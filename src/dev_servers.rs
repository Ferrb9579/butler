//! Web servers that a thread's terminals and agent started on this computer.
//! Pinned T3 PortScanner.ts, which also marks each process with its thread.

/// Everything a thread starts inherits this, so a server is still known to
/// belong to it after the shell that started it ended.
pub const THREAD: &str = "BUTLER_THREAD_ID";
/// Set beside `THREAD` for what was started in a terminal.
pub const TERMINAL: &str = "BUTLER_TERMINAL";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Server {
    pub port: u16,
    pub process: i32,
    pub program: String,
    pub in_terminal: bool,
}

impl Server {
    pub fn address(&self) -> String {
        format!("http://localhost:{}", self.port)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StopError {
    #[error("That server has already stopped.")]
    Gone,
    #[error("Could not stop it: {0}")]
    Io(#[from] std::io::Error),
}

/// An http page that only this computer serves.
pub fn is_local(address: &str) -> bool {
    address.parse::<ureq::http::Uri>().is_ok_and(|address| {
        matches!(address.scheme_str(), Some("http" | "https"))
            && matches!(
                address.host(),
                Some("localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]")
            )
    })
}

/// Any answer counts, also an error page.
pub fn answers(address: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(1)))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    agent.get(address).call().is_ok()
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::{Server, StopError};
    use uuid::Uuid;

    #[derive(Debug, Default)]
    pub struct Scanner;

    impl Scanner {
        pub fn scan(&mut self, _thread: Uuid) -> Vec<Server> {
            Vec::new()
        }
    }

    pub fn stop(_thread: Uuid, _server: &Server) -> Result<(), StopError> {
        Err(StopError::Gone)
    }
}

#[cfg(target_os = "linux")]
mod system {
    use super::{Server, StopError, TERMINAL, THREAD, answers};
    use procfs::{
        net::TcpState,
        process::{FDTarget, Process, all_processes},
    };
    use rustix::process::{Pid, Signal, kill_process, kill_process_group};
    use std::{
        collections::{BTreeMap, HashMap, HashSet},
        ffi::OsStr,
        thread,
        time::{Duration, Instant},
    };
    use uuid::Uuid;

    const GRACE: Duration = Duration::from_secs(3);

    #[derive(Debug, Default)]
    pub struct Scanner {
        /// Servers that have answered as a web page would.
        web: HashSet<(i32, u16)>,
    }

    impl Scanner {
        /// The thread's servers that answer over HTTP, by port.
        pub fn scan(&mut self, thread: Uuid) -> Vec<Server> {
            let found = listening(thread);
            self.web.retain(|(process, port)| {
                found
                    .iter()
                    .any(|server| (server.process, server.port) == (*process, *port))
            });
            found
                .into_iter()
                .filter(|server| {
                    let key = (server.process, server.port);
                    let known = self.web.contains(&key) || answers(&server.address());
                    if known {
                        self.web.insert(key);
                    }
                    known
                })
                .collect()
        }
    }

    fn listening(thread: Uuid) -> Vec<Server> {
        let tables = [procfs::net::tcp(), procfs::net::tcp6()];
        let sockets = tables
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.state == TcpState::Listen)
            .map(|entry| (entry.inode, entry.local_address.port()))
            .collect::<HashMap<_, _>>();
        if sockets.is_empty() {
            return Vec::new();
        }
        let mut found = BTreeMap::new();
        for process in all_processes().into_iter().flatten().flatten() {
            let Some(in_terminal) = belongs(&process, thread) else {
                continue;
            };
            let (Ok(stat), Ok(files)) = (process.stat(), process.fd()) else {
                continue;
            };
            // The agent itself may listen for its own reasons.
            if !in_terminal && u32::try_from(stat.ppid) == Ok(std::process::id()) {
                continue;
            }
            for file in files.flatten() {
                let FDTarget::Socket(inode) = file.target else {
                    continue;
                };
                let Some(port) = sockets.get(&inode) else {
                    continue;
                };
                // Workers share their parent's socket; the first one owns it.
                found.entry(*port).or_insert_with(|| Server {
                    port: *port,
                    process: stat.pid,
                    program: stat.comm.clone(),
                    in_terminal,
                });
            }
        }
        found.into_values().collect()
    }

