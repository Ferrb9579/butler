//! A terminal of a server on the phone's screen. The shell runs on the server
//! and goes on without the phone; what it wrote is sent again when somebody
//! looks.

use crate::{
    phone::{Phone, here},
    shelf::Desk,
    typewriter::{GUARD, Typewriter, with_modifiers},
};
use butler_protocol::{TerminalId, TerminalPlace, TerminalSize, ThreadId};
use butler_terminal::{keys, paste};
use butler_workspace::{
    remote::Fault,
    terminal_grid::TerminalGrid,
    terminal_worker::{MAX_PASTE_BYTES, RejectedInput, SessionStatus, TerminalWorker},
};
use incular::{
    prelude::*,
    text::{TextEditingSubscription, TextEditingValue},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Somebody else's size holds once it lasted this long. What the server sends
/// again of the past also names the sizes that it was written for, and plain
/// output wraps better at the phone's own width.
const LASTING: Duration = Duration::from_millis(1200);
/// The keyboard slides in, and a shell draws its line again at every size.
const STILL: Duration = Duration::from_millis(180);
const PIECES: usize = 32;

/// Ctrl or Alt, which a thumb cannot hold down.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Held {
    #[default]
    No,
    /// For the next key.
    Once,
    /// Until it is tapped again.
    Locked,
}

impl Held {
    pub fn tapped(self) -> Self {
        match self {
            Self::No => Self::Once,
            Self::Once => Self::Locked,
            Self::Locked => Self::No,
        }
    }
}

pub struct Shell {
    worker: TerminalWorker,
    grid: RefCell<TerminalGrid>,
    /// What fits on the phone.
    fits: Cell<TerminalSize>,
    /// The size that the server was asked for last.
    asked: Cell<TerminalSize>,
    /// The size that someone else gave it, and since when.
    foreign: Cell<Option<(TerminalSize, Instant)>>,
    typewriter: RefCell<Typewriter>,
    /// The field that nobody sees.
    pub field: TextEditingController,
    pub focus: FocusNode,
    pub scroll: ScrollController,
    pub ctrl: Signal<Held>,
    pub alt: Signal<Held>,
    changed: Signal<u64>,
    told: Arc<AtomicBool>,
    _watch: TextEditingSubscription,
}

impl Shell {
    fn new(
        id: TerminalId,
        size: TerminalSize,
        open: impl FnOnce() -> Result<TerminalWorker, Fault>,
        ui: UiDispatcher,
    ) -> Result<Rc<Self>, Fault> {
        let worker = open()?;
        let grid = TerminalGrid::new(size.rows, size.cols).map_err(Fault::from)?;
        let told = Arc::new(AtomicBool::new(false));
        {
            let told = told.clone();
            worker.on_change(move || {
                // One message at a time, however fast the terminal writes.
                if !told.swap(true, Ordering::AcqRel) {
                    ui.dispatch(move |_| here(|phone| phone.hear_shell(id)));
                }
            });
        }
        let field = TextEditingController::new();
        field.set_value(guard());
        let watch = field.observe_user_edits(move |value: &TextEditingValue| {
            let now = value.text.to_string();
            here(|phone| {
                if let Some(shell) = phone.shell_if_open(id) {
                    shell.edited(phone, id, &now);
                }
            });
        });
        Ok(Rc::new(Self {
            worker,
            grid: RefCell::new(grid),
            fits: Cell::new(size),
            asked: Cell::new(size),
            foreign: Cell::new(None),
            typewriter: RefCell::default(),
            field,
            focus: FocusNode::new(),
            scroll: ScrollController::new(),
            ctrl: Signal::new(Held::No),
            alt: Signal::new(Held::No),
            changed: Signal::new(0),
            told,
            _watch: watch,
        }))
    }

    /// Whoever builds with it builds again when something changed.
    pub fn look<T>(&self, look: impl FnOnce(&TerminalGrid) -> T) -> T {
        self.changed.get();
        look(&self.grid.borrow())
    }

