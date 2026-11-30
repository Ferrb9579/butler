//! Native PTY transport for a user-initiated local terminal. Run blocking
//! spawn, read, write, resize and close on workers, never the render thread.
use portable_pty::{Child, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};
use std::io::{self, Read, Write};

pub type OutputReader = Box<dyn Read + Send>;

pub struct LocalPty {
    // Close the input writer explicitly before dropping the master.
    writer: Option<Box<dyn Write + Send>>,
    master: Box<dyn MasterPty + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl LocalPty {
    /// The caller supplies an explicit resolved command and working directory;
    /// nothing is read or executed from terminal output.
    pub fn spawn(command: CommandBuilder, size: PtySize) -> io::Result<(Self, OutputReader)> {
        validate_size(size)?;
        let pair = native_pty_system().openpty(size).map_err(pty_error)?;
        let reader = pair.master.try_clone_reader().map_err(pty_error)?;
        let writer = pair.master.take_writer().map_err(pty_error)?;
        let child = pair.slave.spawn_command(command).map_err(pty_error)?;
        drop(pair.slave);
        Ok((
            Self {
                writer: Some(writer),
                master: pair.master,
                child: Some(child),
            },
            reader,
        ))
    }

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
        self.master.resize(size).map_err(pty_error)
    }

    pub fn size(&self) -> io::Result<PtySize> {
        self.master.get_size().map_err(pty_error)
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
        let status = child.wait()?;
        self.child.take();
        self.writer.take();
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
        let root = std::env::temp_dir().join(format!("butler-pty-{}", uuid::Uuid::new_v4()));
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
        let expected_root = root.canonicalize().unwrap();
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
    fn child_exit_and_final_output_do_not_wait_for_an_inherited_slave() {
        use std::{
            sync::mpsc,
            thread,
            time::{Duration, Instant},
        };
        let root = std::env::temp_dir().join(format!("butler-pty-eof-{}", uuid::Uuid::new_v4()));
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