    /// Whether it was started in a terminal, if it is this thread's at all.
    fn belongs(process: &Process, thread: Uuid) -> Option<bool> {
        let environment = process.environ().ok()?;
        let owner = environment.get(OsStr::new(THREAD))?;
        (owner.to_str() == Some(thread.to_string().as_str()))
            .then(|| environment.contains_key(OsStr::new(TERMINAL)))
    }

    /// Ask the server to end, and end it if it does not. The commands that it
    /// was started with go too, but never a shell or an agent.
    pub fn stop(thread: Uuid, server: &Server) -> Result<(), StopError> {
        let process = Process::new(server.process).map_err(|_| StopError::Gone)?;
        // The number may have gone to another program since it was listed.
        if !listening(thread).contains(server) {
            return Err(StopError::Gone);
        }
        let stat = process.stat().map_err(|_| StopError::Gone)?;
        let ours = i32::try_from(std::process::id()).unwrap_or_default();
        let own_group = rustix::process::getpgrp().as_raw_nonzero().get();
        // Alone, unless a shell or an agent gave the command its own group.
        let alone = stat.pgrp == own_group
            || Process::new(stat.pgrp)
                .and_then(|leader| leader.stat())
                .map_or(true, |leader| {
                    leader.ppid == ours || leader.session == leader.pid
                });
        let send = |signal| {
            let target = Pid::from_raw(if alone { stat.pid } else { stat.pgrp });
            match target {
                Some(pid) if alone => kill_process(pid, signal),
                Some(pid) => kill_process_group(pid, signal),
                None => Ok(()),
            }
            .map_err(std::io::Error::from)
        };
        send(Signal::TERM)?;
        let asked = Instant::now();
        while process.is_alive() && asked.elapsed() < GRACE {
            thread::sleep(Duration::from_millis(50));
        }
        if process.is_alive() {
            send(Signal::KILL)?;
        }
        Ok(())
    }
}

pub use system::{Scanner, stop};

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead as _, BufReader, Read as _, Write as _},
        net::TcpListener,
        process::{Command, Stdio},
    };
    use uuid::Uuid;

    /// Not a check of its own: the test below runs it as a server.
    #[test]
    fn serve_when_asked() {
        let Ok(kind) = std::env::var("BUTLER_TEST_SERVER") else {
            return;
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        println!("port={}", listener.local_addr().unwrap().port());
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let _ = stream.read(&mut [0; 1024]);
            if kind == "web" {
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            }
        }
    }

    #[test]
    fn a_threads_web_server_is_found_and_stopped() {
        let (ours, other) = (Uuid::new_v4(), Uuid::new_v4());
        let start = |kind: &str, thread: Uuid| {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "dev_servers::tests::serve_when_asked",
                    "--nocapture",
                ])
                .env("BUTLER_TEST_SERVER", kind)
                .env(THREAD, thread.to_string())
                .env(TERMINAL, "1")
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let port = BufReader::new(child.stdout.take().unwrap())
                .lines()
                .find_map(|line| {
                    let line = line.unwrap();
                    line.split_once("port=")?.1.trim().parse::<u16>().ok()
                })
                .unwrap();
            (child, port)
        };
        // This test is the parent of its servers, as Butler is of an agent,
        // so only one from a terminal is listed.
        let (mut web, port) = start("web", ours);
        let (mut silent, _) = start("silent", ours);
        let (mut theirs, _) = start("web", other);
        let mut scanner = Scanner::default();
        let found = scanner.scan(ours);
        assert_eq!(
            found.iter().map(|server| server.port).collect::<Vec<_>>(),
            [port]
        );
        assert!(found[0].in_terminal);
        assert!(matches!(stop(other, &found[0]), Err(StopError::Gone)));
        // Nobody else reaps the child, so wait for it beside the stop.
        let stopping = found[0].clone();
        let asked = std::thread::spawn(move || stop(ours, &stopping));
        web.wait().unwrap();
        asked.join().unwrap().unwrap();
        assert!(scanner.scan(ours).is_empty());
        for child in [&mut silent, &mut theirs] {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
}
