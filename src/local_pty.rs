//! Native PTY transport for a user-initiated local terminal. Run blocking
//! spawn, read, write, resize and close on workers, never the render thread.
use portable_pty::{Child, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};
use std::io::{self, Read, Write};

pub type OutputReader = Box<dyn Read + Send>;
type InputWriter = Box<dyn Write + Send>;

pub use cancellable::{CancelOutput, PollingOutput};

#[cfg(unix)]
mod cancellable {
    use super::*;
    use std::os::{fd::BorrowedFd, unix::net::UnixStream};

    /// A worker-friendly output reader. Its independent wake descriptor
    /// lets the UI request cancellation without joining a blocked reader.
    pub struct PollingOutput {
        master: std::fs::File,
        wake: UnixStream,
        stopped: bool,
    }

    pub struct CancelOutput(UnixStream);

    impl CancelOutput {
        pub fn cancel(&self) {
            let _ = self.0.shutdown(std::net::Shutdown::Write);
        }
    }

    impl Read for PollingOutput {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            use rustix::{
                event::{PollFd, PollFlags, poll},
                io::Errno,
            };
            if buffer.is_empty() || self.stopped {
                return Ok(0);
            }
            loop {
                let mut sources = [
                    PollFd::new(&self.wake, PollFlags::IN),
                    PollFd::new(&self.master, PollFlags::IN),
                ];
                match poll(&mut sources, None) {
                    Err(Errno::INTR) => continue,
                    Err(error) => return Err(error.into()),
                    Ok(_) => {}
                }
                if !sources[0].revents().is_empty() {
                    self.stopped = true;
                    return Ok(0);
                }
                let master_events = sources[1].revents();
                if !master_events.is_empty() {
                    match self.master.read(buffer) {
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                            ) =>
                        {
                            continue;
                        }
                        // Linux reports EIO rather than zero after the last
                        // slave closes. Preserve a successful pending read.
                        Err(e)
                            if cfg!(target_os = "linux")
                                && master_events.contains(PollFlags::HUP)
                                && e.raw_os_error() == Some(Errno::IO.raw_os_error()) =>
                        {
                            self.stopped = true;
                            return Ok(0);
                        }
                        result => return result,
                    }
                }
            }
        }
    }

    pub(super) fn channels(
        master: &dyn MasterPty,
    ) -> io::Result<(InputWriter, (PollingOutput, CancelOutput))> {
        let fd = master.as_raw_fd().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "Terminal master has no Unix descriptor",
            )
        })?;
        // SAFETY: the master owned by this live immutable borrow keeps
        // its descriptor open until the duplicate is obtained.
        let owned = unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
        // Avoid portable-pty writer's implicit newline on drop.
        // The Unix master file is a duplex descriptor; keep one
        // nonblocking duplicate for reads, one for writes, and no
        // write-all loop in the controller.
        let read = std::fs::File::from(owned);
        let write = read.try_clone()?;
        let flags = rustix::fs::fcntl_getfl(&read)?;
        rustix::fs::fcntl_setfl(&read, flags | rustix::fs::OFlags::NONBLOCK)?;
        let (receiver, sender) = UnixStream::pair()?;
        Ok((
            Box::new(write),
            (
                PollingOutput {
                    master: read,
                    wake: receiver,
                    stopped: false,
                },
                CancelOutput(sender),
            ),
        ))
    }
}

/// Windows ends a read of the terminal's output when its console closes, so
/// closing the terminal is what cancels it here.
#[cfg(windows)]
mod cancellable {
    use super::*;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    /// The console asks this terminal where its cursor is and what kind it
    /// is, and shows nothing until it knows. It answers programs itself, so
    /// these questions are only ever its own.
    const ASKED: [(&[u8], &[u8]); 2] = [(b"\x1b[6n", b"\x1b[1;1R"), (b"\x1b[c", b"\x1b[?61c")];

    #[derive(Clone)]
    struct Shared(Arc<Mutex<InputWriter>>);

