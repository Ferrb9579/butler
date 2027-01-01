//! Connects conversations on screen to running agents. All state lives on
//! the UI thread; agents run in the background and post events to a queue
//! that is drained in small batches.

use crate::{
    preferences::Preferences,
    provider_programs::ProviderPrograms,
    servers::{Place, Servers},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use butler::{
    agent::{
        AgentError, AgentEvent, AgentSession, Approval, Command, Decision, RequestId, RuntimeMode,
        SessionConfig, Turn, TurnOptions, TurnOutcome, TurnRequest, UserQuestions, catalog,
        program::Programs,
        store::{AgentStore, AgentThread, Remote},
        writer::Writer,
    },
    awake::Awake,
    git_actions::Runner,
    git_actions::Style,
    profile::Provider,
    projects::{LocalProject, LocalProjects},
    scratch::ScratchWorkspaces,
    settings::{FollowUpBehavior, NotificationMode, WritingStyle},
    threads::{Conversation, Exchange, ThreadStore, Workspace},
};
use butler_protocol::{
    NewTurn, Overview, Picture, Request, ServerId, Step, ThreadId, TurnId, What, client::News,
};
use incular::{platform::NotificationPresentation, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

/// Deltas arrive far faster than frames; one repaint covers a batch.
const BATCH: Duration = Duration::from_millis(40);
const TICK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Tag {
    thread: Uuid,
    session: u64,
}

/// What the sidebar says about a thread that is not idle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activity {
    Working,
    PendingApproval,
    AwaitingInput,
    /// Finished while another thread was open.
    Completed,
    Failed,
}

/// Answers being picked for the agent's current questions.
#[derive(Clone, Debug)]
pub struct Asked {
    pub request: UserQuestions,
    pub index: usize,
    pub picks: BTreeMap<String, BTreeSet<String>>,
}

impl Asked {
    pub fn complete(&self) -> bool {
        let question = &self.request.questions[self.index];
        self.picks
            .get(&question.id)
            .is_some_and(|picks| !picks.is_empty())
    }

    pub fn is_last(&self) -> bool {
        self.index + 1 == self.request.questions.len()
    }
}

struct Live {
    record: AgentThread,
    session: Option<(u64, AgentSession, TurnOptions)>,
    approvals: Vec<Approval>,
    asked: Option<Asked>,
    queue: Vec<TurnRequest>,
    stopping: bool,
    unseen: bool,
    /// Set to true to drop a message that still waits for a setup to end.
    held: Option<Arc<AtomicBool>>,
}

impl Live {
    fn new(record: AgentThread) -> Self {
        Self {
            record,
            session: None,
            approvals: Vec::new(),
            asked: None,
            queue: Vec::new(),
            stopping: false,
            unseen: false,
            held: None,
        }
    }

    fn running(&self) -> bool {
        self.record.turns.last().is_some_and(Turn::is_running)
    }
}

/// Everything the composer and transcript show for one thread.
#[derive(Clone)]
pub struct ThreadView {
    pub options: TurnOptions,
    pub first_exchange: usize,
    pub turns: Vec<Turn>,
    pub approvals: Vec<Approval>,
    pub asked: Option<Asked>,
    pub queued: Vec<String>,
    pub running: bool,
    pub stopping: bool,
    /// A started thread stays with its provider.
    pub locked: bool,
}

/// A generated title for a new conversation.
type Title = (Conversation, String, bool);
type Saved = Rc<dyn Fn(Conversation)>;

struct Inner {
    /// Set while a turn runs and the computer should stay awake.
    awake: RefCell<Option<Option<Awake>>>,
    state: Option<PathBuf>,
    preferences: Preferences,
    programs: ProviderPrograms,
    servers: Servers,
    available: RefCell<Vec<Provider>>,
    enabled: Cell<Option<[bool; Provider::COUNT]>>,
    live: RefCell<HashMap<Uuid, Live>>,
    draft: RefCell<Option<TurnOptions>>,
    sessions: Cell<u64>,
    send: async_channel::Sender<(Tag, AgentEvent)>,
    receive: async_channel::Receiver<(Tag, AgentEvent)>,
    listening: Cell<bool>,
    looked_for_unsent: Cell<bool>,
    titles: (async_channel::Sender<Title>, async_channel::Receiver<Title>),
    awaiting_title: Cell<bool>,
    ticking: Cell<bool>,
    revision: Signal<u64>,
    open_thread: Cell<Option<Uuid>>,
    /// Where the next thread would start.
    open_project: RefCell<Option<PathBuf>>,
    saved: RefCell<Option<Saved>>,
    folded: RefCell<HashSet<(Uuid, usize, String)>>,
    alerts: RefCell<Vec<(Uuid, &'static str)>>,
    /// Dropping a notification takes it off the screen.
    shown: RefCell<HashMap<Uuid, NotificationHandle>>,
    binaries: RefCell<BTreeMap<Provider, PathBuf>>,
}

#[derive(Clone)]
pub struct Chat(Rc<Inner>);

impl Chat {
    pub fn new(state: Option<PathBuf>, preferences: Preferences) -> Self {
        let (send, receive) = async_channel::unbounded();
        Self(Rc::new(Inner {
            awake: RefCell::default(),
            state,
            programs: ProviderPrograms::new(installed(), preferences.clone()),
            servers: Servers::new(preferences.directory()),
            preferences,
            available: RefCell::default(),
            enabled: Cell::new(None),
            live: RefCell::default(),
            draft: RefCell::new(None),
            sessions: Cell::new(0),
            send,
            receive,
            listening: Cell::new(false),
            looked_for_unsent: Cell::new(false),
            titles: async_channel::unbounded(),
            awaiting_title: Cell::new(false),
            ticking: Cell::new(false),
            revision: Signal::new(0),
            open_thread: Cell::new(None),
            open_project: RefCell::default(),
            saved: RefCell::new(None),
            folded: RefCell::default(),
            alerts: RefCell::default(),
            shown: RefCell::default(),
            binaries: RefCell::default(),
        }))
    }

    /// Called with the conversation whenever its saved text has changed.
    pub fn on_saved(&self, saved: impl Fn(Conversation) + 'static) {
        *self.0.saved.borrow_mut() = Some(Rc::new(saved));
    }

    fn changed(&self) {
        self.0
            .revision
            .update(|value| *value = value.wrapping_add(1));
    }

    /// Runs on every build of the window. `enabled` follows Provider::ALL.
    pub fn poll(&self, cx: &BuildContext, enabled: [bool; Provider::COUNT], open: Option<Uuid>) {
        self.0.revision.get();
        self.stay_awake();
        let binaries = self.0.preferences.get().provider_binaries.clone();
        if self.0.enabled.get() != Some(enabled) || *self.0.binaries.borrow() != binaries {
            *self.0.binaries.borrow_mut() = binaries;
            self.0.enabled.set(Some(enabled));
            self.refresh_providers();
        }
        self.0.open_thread.set(open);
        if !self.0.looked_for_unsent.replace(true) {
            self.load_unsent();
        }
        if let Some(id) = open
            && let Some(live) = self.0.live.borrow_mut().get_mut(&id)
        {
            live.unseen = false;
        }
        self.alert(cx);
        if !self.0.listening.replace(true) {
            let receive = self.0.receive.clone();
            let chat = self.clone();
            cx.spawn_into(
                async move {
                    let first = receive.recv().await.ok()?;
                    incular::runtime::sleep(BATCH).await;
                    let mut batch = vec![first];
                    while let Ok(next) = receive.try_recv() {
                        batch.push(next);
                    }
                    Some(batch)
                },
                move |batch, _| {
                    chat.0.listening.set(false);
                    if let Ok(Some(batch)) = batch {
                        chat.apply(batch);
                    }
                    chat.changed();
                },
            );
        }
        let chat = self.clone();
        self.0.servers.poll(cx, move |news| {
            for (server, news) in news {
                chat.hear(server, news);
            }
            chat.changed();
        });
        if !self.0.awaiting_title.replace(true) {
            let (receive, chat) = (self.0.titles.1.clone(), self.clone());
            cx.spawn_into(async move { receive.recv().await.ok() }, move |title, _| {
                chat.0.awaiting_title.set(false);
                if let Ok(Some(title)) = title {
                    chat.name(title);
                }
                chat.changed();
            });
        }
        let running = open.is_some_and(|id| self.running(id));
        if running && !self.0.ticking.replace(true) {
            let chat = self.clone();
            cx.spawn_into(incular::runtime::sleep(TICK), move |_, _| {
                chat.0.ticking.set(false);
                chat.changed();
            });
        }
    }

    /// Tell the user through the system when Butler is not in front.
    fn alert(&self, cx: &BuildContext) {
        let alerts = self.0.alerts.take();
        if alerts.is_empty()
            || self.0.preferences.get().notification_mode == NotificationMode::Off
            || cx.window_focused()
        {
            return;
        }
        let (Some(shell), Some(state)) = (cx.application_shell(), &self.0.state) else {
            return;
        };
        for (thread, news) in alerts {
            let title = ThreadStore::new(state)
                .load_active(thread)
                .ok()
                .flatten()
                .and_then(|thread| thread.prompt.trim().lines().next().map(str::to_owned))
                .unwrap_or_else(|| "Butler".into());
            match shell.show_notification(NotificationPresentation::new(title, news)) {
                Ok(notification) => {
                    self.0.shown.borrow_mut().insert(thread, notification);
                }
                Err(error) => eprintln!("Butler: could not show a notification: {error}"),
            }
        }
    }

    /// Look for installed agents again, for example after settings close.
    pub fn refresh_providers(&self) {
        let enabled = self.0.enabled.get().unwrap_or_default();
        let programs = &self.0.programs;
        *self.0.available.borrow_mut() = Provider::ALL
            .into_iter()
            .zip(enabled)
            .filter(|(provider, enabled)| *enabled && programs.installed(*provider))
            .map(|(provider, _)| provider)
            .collect();
    }

    pub fn programs(&self) -> &ProviderPrograms {
        &self.0.programs
    }

    pub fn servers(&self) -> &Servers {
        &self.0.servers
    }

    /// Where a new thread of this project works, if not on this computer. A
    /// server's own project is always worked on there.
    fn place_for(&self, project: &Path) -> Option<Place> {
        let servers = &self.0.servers;
        servers.place_of(project).or_else(|| servers.place())
    }

    /// The folder that stands for that place, unless it is the project's own.
    fn elsewhere(&self, place: Option<Place>, workspace: &Workspace) -> Option<PathBuf> {
        let root = self.0.servers.root(place?)?;
        (*workspace != Workspace::Local(root.clone())).then_some(root)
    }

    pub fn set_open_project(&self, project: Option<&Path>) {
        let mut open = self.0.open_project.borrow_mut();
        if open.as_deref() != project {
            *open = project.map(Path::to_owned);
        }
    }

    /// Adds the server's project to the sidebar, for threads that belong to no
    /// project of this computer.
    pub fn adopt_project(&self, place: Place) -> io::Result<LocalProject> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let servers = &self.0.servers;
        let root = servers.root(place).ok_or(io::ErrorKind::NotFound)?;
        let projects = LocalProjects::new(state);
        let known = projects.list()?.into_iter().find(|it| it.root == root);
        match known {
            Some(project) => Ok(project),
            None => projects.open_named(&root, &servers.title(place)),
        }
    }

    /// Where the panels of a new thread in this project look.
    pub fn draft_checkout(&self, project: &Path) -> Option<PathBuf> {
        self.0.servers.root(self.place_for(project)?)
    }

    /// Where a thread's agent works, or where a new thread's would.
    fn place(&self, thread: Option<Uuid>) -> Option<Place> {
        match thread {
            Some(thread) => {
                let live = self.0.live.borrow();
                let remote = live.get(&thread)?.record.remote.as_ref()?;
                Some(Place {
                    server: remote.server,
                    project: remote.project,
                })
            }
            None => match &*self.0.open_project.borrow() {
                Some(project) => self.place_for(project),
                None => self.0.servers.place(),
            },
        }
    }

    /// Enabled providers whose program is installed where the agent works.
    pub fn available(&self) -> Vec<Provider> {
        self.available_for(self.0.open_thread.get())
    }

    fn available_for(&self, thread: Option<Uuid>) -> Vec<Provider> {
        match self.place(thread) {
            Some(place) => self.0.servers.providers(place.server),
            None => self.available_here(),
        }
    }

    /// The same, on this computer.
    pub fn available_here(&self) -> Vec<Provider> {
        self.0.available.borrow().clone()
    }

    /// Under the message box: where the agent works.
    pub fn place_line(&self, thread: Option<Uuid>) -> Option<Widget> {
        // A server's own project is always worked on there.
        let fixed = self
            .0
            .open_project
            .borrow()
            .as_ref()
            .is_some_and(|project| self.0.servers.place_of(project).is_some());
        let choosing = thread.is_none() && !fixed;
        self.0.servers.line(self.place(thread), choosing)
    }

    fn load(&self, thread: Uuid) {
        if self.0.live.borrow().contains_key(&thread) {
            return;
        }
        let loaded = self
            .0
            .state
            .as_ref()
            .map(AgentStore::new)
            .and_then(|store| match store.load(thread) {
                Ok(record) => record,
                Err(error) => {
                    eprintln!("Butler: could not read thread activity: {error}");
                    None
                }
            });
        if let Some(record) = loaded {
            if let Some(remote) = &record.remote {
                self.0
                    .servers
                    .follow(remote.server, ThreadId(thread), remote.seen);
                self.send_unsent(thread, remote);
            }
            self.0.live.borrow_mut().insert(thread, Live::new(record));
        }
    }

    /// Messages written while a server could not be reached, before this app
    /// was closed. Loading their threads sends them.
    fn load_unsent(&self) {
        let Some(state) = &self.0.state else { return };
        match AgentStore::new(state).unsent() {
            Ok(threads) => threads.into_iter().for_each(|thread| self.load(thread)),
            Err(error) => eprintln!("Butler: could not look for unsent messages: {error}"),
        }
    }

    /// Give the server a message that it has not confirmed. It knows one that
    /// it already has.
    fn send_unsent(&self, thread: Uuid, remote: &Remote) {
        if let Some(new) = remote.unsent.clone() {
            self.0.servers.request(
                remote.server,
                Request::StartTurn {
                    thread: ThreadId(thread),
                    project: Some(remote.project),
                    new,
                },
            );
        }
    }

    fn hear(&self, server: ServerId, news: News) {
        match news {
            News::Step(ThreadId(thread), step) => self.take_step(server, thread, step),
            News::Overview(overview) => self.find_changed(server, &overview),
            News::Failed(
                Request::StartTurn {
                    thread: ThreadId(thread),
                    new,
                    ..
                },
                problem,
            ) => {
                let ours = {
                    let mut live = self.0.live.borrow_mut();
                    live.get_mut(&thread)
                        .and_then(|live| live.record.remote.as_mut())
                        .and_then(|remote| remote.unsent.take_if(|unsent| unsent.turn == new.turn))
                        .is_some()
                };
                if ours {
                    self.finish(thread, TurnOutcome::Failed(problem));
                }
            }
            News::Failed(request, problem) => {
                eprintln!("Butler: the server could not do {request:?}: {problem}");
            }
            News::Status(_) | News::Answered(..) => {}
        }
    }

    /// Open the threads that went on while this app was closed.
    fn find_changed(&self, server: ServerId, overview: &Overview) {
        for thread in &overview.threads {
            let known = self
                .0
                .state
                .as_ref()
                .is_some_and(|state| AgentStore::new(state).has(thread.id.0));
            if known {
                self.load(thread.id.0);
            }
            let ours = self.0.live.borrow().get(&thread.id.0).is_some_and(|live| {
                live.record
                    .remote
                    .as_ref()
                    .is_some_and(|remote| remote.server == server)
            });
            self.0.servers.set_known(thread.id, ours);
        }
    }

    /// Bring a thread that another device started to this one.
    pub fn open_remote(&self, place: Place, id: ThreadId, title: &str) -> io::Result<()> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let conversation = Conversation {
            id: id.0,
            workspace: Workspace::Local(self.adopt_project(place)?.root),
            prompt: title.to_owned(),
            reply: String::new(),
            follow_ups: Vec::new(),
            worktree: None,
        };
        ThreadStore::new(state).save(&conversation)?;
        let mut record = AgentThread::new(self.draft_options(), 0);
        let remote = Remote::new(place.server, place.project);
        self.0.servers.follow(place.server, id, remote.seen);
        record.remote = Some(remote);
        self.0.live.borrow_mut().insert(id.0, Live::new(record));
        self.save(id.0);
        self.0.servers.set_known(id, true);
        let saved = self.0.saved.borrow().clone();
        if let Some(saved) = saved {
            saved(conversation);
        }
        self.changed();
        Ok(())
    }

    /// Fold one of the server's steps into the thread.
    fn take_step(&self, server: ServerId, thread: Uuid, step: Step) {
        let at = step.at_millis;
        {
            let mut live = self.0.live.borrow_mut();
            let Some(live) = live.get_mut(&thread) else {
                return;
            };
            let Some(remote) = live
                .record
                .remote
                .as_mut()
                .filter(|remote| remote.server == server && step.sequence > remote.seen)
            else {
                return;
            };
            remote.seen = step.sequence;
        }
        match step.what {
            What::Agent { event } => self.take(thread, event, at),
            What::Settled { request } => {
                self.take(thread, AgentEvent::RequestWithdrawn(request), at);
            }
            What::Steered { text, .. } => {
                if let Some(live) = self.0.live.borrow_mut().get_mut(&thread)
                    && let Some(turn) = live.record.turns.last_mut()
                {
                    turn.items.push(butler::agent::Item::Steer { text });
                }
            }
            What::TurnStarted {
                turn,
                text,
                options,
                ..
            } => {
                let ours = {
                    let mut live = self.0.live.borrow_mut();
                    let Some(live) = live.get_mut(&thread) else {
                        return;
                    };
                    let record = &mut live.record;
                    let Some(remote) = record.remote.as_mut() else {
                        return;
                    };
                    let ours = remote
                        .unsent
                        .take_if(|unsent| unsent.turn == turn)
                        .is_some();
                    remote.turn = Some(turn);
                    if ours && let Some(turn) = record.turns.last_mut() {
                        turn.started_at_millis = at;
                    }
                    ours
                };
                if !ours && let Err(error) = self.add_turn(thread, &text, options, at) {
                    eprintln!("Butler: could not add a message from another device: {error}");
                }
                self.save(thread);
            }
        }
    }

    /// A message that another device sent.
    fn add_turn(&self, thread: Uuid, text: &str, options: TurnOptions, at: u64) -> io::Result<()> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let store = ThreadStore::new(state);
        let mut conversation = store.load_active(thread)?.ok_or(io::ErrorKind::NotFound)?;
        let first = {
            let live = self.0.live.borrow();
            live.get(&thread)
                .is_some_and(|live| live.record.turns.is_empty() && live.record.first_exchange == 0)
        };
        if first {
            conversation.prompt = text.to_owned();
            store.save(&conversation)?;
        } else {
            let exchange = Exchange {
                prompt: text.to_owned(),
                reply: String::new(),
            };
            conversation = store.append(&conversation, exchange)?;
        }
        if let Some(live) = self.0.live.borrow_mut().get_mut(&thread) {
            live.record.options = options;
            live.record.turns.push(Turn::started(at));
        }
        let saved = self.0.saved.borrow().clone();
        if let Some(saved) = saved {
            saved(conversation);
        }
        Ok(())
    }

    pub fn view(&self, conversation: &Conversation) -> ThreadView {
        self.load(conversation.id);
        let live = self.0.live.borrow();
        match live.get(&conversation.id) {
            Some(live) => ThreadView {
                options: live.record.options.clone(),
                first_exchange: live.record.first_exchange,
                turns: live.record.turns.clone(),
                approvals: live.approvals.clone(),
                asked: live.asked.clone(),
                queued: live.queue.iter().map(|turn| turn.text.clone()).collect(),
                running: live.running(),
                stopping: live.stopping,
                locked: !live.record.turns.is_empty(),
            },
            None => ThreadView {
                first_exchange: exchanges(conversation),
                ..self.draft_view()
            },
        }
    }

    pub fn draft_view(&self) -> ThreadView {
        ThreadView {
            options: self.draft_options(),
            first_exchange: 0,
            turns: Vec::new(),
            approvals: Vec::new(),
            asked: None,
            queued: Vec::new(),
            running: false,
            stopping: false,
            locked: false,
        }
    }

    /// How the user wants commits and pull requests written.
    pub fn style(&self) -> Style {
        let settings = self.0.preferences.get();
        match settings.writing_style {
            WritingStyle::Repository => Style::Repository,
            WritingStyle::Conventional => Style::ConventionalCommits,
            WritingStyle::Custom => Style::Custom(settings.writing_instructions.clone()),
        }
    }

    /// Holds the computer awake from the first running turn to the last.
    fn stay_awake(&self) {
        let working = self.0.preferences.get().keep_awake
            && !cfg!(test)
            && self.0.live.borrow().values().any(Live::running);
        let mut awake = self.0.awake.borrow_mut();
        if working != awake.is_some() {
            // The inner value is empty where the system cannot do it, so it
            // is tried once per run.
            *awake = working.then(Awake::hold);
        }
    }

    pub fn running(&self, thread: Uuid) -> bool {
        self.0.live.borrow().get(&thread).is_some_and(Live::running)
    }

    pub fn activity(&self, thread: Uuid) -> Option<Activity> {
        let live = self.0.live.borrow();
        let live = live.get(&thread)?;
        if !live.approvals.is_empty() {
            Some(Activity::PendingApproval)
        } else if live.asked.is_some() {
            Some(Activity::AwaitingInput)
        } else if live.running() {
            Some(Activity::Working)
        } else if live.unseen {
            Some(match live.record.turns.last().map(|turn| &turn.state) {
                Some(butler::agent::TurnState::Failed { .. }) => Activity::Failed,
                _ => Activity::Completed,
            })
        } else {
            None
        }
    }

    pub fn options(&self, thread: Option<Uuid>) -> TurnOptions {
        let live = self.0.live.borrow();
        match thread.and_then(|thread| live.get(&thread)) {
            Some(live) => live.record.options.clone(),
            None => self.draft_options(),
        }
    }

    /// The controls for a new thread: the last ones used, as T3 keeps them.
    pub fn draft_options(&self) -> TurnOptions {
        let available = self.available_for(None);
        let mut draft = self.0.draft.borrow_mut();
        let options = draft.get_or_insert_with(|| {
            self.0
                .preferences
                .get()
                .composer
                .clone()
                .unwrap_or_else(|| TurnOptions {
                    model: catalog::default_choice(
                        available.first().copied().unwrap_or(Provider::Codex),
                    ),
                    runtime: RuntimeMode::default(),
                    interaction: Default::default(),
                })
        });
        // A provider that was disabled or removed cannot stay selected.
        if !available.contains(&options.model.provider)
            && let Some(first) = available.first()
        {
            let mut usable = options.clone();
            usable.model = catalog::default_choice(*first);
            return usable;
        }
        options.clone()
    }

    pub fn set_options(&self, thread: Option<Uuid>, options: TurnOptions) {
        if let Some(id) = thread
            && let Some(live) = self.0.live.borrow_mut().get_mut(&id)
        {
            live.record.options = options.clone();
        }
        self.0
            .preferences
            .update(|settings| settings.composer = Some(options.clone()));
        *self.0.draft.borrow_mut() = Some(options);
        if let Some(id) = thread {
            self.save(id);
        }
        self.changed();
    }

    /// Save a new conversation under this name and start its first turn.
    pub fn begin(
        &self,
        id: Uuid,
        project: Option<PathBuf>,
        worktree: Option<PathBuf>,
        text: &str,
        images: Vec<PathBuf>,
    ) -> io::Result<Conversation> {
        self.begin_after(None, id, project, worktree, text, images)
    }

    /// The agent gets the message once this file exists.
    pub fn begin_after(
        &self,
        ended: Option<PathBuf>,
        id: Uuid,
        project: Option<PathBuf>,
        worktree: Option<PathBuf>,
        text: &str,
        images: Vec<PathBuf>,
    ) -> io::Result<Conversation> {
        self.begin_with(ended, id, project, worktree, text, images, None)
    }

    /// A thread that was not typed in the message box.
    pub fn begin_as(
        &self,
        id: Uuid,
        project: Option<PathBuf>,
        text: &str,
        options: TurnOptions,
    ) -> io::Result<Conversation> {
        self.begin_with(None, id, project, None, text, Vec::new(), Some(options))
    }

    #[expect(clippy::too_many_arguments, reason = "one new thread")]
    fn begin_with(
        &self,
        ended: Option<PathBuf>,
        id: Uuid,
        project: Option<PathBuf>,
        worktree: Option<PathBuf>,
        text: &str,
        images: Vec<PathBuf>,
        options: Option<TurnOptions>,
    ) -> io::Result<Conversation> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let project = match (project, self.0.servers.place()) {
            (None, Some(place)) if options.is_none() => Some(self.adopt_project(place)?.root),
            (project, _) => project,
        };
        let workspace = match project {
            Some(root) => Workspace::Local(root),
            None => {
                let today = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
                ScratchWorkspaces::new(state).prepare(id, &today, text)?;
                Workspace::Scratch
            }
        };
        // Only a thread from the message box goes to the picked server.
        let place = match &workspace {
            Workspace::Local(root) if options.is_none() => self.place_for(root),
            Workspace::Local(root) => self.0.servers.place_of(root),
            Workspace::Scratch => None,
        };
        let worktree = worktree.or_else(|| self.elsewhere(place, &workspace));
        let conversation = Conversation {
            id,
            workspace,
            prompt: text.to_owned(),
            reply: String::new(),
            follow_ups: Vec::new(),
            worktree,
        };
        ThreadStore::new(state).save(&conversation)?;
        let mut record = AgentThread::new(options.unwrap_or_else(|| self.draft_options()), 0);
        record.remote = place.map(|place| Remote::new(place.server, place.project));
        self.0.live.borrow_mut().insert(id, Live::new(record));
        if place.is_none() {
            self.write_title(&conversation, false);
        }
        self.start_turn_after(ended, &conversation, self.request(id, text, images));
        Ok(conversation)
    }

    /// Ask a small model for a title in the background. Until it answers, and
    /// if it cannot, the thread is named after its first message.
    pub fn write_title(&self, conversation: &Conversation, replace: bool) {
        let programs = &self.0.programs;
        let mut candidates = self.available_here();
        let own = self.draft_options().model.provider;
        candidates.sort_by_key(|provider| *provider != own);
        let writer = Writer::choose(
            &programs.programs(),
            candidates
                .into_iter()
                .map(|provider| (provider, programs.chosen(provider))),
        );
        let folder = self.0.state.as_ref().and_then(|state| {
            ThreadStore::new(state)
                .workspace_directory(conversation)
                .ok()
        });
        let (Some(writer), Some(folder)) = (writer, folder) else {
            return;
        };
        if conversation.prompt.trim().is_empty() {
            return;
        }
        let project = match &conversation.workspace {
            Workspace::Local(root) => root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            Workspace::Scratch => None,
        };
        let (send, conversation) = (self.0.titles.0.clone(), conversation.clone());
        let first = conversation.worktree.as_ref().filter(|_| !replace);
        let branch = first.and_then(|_| {
            let git = Runner::new(&programs.tools(), &folder, None).ok()?;
            Some((git, self.0.preferences.get().branch_prefix.clone()))
        });
        std::thread::spawn(move || {
            match writer.thread_title(&folder, &conversation.prompt, project.as_deref()) {
                Ok(title) => {
                    if let Some((git, prefix)) = &branch
                        && let Err(error) = git.name_worktree_branch(prefix, &title)
                    {
                        eprintln!("Butler: could not name the branch: {error}");
                    }
                    let _ = send.send_blocking((conversation, title, replace));
                }
                Err(error) => eprintln!("Butler: could not name the thread: {error}"),
            }
        });
    }

    fn name(&self, (conversation, title, replace): Title) {
        let Some(state) = &self.0.state else { return };
        let store = ThreadStore::new(state);
        let (id, workspace) = (conversation.id, &conversation.workspace);
        let named = if replace {
            store.rename(id, workspace, &title)
        } else {
            store.suggest_title(id, workspace, &title)
        };
        let named = named.and_then(|()| store.load_active(conversation.id));
        match named {
            Ok(Some(conversation)) => {
                if let Some(saved) = self.0.saved.borrow().clone() {
                    saved(conversation);
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("Butler: could not name the thread: {error}"),
        }
    }

    /// Add a message to a saved conversation. While the agent is working,
    /// Codex takes it into the running turn; other agents get it next.
    pub fn send(
        &self,
        conversation: &Conversation,
        text: &str,
        images: Vec<PathBuf>,
        opposite: bool,
    ) -> io::Result<Conversation> {
        self.load(conversation.id);
        let id = conversation.id;
        self.0.live.borrow_mut().entry(id).or_insert_with(|| {
            Live::new(AgentThread::new(
                self.draft_options(),
                exchanges(conversation),
            ))
        });
        let request = self.request(id, text, images);
        {
            let mut threads = self.0.live.borrow_mut();
            let live = threads.get_mut(&id).expect("inserted above");
            if live.running() {
                let steers = self.steers(request.options.model.provider) != opposite
                    && request.options.model.provider == Provider::Codex;
                if let Some(remote) = live.record.remote.as_ref().filter(|_| steers) {
                    if !live.stopping && remote.unsent.is_none() {
                        let new = new_turn(request, None, false)?;
                        let thread = ThreadId(id);
                        self.0
                            .servers
                            .request(remote.server, Request::Steer { thread, new });
                    } else {
                        live.queue.push(request);
                    }
                    drop(threads);
                    self.changed();
                    return Ok(conversation.clone());
                }
                match (&live.session, live.record.turns.last_mut()) {
                    (Some((_, session, _)), Some(turn)) if steers && !live.stopping => {
                        turn.items.push(butler::agent::Item::Steer {
                            text: text.to_owned(),
                        });
                        session.send(Command::Send(request));
                    }
                    _ => live.queue.push(request),
                }
                drop(threads);
                self.changed();
                return Ok(conversation.clone());
            }
        }
        self.append(conversation, request)
    }

    /// Send a message to a thread that need not be open, to a new session with
    /// the agent if it should start over. `None` if there is no such thread.
    pub fn send_to(&self, id: Uuid, text: &str, fresh: bool) -> io::Result<Option<Conversation>> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let Some(conversation) = ThreadStore::new(state).load_active(id)? else {
            return Ok(None);
        };
        self.load(id);
        if fresh {
            self.fresh_session(id);
        }
        let conversation = self.send(&conversation, text, Vec::new(), false)?;
        let saved = self.0.saved.borrow().clone();
        if let Some(saved) = saved {
            saved(conversation.clone());
        }
        Ok(Some(conversation))
    }

    /// Whether a message sent while this agent works joins the running turn.
    /// Only Codex can take one; the others get it as their next turn.
    pub fn steers(&self, provider: Provider) -> bool {
        provider == Provider::Codex
            && self.0.preferences.get().follow_up_behavior == FollowUpBehavior::Steer
    }

    fn append(
        &self,
        conversation: &Conversation,
        request: TurnRequest,
    ) -> io::Result<Conversation> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let updated = ThreadStore::new(state).append(
            conversation,
            Exchange {
                prompt: request.text.clone(),
                reply: String::new(),
            },
        )?;
        self.start_turn(&updated, request);
        Ok(updated)
    }

    fn request(&self, thread: Uuid, text: &str, images: Vec<PathBuf>) -> TurnRequest {
        let live = self.0.live.borrow();
        TurnRequest {
            text: text.to_owned(),
            images,
            options: live
                .get(&thread)
                .map(|live| live.record.options.clone())
                .unwrap_or_else(|| self.draft_options()),
        }
    }

    fn start_turn(&self, conversation: &Conversation, request: TurnRequest) {
        self.start_turn_after(None, conversation, request);
    }

    fn start_turn_after(
        &self,
        ended: Option<PathBuf>,
        conversation: &Conversation,
        request: TurnRequest,
    ) {
        let id = conversation.id;
        if self
            .0
            .live
            .borrow()
            .get(&id)
            .is_some_and(|live| live.record.remote.is_some())
        {
            self.start_remote_turn(conversation, request);
            return;
        }
        let mut failed = None;
        {
            let mut live = self.0.live.borrow_mut();
            let Some(live) = live.get_mut(&id) else {
                return;
            };
            live.stopping = false;
            live.unseen = false;
            live.record.turns.push(Turn {
                images: request.images.clone(),
                ..Turn::started(now())
            });
            let reusable = live.session.as_ref().is_some_and(|(_, session, used)| {
                session.is_open() && used.can_become(&request.options)
            });
            if !reusable {
                live.session = None;
                match self.open_session(conversation, live, &request.options) {
                    Ok(session) => live.session = Some(session),
                    Err(error) => failed = Some(error),
                }
            }
            if let Some((_, session, used)) = &mut live.session {
                *used = request.options.clone();
                let mut request = request;
                if live.record.recap && live.record.native_id.is_none() {
                    request.text = with_recap(conversation, &request.text);
                }
                if let Some(ended) = ended {
                    let dropped = Arc::new(AtomicBool::new(false));
                    live.held = Some(dropped.clone());
                    session.send_after(ended, dropped, request);
                } else {
                    session.send(Command::Send(request));
                }
            }
        }
        match failed {
            Some(error) => self.finish(id, TurnOutcome::Failed(error.to_string())),
            None => self.save(id),
        }
        self.changed();
    }

    /// The message is saved here first and sent until the server confirms it.
    fn start_remote_turn(&self, conversation: &Conversation, request: TurnRequest) {
        let id = conversation.id;
        let failed = {
            let mut live = self.0.live.borrow_mut();
            let Some(live) = live.get_mut(&id) else {
                return;
            };
            live.stopping = false;
            live.unseen = false;
            let record = &mut live.record;
            record.turns.push(Turn {
                images: request.images.clone(),
                ..Turn::started(now())
            });
            let fresh = record.native_id.is_none();
            let context = (record.recap && fresh)
                .then(|| recap(conversation))
                .flatten();
            let Some(remote) = record.remote.as_mut() else {
                return;
            };
            match new_turn(request, context, fresh) {
                Ok(new) => {
                    remote.turn = Some(new.turn);
                    remote.unsent = Some(new);
                    None
                }
                Err(error) => Some(error),
            }
        };
        // On disk before it is sent, or a crash would show it as someone else's.
        self.save(id);
        if let Some(error) = failed {
            self.finish(id, TurnOutcome::Failed(error.to_string()));
        } else {
            let remote = self
                .0
                .live
                .borrow()
                .get(&id)
                .and_then(|live| live.record.remote.clone());
            if let Some(remote) = remote {
                self.0
                    .servers
                    .follow(remote.server, ThreadId(id), remote.seen);
                self.send_unsent(id, &remote);
            }
        }
        self.changed();
    }

    fn open_session(
        &self,
        conversation: &Conversation,
        live: &Live,
        options: &TurnOptions,
    ) -> Result<(u64, AgentSession, TurnOptions), AgentError> {
        let folder = self
            .0
            .state
            .as_ref()
            .map(ThreadStore::new)
            .ok_or_else(no_profile)
            .and_then(|store| store.workspace_directory(conversation))
            .map_err(|error| AgentError::Rejected(error.to_string()))?;
        if butler::remote::is_remote(&folder) {
            let problem = "This project is on a server. Start a new thread to work there.";
            return Err(AgentError::Rejected(problem.into()));
        }
        let session = self.0.sessions.get() + 1;
        self.0.sessions.set(session);
        let programs = self
            .0
            .programs
            .programs_for(&options.model)
            .map_err(|error| AgentError::Rejected(error.to_string()))?;
        let started = AgentSession::start(
            &programs,
            SessionConfig {
                cwd: folder,
                resume: live.record.native_id.clone(),
                options: options.clone(),
                program: self.0.programs.chosen(options.model.provider),
                thread: Some(conversation.id),
            },
            Tag {
                thread: conversation.id,
                session,
            },
            self.0.send.clone(),
        )?;
        Ok((session, started, options.clone()))
    }

    fn apply(&self, batch: Vec<(Tag, AgentEvent)>) {
        for (tag, event) in batch {
            // A replaced session can still have events in the queue.
            let current = self.0.live.borrow().get(&tag.thread).is_some_and(|live| {
                live.session
                    .as_ref()
                    .is_some_and(|(id, ..)| *id == tag.session)
            });
            if current {
                self.take(tag.thread, event, now());
            }
        }
    }

    /// Show what an agent did.
    fn take(&self, thread: Uuid, event: AgentEvent, at: u64) {
        {
            let mut finished = None;
            let mut store = false;
            let mut offered = None;
            {
                let mut live = self.0.live.borrow_mut();
                let Some(live) = live.get_mut(&thread) else {
                    return;
                };
                match &event {
                    AgentEvent::Models(models) => offered = Some(models.clone()),
                    AgentEvent::SessionStarted { native_id } => {
                        store = live.record.native_id.as_ref() != Some(native_id);
                        live.record.native_id = Some(native_id.clone());
                    }
                    AgentEvent::Usage(usage) => live.record.usage = Some(*usage),
                    AgentEvent::ApprovalRequested(approval) => {
                        self.0.alerts.borrow_mut().push((thread, "Needs approval"));
                        live.approvals.push(approval.clone());
                    }
                    AgentEvent::QuestionsAsked(request) if !request.questions.is_empty() => {
                        self.0
                            .alerts
                            .borrow_mut()
                            .push((thread, "Needs your input"));
                        live.asked = Some(Asked {
                            request: request.clone(),
                            index: 0,
                            picks: BTreeMap::new(),
                        });
                    }
                    AgentEvent::RequestWithdrawn(request) => {
                        // Nothing to tell the user about any more.
                        self.0.alerts.borrow_mut().retain(|(of, _)| *of != thread);
                        live.approvals
                            .retain(|approval| &approval.request != request);
                        if live
                            .asked
                            .as_ref()
                            .is_some_and(|asked| &asked.request.request == request)
                        {
                            live.asked = None;
                        }
                    }
                    AgentEvent::TurnFinished(outcome) => finished = Some(outcome.clone()),
                    _ => {
                        if let Some(turn) = live.record.turns.last_mut()
                            && turn.is_running()
                        {
                            turn.apply(&event, at);
                        }
                    }
                }
            }
            if let Some(models) = offered {
                self.0.preferences.report_models(models);
            }
            if let Some(outcome) = finished {
                self.finish_at(thread, outcome, at);
            } else if store {
                self.save(thread);
            }
        }
    }

    /// Close the running turn, keep its answer, then send what is queued.
    fn finish(&self, id: Uuid, outcome: TurnOutcome) {
        self.finish_at(id, outcome, now());
    }

    fn finish_at(&self, id: Uuid, outcome: TurnOutcome, at: u64) {
        let (exchange, answer, next) = {
            let mut live = self.0.live.borrow_mut();
            let Some(live) = live.get_mut(&id) else {
                return;
            };
            let Some(turn) = live
                .record
                .turns
                .last_mut()
                .filter(|turn| turn.is_running())
            else {
                return;
            };
            turn.finish(&outcome, at);
            let answer = turn.answer();
            live.approvals.clear();
            live.asked = None;
            live.stopping = false;
            live.unseen = self.0.open_thread.get() != Some(id);
            let news = match (&outcome, live.queue.is_empty()) {
                (TurnOutcome::Failed(_), _) => Some("Failed"),
                (TurnOutcome::Completed, true) => Some("Finished"),
                _ => None,
            };
            if let Some(news) = news {
                self.0.alerts.borrow_mut().push((id, news));
            }
            let next = (outcome == TurnOutcome::Completed && !live.queue.is_empty())
                .then(|| live.queue.remove(0));
            let exchange = live.record.first_exchange + live.record.turns.len() - 1;
            (exchange, answer, next)
        };
        self.save(id);
        let Some(state) = &self.0.state else { return };
        match ThreadStore::new(state).set_reply(id, exchange, &answer) {
            Ok(conversation) => {
                let conversation = match next {
                    Some(request) => match self.append(&conversation, request) {
                        Ok(updated) => updated,
                        Err(error) => {
                            eprintln!("Butler: could not send a queued message: {error}");
                            conversation
                        }
                    },
                    None => conversation,
                };
                let saved = self.0.saved.borrow().clone();
                if let Some(saved) = saved {
                    saved(conversation);
                }
            }
            Err(error) => eprintln!("Butler: could not save a reply: {error}"),
        }
    }

    pub fn stop(&self, thread: Uuid) {
        let held = self
            .0
            .live
            .borrow_mut()
            .get_mut(&thread)
            .and_then(|live| live.held.take());
        // Whoever changes it first decides whether the agent gets the message.
        if held.is_some_and(|held| !held.swap(true, Ordering::AcqRel)) {
            self.finish(thread, TurnOutcome::Interrupted);
            self.changed();
            return;
        }
        // Nobody is left to say that this turn ended.
        let place = self.place(Some(thread));
        if place.is_some_and(|place| self.0.servers.gone(place.server)) {
            self.finish(thread, TurnOutcome::Interrupted);
            self.changed();
            return;
        }
        if let Some(live) = self.0.live.borrow_mut().get_mut(&thread)
            && live.running()
        {
            if let Some((_, session, _)) = &live.session {
                live.stopping = true;
                session.send(Command::Interrupt);
            } else if let Some(Remote {
                server,
                turn: Some(turn),
                ..
            }) = live.record.remote
            {
                live.stopping = true;
                let thread = ThreadId(thread);
                self.0
                    .servers
                    .request(server, Request::Interrupt { thread, turn });
            }
        }
        self.changed();
    }

    /// The next message starts a new session with the agent. Earlier
    /// messages stay in the thread, but the agent no longer knows them.
    pub fn fresh_session(&self, thread: Uuid) {
        if self.running(thread) {
            return;
        }
        if let Some(live) = self.0.live.borrow_mut().get_mut(&thread) {
            live.session = None;
            live.record.native_id = None;
            live.record.usage = None;
            live.record.recap = false;
        }
        self.save(thread);
        self.changed();
    }

    /// Go back to before this message, which the user wants to write again.
    /// Files keep their changes.
    pub fn rewind(&self, conversation: &Conversation, exchange: usize) -> io::Result<Conversation> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        let id = conversation.id;
        self.load(id);
        if self.running(id) || exchange == 0 {
            return Err(io::Error::other("Stop the agent before editing."));
        }
        let kept = ThreadStore::new(state).rewind(conversation, exchange)?;
        if let Some(live) = self.0.live.borrow_mut().get_mut(&id) {
            live.session = None;
            live.record.cut(exchange);
        }
        self.save(id);
        self.changed();
        Ok(kept)
    }

    /// A new thread with the conversation up to and including this reply.
    pub fn fork(&self, conversation: &Conversation, exchange: usize) -> io::Result<Conversation> {
        let state = self.0.state.as_ref().ok_or_else(no_profile)?;
        self.load(conversation.id);
        let store = ThreadStore::new(state);
        let id = Uuid::new_v4();
        if conversation.workspace == Workspace::Scratch {
            let today = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
            ScratchWorkspaces::new(state).prepare(id, &today, &conversation.prompt)?;
        }
        let mut copy = Conversation {
            id,
            follow_ups: Vec::new(),
            ..conversation.clone()
        };
        store.save(&copy)?;
        for later in conversation.follow_ups.iter().take(exchange) {
            copy = store.append(&copy, later.clone())?;
        }
        let mut record = self.0.live.borrow().get(&conversation.id).map_or_else(
            || AgentThread::new(self.draft_options(), exchange + 1),
            |live| live.record.clone(),
        );
        record.cut(exchange + 1);
        // The server knows the copy as a thread of its own.
        record.remote = record
            .remote
            .map(|remote| Remote::new(remote.server, remote.project));
        self.0.live.borrow_mut().insert(id, Live::new(record));
        self.save(id);
        self.write_title(&copy, false);
        self.changed();
        Ok(copy)
    }

    /// Whether the agent remembers earlier messages of this thread.
    pub fn has_session(&self, thread: Uuid) -> bool {
        self.0
            .live
            .borrow()
            .get(&thread)
            .is_some_and(|live| live.record.native_id.is_some())
    }

    /// End the agent when its thread is archived or deleted.
    pub fn close(&self, thread: Uuid) {
        if self.place(Some(thread)).is_some() {
            self.stop(thread);
        }
        self.finish(thread, TurnOutcome::Interrupted);
        self.0.live.borrow_mut().remove(&thread);
    }

    pub fn decide(&self, thread: Uuid, request: &RequestId, decision: Decision) {
        if let Some(live) = self.0.live.borrow_mut().get_mut(&thread) {
            live.approvals
                .retain(|approval| &approval.request != request);
            if let Some((_, session, _)) = &live.session {
                session.send(Command::Decide(request.clone(), decision));
            } else if let Some(remote) = &live.record.remote {
                let request = Request::Decide {
                    thread: ThreadId(thread),
                    request: request.clone(),
                    decision,
                };
                self.0.servers.request(remote.server, request);
            }
        }
        self.changed();
    }

    pub fn pick(&self, thread: Uuid, label: &str) {
        if let Some(asked) = self
            .0
            .live
            .borrow_mut()
            .get_mut(&thread)
            .and_then(|live| live.asked.as_mut())
        {
            let question = &asked.request.questions[asked.index];
            let picks = asked.picks.entry(question.id.clone()).or_default();
            if question.multiple {
                if !picks.remove(label) {
                    picks.insert(label.to_owned());
                }
            } else {
                *picks = BTreeSet::from([label.to_owned()]);
            }
        }
        self.changed();
    }

    /// Move to another question; past the last one the answers are sent.
    pub fn next_question(&self, thread: Uuid, typed: Option<String>) {
        if let Some(live) = self.0.live.borrow_mut().get_mut(&thread)
            && let Some(asked) = &mut live.asked
        {
            let question = asked.request.questions[asked.index].id.clone();
            if let Some(typed) = typed.filter(|typed| !typed.trim().is_empty()) {
                asked
                    .picks
                    .insert(question, BTreeSet::from([typed.trim().to_owned()]));
            }
            if !asked.complete() {
                return;
            }
            if asked.is_last() {
                let answers = asked
                    .picks
                    .iter()
                    .map(|(id, picks)| (id.clone(), picks.iter().cloned().collect()))
                    .collect();
                let request = asked.request.request.clone();
                live.asked = None;
                if let Some((_, session, _)) = &live.session {
                    session.send(Command::Answer(request, answers));
                } else if let Some(remote) = &live.record.remote {
                    let request = Request::Answer {
                        thread: ThreadId(thread),
                        request,
                        answers,
                    };
                    self.0.servers.request(remote.server, request);
                }
            } else {
                asked.index += 1;
            }
        }
        self.changed();
    }

    pub fn previous_question(&self, thread: Uuid) {
        if let Some(asked) = self
            .0
            .live
            .borrow_mut()
            .get_mut(&thread)
            .and_then(|live| live.asked.as_mut())
        {
            asked.index = asked.index.saturating_sub(1);
        }
        self.changed();
    }

    pub fn unqueue(&self, thread: Uuid, index: usize) -> Option<(String, Vec<PathBuf>)> {
        let request = {
            let mut threads = self.0.live.borrow_mut();
            let queue = &mut threads.get_mut(&thread)?.queue;
            (index < queue.len()).then(|| queue.remove(index))?
        };
        self.changed();
        Some((request.text, request.images))
    }

    pub fn queued(&self, thread: Uuid) -> usize {
        let threads = self.0.live.borrow();
        threads.get(&thread).map_or(0, |live| live.queue.len())
    }

    /// Hands a waiting message to the running turn, where the agent can take
    /// one.
    pub fn steer_queued(&self, thread: Uuid, index: usize) -> bool {
        {
            let mut threads = self.0.live.borrow_mut();
            let Some(live) = threads.get_mut(&thread) else {
                return false;
            };
            if !live.running()
                || live.stopping
                || live
                    .queue
                    .get(index)
                    .is_none_or(|request| request.options.model.provider != Provider::Codex)
            {
                return false;
            }
            if let Some(remote) = live.record.remote.clone() {
                let request = live.queue.remove(index);
                let new = match new_turn(request, None, false) {
                    Ok(new) => new,
                    Err(error) => {
                        eprintln!("Butler: could not read a picture: {error}");
                        return false;
                    }
                };
                let thread = ThreadId(thread);
                self.0
                    .servers
                    .request(remote.server, Request::Steer { thread, new });
                drop(threads);
                self.changed();
                return true;
            }
            let (Some((_, session, _)), Some(turn)) = (&live.session, live.record.turns.last_mut())
            else {
                return false;
            };
            let request = live.queue.remove(index);
            turn.items.push(butler::agent::Item::Steer {
                text: request.text.clone(),
            });
            session.send(Command::Send(request));
        }
        self.changed();
        true
    }

    /// Rows the user has opened or closed against their default.
    pub fn toggled(&self, thread: Uuid, exchange: usize, row: &str) -> bool {
        self.0
            .folded
            .borrow()
            .contains(&(thread, exchange, row.to_owned()))
    }

    pub fn toggle(&self, thread: Uuid, exchange: usize, row: &str) {
        let key = (thread, exchange, row.to_owned());
        {
            let mut folded = self.0.folded.borrow_mut();
            if !folded.remove(&key) {
                folded.insert(key);
            }
        }
        self.changed();
    }

    fn save(&self, thread: Uuid) {
        let (Some(state), live) = (&self.0.state, self.0.live.borrow()) else {
            return;
        };
        if let Some(live) = live.get(&thread)
            && let Err(error) = AgentStore::new(state).save(thread, &live.record)
        {
            eprintln!("Butler: could not save thread activity: {error}");
        }
    }
}

