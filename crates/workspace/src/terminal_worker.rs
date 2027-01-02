//! Worker-owned local terminal. Requests are bounded; Close is a separate
//! signal that never has to wait behind pending PTY input or output.
use crate::{
    local_pty::{CancelOutput, LocalPty},
    terminal_grid::TerminalGrid,
};
use portable_pty::CommandBuilder;
pub use portable_pty::PtySize;
use std::{
    io::{self, Read},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

const CHUNK_BYTES: usize = 4096;
/// Each explicit paste occupies one queue slot and is sent in order.
pub const MAX_PASTE_BYTES: usize = 64 * 1024;
const INPUT_QUEUE: usize = 32;
const OUTPUT_QUEUE: usize = 32;
const POLL_INTERVAL: Duration = Duration::from_millis(12);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionStatus {
    Starting,
    Running,
    Exited(u32),
    Failed(String),
    /// It was on a server, which no longer has it.
    Lost,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectedInput {
    Closed,
    Full,
    TooLarge,
    InvalidSize,
}

enum Input {
    Data(Vec<u8>),
    Resize(PtySize),
}

struct Shared {
    closing: AtomicBool,
    reader_done: AtomicBool,
    status: Mutex<SessionStatus>,
    applied_size: Mutex<PtySize>,
    cancel: Mutex<Option<CancelOutput>>,
    wake: Mutex<Option<Wake>>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// What an app wants of a terminal that runs on a server.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LineInput {
    Data(Vec<u8>),
    Resize(PtySize),
    /// So many more bytes were drawn, so as many more can come.
    Drawn(usize),
    Close,
    /// The app is done looking. The terminal goes on.
    Leave,
}

/// The way to a terminal on a server. It never waits.
pub trait Line: Send {
    fn send(&self, input: LineInput) -> Result<(), RejectedInput>;
}

/// How much is drawn before the server hears of it.
const DRAWN: usize = 64 * 1024;

enum End {
    Here(mpsc::SyncSender<Input>),
    There {
        line: Box<dyn Line>,
        drawn: AtomicUsize,
    },
}

/// What a terminal writes, and where its size changed in between.
pub enum Piece {
    Bytes(Vec<u8>),
    Size(PtySize),
}

/// What a connection passes on from a terminal on a server.
pub struct Feed {
    output: async_channel::Sender<Piece>,
    shared: Arc<Shared>,
}

impl Feed {
    /// False once nobody looks any more.
    pub fn output(&self, bytes: Vec<u8>) -> bool {
        let taken = self.output.try_send(Piece::Bytes(bytes)).is_ok();
        self.shared.changed();
        taken
    }

    /// Something was missed, so what is on the screen no longer holds.
    pub fn reset(&self) {
        self.output(b"\x1bc".to_vec());
    }

    pub fn resized(&self, size: PtySize) {
        if validate(size).is_ok() {
            let _ = self.output.try_send(Piece::Size(size));
            self.shared.changed();
        }
    }

    pub fn status(&self, status: SessionStatus) {
        let ended = matches!(
            status,
            SessionStatus::Exited(_)
                | SessionStatus::Failed(_)
                | SessionStatus::Lost
                | SessionStatus::Closed
        );
        if ended {
            self.output.close();
            self.shared.reader_done.store(true, Ordering::Release);
        }
        self.shared.set(status);
    }
}

pub struct TerminalWorker {
    end: End,
    output: async_channel::Receiver<Piece>,
    shared: Arc<Shared>,
}

/// Native shell startup, independent of the pane or drawer hosting the PTY.
/// On POSIX an explicit argv preserves T3Code's interactive, non-login
/// Linux bash behavior (portable-pty's default always requests login).
pub fn interactive_shell_command() -> CommandBuilder {
    #[cfg(unix)]
    {
        let inherited = CommandBuilder::new_default_prog();
        let shell = inherited.get_shell();
        return posix_shell_command(&shell, cfg!(target_os = "macos"));
    }
    #[cfg(windows)]
    windows_shell_command()
}

/// PowerShell 7, or else the PowerShell that Windows has. Both print other
/// programs' words in the console's old code page unless they are told not to.
#[cfg(windows)]
fn windows_shell_command() -> CommandBuilder {
    const UTF_8: &str =
        "[Console]::OutputEncoding = $OutputEncoding = [System.Text.UTF8Encoding]::new()";
    let Ok(shell) = which::which("pwsh.exe").or_else(|_| which::which("powershell.exe")) else {
        return CommandBuilder::new_default_prog();
    };
    let mut command = CommandBuilder::new(shell);
    command.args(["-NoLogo", "-NoExit", "-Command", UTF_8]);
    command
}

#[cfg(unix)]
fn posix_shell_command(shell: &str, macos: bool) -> CommandBuilder {
    let mut command = CommandBuilder::new(shell);
    match std::path::Path::new(shell)
        .file_name()
        .and_then(|part| part.to_str())
    {
        Some("zsh") => command.args(["-o", "nopromptsp"]),
        Some("bash") if macos => command.arg("-l"),
        _ => {}
    }
    command
}

impl TerminalWorker {
    pub fn start(command: CommandBuilder, size: PtySize) -> io::Result<Self> {
        // Keep the native viewport and the parser on the same valid bounds.
        validate(size)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid terminal size"))?;
        let (input, input_queue) = mpsc::sync_channel(INPUT_QUEUE);
        let (output_queue, output) = async_channel::bounded(OUTPUT_QUEUE);
        let shared = Arc::new(Shared {
            closing: AtomicBool::new(false),
            reader_done: AtomicBool::new(false),
            status: Mutex::new(SessionStatus::Starting),
            applied_size: Mutex::new(size),
            cancel: Mutex::new(None),
            wake: Mutex::new(None),
        });
        let controller = shared.clone();
        thread::Builder::new()
            .name("butler-terminal-control".into())
            .spawn(move || {
                if let Err(error) = work(command, size, input_queue, &output_queue, &controller) {
                    controller.set(SessionStatus::Failed(error.to_string()));
                    controller.stop_reader();
                    output_queue.close();
                    if controller
                        .cancel
                        .lock()
                        .expect("terminal cancel lock")
                        .is_none()
                    {
                        controller.reader_done.store(true, Ordering::Release);
                    }
                }
            })?;
        Ok(Self {
            end: End::Here(input),
            output,
            shared,
        })
    }

    /// A terminal on a server, whose output comes through the `Feed`.
    pub fn elsewhere(size: PtySize, line: Box<dyn Line>) -> (Self, Feed) {
        let (send, output) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            closing: AtomicBool::new(false),
            reader_done: AtomicBool::new(false),
            status: Mutex::new(SessionStatus::Starting),
            applied_size: Mutex::new(size),
            cancel: Mutex::new(None),
            wake: Mutex::new(None),
        });
        let feed = Feed {
            output: send,
            shared: shared.clone(),
        };
        let worker = Self {
            end: End::There {
                line,
                drawn: AtomicUsize::new(0),
            },
            output,
            shared,
        };
        (worker, feed)
    }

    /// For a server, which keeps the bytes instead of drawing them. The shell
    /// waits while they are not taken.
    pub fn output(&self) -> async_channel::Receiver<Piece> {
        self.output.clone()
    }

    /// Calls `wake` from another thread whenever there is something new to
    /// read here, so that the owner need not keep asking.
    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.wake.lock().expect("terminal wake lock") = Some(Arc::new(wake));
        self.shared.changed();
    }

    pub fn status(&self) -> SessionStatus {
        self.shared
            .status
            .lock()
            .expect("terminal status lock")
            .clone()
    }

    /// Most recent dimensions acknowledged by the kernel, not queued UI input.
    pub fn applied_size(&self) -> PtySize {
        *self.shared.applied_size.lock().expect("terminal size lock")
    }

    pub fn send(&self, bytes: &[u8]) -> Result<(), RejectedInput> {
        if bytes.len() > CHUNK_BYTES {
            return Err(RejectedInput::TooLarge);
        }
        self.submit(Input::Data(bytes.to_owned()))
    }

    pub fn send_paste(&self, encoded: Vec<u8>) -> Result<(), RejectedInput> {
        if encoded.len() > MAX_PASTE_BYTES {
            return Err(RejectedInput::TooLarge);
        }
        self.submit(Input::Data(encoded))
    }

    pub fn resize(&self, size: PtySize) -> Result<(), RejectedInput> {
        validate(size)?;
        self.submit(Input::Resize(size))
    }

    fn submit(&self, input: Input) -> Result<(), RejectedInput> {
        // An ended shell reads nothing more, even while its writer still stops.
        let ended = matches!(self.status(), SessionStatus::Exited(_));
        if ended || self.shared.closing.load(Ordering::Acquire) {
            return Err(RejectedInput::Closed);
        }
        match &self.end {
            End::Here(queue) => queue.try_send(input).map_err(|error| match error {
                mpsc::TrySendError::Disconnected(_) => RejectedInput::Closed,
                mpsc::TrySendError::Full(_) => RejectedInput::Full,
            }),
            End::There { line, .. } => line.send(match input {
                Input::Data(data) => LineInput::Data(data),
                Input::Resize(size) => LineInput::Resize(size),
            }),
        }
    }

    /// Feed ordered bytes into a persistent parser. Bound each call so
    /// the renderer can coalesce notifications by frame.
    pub fn drain(&self, grid: &mut TerminalGrid, chunks: usize) -> usize {
        self.drain_sized(grid, chunks, |grid, size| {
            let _ = grid.resize(size.rows, size.cols);
        })
    }

    /// The same for an app that decides itself what a new size does to its
    /// grid. The size given last is `applied_size`.
    pub fn drain_sized(
        &self,
        grid: &mut TerminalGrid,
        chunks: usize,
        mut resized: impl FnMut(&mut TerminalGrid, PtySize),
    ) -> usize {
        let mut received = 0;
        for _ in 0..chunks.min(OUTPUT_QUEUE) {
            let Ok(piece) = self.output.try_recv() else {
                break;
            };
            let bytes = match piece {
                Piece::Bytes(bytes) => bytes,
                Piece::Size(size) => {
                    // Only sizes that a grid can have come this far.
                    resized(grid, size);
                    *self.shared.applied_size.lock().expect("terminal size lock") = size;
                    continue;
                }
            };
            received += bytes.len();
            grid.push(&bytes);
        }
        if let End::There { line, drawn } = &self.end {
            let whole = drawn.load(Ordering::Relaxed) + received;
            drawn.store(if whole < DRAWN { whole } else { 0 }, Ordering::Relaxed);
            if whole >= DRAWN {
                let _ = line.send(LineInput::Drawn(whole));
            }
        }
        received
    }

    pub fn output_closed(&self) -> bool {
        self.shared.reader_done.load(Ordering::Acquire) && self.output.is_empty()
    }

    pub fn close(&self) {
        let first = !self.shared.closing.swap(true, Ordering::AcqRel);
        if let End::There { line, .. } = &self.end
            && first
        {
            let _ = line.send(LineInput::Close);
        }
        // Unblock a reader parked on a full queue before waking poll.
        self.output.close();
        self.shared.stop_reader();
    }
}