    impl Write for Shared {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("terminal input lock").write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.lock().expect("terminal input lock").flush()
        }
    }

    pub struct PollingOutput {
        output: OutputReader,
        input: Shared,
        stopped: Arc<AtomicBool>,
    }

    pub struct CancelOutput(Arc<AtomicBool>);

    impl CancelOutput {
        pub fn cancel(&self) {
            self.0.store(true, Ordering::Release);
        }
    }

    impl Read for PollingOutput {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.stopped.load(Ordering::Acquire) {
                return Ok(0);
            }
            let count = self.output.read(buffer)?;
            if self.stopped.load(Ordering::Acquire) {
                return Ok(0);
            }
            for (question, answer) in ASKED {
                if buffer[..count]
                    .windows(question.len())
                    .any(|part| part == question)
                {
                    self.input.write_all(answer)?;
                }
            }
            Ok(count)
        }
    }

    impl Drop for PollingOutput {
        /// A console waits for someone to read its last output before it
        /// closes.
        fn drop(&mut self) {
            let mut rest = [0; 4096];
            while self.output.read(&mut rest).is_ok_and(|count| count > 0) {}
        }
    }

    pub(super) fn channels(
        master: &dyn MasterPty,
    ) -> io::Result<(InputWriter, (PollingOutput, CancelOutput))> {
        let output = master.try_clone_reader().map_err(pty_error)?;
        let input = Shared(Arc::new(Mutex::new(
            master.take_writer().map_err(pty_error)?,
        )));
        let stopped = Arc::new(AtomicBool::new(false));
        Ok((
            Box::new(input.clone()),
            (
                PollingOutput {
                    output,
                    input,
                    stopped: stopped.clone(),
                },
                CancelOutput(stopped),
            ),
        ))
    }
}

pub struct LocalPty {
    // Close the input writer explicitly before dropping the master.
    writer: Option<InputWriter>,
    /// Gone once the child has been told to end.
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl LocalPty {
    /// The caller supplies an explicit resolved command and working directory;
    /// nothing is read or executed from terminal output.
    pub fn spawn(command: CommandBuilder, size: PtySize) -> io::Result<(Self, OutputReader)> {
        Self::spawn_with(command, size, |master| {
            let reader = master.try_clone_reader().map_err(pty_error)?;
            let writer = master.take_writer().map_err(pty_error)?;
            Ok((writer, reader))
        })
    }

    fn spawn_with<R>(
        command: CommandBuilder,
        size: PtySize,
        channels: impl FnOnce(&dyn MasterPty) -> io::Result<(InputWriter, R)>,
    ) -> io::Result<(Self, R)> {
        validate_size(size)?;
        let pair = native_pty_system().openpty(size).map_err(pty_error)?;
        let (writer, reader) = channels(pair.master.as_ref())?;
        let child = pair.slave.spawn_command(command).map_err(pty_error);
        drop(pair.slave);
        let child = match child {
            Ok(child) => child,
            Err(error) => {
                // A console ends its output only once it is gone, and the
                // reader waits for that when it is dropped.
                drop(writer);
                drop(pair.master);
                return Err(error);
            }
        };
        Ok((
            Self {
                writer: Some(writer),
                master: Some(pair.master),
                child: Some(child),
            },
            reader,
        ))
    }

    /// Starts one master reader and its own cancellation handle. A
    /// caller must choose this or the blocking reader, not read twice.
    pub fn spawn_cancellable(
        command: CommandBuilder,
        size: PtySize,
    ) -> io::Result<(Self, PollingOutput, CancelOutput)> {
        let (terminal, (reader, cancel)) = Self::spawn_with(command, size, cancellable::channels)?;
        Ok((terminal, reader, cancel))
    }

    /// Write an available prefix without concealing partial progress.
    /// With spawn_cancellable the Unix descriptor is nonblocking.
    pub fn write_input(&mut self, input: &[u8]) -> io::Result<usize> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "Terminal input is closed"))?;
        writer.write(input)
    }

    /// For the ordinary blocking transport only. The cancellable Unix
    /// controller instead retains any unwritten suffix from write_input.
    pub fn send_input(&mut self, input: &[u8]) -> io::Result<()> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "Terminal input is closed"))?;
        writer.write_all(input)?;
        writer.flush()
    }

    pub fn resize(&self, size: PtySize) -> io::Result<()> {
        validate_size(size)?;
        self.master()?.resize(size).map_err(pty_error)
    }

    pub fn size(&self) -> io::Result<PtySize> {
        self.master()?.get_size().map_err(pty_error)
    }

    fn master(&self) -> io::Result<&(dyn MasterPty + Send)> {
        self.master
            .as_deref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "Terminal is closed"))
    }

    /// The controller may poll asynchronously while draining final output.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child
            .as_mut()
            .map_or(Ok(None), |child| child.try_wait())
    }

    /// Reap the owned terminal child only. Do not invoke on an unrelated PID.
    pub fn close(mut self) -> io::Result<ExitStatus> {
        self.terminate()
    }

    fn terminate(&mut self) -> io::Result<ExitStatus> {
        // Some Unix PTY writers send a newline before EOF on drop. Stop
        // the child first so Close cannot submit its pending line.
        let child = self.child.as_mut().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Terminal child was already released",
            )
        })?;
        if let Some(status) = child.try_wait()? {
            self.child.take();
            self.writer.take();
            return Ok(status);
        }
        if let Err(kill_error) = child.kill() {
            if let Some(status) = child.try_wait()? {
                self.child.take();
                self.writer.take();
                return Ok(status);
            }
            return Err(kill_error);
        }
        // On macOS a killed child cannot end while output that nobody reads
        // is left in the terminal; closing our side throws that away.
        self.writer.take();
        self.master.take();
        let status = child.wait()?;
        self.child.take();
        Ok(status)
    }
}