fn exchanges(conversation: &Conversation) -> usize {
    1 + conversation.follow_ups.len()
}

/// The newest part of a long conversation is what the next answer needs.
const RECAP_LIMIT: usize = 100_000;

/// The message, after the conversation that the agent has not seen.
fn with_recap(conversation: &Conversation, message: &str) -> String {
    match recap(conversation) {
        Some(recap) => format!("{recap}\n\n{message}"),
        None => message.to_owned(),
    }
}

fn new_turn(request: TurnRequest, context: Option<String>, fresh: bool) -> io::Result<NewTurn> {
    let mut options = request.options;
    // Accounts are kept on each computer; the server has its own.
    options.model.account = None;
    let pictures = request
        .images
        .iter()
        .map(|path| {
            Ok(Picture {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                base64: STANDARD.encode(std::fs::read(path)?),
            })
        })
        .collect::<io::Result<_>>()?;
    Ok(NewTurn {
        turn: TurnId::new(),
        text: request.text,
        pictures,
        options,
        context,
        fresh,
    })
}

/// The earlier messages, for an agent that has not seen them.
fn recap(conversation: &Conversation) -> Option<String> {
    let mut said = vec![(&conversation.prompt, &conversation.reply)];
    said.extend(
        conversation
            .follow_ups
            .iter()
            .map(|exchange| (&exchange.prompt, &exchange.reply)),
    );
    // The last one is the message itself.
    said.pop();
    let mut room = RECAP_LIMIT;
    let mut parts = Vec::new();
    for (prompt, reply) in said.into_iter().rev() {
        let part = format!("User: {prompt}\n\nYou: {reply}\n");
        let Some(left) = room.checked_sub(part.len()) else {
            break;
        };
        room = left;
        parts.push(part);
    }
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    Some(format!(
        "This continues an earlier conversation, repeated here because you have not seen it:\n\n<conversation>\n{}</conversation>",
        parts.join("\n")
    ))
}

fn no_profile() -> io::Error {
    io::Error::other("No local profile.")
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}

/// Tests must not find, or start, an agent that this machine really has.
fn installed() -> Programs {
    if cfg!(test) {
        Programs::only_in(std::path::Path::new("/butler-test-has-no-agents"))
    } else {
        Programs::default()
    }
}