    pub fn status(&self) -> SessionStatus {
        self.changed.get();
        self.worker.status()
    }

    /// Whether another device looks at it with a size of its own.
    pub fn is_foreign(&self) -> bool {
        self.changed.get();
        let (rows, cols) = self.grid.borrow().screen().size();
        let fits = self.asked.get();
        (rows.get(), cols.get()) != (fits.rows, fits.cols)
    }

    fn change(&self) {
        self.changed.update(|count| *count += 1);
    }

    /// Takes what came. True if there is more.
    fn take(&self) -> bool {
        self.told.store(false, Ordering::Release);
        let before = self.history();
        let mut last = None;
        let received = {
            let mut grid = self.grid.borrow_mut();
            self.worker
                .drain_sized(&mut grid, PIECES, |_, size| last = Some(size.into()))
        };
        if let Some(size) = last {
            let own = size == self.asked.get();
            self.foreign.set((!own).then(|| (size, Instant::now())));
            if own {
                self.fit_grid(size);
            }
        }
        // Further up, the same lines stay under the eyes.
        let after = self.history();
        if before != after || received > 0 {
            self.change();
        }
        received > 0
    }

    /// True while it has to be asked again later.
    fn settle_size(&self) -> bool {
        let Some((size, since)) = self.foreign.get() else {
            return false;
        };
        let ended = !is_open(&self.worker.status());
        if !ended && since.elapsed() < LASTING {
            return true;
        }
        self.foreign.set(None);
        if ended {
            return false;
        }
        self.fit_grid(size);
        false
    }

    fn fit_grid(&self, size: TerminalSize) {
        // The server takes only sizes that a grid can have.
        if self.grid.borrow_mut().resize(size.rows, size.cols).is_ok() {
            self.change();
        }
    }

    /// Takes the terminal for this phone's screen.
    pub fn claim(&self) {
        let size = self.fits.get();
        if self.worker.resize(size.into()).is_ok() {
            self.asked.set(size);
            self.foreign.set(None);
            self.fit_grid(size);
        }
    }

    /// Its page can hold it for another frame.
    pub fn leave(&self) {
        self.worker.leave();
    }

    /// How many lines are above the screen.
    pub fn history(&self) -> usize {
        self.grid.borrow().screen().scrollback_len()
    }

    /// Shows what is so many lines above the newest.
    pub fn scroll_to(&self, lines: usize) {
        let mut grid = self.grid.borrow_mut();
        if grid.screen().scrollback() != lines {
            grid.scrollback(lines);
            drop(grid);
            self.change();
        }
    }

    // What the user does.

    fn edited(&self, phone: &Phone, id: TerminalId, now: &str) {
        let typing = self.typewriter.borrow_mut().edit(now);
        let mut bytes = vec![0x7f; typing.taken_back];
        if !typing.typed.is_empty() {
            bytes.extend(with_modifiers(
                &typing.typed,
                let_go(&self.ctrl),
                let_go(&self.alt),
            ));
        }
        self.send(phone, &bytes);
        if self.typewriter.borrow().must_start_over() {
            // Not within the edit that it follows.
            phone.ui().dispatch(move |_| {
                here(|phone| {
                    if let Some(shell) = phone.shell_if_open(id) {
                        shell.start_over();
                    }
                });
            });
        }
    }

    fn start_over(&self) {
        if self.typewriter.borrow().must_start_over() {
            self.typewriter.borrow_mut().start_over();
            self.field.set_value(guard());
        }
    }

    /// A key of a keyboard that is plugged in and is no letter. False if the
    /// shell has no use for it.
    pub fn plugged_in(&self, phone: &Phone, event: &KeyboardEvent) -> bool {
        if !event.state.is_down() {
            return false;
        }
        match &event.key {
            // These reach the field as edits.
            KeyboardKey::Named(NamedKey::Enter | NamedKey::Backspace) => false,
            KeyboardKey::Named(key) => self.press_with(phone, *key, event.modifiers),
            KeyboardKey::Character(sign) => {
                let (ctrl, alt) = (event.modifiers.ctrl(), event.modifiers.alt());
                if ctrl {
                    self.send(phone, &with_modifiers(sign, ctrl, alt));
                }
                ctrl
            }
        }
    }

