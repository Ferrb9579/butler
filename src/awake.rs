//! Keeps the computer from sleeping while agents work, with the program that
//! each system has for it.

use std::process::{Child, Command, Stdio};

/// Lets the computer sleep again when it is dropped.
#[derive(Debug)]
pub struct Awake(Child);

impl Awake {
    /// `None` where the system has no such program.
    pub fn hold() -> Option<Self> {
        let mut command = if cfg!(target_os = "linux") {
            let mut command = Command::new("systemd-inhibit");
            command.args([
                "--what=idle:sleep",
                "--who=Butler",
                "--why=An agent is working",
                "--mode=block",
                // Ends with its input, so also when Butler stops unexpectedly.
                "cat",
            ]);
            command
        } else if cfg!(target_os = "macos") {
            let mut command = Command::new("caffeinate");
            command.args(["-i", "-w", &std::process::id().to_string()]);
            command
        } else {
            return None;
        };
        Self::with(&mut command)
    }

    fn with(command: &mut Command) -> Option<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(Self)
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        if cfg!(target_os = "macos") {
            let _ = self.0.kill();
        }
        // Without a service to ask, systemd-inhibit has already left.
        let _ = self.0.wait();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn letting_go_ends_the_program() {
        let awake = Awake::with(&mut Command::new("cat")).unwrap();
        let id = awake.0.id();
        let alive = || {
            Command::new("kill")
                .args(["-0", &id.to_string()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        assert!(alive());
        if cfg!(target_os = "linux") {
            drop(awake);
            assert!(!alive());
        }
    }
}
