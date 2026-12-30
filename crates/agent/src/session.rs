//! Runs one agent process per conversation and carries messages both ways.

use super::{
    AgentError, AgentEvent, Decision, RequestId, TurnOptions, TurnOutcome, TurnRequest,
    acp::Acp,
    claude::{self, Claude},
    codex::Codex,
    program::Programs,
    protocol::{Answers, Outbox, Protocol},
};
use crate::Provider;
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command as Process},
    runtime::Runtime,
    sync::mpsc,
};

const STDERR_TAIL: usize = 4 * 1024;
/// A provider that ignores a stop is ended after this long.
const STOP_GRACE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionConfig {
    pub cwd: PathBuf,
    /// Continue this provider conversation instead of starting a new one.
    pub resume: Option<String>,
    pub options: TurnOptions,
    /// The binary path from provider settings.
    pub program: Option<PathBuf>,
    /// Whose servers are started by what the agent runs.
    pub thread: Option<uuid::Uuid>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    Send(TurnRequest),
    Interrupt,
    Decide(RequestId, Decision),
    Answer(RequestId, Answers),
}

/// Dropping the session closes the agent's input and ends its process.
#[derive(Debug)]
pub struct AgentSession {
    commands: mpsc::UnboundedSender<Command>,
}

impl AgentSession {
    /// Start the provider. Events arrive on `events` with `tag`, which tells
    /// several sessions apart on one channel, until the process ends. A
    /// running turn always gets a final `TurnFinished`.
    pub fn start<T: Clone + Send + Sync + 'static>(
        programs: &Programs,
        config: SessionConfig,
        tag: T,
        events: async_channel::Sender<(T, AgentEvent)>,
    ) -> Result<Self, AgentError> {
        let provider = config.options.model.provider;
        let program = programs.find(provider, config.program.as_deref())?;
        if !config.cwd.is_dir() {
            return Err(AgentError::WorkspaceMissing(config.cwd));
        }
        let mut process = Process::new(program);
        process
            .current_dir(&config.cwd)
            .env("PATH", programs.search_path())
            .envs(programs.environment(provider))
            .envs(
                config
                    .thread
                    .map(|thread| (super::THREAD, thread.to_string())),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Its own group, so ending it also ends the commands it started.
        #[cfg(unix)]
        process.process_group(0);
        let protocol: Box<dyn Protocol> = match provider {
            Provider::Claude => {
                process.args(claude::arguments(
                    &config,
                    &uuid::Uuid::new_v4().to_string(),
                ));
                process.env("CLAUDE_CODE_ENTRYPOINT", "sdk-rs");
                process.env_remove("CLAUDECODE");
                Box::new(Claude::default())
            }
            Provider::Codex => {
                process.arg("app-server");
                Box::new(Codex::new(&config))
            }
            Provider::Cursor | Provider::Grok | Provider::OpenCode | Provider::Kiro => {
                process.args(super::acp::arguments(provider, config.options.runtime));
                Box::new(Acp::new(&config))
            }
        };
        let runtime = runtime().map_err(|source| AgentError::Spawn { provider, source })?;
        let child = {
            let _guard = runtime.enter();
            process
                .spawn()
                .map_err(|source| AgentError::Spawn { provider, source })?
        };
        let (commands, inbox) = mpsc::unbounded_channel();
        runtime.spawn(
            Worker {
                provider,
                protocol,
                tag,
                events,
                running: false,
            }
            .run(child, inbox),
        );
        Ok(Self { commands })
    }

    /// Returns false when the process has already ended.
    /// Send the message once this file exists, and remove the file. Nothing
    /// is sent if `dropped` was set before that.
    pub fn send_after(&self, file: PathBuf, dropped: Arc<AtomicBool>, request: TurnRequest) {
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            while !file.exists() {
                if commands.is_closed() || dropped.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = std::fs::remove_file(&file);
            if !dropped.swap(true, Ordering::AcqRel) {
                let _ = commands.send(Command::Send(request));
            }
        });
    }

    pub fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }

    pub fn is_open(&self) -> bool {
        !self.commands.is_closed()
    }
}

/// Where agents and connections run, apart from the window.
pub fn runtime() -> std::io::Result<&'static Runtime> {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    // Only ever one: a second runtime could not be dropped inside the first.
    static BUILDING: Mutex<()> = Mutex::new(());
    let _building = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("butler-agents")
        .enable_all()
        .build()?;
    Ok(RUNTIME.get_or_init(|| runtime))
}

struct Worker<T> {
    provider: Provider,
    protocol: Box<dyn Protocol>,
    tag: T,
    events: async_channel::Sender<(T, AgentEvent)>,
    running: bool,
}

