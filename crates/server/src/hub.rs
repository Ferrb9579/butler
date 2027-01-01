//! Runs the agents. Every request is saved before it is acted on and every
//! event before it is told, so apps only ever see what will still be there.

use crate::{
    store::{RESTARTED, Saved, Store, StoreError, now},
    terminals::{TerminalError, Terminals},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use butler_agent::{
    AgentError, AgentEvent, AgentSession, Command, NoticeLevel, RequestId, SessionConfig,
    TurnOptions, TurnOutcome, TurnRequest, program::Programs,
};
use butler_protocol::{
    Alert, Answered, Call, Concern, DeviceId, NewTurn, Overview, Picture, ProjectId, Provider,
    Request, Sequence, Step, TerminalId, ThreadId, TurnId, What,
};
use butler_workspace::remote::{Fault, FaultKind, Work};
use std::{
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;

/// An agent that nobody writes to is ended after this long. The next message
/// opens its conversation again.
const IDLE: Duration = Duration::from_secs(30 * 60);
const LOOK: Duration = Duration::from_secs(2);
const TITLE: usize = 80;
/// Work that ended longer ago than this is no news to anyone.
const NEWS: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("The agent is still working on this thread.")]
    Working,
    #[error("The agent is not working on this thread now.")]
    Idle,
    #[error("This agent cannot take another message while it works.")]
    CannotSteer,
    /// Not told to the app, which sends the request again to the next server.
    #[error("The server is stopping.")]
    Stopping,
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    /// These belong to one connection, which sees to them itself.
    #[error("This cannot be asked here.")]
    Elsewhere,
    #[error("Another device already answered that.")]
    Settled,
    #[error("Could not keep a picture: {0}")]
    Picture(#[from] io::Error),
    #[error("A picture could not be read.")]
    Unreadable(#[from] base64::DecodeError),
}

/// Something that connected apps may want to look at.
#[derive(Clone, Copy, Debug)]
pub enum Notice {
    Steps(ThreadId),
    Terminal(TerminalId),
    Overview,
    Access,
    Stopping,
}

/// Events of a replaced session can still be on their way.
#[derive(Clone, Copy, Debug)]
struct Tag {
    thread: ThreadId,
    session: u64,
}

struct Live {
    number: u64,
    session: AgentSession,
    options: TurnOptions,
    /// What the agent waits for, and since when.
    waiting: HashMap<RequestId, (Concern, u64)>,
    used: Instant,
}

#[derive(Default)]
struct Sessions {
    live: HashMap<ThreadId, Live>,
    count: u64,
    stopping: bool,
}

pub struct Hub {
    store: Store,
    programs: Programs,
    pictures: PathBuf,
    /// Held while a request is handled, so two devices cannot start one
    /// thread's agent at the same time.
    sessions: Mutex<Sessions>,
    events: async_channel::Sender<(Tag, AgentEvent)>,
    notices: broadcast::Sender<Notice>,
    terminals: Terminals,
}

impl Hub {
    /// Must be called inside a Tokio runtime.
    pub fn start(
        store: Store,
        programs: Programs,
        folder: &std::path::Path,
    ) -> Result<Arc<Self>, StoreError> {
        let (events, incoming) = async_channel::unbounded();
        let notices = broadcast::channel(1024).0;
        let terminals = {
            let notices = notices.clone();
            Terminals::new(move |id| {
                let _ = notices.send(Notice::Terminal(id));
            })
        };
        let hub = Arc::new(Self {
            store,
            programs,
            pictures: folder.join("pictures"),
            sessions: Mutex::default(),
            events,
            notices,
            terminals,
        });
        hub.close_unfinished()?;
        tokio::spawn(hub.clone().listen(incoming));
        tokio::spawn(hub.clone().look_around());
        Ok(hub)
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn terminals(&self) -> &Terminals {
        &self.terminals
    }

    /// Takes as long as it takes, so never on a thread that serves others.
    pub fn work(
        &self,
        project: ProjectId,
        call: Call,
        progress: &dyn Fn(&str),
    ) -> Result<serde_json::Value, Fault> {
        let root = self.store.folder(project).map_err(|problem| {
            let kind = match problem {
                StoreError::NoProject => FaultKind::NotFound,
                _ => FaultKind::Other,
            };
            Fault::new(kind, problem.to_string())
        })?;
        let initializes = matches!(call, Call::Initialize(_));
        let answer = call.run(&Work {
            root: &root,
            programs: &self.programs,
            progress,
        });
        if initializes {
            self.tell(Notice::Overview);
        }
        answer
    }

    pub fn notices(&self) -> broadcast::Receiver<Notice> {
        self.notices.subscribe()
    }

    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, notice: Notice) {
        // Fails only while no app is connected.
        let _ = self.notices.send(notice);
    }

    /// Agents end with the server. Say so in the threads they worked on.
    fn close_unfinished(&self) -> Result<(), StoreError> {
        for thread in self.store.threads()?.into_iter().filter(|it| it.running) {
            let steps = [
                AgentEvent::Notice {
                    level: NoticeLevel::Warning,
                    text: RESTARTED.into(),
                },
                AgentEvent::TurnFinished(TurnOutcome::Interrupted),
            ]
            .map(|event| What::Agent { event });
            self.store.append(thread.id, &steps, now())?;
        }
        Ok(())
    }

    pub fn overview(&self) -> Result<Overview, StoreError> {
        let mut threads = self.store.threads()?;
        {
            let sessions = self.sessions();
            for thread in &mut threads {
                let live = sessions.live.get(&thread.id);
                thread.asking = live.is_some_and(|live| !live.waiting.is_empty());
            }
        }
        Ok(Overview {
            projects: self
                .store
                .projects()?
                .into_iter()
                .map(|(project, _)| project)
                .collect(),
            threads,
            providers: Provider::ALL
                .into_iter()
                .filter(|provider| self.programs.find(*provider, None).is_ok())
                .collect(),
            terminals: self.terminals.list(),
        })
    }

    /// Every thread that has something for the user, for a device that is put
    /// away.
    pub fn alerts(&self) -> Result<Vec<Alert>, StoreError> {
        let long_ago = now().saturating_sub(u64::try_from(NEWS.as_millis()).unwrap_or_default());
        let mut alerts = self.store.endings(long_ago)?;
        // Once for each thread, for the newest thing that it waits for.
        let waiting: HashMap<ThreadId, (Concern, u64)> = self
            .sessions()
            .live
            .iter()
            .filter_map(|(thread, live)| {
                let newest = live.waiting.values().max_by_key(|(_, since)| *since)?;
                Some((*thread, *newest))
            })
            .collect();
        for (thread, (concern, since_millis)) in waiting {
            if let Some((project, project_name, title)) = self.store.place(thread)? {
                alerts.push(Alert {
                    thread,
                    project,
                    project_name,
                    title,
                    concern,
                    since_millis,
                });
            }
        }
        // In the same order each time, so that an unchanged list is the same.
        alerts.sort_by_key(|alert| (alert.since_millis, alert.thread));
        Ok(alerts)
    }

    pub fn steps(&self, thread: ThreadId, after: Sequence) -> Result<Vec<Step>, StoreError> {
        self.store.steps(thread, after, 500)
    }

    /// Following is up to each connection; everything else is done here.
    pub fn handle(&self, request: Request, device: DeviceId) -> Result<Answered, HubError> {
        match request {
            Request::Follow { .. }
            | Request::FollowTerminal { .. }
            | Request::DrewTerminal { .. }
            | Request::LeaveTerminal { .. } => {}
            Request::Work { .. } => return Err(HubError::Elsewhere),
            Request::OpenTerminal(new) => {
                let folder = self.store.folder(new.project)?;
                self.terminals.open(new, &folder, device)?;
                self.tell(Notice::Overview);
            }
            Request::TypeInTerminal { terminal, input } => {
                self.terminals.write(terminal, input)?;
            }
            Request::ResizeTerminal { terminal, size } => {
                self.terminals.resize(terminal, size)?;
            }
            Request::CloseTerminal { terminal } => {
                self.terminals.close(terminal);
                self.tell(Notice::Overview);
            }
            Request::StartTurn {
                thread,
                project,
                new,
            } => self.start_turn(thread, project, new)?,
            Request::Steer { thread, new } => self.steer(thread, new)?,
            Request::Interrupt { thread, turn } => self.interrupt(thread, turn)?,
            Request::Decide {
                thread,
                request,
                decision,
            } => self.settle(thread, &request, Command::Decide(request.clone(), decision))?,
            Request::Answer {
                thread,
                request,
                answers,
            } => self.settle(thread, &request, Command::Answer(request.clone(), answers))?,
            Request::Devices => {
                return Ok(Answered::Devices {
                    devices: self.store.devices()?,
                });
            }
            Request::Revoke { device } => self.revoke(device)?,
        }
        Ok(Answered::Done)
    }

    fn start_turn(
        &self,
        thread: ThreadId,
        project: Option<ProjectId>,
        new: NewTurn,
    ) -> Result<(), HubError> {
        let mut sessions = self.sessions();
        if sessions.stopping {
            return Err(HubError::Stopping);
        }
        let running = self.store.thread(thread)?.and_then(|saved| saved.running);
        if running == Some(new.turn) {
            return Ok(());
        }
        if running.is_some() {
            return Err(HubError::Working);
        }
        let images = self.keep(new.turn, &new.pictures)?;
        let started = What::TurnStarted {
            turn: new.turn,
            text: new.text.clone(),
            options: new.options.clone(),
            pictures: images.len(),
        };
        let title = title(&new.text);
        if !self
            .store
            .begin(thread, project, new.turn, &started, &title, now())?
        {
            return Ok(());
        }
        if new.fresh {
            self.store.forget_session(thread)?;
            sessions.live.remove(&thread);
        }
        let saved = self.store.thread(thread)?.ok_or(StoreError::NoThread)?;
        let request = TurnRequest {
            text: match new.context {
                Some(context) => format!("{context}\n\n{}", new.text),
                None => new.text,
            },
            images,
            options: new.options,
        };
        if let Err(problem) = self.run(&mut sessions, thread, saved, request) {
            let outcome = TurnOutcome::Failed(problem.to_string());
            let event = AgentEvent::TurnFinished(outcome);
            self.store.append(thread, &[What::Agent { event }], now())?;
        }
        drop(sessions);
        self.tell(Notice::Steps(thread));
        self.tell(Notice::Overview);
        Ok(())
    }

    fn run(
        &self,
        sessions: &mut Sessions,
        thread: ThreadId,
        saved: Saved,
        request: TurnRequest,
    ) -> Result<(), AgentError> {
        if let Some(live) = sessions.live.get_mut(&thread)
            && live.session.is_open()
            && live.options.can_become(&request.options)
        {
            live.options = request.options.clone();
            live.used = Instant::now();
            if live.session.send(Command::Send(request.clone())) {
                return Ok(());
            }
        }
        sessions.live.remove(&thread);
        sessions.count += 1;
        let number = sessions.count;
        let options = request.options.clone();
        let session = AgentSession::start(
            &self.programs,
            SessionConfig {
                cwd: saved.folder,
                resume: saved.native_id,
                options: options.clone(),
                program: None,
                thread: Some(thread.0),
            },
            Tag {
                thread,
                session: number,
            },
            self.events.clone(),
        )?;
        session.send(Command::Send(request));
        sessions.live.insert(
            thread,
            Live {
                number,
                session,
                options,
                waiting: HashMap::new(),
                used: Instant::now(),
            },
        );
        Ok(())
    }

    fn steer(&self, thread: ThreadId, new: NewTurn) -> Result<(), HubError> {
        if new.options.model.provider != Provider::Codex {
            return Err(HubError::CannotSteer);
        }
        let sessions = self.sessions();
        let running = self.store.thread(thread)?.and_then(|saved| saved.running);
        let (Some(live), Some(_)) = (sessions.live.get(&thread), running) else {
            return Err(HubError::Idle);
        };
        let images = self.keep(new.turn, &new.pictures)?;
        let steered = What::Steered {
            turn: new.turn,
            text: new.text.clone(),
        };
        if self.store.steer(thread, new.turn, &steered, now())? {
            live.session.send(Command::Send(TurnRequest {
                text: new.text,
                images,
                options: new.options,
            }));
            self.tell(Notice::Steps(thread));
        }
        Ok(())
    }

    fn interrupt(&self, thread: ThreadId, turn: TurnId) -> Result<(), HubError> {
        let sessions = self.sessions();
        let running = self.store.thread(thread)?.and_then(|saved| saved.running);
        if running == Some(turn)
            && let Some(live) = sessions.live.get(&thread)
        {
            live.session.send(Command::Interrupt);
        }
        Ok(())
    }

    fn settle(
        &self,
        thread: ThreadId,
        request: &RequestId,
        command: Command,
    ) -> Result<(), HubError> {
        let mut sessions = self.sessions();
        let live = sessions.live.get_mut(&thread).ok_or(HubError::Settled)?;
        if live.waiting.remove(request).is_none() {
            return Err(HubError::Settled);
        }
        let settled = What::Settled {
            request: request.clone(),
        };
        self.store.append(thread, &[settled], now())?;
        live.session.send(command);
        drop(sessions);
        self.tell(Notice::Steps(thread));
        self.tell(Notice::Overview);
        Ok(())
    }

    fn revoke(&self, device: DeviceId) -> Result<(), StoreError> {
        match self.store.revoke(device) {
            // Asked twice after a lost connection.
            Ok(()) | Err(StoreError::NoDevice) => {}
            Err(problem) => return Err(problem),
        }
        self.close_terminals();
        self.tell(Notice::Access);
        Ok(())
    }

    /// A terminal ends with the access of the device that opened it, and with
    /// its project.
    fn close_terminals(&self) {
        let (Ok(devices), Ok(projects)) = (self.store.devices(), self.store.projects()) else {
            return;
        };
        let closed = self.terminals.close_if(|terminal, owner| {
            devices.iter().all(|device| device.id != owner)
                || projects
                    .iter()
                    .all(|(known, _)| known.id != terminal.project)
        });
        if closed > 0 {
            self.tell(Notice::Overview);
        }
    }

    /// Agents read pictures from disk.
    fn keep(&self, turn: TurnId, pictures: &[Picture]) -> Result<Vec<PathBuf>, HubError> {
        let folder = self.pictures.join(turn.to_string());
        let mut kept = Vec::new();
        for (index, picture) in pictures.iter().enumerate() {
            // Only the format is taken from the name, never a path.
            let format = std::path::Path::new(&picture.name)
                .extension()
                .and_then(|format| format.to_str())
                .filter(|format| format.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or("bin");
            let data = STANDARD.decode(&picture.base64)?;
            fs::create_dir_all(&folder)?;
            let path = folder.join(format!("{index}.{format}"));
            fs::write(&path, data)?;
            kept.push(path);
        }
        Ok(kept)
    }

    async fn listen(self: Arc<Self>, incoming: async_channel::Receiver<(Tag, AgentEvent)>) {
        while let Ok(first) = incoming.recv().await {
            let mut batch = vec![first];
            while batch.len() < 256
                && let Ok(next) = incoming.try_recv()
            {
                batch.push(next);
            }
            self.save(batch);
        }
    }

    fn save(&self, batch: Vec<(Tag, AgentEvent)>) {
        let mut threads: Vec<(ThreadId, Vec<What>)> = Vec::new();
        let mut sessions = self.sessions();
        for (tag, event) in batch {
            let Some(live) = sessions
                .live
                .get_mut(&tag.thread)
                .filter(|live| live.number == tag.session)
            else {
                continue;
            };
            live.used = Instant::now();
            match &event {
                AgentEvent::ApprovalRequested(approval) => {
                    live.waiting
                        .insert(approval.request.clone(), (Concern::Approval, now()));
                }
                AgentEvent::QuestionsAsked(asked) => {
                    live.waiting
                        .insert(asked.request.clone(), (Concern::Question, now()));
                }
                AgentEvent::RequestWithdrawn(request) => {
                    live.waiting.remove(request);
                }
                AgentEvent::TurnFinished(_) => live.waiting.clear(),
                _ => {}
            }
            let step = What::Agent { event };
            match threads.iter_mut().find(|(thread, _)| *thread == tag.thread) {
                Some((_, steps)) => steps.push(step),
                None => threads.push((tag.thread, vec![step])),
            }
        }
        for (thread, steps) in threads {
            let listed = steps.iter().any(|step| {
                matches!(
                    step,
                    What::Agent {
                        event: AgentEvent::TurnFinished(_)
                            | AgentEvent::ApprovalRequested(_)
                            | AgentEvent::QuestionsAsked(_)
                            | AgentEvent::RequestWithdrawn(_)
                    }
                )
            });
            if let Err(problem) = self.store.append(thread, &steps, now()) {
                // Without its record the work cannot be shown or resumed.
                tracing::error!(%thread, %problem, "ending an agent whose steps cannot be saved");
                sessions.live.remove(&thread);
                continue;
            }
            self.tell(Notice::Steps(thread));
            if listed {
                self.tell(Notice::Overview);
            }
        }
    }

    /// End idle agents, and notice what the command line changed.
    async fn look_around(self: Arc<Self>) {
        let mut version = self.store.outside_changes().ok();
        let mut clock = tokio::time::interval(LOOK);
        loop {
            clock.tick().await;
            match self.store.outside_changes() {
                Ok(new) if version != Some(new) => {
                    version = Some(new);
                    self.close_terminals();
                    self.tell(Notice::Access);
                    self.tell(Notice::Overview);
                }
                Ok(_) => {}
                Err(problem) => tracing::warn!(%problem, "could not look for changes"),
            }
            let mut sessions = self.sessions();
            let idle: Vec<_> = sessions
                .live
                .iter()
                .filter(|(_, live)| live.used.elapsed() > IDLE)
                .map(|(thread, _)| *thread)
                .collect();
            for thread in idle {
                match self.store.thread(thread) {
                    Ok(Some(Saved { running: None, .. })) => {
                        sessions.live.remove(&thread);
                    }
                    Ok(_) => {}
                    Err(problem) => tracing::warn!(%problem, "could not look at a thread"),
                }
            }
        }
    }

    /// Hang up, and close every agent's input, which lets it save its
    /// conversation.
    pub async fn stop(&self) {
        let ended = {
            let mut sessions = self.sessions();
            sessions.stopping = true;
            std::mem::take(&mut sessions.live).len()
        };
        let ended = ended + self.terminals.stop();
        self.tell(Notice::Stopping);
        if ended > 0 {
            // Longer than an agent gets before it is ended by force.
            tokio::time::sleep(Duration::from_millis(2500)).await;
        }
    }
}

fn title(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() <= TITLE {
        line.to_owned()
    } else {
        let mut short: String = line.chars().take(TITLE - 1).collect();
        short.push('…');
        short
    }
}