impl Drop for LocalPty {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.terminate();
        }
    }
}

fn validate_size(size: PtySize) -> io::Result<()> {
    if size.rows == 0 || size.cols == 0 {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Terminal needs at least one row and column",
        ))
    } else {
        Ok(())
    }
}

fn pty_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::RealPath;

    fn size(rows: u16, cols: u16) -> PtySize {
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    #[test]
    fn invalid_geometry_is_rejected_before_any_process_launch() {
        let command = CommandBuilder::new("never-launch-for-invalid-geometry");
        let error = LocalPty::spawn(command, size(0, 80)).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[cfg(unix)]
    #[test]
    fn explicit_close_reaps_a_child_that_is_still_awaiting_input() {
        let mut command = CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.args(["-c", "IFS= read -r ignored"]);
        let (mut terminal, output) = LocalPty::spawn(command, size(24, 80)).unwrap();
        assert!(terminal.try_wait().unwrap().is_none());
        drop(output);
        let status = terminal.close().unwrap();
        assert!(!status.success());
    }

    #[cfg(unix)]
    #[test]
    fn sandbox_shell_observes_pty_input_cwd_and_resize_and_exits() {
        use std::{
            sync::mpsc,
            thread,
            time::{Duration, Instant},
        };
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-pty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        struct Remove(std::path::PathBuf);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir(&self.0);
            }
        }
        let _remove = Remove(root.clone());

        let mut command = CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.env("TERM", "xterm-256color");
        command.cwd(&root);
        command.args([
            "-c",
            "IFS= read -r value; printf 'seen:%s\\n' \"$value\"; pwd -P; stty size; exit 7",
        ]);
        let (mut terminal, mut output) = LocalPty::spawn(command, size(24, 80)).unwrap();
        terminal.resize(size(31, 92)).unwrap();
        assert_eq!(terminal.size().unwrap(), size(31, 92));
        assert!(terminal.resize(size(10, 0)).is_err());
        let (send, recv) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            let mut transcript = Vec::new();
            while let Ok(count) = output.read(&mut chunk) {
                if count == 0 || transcript.len() >= 16 * 1024 {
                    break;
                }
                transcript.extend_from_slice(&chunk[..count]);
            }
            let _ = send.send(transcript);
        });
        terminal.send_input(b"butler-test-value\n").unwrap();
        let transcript = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        reader.join().unwrap();
        let text = String::from_utf8(transcript).unwrap();
        let expected_root = root.real_path().unwrap();
        let text = text.replace("\r\n", "\n");
        assert!(text.contains("seen:butler-test-value\n"), "{text}");
        assert!(
            text.lines()
                .any(|line| std::path::Path::new(line) == expected_root),
            "{text}"
        );
        assert!(text.contains("31 92\n"), "{text}");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = terminal.try_wait().unwrap() {
                assert_eq!(status.exit_code(), 7);
                break;
            }
            assert!(Instant::now() < deadline, "terminal child was not reaped");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(terminal.close().unwrap().exit_code(), 7);
    }
    #[cfg(unix)]
    #[test]
    fn cancelling_a_blocked_reader_is_independent_of_the_running_child() {
        use std::{sync::mpsc, thread, time::Duration};
        let mut command = CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.args(["-c", "printf 'ready\n'; IFS= read -r ignored"]);
        let (mut terminal, mut reader, cancel) =
            LocalPty::spawn_cancellable(command, size(24, 80)).unwrap();
        let (send, receive) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut bytes = Vec::new();
            let mut block = [0; 16];
            while !bytes.ends_with(b"\n") {
                let n = reader.read(&mut block).unwrap();
                assert!(n > 0 && bytes.len() < 128);
                bytes.extend_from_slice(&block[..n]);
            }
            send.send((true, bytes.len())).unwrap();
            let n = reader.read(&mut block).unwrap();
            send.send((false, n)).unwrap();
        });
        assert!(receive.recv_timeout(Duration::from_secs(3)).unwrap().0);
        assert_eq!(
            receive.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        cancel.cancel();
        assert_eq!(
            receive.recv_timeout(Duration::from_secs(3)).unwrap(),
            (false, 0)
        );
        worker.join().unwrap();
        assert!(
            terminal.try_wait().unwrap().is_none(),
            "reader cancel does not kill the shell"
        );
        assert!(!terminal.close().unwrap().success());
    }

    // Elsewhere the end of the session closes the terminal for everyone.
    #[cfg(target_os = "linux")]
    #[test]
    fn child_exit_and_final_output_do_not_wait_for_an_inherited_slave() {
        use std::{
            sync::mpsc,
            thread,
            time::{Duration, Instant},
        };
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-pty-eof-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        struct Release(std::path::PathBuf);
        impl Drop for Release {
            fn drop(&mut self) {
                let _ = std::fs::write(self.0.join("release"), b"");
            }
        }
        let guard = Release(root.clone());
        let mut command = CommandBuilder::new("/bin/sh");
        command.env_clear();
        command.env("PATH", "/usr/bin:/bin");
        command.cwd(&root);
        command.args([
            "-c",
            r#"
            trap '' HUP
            ( i=0; while [ "$i" -lt 300 ] && [ ! -f release ]; do sleep .02; i=$((i + 1)); done ) &
            printf 'terminal-final-marker\n'
            exit 23
        "#,
        ]);
        let (mut terminal, mut reader) = LocalPty::spawn(command, size(24, 80)).unwrap();
        let (markers, marker) = mpsc::channel();
        let (complete, done) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut seen = Vec::new();
            let mut marked = false;
            let mut chunk = [0; 64];
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 || seen.len() >= 16 * 1024 {
                    break;
                }
                seen.extend_from_slice(&chunk[..n]);
                if !marked
                    && seen
                        .windows(b"terminal-final-marker".len())
                        .any(|w| w == b"terminal-final-marker")
                {
                    marked = true;
                    let _ = markers.send(());
                }
            }
            let _ = complete.send(());
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = terminal.try_wait().unwrap() {
                assert_eq!(status.exit_code(), 23);
                break;
            }
            assert!(Instant::now() < deadline, "child exit was not observed");
            thread::sleep(Duration::from_millis(10));
        }
        marker.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            done.recv_timeout(Duration::from_millis(120)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "a live slave holder prevents EOF, not child exit or receipt of the final output"
        );
        assert_eq!(terminal.close().unwrap().exit_code(), 23);
        assert_eq!(
            done.recv_timeout(Duration::from_millis(120)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "closing an exited session does not join the independently blocked reader"
        );
        drop(guard);
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        reader.join().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