impl TerminalWorker {
    /// Done looking at a terminal of a server. Dropping it says the same, but
    /// that can come too late when something still holds it and the terminal
    /// was opened again meanwhile.
    pub fn leave(&self) {
        if let End::There { line, .. } = &self.end
            && !self.shared.closing.swap(true, Ordering::AcqRel)
        {
            let _ = line.send(LineInput::Leave);
        }
    }
}

impl Drop for TerminalWorker {
    fn drop(&mut self) {
        self.leave();
        self.close();
    }
}

impl Shared {
    fn stop_reader(&self) {
        if let Some(cancel) = self.cancel.lock().expect("terminal cancel lock").as_ref() {
            cancel.cancel();
        }
    }

    fn changed(&self) {
        let wake = self.wake.lock().expect("terminal wake lock").clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    fn set(&self, status: SessionStatus) {
        *self.status.lock().expect("terminal status lock") = status;
        self.changed();
    }
}

fn validate(size: PtySize) -> Result<(), RejectedInput> {
    use crate::terminal_grid::{MAX_COLS, MAX_ROWS};
    if (1..=MAX_ROWS).contains(&size.rows) && (1..=MAX_COLS).contains(&size.cols) {
        Ok(())
    } else {
        Err(RejectedInput::InvalidSize)
    }
}

fn work(
    command: CommandBuilder,
    size: PtySize,
    input: mpsc::Receiver<Input>,
    output: &async_channel::Sender<Piece>,
    shared: &Arc<Shared>,
) -> io::Result<()> {
    if shared.closing.load(Ordering::Acquire) {
        output.close();
        shared.reader_done.store(true, Ordering::Release);
        shared.set(SessionStatus::Closed);
        return Ok(());
    }
    let (mut terminal, mut reader, cancel) = LocalPty::spawn_cancellable(command, size)?;
    *shared.applied_size.lock().expect("terminal size lock") = terminal.size()?;
    *shared.cancel.lock().expect("terminal cancel lock") = Some(cancel);
    let bytes = output.clone();
    let read_state = shared.clone();
    let reader_thread = thread::Builder::new()
        .name("butler-terminal-output".into())
        .spawn(move || {
            let mut buffer = [0; CHUNK_BYTES];
            while let Ok(count) = reader.read(&mut buffer) {
                if count == 0
                    || bytes
                        .send_blocking(Piece::Bytes(buffer[..count].to_vec()))
                        .is_err()
                {
                    break;
                }
                read_state.changed();
            }
            bytes.close();
            read_state.reader_done.store(true, Ordering::Release);
            read_state.changed();
        });
    if let Err(error) = reader_thread {
        shared.reader_done.store(true, Ordering::Release);
        return Err(error);
    }
    shared.set(SessionStatus::Running);
    let mut pending = None::<(Vec<u8>, usize)>;
    loop {
        if shared.closing.load(Ordering::Acquire) {
            if let Some(cancel) = shared.cancel.lock().expect("terminal cancel lock").take() {
                cancel.cancel();
            }
            terminal.close()?;
            shared.set(SessionStatus::Closed);
            return Ok(());
        }
        if let Some(exit) = terminal.try_wait()? {
            // Scope the process and byte-stream lifetimes independently.
            // The reader may still hold the last output or see a slave
            // inherited by a descendant; explicit Close cancels it.
            shared.set(SessionStatus::Exited(exit.exit_code()));
            return Ok(());
        }
        if let Some((data, sent)) = pending.as_mut() {
            match terminal.write_input(&data[*sent..data.len().min(*sent + CHUNK_BYTES)]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => {
                    *sent += count;
                    if *sent == data.len() {
                        pending = None;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(POLL_INTERVAL)
                }
                Err(error) => return Err(error),
            }
            continue;
        }
        match input.recv_timeout(POLL_INTERVAL) {
            Ok(command) => {
                // Close can race with receive; never submit a queued line
                // after the controller has observed its close request.
                if shared.closing.load(Ordering::Acquire) {
                    continue;
                }
                match command {
                    Input::Data(data) if !data.is_empty() => pending = Some((data, 0)),
                    Input::Data(_) => {}
                    Input::Resize(size) => {
                        terminal.resize(size)?;
                        *shared.applied_size.lock().expect("terminal size lock") =
                            terminal.size()?;
                        shared.changed();
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                shared.closing.store(true, Ordering::Release);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::RealPath;
    use std::time::Instant;

    fn size(rows: u16, cols: u16) -> PtySize {
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    fn shell(script: &str) -> CommandBuilder {
        #[cfg(unix)]
        let mut command = {
            let mut command = CommandBuilder::new("/bin/sh");
            command.env_clear();
            command.env("PATH", "/usr/bin:/bin");
            command
        };
        // Git for Windows brings the same programs.
        #[cfg(windows)]
        let mut command = {
            let git = which::which("git").unwrap();
            let tools = git
                .ancestors()
                .map(|folder| folder.join("usr").join("bin"))
                .find(|folder| folder.join("sh.exe").is_file())
                .unwrap();
            let mut command = CommandBuilder::new(tools.join("sh.exe"));
            command.env("PATH", tools);
            command
        };
        command.args(["-c", script]);
        command
    }

    fn until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(6);
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "terminal worker fixture timed out"
            );
            thread::sleep(Duration::from_millis(8));
        }
    }

    #[cfg(unix)]
    #[test]
    fn posix_shell_flags_match_reference_startup() {
        assert_eq!(
            posix_shell_command("/bin/bash", false).get_argv(),
            &["/bin/bash"]
        );
        assert_eq!(
            posix_shell_command("/bin/bash", true).get_argv(),
            &["/bin/bash", "-l"]
        );
        for macos in [false, true] {
            assert_eq!(
                posix_shell_command("/tmp/my shell/zsh", macos).get_argv(),
                &["/tmp/my shell/zsh", "-o", "nopromptsp"],
            );
            assert_eq!(
                posix_shell_command("/bin/sh", macos).get_argv(),
                &["/bin/sh"]
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_bash_keeps_interactive_non_login_startup_in_the_real_pty() {
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        use std::os::unix::fs::DirBuilderExt;
        let path = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-pty-shell-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        let home = Temp(path);
        std::fs::write(
            home.0.join(".bashrc"),
            "PS1='FixturePrompt>'\nprintf 'FixtureRcLoaded\\n'\n",
        )
        .unwrap();
        let mut command = posix_shell_command("/bin/bash", false);
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.env("TERM", "xterm-256color");
        command.env("HOME", &home.0);
        command.cwd(&home.0);
        let worker = TerminalWorker::start(command, size(24, 110)).unwrap();
        let mut grid = TerminalGrid::new(24, 110).unwrap();
        until(|| {
            worker.drain(&mut grid, 8);
            let text = grid.screen().contents();
            assert!(
                !matches!(
                    worker.status(),
                    SessionStatus::Failed(_) | SessionStatus::Exited(_)
                ),
                "{:?}: {text}",
                worker.status()
            );
            text.contains("FixturePrompt>") && text.contains("FixtureRcLoaded")
        });
        worker
            .send(b"shopt -q login_shell; printf 'FixtureShellMode:%s\\n' \"$?\"; exit\n")
            .unwrap();
        until(|| {
            worker.drain(&mut grid, 8);
            worker.status() == SessionStatus::Exited(0) && worker.output_closed()
        });
        let text = grid.screen().contents();
        assert!(text.lines().any(|line| line == "FixtureRcLoaded"), "{text}");
        assert!(
            text.lines().any(|line| line == "FixtureShellMode:1"),
            "{text}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_shell_that_windows_has_starts_and_takes_a_command() {
        let worker = TerminalWorker::start(interactive_shell_command(), size(24, 110)).unwrap();
        let mut grid = TerminalGrid::new(24, 110).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut sent = false;
        while worker.status() != SessionStatus::Exited(7) {
            worker.drain(&mut grid, 8);
            let text = grid.screen().contents();
            assert!(Instant::now() < deadline, "{:?}: {text}", worker.status());
            if !sent && text.contains("PS ") {
                sent = true;
                worker
                    .send("'seen:' + (6 * 7) + [char]0x00e9; exit 7\r".as_bytes())
                    .unwrap();
            }
            thread::sleep(Duration::from_millis(20));
        }
        until(|| {
            worker.drain(&mut grid, 8);
            worker.output_closed()
        });
        let text = grid.screen().contents();
        assert!(text.contains("seen:42\u{e9}"), "{text}");
    }

    #[test]
    fn real_terminal_worker_orders_resize_input_and_final_colored_output() {
        let worker = TerminalWorker::start(
            shell("IFS= read -r value; stty size; printf '\\033[32mseen:%s\\033[0m\\n' \"$value\"; exit 23"),
            size(24, 80),
        ).unwrap();
        worker.resize(size(31, 92)).unwrap();
        worker.send(b"fixture-input\r").unwrap();
        assert_eq!(worker.resize(size(0, 92)), Err(RejectedInput::InvalidSize));
        assert_eq!(
            worker.send(&[0; CHUNK_BYTES + 1]),
            Err(RejectedInput::TooLarge)
        );
        let mut grid = TerminalGrid::new(31, 92).unwrap();
        until(|| {
            worker.drain(&mut grid, 8);
            worker.status() == SessionStatus::Exited(23) && worker.output_closed()
        });
        let contents = grid.screen().contents();
        assert!(contents.contains("31 92\n"), "{contents}");
        assert_eq!(worker.applied_size(), size(31, 92));
        assert!(contents.contains("seen:fixture-input"), "{contents}");
        let row = contents
            .lines()
            .position(|s| s == "seen:fixture-input")
            .unwrap();
        assert_eq!(
            grid.screen().cell(row as u16, 0).unwrap().fgcolor(),
            crate::terminal_grid::Color::Indexed(2)
        );
        assert_eq!(worker.send(b"not allowed"), Err(RejectedInput::Closed));
    }

    #[test]
    fn paste_larger_than_one_write_reaches_the_pty_before_following_input() {
        let worker = TerminalWorker::start(
            shell("stty -echo -icanon; printf 'paste-ready\\n'; dd bs=1 count=8192 2>/dev/null | wc -c; dd bs=1 count=3 2>/dev/null; printf '\\n'"),
            size(24, 80),
        ).unwrap();
        let mut grid = TerminalGrid::new(24, 80).unwrap();
        until(|| {
            worker.drain(&mut grid, 8);
            grid.screen().contents().contains("paste-ready")
        });
        assert_eq!(
            worker.send_paste(vec![b'x'; MAX_PASTE_BYTES + 1]),
            Err(RejectedInput::TooLarge)
        );
        worker.send_paste(vec![b'x'; 8192]).unwrap();
        worker.send(b"end").unwrap();
        until(|| {
            worker.drain(&mut grid, 8);
            worker.status() == SessionStatus::Exited(0) && worker.output_closed()
        });
        let text = grid.screen().contents();
        assert!(text.lines().any(|line| line.trim() == "8192"), "{text}");
        assert!(text.lines().any(|line| line == "end"), "{text}");
    }

    #[test]
    fn failed_shell_launch_is_visible_and_closes_the_byte_stream() {
        let worker = TerminalWorker::start(
            CommandBuilder::new("/butler-test-no-such-program"),
            size(24, 80),
        )
        .unwrap();
        until(|| matches!(worker.status(), SessionStatus::Failed(_)) && worker.output_closed());
        assert_eq!(worker.send(b"unable to run"), Err(RejectedInput::Closed));
    }

    #[test]
    fn close_reaps_the_shell_even_with_a_full_output_queue() {
        let worker = TerminalWorker::start(
            shell("while :; do printf 'bounded-terminal-output-saturation\\n'; done"),
            size(24, 80),
        )
        .unwrap();
        until(|| worker.output.len() == OUTPUT_QUEUE);
        let start = Instant::now();
        worker.close();
        assert!(
            start.elapsed() < Duration::from_millis(250),
            "Close blocked the caller"
        );
        until(|| {
            worker.status() == SessionStatus::Closed
                && worker.shared.reader_done.load(Ordering::Acquire)
        });
        assert_eq!(worker.send(b"not allowed"), Err(RejectedInput::Closed));
    }
}
