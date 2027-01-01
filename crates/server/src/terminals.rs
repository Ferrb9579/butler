//! The shells that apps opened. They go on without the app, and the newest
//! part of what they wrote is kept for the next one that looks.

use butler_protocol::{
    Bytes, DeviceId, NewTerminal, Terminal, TerminalId, TerminalNews, TerminalSize,
};
use butler_workspace::{
    terminal_grid::{MAX_COLS, MAX_ROWS},
    terminal_worker::{
        MAX_PASTE_BYTES, Piece, RejectedInput, SessionStatus, TerminalWorker,
        interactive_shell_command,
    },
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::Notify;

/// How much of a terminal's output is kept.
const KEPT: usize = 1024 * 1024;
/// A shell waits when an app that looks at it has drawn so much less.
const AHEAD: u64 = 256 * 1024;
/// As much as one message carries.
const PIECE: usize = 64 * 1024;
const MOST: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    #[error("This server has {MOST} open terminals. Close some first.")]
    TooMany,
    #[error("That terminal is no longer open.")]
    Gone,
    #[error("The terminal takes no more input now.")]
    Busy,
    #[error("That is not a size for a terminal.")]
    Size,
    #[error("Could not open a terminal: {0}")]
    Io(#[from] io::Error),
}

/// One connection of an app.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Viewer(u64);

impl Viewer {
    #[expect(clippy::new_without_default, reason = "every one is different")]
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Output, and how much came before it.
#[derive(Default)]
struct Kept {
    from: u64,
    bytes: VecDeque<u8>,
    /// From where on the terminal had which size. Output only makes sense at
    /// the size that it was written for.
    sizes: VecDeque<(u64, TerminalSize)>,
}

impl Kept {
    fn end(&self) -> u64 {
        self.from + self.bytes.len() as u64
    }

    fn add(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
        let over = self.bytes.len().saturating_sub(KEPT);
        self.bytes.drain(..over);
        self.from += over as u64;
        while self.sizes.get(1).is_some_and(|(at, _)| *at <= self.from) {
            self.sizes.pop_front();
        }
    }

    fn sized(&mut self, size: TerminalSize) {
        let end = self.end();
        match self.sizes.back_mut() {
            Some((_, last)) if *last == size => {}
            Some((at, last)) if *at == end => *last = size,
            _ => self.sizes.push_back((end, size)),
        }
    }

    fn size_at(&self, place: u64) -> Option<TerminalSize> {
        let before = self.sizes.iter().rev().find(|(at, _)| *at <= place);
        before.or(self.sizes.front()).map(|(_, size)| *size)
    }

    fn after(&self, seen: u64) -> Option<(u64, Vec<u8>)> {
        let from = seen.max(self.from);
        let skipped = usize::try_from(from - self.from).ok()?;
        let next_size = self.sizes.iter().find(|(at, _)| *at > from);
        let most = next_size.map_or(PIECE, |(at, _)| {
            usize::try_from(at - from).map_or(PIECE, |left| left.min(PIECE))
        });
        let bytes: Vec<u8> = self
            .bytes
            .iter()
            .skip(skipped)
            .take(most)
            .copied()
            .collect();
        (!bytes.is_empty()).then_some((from, bytes))
    }
}

struct Open {
    about: Terminal,
    owner: DeviceId,
    worker: TerminalWorker,
    kept: Kept,
    /// All of its output is in `kept`.
    ended: bool,
    /// How much each connection that looks at it has drawn.
    viewers: HashMap<Viewer, u64>,
    room: Arc<Notify>,
}

impl Open {
    fn waits(&self) -> bool {
        let slowest = self.viewers.values().min();
        slowest.is_some_and(|drawn| self.kept.end().saturating_sub(*drawn) > AHEAD)
    }
}

#[derive(Default)]
struct All {
    open: BTreeMap<u64, Open>,
    count: u64,
    stopping: bool,
}

impl All {
    fn get(&mut self, id: TerminalId) -> Result<&mut Open, TerminalError> {
        self.open
            .values_mut()
            .find(|open| open.about.id == id)
            .ok_or(TerminalError::Gone)
    }
}

/// What a connection was sent of a terminal.
#[derive(Clone, Copy, Debug)]
pub struct Sent {
    pub bytes: u64,
    pub size: Option<TerminalSize>,
}

type Tell = Arc<dyn Fn(TerminalId) + Send + Sync>;

#[derive(Clone)]
pub struct Terminals {
    all: Arc<Mutex<All>>,
    /// Something about this one is new.
    tell: Tell,
}

impl Terminals {
    pub fn new(tell: impl Fn(TerminalId) + Send + Sync + 'static) -> Self {
        Self {
            all: Arc::default(),
            tell: Arc::new(tell),
        }
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Vec<Terminal> {
        let all = self.all();
        all.open.values().map(|open| open.about.clone()).collect()
    }

    /// Must be called inside a Tokio runtime. Asking twice opens one.
    pub fn open(
        &self,
        new: NewTerminal,
        folder: &Path,
        owner: DeviceId,
    ) -> Result<(), TerminalError> {
        let mut all = self.all();
        if all.stopping {
            return Err(TerminalError::Gone);
        }
        if all.get(new.terminal).is_ok() {
            return Ok(());
        }
        if all.open.len() >= MOST {
            // One whose shell has ended makes room.
            let ended = all.open.iter().find(|(_, open)| open.ended);
            let key = ended.map(|(key, _)| *key).ok_or(TerminalError::TooMany)?;
            all.open.remove(&key);
        }
        let mut command = interactive_shell_command();
        command.cwd(folder);
        command.env("TERM", "xterm-256color");
        // What scripts written for T3 Code look for.
        command.env("T3CODE_PROJECT_ROOT", folder);
        let worker = TerminalWorker::start(command, checked(new.size)?.into())?;
        let output = worker.output();
        let room = Arc::new(Notify::new());
        all.count += 1;
        let key = all.count;
        {
            let (terminals, id) = (self.clone(), new.terminal);
            worker.on_change(move || (terminals.tell)(id));
        }
        all.open.insert(
            key,
            Open {
                about: Terminal {
                    id: new.terminal,
                    project: new.project,
                    thread: new.thread,
                    place: new.place,
                },
                owner,
                worker,
                kept: Kept::default(),
                ended: false,
                viewers: HashMap::new(),
                room: room.clone(),
            },
        );
        drop(all);
        let terminals = self.clone();
        tokio::spawn(async move { terminals.listen(key, new.terminal, output, room).await });
        Ok(())
    }

    async fn listen(
        &self,
        key: u64,
        id: TerminalId,
        output: async_channel::Receiver<Piece>,
        room: Arc<Notify>,
    ) {
        loop {
            // Asked before looking, so that no wake is missed.
            let more_room = room.notified();
            let waits = self.all().open.get(&key).is_some_and(Open::waits);
            if waits {
                more_room.await;
                continue;
            }
            let received = output.recv().await;
            let mut all = self.all();
            let Some(open) = all.open.get_mut(&key) else {
                return;
            };
            match received {
                Ok(Piece::Bytes(bytes)) => {
                    open.kept.sized(open.worker.applied_size().into());
                    open.kept.add(&bytes);
                }
                Ok(Piece::Size(_)) => {}
                Err(_) => {
                    open.ended = true;
                    drop(all);
                    (self.tell)(id);
                    return;
                }
            }
            drop(all);
            (self.tell)(id);
        }
    }

    pub fn write(&self, id: TerminalId, Bytes(input): Bytes) -> Result<(), TerminalError> {
        if input.len() > MAX_PASTE_BYTES {
            return Err(TerminalError::Busy);
        }
        let mut all = self.all();
        all.get(id)?
            .worker
            .send_paste(input)
            .map_err(|problem| match problem {
                RejectedInput::Closed => TerminalError::Gone,
                _ => TerminalError::Busy,
            })
    }

    pub fn resize(&self, id: TerminalId, size: TerminalSize) -> Result<(), TerminalError> {
        let size = checked(size)?;
        match self.all().get(id)?.worker.resize(size.into()) {
            Ok(()) | Err(RejectedInput::Closed) => Ok(()),
            Err(_) => Err(TerminalError::Busy),
        }
    }

    /// Asking twice is fine.
    pub fn close(&self, id: TerminalId) {
        self.close_if(|open, _| open.id == id);
    }

    /// Dropping a worker ends its shell and what runs in it.
    pub fn close_if(&self, unwanted: impl Fn(&Terminal, DeviceId) -> bool) -> usize {
        let mut all = self.all();
        let keys: Vec<_> = all
            .open
            .iter()
            .filter(|(_, open)| unwanted(&open.about, open.owner))
            .map(|(key, _)| *key)
            .collect();
        let closed: Vec<_> = keys.iter().filter_map(|key| all.open.remove(key)).collect();
        drop(all);
        for open in &closed {
            open.room.notify_one();
            (self.tell)(open.about.id);
        }
        closed.len()
    }

    pub fn stop(&self) -> usize {
        self.all().stopping = true;
        self.close_if(|_, _| true)
    }

    /// The next thing this connection has not been sent yet.
    pub fn next(&self, id: TerminalId, viewer: Viewer, sent: &mut Sent) -> Option<TerminalNews> {
        let mut all = self.all();
        let Ok(open) = all.get(id) else {
            return Some(TerminalNews::Ended {
                code: None,
                problem: None,
            });
        };
        open.kept.sized(open.worker.applied_size().into());
        // Another terminal by this name had more.
        sent.bytes = sent.bytes.min(open.kept.end());
        if let Some(size) = open.kept.size_at(sent.bytes)
            && sent.size != Some(size)
        {
            sent.size = Some(size);
            return Some(TerminalNews::Resized { size });
        }
        let drawn = *open.viewers.entry(viewer).or_insert(sent.bytes);
        if sent.bytes.saturating_sub(drawn) > AHEAD {
            return None;
        }
        if let Some((from, bytes)) = open.kept.after(sent.bytes) {
            if from > sent.bytes {
                // What is no longer kept will never be drawn.
                open.viewers.insert(viewer, from);
            }
            sent.bytes = from + bytes.len() as u64;
            return Some(TerminalNews::Output {
                from,
                bytes: Bytes(bytes),
            });
        }
        if !open.ended {
            return None;
        }
        let (code, problem) = match open.worker.status() {
            SessionStatus::Starting | SessionStatus::Running => return None,
            SessionStatus::Exited(code) => (Some(code), None),
            SessionStatus::Failed(problem) => (None, Some(problem)),
            SessionStatus::Lost | SessionStatus::Closed => (None, None),
        };
        Some(TerminalNews::Ended { code, problem })
    }

    pub fn drew(&self, id: TerminalId, viewer: Viewer, bytes: u64) {
        if let Ok(open) = self.all().get(id)
            && let Some(drawn) = open.viewers.get_mut(&viewer)
        {
            *drawn = bytes.max(*drawn).min(open.kept.end());
            open.room.notify_one();
        }
    }

    pub fn leave(&self, id: TerminalId, viewer: Viewer) {
        if let Ok(open) = self.all().get(id) {
            open.viewers.remove(&viewer);
            open.room.notify_one();
        }
    }
}

fn checked(size: TerminalSize) -> Result<TerminalSize, TerminalError> {
    let fits = (1..=MAX_ROWS).contains(&size.rows) && (1..=MAX_COLS).contains(&size.cols);
    fits.then_some(size).ok_or(TerminalError::Size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_output_is_kept_and_its_place_is_known() {
        let mut kept = Kept::default();
        kept.add(b"hello");
        assert_eq!(kept.after(2), Some((2, b"llo".to_vec())));
        assert_eq!(kept.after(5), None);
        kept.add(&vec![b'x'; KEPT]);
        assert_eq!(kept.end(), 5 + KEPT as u64);
        let (from, bytes) = kept.after(0).unwrap();
        assert_eq!((from, bytes.len()), (5, PIECE));
        assert_eq!(kept.after(kept.end()), None);
    }

    #[test]
    fn output_is_sent_with_the_size_it_was_written_for() {
        let size = |cols| TerminalSize { rows: 24, cols };
        let mut kept = Kept::default();
        kept.sized(size(80));
        kept.add(b"wide");
        kept.sized(size(40));
        kept.sized(size(50));
        kept.add(b"narrow");
        assert_eq!(kept.size_at(0), Some(size(80)));
        assert_eq!(kept.after(0), Some((0, b"wide".to_vec())));
        assert_eq!(kept.size_at(4), Some(size(50)));
        assert_eq!(kept.after(4), Some((4, b"narrow".to_vec())));
        kept.add(&vec![b'x'; KEPT]);
        assert_eq!(kept.sizes.len(), 1);
        assert_eq!(kept.size_at(0), Some(size(50)));
    }
}