    /// One of the keys that Android's keyboard does not have.
    pub fn press(&self, phone: &Phone, key: NamedKey) {
        self.press_with(phone, key, Modifiers::empty());
    }

    /// False for a key that means nothing to a shell.
    fn press_with(&self, phone: &Phone, key: NamedKey, mut modifiers: Modifiers) -> bool {
        if let_go(&self.ctrl) {
            modifiers |= Modifiers::CONTROL;
        }
        if let_go(&self.alt) {
            modifiers |= Modifiers::ALT;
        }
        let (cursor, keypad) = {
            let grid = self.grid.borrow();
            let screen = grid.screen();
            (screen.application_cursor(), screen.application_keypad())
        };
        let bytes = keys::encode(key, modifiers, cursor, keypad);
        if let Some(bytes) = &bytes {
            self.send(phone, bytes);
        }
        bytes.is_some()
    }

    pub fn type_sign(&self, phone: &Phone, sign: &str) {
        let bytes = with_modifiers(sign, let_go(&self.ctrl), let_go(&self.alt));
        self.send(phone, &bytes);
    }

    pub fn interrupt(&self, phone: &Phone) {
        self.send(phone, &[3]);
    }

    fn paste(&self, phone: &Phone, text: &str) {
        let bracketed = self.grid.borrow().screen().bracketed_paste();
        let bytes = paste::encode(text, bracketed);
        if bytes.len() > MAX_PASTE_BYTES {
            phone.say("That is too much to paste.");
        } else {
            self.send(phone, &bytes);
        }
    }

    fn send(&self, phone: &Phone, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        // Whoever types wants to see it.
        let _ = self.scroll.jump_to(0.0);
        self.scroll_to(0);
        match self.worker.send_paste(bytes.to_owned()) {
            Ok(()) => {}
            Err(RejectedInput::Full) => {
                phone.say("Not sent. The server can't be reached right now.");
            }
            Err(_) => phone.say("This terminal has ended."),
        }
    }

    /// All that the phone has of it, oldest first, to select and copy.
    pub fn text(&self) -> String {
        let mut grid = self.grid.borrow_mut();
        let back = grid.screen().scrollback();
        let (rows, cols) = grid.screen().size();
        let (rows, cols) = (usize::from(rows.get()), cols.get());
        let all = grid.screen().scrollback_len() + rows;
        let mut text = String::new();
        let mut seen = 0;
        while seen < all {
            // The last screen can begin with lines that were seen.
            grid.scrollback((all - rows).saturating_sub(seen));
            let screen = grid.screen();
            let first = all - rows - screen.scrollback();
            for (at, line) in screen.rows(0, cols).enumerate().skip(seen - first) {
                let wrapped = u16::try_from(at).is_ok_and(|at| screen.row_wrapped(at));
                if wrapped {
                    text.push_str(&line);
                } else {
                    text.push_str(line.trim_end());
                    text.push('\n');
                }
            }
            seen = first + rows;
        }
        grid.scrollback(back);
        text.truncate(text.trim_end().len());
        text
    }
}

/// The cursor stands after it, or Backspace would find nothing.
fn guard() -> TextEditingValue {
    TextEditingValue::new(GUARD).with_selection(TextSelection::collapsed(GUARD.len()))
}

pub fn is_open(status: &SessionStatus) -> bool {
    matches!(status, SessionStatus::Starting | SessionStatus::Running)
}

/// Whether the key counts for what is typed now. Once is then over.
fn let_go(held: &Signal<Held>) -> bool {
    let now = held.get_untracked();
    if now == Held::Once {
        held.set(Held::No);
    }
    now != Held::No
}