impl<T: Clone + Send + Sync> Worker<T> {
    async fn run(mut self, mut child: Child, mut inbox: mpsc::UnboundedReceiver<Command>) {
        let group = child.id();
        let (Some(mut stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return;
        };
        let errors = tokio::spawn(tail(stderr));
        let mut lines = BufReader::new(stdout).lines();
        let mut stop_deadline = None;
        let mut failure = None;

        let mut out = Outbox::default();
        let opened = self.protocol.open(&mut out);
        if let Err(error) = self.deliver(opened, out, &mut stdin).await {
            failure = Some(error);
        }
        while failure.is_none() {
            let quiet = self.protocol.quiet_limit();
            let quiet = quiet.map(|limit| tokio::time::Instant::now() + limit);
            let mut out = Outbox::default();
            let outcome = tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) if line.trim().is_empty() => continue,
                    // One unreadable message must not end a working session.
                    Ok(Some(line)) => match self.protocol.receive(&line, &mut out) {
                        Err(AgentError::Protocol(_)) => Ok(()),
                        other => other,
                    },
                    Ok(None) | Err(_) => break,
                },
                command = inbox.recv() => match command {
                    None => break,
                    Some(Command::Send(turn)) => {
                        self.running = true;
                        self.protocol.send(turn, &mut out)
                    }
                    Some(Command::Interrupt) => {
                        if self.running && stop_deadline.is_none() {
                            stop_deadline = Some(tokio::time::Instant::now() + STOP_GRACE);
                        }
                        self.protocol.interrupt(&mut out)
                    }
                    Some(Command::Decide(request, decision)) => {
                        self.protocol.decide(&request, decision, &mut out)
                    }
                    Some(Command::Answer(request, answers)) => {
                        self.protocol.answer(&request, answers, &mut out)
                    }
                },
                () = wait_until(quiet) => self.protocol.went_quiet(&mut out),
                () = wait_until(stop_deadline) => {
                    self.finish(TurnOutcome::Interrupted).await;
                    break;
                }
            };
            if let Err(error) = self.deliver(outcome, out, &mut stdin).await {
                failure = Some(error);
            }
            if !self.running {
                stop_deadline = None;
            }
        }
        inbox.close();
        drop(stdin);
        end_group(group, &mut child).await;
        if self.running {
            let message = match failure {
                Some(error) => error.to_string(),
                None => {
                    let detail = errors.await.unwrap_or_default();
                    let name = self.provider.label();
                    if detail.is_empty() {
                        format!("{name} exited before finishing.")
                    } else {
                        format!("{name} exited before finishing.\n{detail}")
                    }
                }
            };
            self.finish(TurnOutcome::Failed(message)).await;
        }
    }

    async fn deliver(
        &mut self,
        outcome: Result<(), AgentError>,
        out: Outbox,
        stdin: &mut ChildStdin,
    ) -> Result<(), AgentError> {
        for event in out.events {
            if matches!(event, AgentEvent::TurnFinished(_)) {
                self.running = false;
            }
            let _ = self.events.send((self.tag.clone(), event)).await;
        }
        if !out.lines.is_empty() {
            let mut text = out.lines.join("\n");
            text.push('\n');
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|source| AgentError::Write {
                    provider: self.provider,
                    source,
                })?;
        }
        outcome
    }

    async fn finish(&mut self, outcome: TurnOutcome) {
        self.running = false;
        let event = AgentEvent::TurnFinished(outcome);
        let _ = self.events.send((self.tag.clone(), event)).await;
    }
}

async fn wait_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

async fn tail(mut stream: impl AsyncReadExt + Unpin) -> String {
    let mut kept = Vec::new();
    let mut chunk = [0; 1024];
    while let Ok(count @ 1..) = stream.read(&mut chunk).await {
        kept.extend_from_slice(&chunk[..count]);
        if kept.len() > 2 * STDERR_TAIL {
            kept.drain(..kept.len() - STDERR_TAIL);
        }
    }
    let start = kept.len().saturating_sub(STDERR_TAIL);
    String::from_utf8_lossy(&kept[start..]).trim().to_owned()
}

/// Closing its input lets the agent save its session; what remains is ended.
async fn end_group(group: Option<u32>, child: &mut Child) {
    let ended = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    #[cfg(unix)]
    if let Some(group) = group
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = group;
    if ended.is_err() {
        let _ = child.kill().await;
    }
}

#[cfg(all(test, unix))]
#[path = "session_tests.rs"]
mod tests;