impl Phone {
    /// Called by the page each time that it is laid out. The terminal is there
    /// from the first time that the page knows how much fits.
    pub fn fit_shell(&self, desk: Desk, id: TerminalId, size: TerminalSize) {
        let known = self.shell_if_open(id);
        if known.is_some_and(|shell| shell.fits.get() == size) {
            return;
        }
        // Nothing may change while the page is being built.
        self.ui().dispatch(move |_| {
            here(|phone| match phone.shell_if_open(id) {
                Some(shell) if shell.fits.get().cols == size.cols => phone.fit(id, &shell, size),
                old => {
                    drop(old);
                    phone.show_shell(desk, id, size);
                }
            });
        });
    }

    fn show_shell(&self, desk: Desk, id: TerminalId, size: TerminalSize) {
        if !self.shows_terminal(id) {
            return;
        }
        // At another width the server sends it all once more, so that long
        // lines wrap anew instead of being cut.
        self.leave_shell(id);
        let Some(project) = self.project(desk) else {
            return;
        };
        let new = self.take_new_terminal(id);
        let open = || {
            if new {
                let thread = self.thread_of(desk);
                project.open_terminal(id, thread, TerminalPlace::Panel, size)
            } else {
                project.show_terminal(id, size)
            }
        };
        match Shell::new(id, size, open, self.ui()) {
            Ok(shell) => {
                if !new {
                    let _ = shell.worker.resize(size.into());
                }
                self.keep_shell(id, shell);
                if new {
                    // The field is there after the next frame. One that is
                    // opened again is mostly for reading first.
                    self.later(STILL, move |phone| {
                        if let Some(shell) = phone.shell_if_open(id) {
                            shell.focus.request_focus();
                        }
                    });
                }
            }
            Err(problem) => self.say(problem.message),
        }
    }

    /// Changes the height once it has stopped changing.
    fn fit(&self, id: TerminalId, shell: &Rc<Shell>, size: TerminalSize) {
        if shell.fits.replace(size) == size {
            return;
        }
        self.later(STILL, move |phone| {
            let Some(shell) = phone.shell_if_open(id) else {
                return;
            };
            if shell.fits.get() == size && shell.asked.get() != size && !shell.is_foreign() {
                shell.claim();
            }
        });
    }

    fn hear_shell(&self, id: TerminalId) {
        let Some(shell) = self.shell_if_open(id) else {
            return;
        };
        let status = shell.worker.status();
        if shell.take() {
            self.ui()
                .dispatch(move |_| here(|phone| phone.hear_shell(id)));
        }
        if shell.settle_size() {
            self.later(LASTING, move |phone| {
                if let Some(shell) = phone.shell_if_open(id) {
                    shell.settle_size();
                }
            });
        }
        if !is_open(&status) {
            shell.change();
        }
    }

    /// The chat that a terminal is kept with. On the desktop it shows there.
    fn thread_of(&self, desk: Desk) -> ThreadId {
        desk.thread
            .or_else(|| {
                self.with(desk.server, |known| {
                    let mut threads = known.overview().threads.iter();
                    threads
                        .find(|thread| thread.project == desk.project)
                        .map(|thread| thread.id)
                })
                .flatten()
            })
            .unwrap_or_else(ThreadId::new)
    }

    pub fn paste_into(&self, id: TerminalId) {
        use incular::platform::{TransferFormat, TransferReadRequest};
        self.ui().dispatch(move |runtime| {
            let request = TransferReadRequest::format(TransferFormat::PlainText);
            let text = runtime.read_clipboard(request).ok().and_then(|read| {
                read.plain_text_value()
                    .ok()
                    .flatten()
                    .map(|it| it.to_string())
            });
            here(|phone| match (phone.shell_if_open(id), text) {
                (Some(shell), Some(text)) if !text.is_empty() => shell.paste(phone, &text),
                (Some(_), _) => phone.say("There is nothing to paste."),
                (None, _) => {}
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler_workspace::terminal_worker::{Feed, Line, LineInput, PtySize};

    fn shell(rows: u16, cols: u16) -> (Rc<Shell>, Feed) {
        shell_with(rows, cols, Box::new(|_| {}))
    }

    type Hears = Box<dyn Fn(LineInput) + Send>;

    fn shell_with(rows: u16, cols: u16, hears: Hears) -> (Rc<Shell>, Feed) {
        struct Heard(Hears);
        impl Line for Heard {
            fn send(&self, input: LineInput) -> Result<(), RejectedInput> {
                (self.0)(input);
                Ok(())
            }
        }
        let size = TerminalSize { rows, cols };
        let app = Application::new(|_| SizedBox::shrink().into()).unwrap();
        let mut feed = None;
        let open = || {
            let line = Box::new(Heard(hears));
            let (worker, its) = TerminalWorker::elsewhere(size.into(), line);
            feed = Some(its);
            Ok(worker)
        };
        let shell = Shell::new(TerminalId::new(), size, open, app.dispatcher()).unwrap();
        (shell, feed.unwrap())
    }

    fn size(rows: u16, cols: u16) -> PtySize {
        TerminalSize { rows, cols }.into()
    }

    /// Opening it again at another width would otherwise be followed by the
    /// old one's leaving, and nothing more would come.
    #[test]
    fn it_leaves_at_once_and_only_once() {
        let (said, hears) = std::sync::mpsc::channel();
        let (shell, _feed) = shell_with(4, 10, Box::new(move |input| said.send(input).unwrap()));
        let held = shell.clone();
        shell.leave();
        assert!(matches!(hears.try_recv(), Ok(LineInput::Leave)));
        drop((shell, held));
        assert!(!hears.try_iter().any(|it| matches!(it, LineInput::Leave)));
    }

    #[test]
    fn what_was_written_wide_wraps_on_the_phone() {
        let (shell, feed) = shell(4, 10);
        feed.resized(size(40, 120));
        feed.output(b"one two three four\r\n$ ".to_vec());
        feed.resized(size(4, 10));
        while shell.take() {}
        assert_eq!(shell.text(), "one two three four\n$");
        assert!(!shell.is_foreign());
        assert!(!shell.settle_size());
    }

    #[test]
    fn the_size_of_another_device_holds_once_it_lasts() {
        let (shell, feed) = shell(4, 10);
        feed.resized(size(4, 20));
        while shell.take() {}
        assert!(shell.settle_size(), "it is new");
        assert!(!shell.is_foreign());
        let (since, long) = (shell.foreign.get().unwrap(), LASTING * 2);
        shell
            .foreign
            .set(Some((since.0, since.1.checked_sub(long).unwrap())));
        assert!(!shell.settle_size());
        assert!(shell.is_foreign());
        shell.claim();
        assert!(!shell.is_foreign());
    }

    #[test]
    fn all_of_its_text_can_be_copied_once() {
        let (shell, feed) = shell(3, 10);
        for line in 1..=8 {
            feed.output(format!("line {line}\r\n").into_bytes());
        }
        feed.output(b"a line that is too long".to_vec());
        while shell.take() {}
        shell.scroll_to(2);
        let text = shell.text();
        let expected: String = (1..=8).map(|line| format!("line {line}\n")).collect();
        assert_eq!(text, expected + "a line that is too long");
        assert_eq!(shell.grid.borrow().screen().scrollback(), 2);
    }

    #[test]
    fn a_held_key_counts_once_or_until_it_is_let_go() {
        let held = Signal::new(Held::No.tapped());
        assert!(let_go(&held));
        assert!(!let_go(&held));
        held.set(Held::No.tapped().tapped());
        assert!(let_go(&held) && let_go(&held));
        held.update(|held| *held = held.tapped());
        assert!(!let_go(&held));
    }
}
