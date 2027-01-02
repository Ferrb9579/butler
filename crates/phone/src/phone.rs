//! The app's state: its servers, their chats, and what is on the screen. All
//! of it belongs to the window's thread; connections run beside it and their
//! news is handed over in batches.

use crate::{
    alerts::{self, Place, Wishes},
    conversation::Conversation,
    saved::{Outgoing, Saved, SavedServer},
    shelf::{Changed, Desk, Hunt, Shelf},
    shell::Shell,
    vault,
};
use butler_agent::{RuntimeMode, catalog};
use butler_protocol::{
    Address, Answered, Answers, Decision, Device, DeviceId, NewTurn, Overview, Project, ProjectId,
    Provider, Refusal, Request, RequestId, Sequence, ServerId, TerminalId, ThreadId, ThreadSummary,
    TurnId, TurnOptions, Welcome,
    client::{self, Connection, News, RemoteProject, Status},
};
use butler_workspace::workspace_branch::WorkingScope;
use incular::{material::ScaffoldMessengerController, material::SnackBar, prelude::*};
use std::{
    cell::{Cell, Ref, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// Steps arrive far faster than frames; one repaint covers a batch.
const BATCH: Duration = Duration::from_millis(40);
/// How long connecting again may take before the app says so.
const BLINK: Duration = Duration::from_millis(1500);
/// How long typing has to pause before it is searched for.
const TYPED: Duration = Duration::from_millis(250);
/// How long something new on the screen takes no taps that give consent.
const SETTLED: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Chat {
    pub server: ServerId,
    pub thread: ThreadId,
    /// Where a chat that the server does not know yet will start.
    pub project: ProjectId,
}

/// What of a project shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Part {
    #[default]
    Files,
    Changes,
    Terminals,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Page {
    Chats,
    Chat(Chat),
    Projects,
    Project(Desk),
    /// A folder below the project's own.
    Folder(Desk, String),
    /// A file, at a line if it was found by its text.
    File(Desk, String, Option<usize>),
    Search(Desk),
    Change(Desk, Changed),
    Terminal(Desk, TerminalId),
    /// What a terminal wrote, to select.
    TerminalText(Desk, TerminalId),
    Servers,
    Server(ServerId),
    Alerts,
    Pair,
}

pub struct Known {
    pub saved: SavedServer,
    connection: Option<Connection>,
    pub status: Status,
    since: Instant,
    /// Counts the changes of the real status, which the shown one may lag.
    changes: u64,
    pub devices: Vec<Device>,
    chats: HashMap<ThreadId, Conversation>,
}

impl Known {
    /// Connecting for the first time, which mostly takes a blink.
    pub fn is_new(&self) -> bool {
        self.since.elapsed() < BLINK
    }

    pub fn overview(&self) -> &Overview {
        &self.saved.overview
    }

    pub fn project(&self, id: ProjectId) -> Option<&Project> {
        self.overview().projects.iter().find(|it| it.id == id)
    }

    pub fn thread(&self, id: ThreadId) -> Option<&ThreadSummary> {
        self.overview().threads.iter().find(|it| it.id == id)
    }
}

impl Page {
    fn terminal(&self) -> Option<TerminalId> {
        match self {
            Self::Terminal(_, id) | Self::TerminalText(_, id) => Some(*id),
            _ => None,
        }
    }

    /// The project that it shows a part of.
    fn desk(&self) -> Option<Desk> {
        match self {
            Self::Project(desk)
            | Self::Folder(desk, _)
            | Self::File(desk, ..)
            | Self::Search(desk)
            | Self::Change(desk, _)
            | Self::Terminal(desk, _)
            | Self::TerminalText(desk, _) => Some(*desk),
            _ => None,
        }
    }
}

/// Something the user types, and a count that whoever shows it can follow.
#[derive(Clone)]
pub struct Typed {
    pub text: TextEditingController,
    pub focus: FocusNode,
    edits: Signal<u64>,
    _watch: Rc<dyn std::any::Any>,
}

impl Typed {
    fn new() -> Self {
        let (text, edits) = (TextEditingController::new(), Signal::new(0));
        let count = edits.clone();
        let watch = text.observe(move |_| count.update(|count| *count += 1));
        Self {
            text,
            focus: FocusNode::new(),
            edits,
            _watch: Rc::new(watch),
        }
    }

    /// Whoever builds with it builds again after each edit.
    pub fn read(&self) -> String {
        self.edits.get();
        self.text.text()
    }
}

/// The message box of one chat.
#[derive(Clone)]
pub struct Composer {
    pub typed: Typed,
    /// None until something was picked or is known of the chat.
    picked: Signal<Option<TurnOptions>>,
}

/// Answers being picked for the agent's questions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Picks {
    pub question: usize,
    pub chosen: BTreeMap<String, Vec<String>>,
}

/// What covers the page until something is picked.
#[derive(Clone)]
pub enum Sheet {
    Place(Chat),
    Options(Chat),
    Terminal(Desk, TerminalId),
    Confirm(Confirm),
}

/// "Are you sure?"
#[derive(Clone)]
pub struct Confirm {
    pub title: String,
    pub words: &'static str,
    pub button: &'static str,
    pub act: Rc<dyn Fn()>,
}

type Heard = (ServerId, News);

struct Inner {
    servers: RefCell<Vec<Known>>,
    /// Goes up when anything above changed.
    changed: Signal<u64>,
    pages: Signal<Vec<Page>>,
    sheet: Signal<Option<Sheet>>,
    opened: Cell<Instant>,
    /// Whether the keyboard takes a part of the screen.
    keyboard: Cell<bool>,
    outbox: RefCell<Vec<Outgoing>>,
    composers: RefCell<HashMap<ThreadId, Composer>>,
    picks: RefCell<HashMap<RequestId, (Signal<Picks>, Typed)>>,
    /// When each request first showed.
    seen: RefCell<HashMap<RequestId, Instant>>,
    unfolded: Signal<HashSet<String>>,
    /// Whether the app is on the screen.
    visible: Cell<bool>,
    options: RefCell<Option<TurnOptions>>,
    project: Cell<Option<(ServerId, ProjectId)>>,
    shelf: Shelf,
    shells: RefCell<HashMap<TerminalId, Rc<Shell>>>,
    /// A key that is held down, and which time that is.
    held_key: RefCell<Option<Rc<dyn Fn()>>>,
    held_times: Cell<u64>,
    /// Terminals that this phone made up and the server has not opened yet.
    new_terminals: RefCell<HashSet<TerminalId>>,
    part: Signal<Part>,
    scope: Signal<WorkingScope>,
    wraps: Signal<bool>,
    terminal_font: Signal<f32>,
    /// What is typed in the page for searching.
    query: Typed,
    hunt: Signal<Hunt>,
    _search: Rc<dyn std::any::Any>,
    /// Where the pages with code are scrolled to.
    reading: RefCell<HashMap<Page, ScrollController>>,
    tokio: TokioHandle,
    ui: UiDispatcher,
    news: async_channel::Sender<Heard>,
    pub pairing: Signal<bool>,
    pub problem: Signal<Option<String>>,
    pub address: TextEditingController,
    pub code: TextEditingController,
    pub messenger: ScaffoldMessengerController,
}

#[derive(Clone)]
pub struct Phone(Rc<Inner>);

thread_local! {
    /// News reaches the window's thread through closures that other threads
    /// make, and those cannot hold the state itself.
    static PHONE: RefCell<Option<Phone>> = const { RefCell::new(None) };
}

pub fn here(act: impl FnOnce(&Phone)) {
    if let Some(phone) = PHONE.with_borrow(Clone::clone) {
        act(&phone);
    }
}

/// The chat of an alert that was tapped before there was a window.
static TAPPED: Mutex<Option<Place>> = Mutex::new(None);

/// Called by Android when an alert was tapped, on the window's thread if there
/// is one.
#[cfg_attr(
    not(target_os = "android"),
    expect(dead_code, reason = "Android calls")
)]
pub fn open_from_alert(place: Place) {
    *TAPPED.lock().unwrap_or_else(PoisonError::into_inner) = Some(place);
    here(|phone| {
        let ui = phone.0.ui.clone();
        ui.dispatch(|_| here(Phone::open_tapped));
    });
}

fn now_millis() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or_default()
}

impl Phone {
    pub fn open(tokio: TokioHandle, ui: UiDispatcher) -> Self {
        let (saved, problem) = match vault::open()
            .map_err(|problem| problem.to_string())
            .and_then(|()| Saved::read().map_err(|problem| problem.to_string()))
        {
            Ok(saved) => (saved, None),
            Err(problem) => (Saved::default(), Some(problem)),
        };
        let (news, heard) = async_channel::unbounded();
        let query = Typed::new();
        let search = query.text.observe(|_| {
            here(|phone| {
                let typed = phone.0.query.text.text();
                phone.later(TYPED, move |phone| {
                    if phone.0.query.text.text() == typed {
                        phone.search_again();
                    }
                });
            });
        });
        let phone = Self(Rc::new(Inner {
            servers: RefCell::default(),
            changed: Signal::new(0),
            pages: Signal::new(vec![Page::Chats]),
            sheet: Signal::new(None),
            opened: Cell::new(Instant::now()),
            keyboard: Cell::new(false),
            outbox: RefCell::new(saved.outbox),
            composers: RefCell::default(),
            picks: RefCell::default(),
            seen: RefCell::default(),
            unfolded: Signal::new(HashSet::new()),
            visible: Cell::new(true),
            options: RefCell::new(saved.options),
            project: Cell::new(saved.project),
            shelf: Shelf::default(),
            shells: RefCell::default(),
            held_key: RefCell::default(),
            held_times: Cell::new(0),
            new_terminals: RefCell::default(),
            part: Signal::new(Part::default()),
            scope: Signal::new(WorkingScope::Uncommitted),
            wraps: Signal::new(saved.wraps),
            terminal_font: Signal::new(saved.terminal_font),
            query,
            hunt: Signal::new(Hunt::default()),
            _search: Rc::new(search),
            reading: RefCell::default(),
            tokio: tokio.clone(),
            ui: ui.clone(),
            news,
            pairing: Signal::new(false),
            problem: Signal::new(problem),
            address: TextEditingController::new(),
            code: TextEditingController::new(),
            messenger: ScaffoldMessengerController::new(),
        }));
        for (thread, text) in saved.drafts {
            phone.composer(thread).typed.text.set_text(text);
        }
        for server in saved.servers {
            match vault::token(server.id) {
                Ok(Some(token)) => phone.keep(server, token),
                // The key can be gone, for example after a restored backup.
                Ok(None) => phone.keep_locked(server),
                Err(problem) => {
                    phone.0.problem.set(Some(problem.to_string()));
                    phone.keep_locked(server);
                }
            }
        }
        PHONE.set(Some(phone.clone()));
        let telling = ui.clone();
        alerts::on_change(move || telling.dispatch(|_| here(Phone::change)));
        alerts::open_app();
        phone.open_tapped();
        tokio.spawn(async move {
            while let Ok(first) = heard.recv().await {
                tokio::time::sleep(BATCH).await;
                let mut batch = vec![first];
                while let Ok(next) = heard.try_recv() {
                    batch.push(next);
                }
                ui.dispatch(move |_| here(|phone| phone.hear(batch)));
            }
        });
        phone
    }

    // What is on the screen.

    pub fn pages(&self) -> Vec<Page> {
        self.0.pages.get()
    }

    pub fn show(&self, page: Page) {
        if let Page::Chat(chat) = &page {
            self.follow(*chat);
        }
        if matches!(page, Page::Search(_)) {
            self.0.shelf.forget_searches();
            self.0.query.text.clear();
            // Its page is there after the next frame.
            self.later(Duration::from_millis(180), |phone| {
                phone.query().focus.request_focus();
            });
        }
        self.ask_for(&page);
        self.0.pages.update(|pages| {
            if pages.last() != Some(&page) {
                pages.push(page);
            }
        });
        self.say_what_shows();
    }

    /// Lets go of what only pages that are gone have shown.
    fn tidy(&self) {
        let pages = self.0.pages.get_untracked();
        // Dropping one only ends the looking.
        let gone = |(id, _): &(TerminalId, _)| !self.shows_terminal(*id);
        let gone: Vec<_> = {
            let mut shells = self.0.shells.borrow_mut();
            let all = std::mem::take(&mut *shells);
            let (gone, kept) = all.into_iter().partition::<Vec<_>, _>(gone);
            shells.extend(kept);
            gone
        };
        drop(gone);
        self.0
            .reading
            .borrow_mut()
            .retain(|page, _| pages.contains(page));
        if !pages.iter().any(|page| page.desk().is_some()) {
            self.0.shelf.clear();
        }
    }

    fn put_pages(&self, pages: Vec<Page>) {
        self.0.pages.set(pages);
        self.tidy();
    }

    /// Alerts stay quiet for the chat on the screen.
    fn say_what_shows(&self) {
        let pages = self.0.pages.get_untracked();
        alerts::look_at(match pages.last() {
            Some(Page::Chat(chat)) if self.0.visible.get() => Some(Place {
                server: chat.server,
                thread: chat.thread,
            }),
            _ => None,
        });
    }

    /// Shows the chat of an alert that was tapped. Back leads to all chats.
    fn open_tapped(&self) {
        let tapped = TAPPED.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(Place { server, thread }) = tapped else {
            return;
        };
        // What the app knows can be older than the alert.
        if let Some(alert) = alerts::about(Place { server, thread }) {
            self.edit(server, |known| {
                if known.thread(thread).is_none() {
                    known.saved.overview.threads.insert(
                        0,
                        ThreadSummary {
                            id: thread,
                            project: alert.project,
                            title: alert.title,
                            last: Sequence::default(),
                            running: alert.concern.waits(),
                            asking: alert.concern.waits(),
                            changed_at_millis: alert.since_millis,
                        },
                    );
                }
            });
        }
        let project = self.with(server, |known| known.thread(thread).map(|it| it.project));
        let Some(Some(project)) = project else { return };
        self.close_sheet();
        self.put_pages(vec![Page::Chats]);
        self.show(Page::Chat(Chat {
            server,
            thread,
            project,
        }));
        self.change();
    }

    // Alerts.

    /// Whether to ask the user if they want alerts. Work that goes on without
    /// them is when they can tell.
    pub fn offers_alerts(&self) -> bool {
        alerts::wishes().on.is_none()
    }

    pub fn want_alerts(&self, on: bool) {
        self.wish(Wishes {
            on: Some(on),
            ..alerts::wishes()
        });
        if on && !alerts::allowed().alerts {
            alerts::system::ask_to_alert();
        }
    }

    pub fn wish(&self, wishes: Wishes) {
        alerts::wish(wishes);
        self.change();
    }

    pub fn sheet(&self) -> Option<Sheet> {
        self.0.sheet.get()
    }

    pub fn open_sheet(&self, sheet: Sheet) {
        self.0.opened.set(Instant::now());
        self.0.sheet.update(|open| *open = Some(sheet));
    }

    pub fn close_sheet(&self) {
        self.0.sheet.update(|open| *open = None);
    }

    /// Closes what is on top: a sheet, or a page that is not the first.
    pub fn back(&self) {
        if self.0.sheet.get_untracked().is_some() {
            self.close_sheet();
        } else if self.0.pages.get_untracked().len() > 1 {
            self.0.pages.update(|pages| {
                pages.pop();
            });
            self.tidy();
            self.say_what_shows();
            self.ask_again();
        }
    }

    pub fn changed(&self) -> u64 {
        self.0.changed.get()
    }

    fn change(&self) {
        self.0.changed.update(|count| *count += 1);
    }

    pub fn say(&self, words: impl Into<String>) {
        self.0.messenger.clear_snack_bars();
        self.0.messenger.show_snack_bar(SnackBar::text(words));
        self.change();
    }

    pub fn messenger(&self) -> &ScaffoldMessengerController {
        &self.0.messenger
    }

    pub fn pairing(&self) -> bool {
        self.0.pairing.get()
    }

    pub fn problem(&self) -> Option<String> {
        self.0.problem.get()
    }

    pub fn address(&self) -> &TextEditingController {
        &self.0.address
    }

    pub fn code(&self) -> &TextEditingController {
        &self.0.code
    }

    /// Whether a part of a chat that starts folded was opened.
    pub fn is_unfolded(&self, part: &str) -> bool {
        self.0.unfolded.get().contains(part)
    }

    pub fn fold_or_unfold(&self, part: &str) {
        self.0.unfolded.update(|unfolded| {
            if !unfolded.remove(part) {
                unfolded.insert(part.to_owned());
            }
        });
    }

    // Projects.

    /// The answers that the page needs, which are asked for each time that it
    /// shows.
    fn ask_for(&self, page: &Page) {
        match page {
            Page::Project(desk) => match self.0.part.get_untracked() {
                Part::Files => self.fetch_folder(*desk, ""),
                Part::Changes => self.fetch_changes(*desk, self.0.scope.get_untracked()),
                Part::Terminals => {}
            },
            Page::Folder(desk, path) => self.fetch_folder(*desk, path),
            Page::File(desk, path, _) => self.fetch_file(*desk, path),
            Page::Change(desk, changed) => self.fetch_patch(*desk, changed.clone()),
            Page::Search(desk) => {
                let text = self.0.query.text.text().trim().to_owned();
                if !text.is_empty() {
                    self.search(*desk, self.0.hunt.get_untracked(), &text);
                }
            }
            _ => {}
        }
    }

    /// For the page on the screen, when what it shows may have changed.
    pub fn ask_again(&self) {
        if let Some(page) = self.0.pages.get_untracked().last() {
            self.ask_for(page);
        }
    }

    fn search_again(&self) {
        if let Some(Page::Search(_)) = self.0.pages.get_untracked().last() {
            self.ask_again();
        }
    }

    pub fn query(&self) -> &Typed {
        &self.0.query
    }

    pub fn hunt(&self) -> Hunt {
        self.0.hunt.get()
    }

    pub fn hunt_for(&self, hunt: Hunt) {
        self.0.hunt.set(hunt);
        self.search_again();
    }

    pub fn part(&self) -> Part {
        self.0.part.get()
    }

    pub fn show_part(&self, part: Part) {
        self.0.part.set(part);
        self.ask_again();
    }

    pub fn scope(&self) -> WorkingScope {
        self.0.scope.get()
    }

    pub fn show_scope(&self, scope: WorkingScope) {
        self.0.scope.set(scope);
        self.ask_again();
    }

    pub fn wraps(&self) -> bool {
        self.0.wraps.get()
    }

    pub fn wrap(&self, wraps: bool) {
        self.0.wraps.set(wraps);
        self.save();
    }

    pub fn terminal_font(&self) -> f32 {
        self.0.terminal_font.get()
    }

    pub fn set_terminal_font(&self, size: f32) {
        self.0.terminal_font.set(size.clamp(8.0, 22.0));
        self.save();
    }

    pub fn shelf(&self) -> &Shelf {
        &self.0.shelf
    }

    pub fn ui(&self) -> UiDispatcher {
        self.0.ui.clone()
    }

    pub fn tokio(&self) -> &TokioHandle {
        &self.0.tokio
    }

    pub fn later(&self, pause: Duration, act: impl FnOnce(&Phone) + Send + 'static) {
        let ui = self.ui();
        self.0.tokio.spawn(async move {
            tokio::time::sleep(pause).await;
            ui.dispatch(move |_| here(act));
        });
    }

    /// The way to a project, unless this phone lost its access.
    pub fn project(&self, desk: Desk) -> Option<RemoteProject> {
        self.with(desk.server, |known| {
            let connection = known.connection.as_ref()?;
            Some(connection.project(desk.project))
        })?
    }

    /// Where a page with code is scrolled to. A new one starts at `offset`.
    pub fn reading(&self, page: &Page, offset: f32) -> ScrollController {
        let mut reading = self.0.reading.borrow_mut();
        let start = || ScrollController::new().with_initial_scroll_offset(offset);
        reading.entry(page.clone()).or_insert_with(start).clone()
    }

    // Terminals. The rest is in `shell.rs`.

    /// Goes on until `stop_repeating`.
    pub fn repeat(&self, act: Rc<dyn Fn()>, pause: Duration) {
        *self.0.held_key.borrow_mut() = Some(act);
        self.0.held_times.update(|times| times + 1);
        self.repeat_held(self.0.held_times.get(), pause);
    }

    fn repeat_held(&self, time: u64, pause: Duration) {
        let act = self.0.held_key.borrow().clone();
        if let Some(act) = act.filter(|_| self.0.held_times.get() == time) {
            act();
            self.later(pause, move |phone| phone.repeat_held(time, pause));
        }
    }

    pub fn stop_repeating(&self) {
        self.0.held_key.borrow_mut().take();
    }

    pub fn new_terminal(&self, desk: Desk) {
        let id = TerminalId::new();
        self.0.new_terminals.borrow_mut().insert(id);
        self.show(Page::Terminal(desk, id));
    }

    pub fn take_new_terminal(&self, id: TerminalId) -> bool {
        self.0.new_terminals.borrow_mut().remove(&id)
    }

    pub fn shell_if_open(&self, id: TerminalId) -> Option<Rc<Shell>> {
        self.0.shells.borrow().get(&id).cloned()
    }

    pub fn keep_shell(&self, id: TerminalId, shell: Rc<Shell>) {
        self.0.shells.borrow_mut().insert(id, shell);
        self.change();
    }

    /// Whether one of the pages is about it.
    pub fn shows_terminal(&self, id: TerminalId) -> bool {
        self.0
            .pages
            .get_untracked()
            .iter()
            .any(|page| page.terminal() == Some(id))
    }

    pub fn note_keyboard(&self, shows: bool) {
        self.0.keyboard.set(shows);
    }

    /// Brings the keyboard for a terminal.
    pub fn type_into(&self, id: TerminalId) {
        let Some(shell) = self.shell_if_open(id) else {
            return;
        };
        if self.0.keyboard.get() || !shell.focus.has_focus() {
            shell.focus.request_focus();
            return;
        }
        // Android's Back put the keyboard away and left the focus, and asking
        // for a focus that is there already does nothing.
        shell.focus.unfocus();
        self.later(Duration::from_millis(30), move |phone| {
            if let Some(shell) = phone.shell_if_open(id) {
                shell.focus.request_focus();
            }
        });
    }

    pub fn leave_shell(&self, id: TerminalId) {
        let shell = self.0.shells.borrow_mut().remove(&id);
        if let Some(shell) = shell {
            shell.leave();
        }
    }

    /// Ends what runs in it, for everyone.
    pub fn close_terminal(&self, desk: Desk, id: TerminalId) {
        self.0.pages.update(|pages| {
            pages.retain(|page| page.terminal() != Some(id));
        });
        self.tidy();
        self.ask(desk.server, Request::CloseTerminal { terminal: id });
        // The server says so too, but perhaps only in a while.
        self.edit(desk.server, |known| {
            known.saved.overview.terminals.retain(|it| it.id != id);
        });
        self.change();
    }

    // Servers.

    pub fn servers(&self) -> Ref<'_, Vec<Known>> {
        self.0.servers.borrow()
    }

    pub fn with<T>(&self, server: ServerId, read: impl FnOnce(&Known) -> T) -> Option<T> {
        let servers = self.0.servers.borrow();
        servers.iter().find(|it| it.saved.id == server).map(read)
    }

    fn keep(&self, saved: SavedServer, token: String) {
        let connection = {
            let _inside = self.0.tokio.enter();
            Connection::keep(saved.address.clone(), token, saved.id, self.0.news.clone())
        };
        for message in self.0.outbox.borrow().iter() {
            if message.server == saved.id {
                connection.request(send(message));
            }
        }
        self.put(saved, Some(connection), Status::Connecting);
        let ui = self.0.ui.clone();
        self.0.tokio.spawn(async move {
            tokio::time::sleep(BLINK).await;
            ui.dispatch(|_| here(|phone| phone.change()));
        });
    }

    /// One that this phone lost its access to.
    fn keep_locked(&self, saved: SavedServer) {
        self.put(saved, None, Status::Refused(Refusal::Access));
    }

    fn put(&self, saved: SavedServer, connection: Option<Connection>, status: Status) {
        let mut servers = self.0.servers.borrow_mut();
        let at = servers.iter().position(|it| it.saved.id == saved.id);
        let mut known = Known {
            saved,
            connection,
            status,
            since: Instant::now(),
            changes: 0,
            devices: Vec::new(),
            chats: HashMap::new(),
        };
        match at {
            Some(at) => {
                // Paired again: go on where the chats were.
                known.chats = std::mem::take(&mut servers[at].chats);
                if let Some(connection) = &known.connection {
                    for (&thread, chat) in &known.chats {
                        let after = chat.last;
                        connection.request(Request::Follow { thread, after });
                    }
                }
                servers[at] = known;
            }
            None => servers.push(known),
        }
    }

    pub fn pair(&self) {
        if self.0.pairing.get_untracked() {
            return;
        }
        let address = match self.0.address.text().parse::<Address>() {
            Ok(address) => address,
            Err(problem) => {
                self.0.problem.set(Some(problem.to_string()));
                return;
            }
        };
        let code = self.0.code.text();
        if code.trim().is_empty() {
            let problem = "Type the code that the server made for this phone.";
            self.0.problem.set(Some(problem.into()));
            return;
        }
        self.0.problem.set(None);
        self.0.pairing.set(true);
        let ui = self.0.ui.clone();
        self.0.tokio.spawn(async move {
            let paired = client::pair(&address, &code, &device_name())
                .await
                .map_err(|problem| problem.to_string());
            ui.dispatch(move |_| here(|phone| phone.finish_pairing(address, paired)));
        });
    }

    fn finish_pairing(&self, address: Address, paired: Result<Welcome, String>) {
        self.0.pairing.set(false);
        let welcome = match paired {
            Ok(welcome) => welcome,
            Err(problem) => {
                self.0.problem.set(Some(problem));
                return;
            }
        };
        let Some(token) = welcome.token else { return };
        if let Err(problem) = vault::keep(welcome.server, &token) {
            self.0.problem.set(Some(problem.to_string()));
        }
        self.keep(
            SavedServer {
                id: welcome.server,
                name: welcome.name,
                address,
                device: welcome.device,
                overview: Overview::default(),
            },
            token,
        );
        self.0.address.clear();
        self.0.code.clear();
        self.put_pages(vec![Page::Chats]);
        self.save();
        alerts::servers_changed();
        self.change();
    }

    /// Start pairing, or pair again with a server that this phone knows.
    pub fn ask_to_pair(&self, server: Option<ServerId>) {
        if let Some(address) =
            server.and_then(|it| self.with(it, |known| known.saved.address.to_string()))
        {
            self.0.address.set_text(address);
        }
        self.0.problem.set(None);
        self.show(Page::Pair);
    }

    /// The phone forgets the server, and asks it to do the same.
    pub fn forget(&self, server: ServerId) {
        let device = self.with(server, |known| known.saved.device);
        if let Some(device) = device {
            self.ask(server, Request::Revoke { device });
        }
        if let Err(problem) = vault::forget(server) {
            self.say(problem.to_string());
        }
        // Dropped after the request above, which still goes out.
        self.0
            .servers
            .borrow_mut()
            .retain(|known| known.saved.id != server);
        self.0
            .outbox
            .borrow_mut()
            .retain(|message| message.server != server);
        self.put_pages(vec![Page::Chats]);
        self.save();
        alerts::servers_changed();
        self.change();
    }

    pub fn revoke(&self, server: ServerId, device: DeviceId) {
        self.ask(server, Request::Revoke { device });
        self.ask(server, Request::Devices);
    }

    pub fn ask_for_devices(&self, server: ServerId) {
        self.ask(server, Request::Devices);
    }

    fn ask(&self, server: ServerId, request: Request) {
        self.with(server, |known| {
            if let Some(connection) = &known.connection {
                connection.request(request);
            }
        });
    }

    /// The app is no longer on the screen.
    pub fn rest(&self) {
        self.0.visible.set(false);
        self.say_what_shows();
        self.save();
        // Or the keyboard would be up again on the way back.
        for composer in self.0.composers.borrow().values() {
            composer.typed.focus.unfocus();
        }
        for shell in self.0.shells.borrow().values() {
            shell.focus.unfocus();
        }
        for known in self.0.servers.borrow().iter() {
            if let Some(connection) = &known.connection {
                connection.rest();
            }
        }
    }

    pub fn wake(&self) {
        if self.0.visible.replace(true) {
            return;
        }
        self.say_what_shows();
        for known in self.0.servers.borrow().iter() {
            if let Some(connection) = &known.connection {
                connection.wake();
            }
        }
    }

    fn save(&self) {
        let composers = self.0.composers.borrow();
        let saved = Saved {
            servers: self
                .0
                .servers
                .borrow()
                .iter()
                .map(|known| known.saved.clone())
                .collect(),
            outbox: self.0.outbox.borrow().clone(),
            drafts: composers
                .iter()
                .map(|(thread, composer)| (*thread, composer.typed.text.text()))
                .filter(|(_, text)| !text.trim().is_empty())
                .collect(),
            options: self.0.options.borrow().clone(),
            project: self.0.project.get(),
            wraps: self.0.wraps.get_untracked(),
            terminal_font: self.0.terminal_font.get_untracked(),
        };
        if let Err(problem) = saved.write() {
            self.0.problem.set(Some(problem.to_string()));
        }
    }

    // News.

    fn hear(&self, batch: Vec<Heard>) {
        for (server, news) in batch {
            self.note(server, news);
        }
        self.change();
    }

    fn note(&self, server: ServerId, news: News) {
        match news {
            News::Status(status) => self.note_status(server, status),
            News::Overview(overview) => {
                let mut done = false;
                self.edit(server, |known| {
                    // An agent that stopped may have changed files.
                    done = overview.threads.iter().any(|now| {
                        let before = known.thread(now.id);
                        before.is_some_and(|it| {
                            (it.running && !now.running) || (!it.asking && now.asking)
                        })
                    });
                    known.saved.overview = overview;
                });
                if done {
                    self.ask_again_about(server);
                }
            }
            News::Step(thread, step) => {
                self.edit(server, |known| {
                    known.chats.entry(thread).or_default().apply(&step);
                });
                self.confirm_sent(server, thread);
            }
            News::Answered(Request::StartTurn { thread, new, .. }, _) => {
                self.drop_outgoing(new.turn);
                // The server did not know a new thread before this.
                let after = self.with(server, |known| {
                    (!known.chats.contains_key(&thread)).then_some(Sequence::default())
                });
                if let Some(Some(after)) = after {
                    self.edit(server, |known| {
                        known.chats.insert(thread, Conversation::default());
                    });
                    self.ask(server, Request::Follow { thread, after });
                }
            }
            News::Answered(Request::Steer { new, .. }, _) => self.drop_outgoing(new.turn),
            News::Answered(Request::Devices, Answered::Devices { devices }) => {
                self.edit(server, |known| known.devices = devices);
            }
            News::Answered(..) => {}
            News::Failed(
                Request::StartTurn { thread, new, .. } | Request::Steer { thread, new },
                problem,
            ) => {
                self.drop_outgoing(new.turn);
                // Give the words back, unless others were typed meanwhile.
                let text = self.composer(thread).typed.text;
                if text.text().trim().is_empty() {
                    text.set_text(new.text);
                }
                self.say(problem);
            }
            News::Failed(_, problem) => self.say(problem),
        }
    }

    /// Coming back to the app connects again, mostly within a blink. That is
    /// not worth a word, and neither is every new try at a lost server.
    fn note_status(&self, server: ServerId, status: Status) {
        if status == Status::Connected {
            self.ask_again_about(server);
        }
        let mut waits = None;
        self.edit(server, |known| {
            known.changes += 1;
            match (&known.status, status) {
                (Status::Connected, Status::Connecting) => waits = Some(known.changes),
                (Status::Lost { .. }, Status::Connecting) => {}
                (_, status) => known.status = status,
            }
        });
        let Some(change) = waits else { return };
        let ui = self.0.ui.clone();
        self.0.tokio.spawn(async move {
            tokio::time::sleep(BLINK).await;
            ui.dispatch(move |_| {
                here(|phone| {
                    phone.edit(server, |known| {
                        if known.changes == change {
                            known.status = Status::Connecting;
                        }
                    });
                    phone.change();
                });
            });
        });
    }

    fn ask_again_about(&self, server: ServerId) {
        let pages = self.0.pages.get_untracked();
        let desk = pages.last().and_then(Page::desk);
        if desk.is_some_and(|desk| desk.server == server) {
            self.ask_again();
        }
    }

    fn edit(&self, server: ServerId, edit: impl FnOnce(&mut Known)) {
        let mut servers = self.0.servers.borrow_mut();
        if let Some(known) = servers.iter_mut().find(|it| it.saved.id == server) {
            edit(known);
        }
    }

    fn drop_outgoing(&self, turn: TurnId) {
        let before = self.0.outbox.borrow().len();
        self.0
            .outbox
            .borrow_mut()
            .retain(|message| message.new.turn != turn);
        if self.0.outbox.borrow().len() != before {
            self.save();
        }
    }

    /// A step can show a message before its own answer comes.
    fn confirm_sent(&self, server: ServerId, thread: ThreadId) {
        let sent: Vec<_> = self
            .outgoing(thread)
            .into_iter()
            .map(|message| message.new.turn)
            .collect();
        for turn in sent {
            let there = self.with(server, |known| {
                let chat = known.chats.get(&thread);
                chat.is_some_and(|chat| chat.has(turn))
            });
            if there == Some(true) {
                self.drop_outgoing(turn);
            }
        }
    }

    // Chats.

    fn follow(&self, chat: Chat) {
        let Chat { server, thread, .. } = chat;
        let wanted = self.with(server, |known| {
            known.thread(thread).is_some() && !known.chats.contains_key(&thread)
        });
        if wanted == Some(true) {
            self.edit(server, |known| {
                known.chats.insert(thread, Conversation::default());
            });
            let after = Sequence::default();
            self.ask(server, Request::Follow { thread, after });
        }
    }

    pub fn conversation(&self, chat: Chat) -> Option<Conversation> {
        self.with(chat.server, |known| known.chats.get(&chat.thread).cloned())?
    }

    pub fn outgoing(&self, thread: ThreadId) -> Vec<Outgoing> {
        let outbox = self.0.outbox.borrow();
        outbox
            .iter()
            .filter(|message| message.thread == thread)
            .cloned()
            .collect()
    }

    /// Where a new chat most likely goes: where the last one did.
    pub fn usual_place(&self) -> Option<(ServerId, ProjectId)> {
        let servers = self.0.servers.borrow();
        let there = |(server, project): &(ServerId, ProjectId)| {
            servers
                .iter()
                .any(|known| known.saved.id == *server && known.project(*project).is_some())
        };
        self.0.project.get().filter(there).or_else(|| {
            servers.iter().find_map(|known| {
                let project = known.overview().projects.first()?;
                Some((known.saved.id, project.id))
            })
        })
    }

    pub fn new_chat(&self, server: ServerId, project: ProjectId) {
        self.0.project.set(Some((server, project)));
        self.show(Page::Chat(Chat {
            server,
            thread: ThreadId::new(),
            project,
        }));
    }

    /// Another project for a chat that has not started.
    pub fn move_chat(&self, chat: Chat, server: ServerId, project: ProjectId) {
        self.0.project.set(Some((server, project)));
        self.0.pages.update(|pages| {
            for page in pages {
                if *page == Page::Chat(chat) {
                    *page = Page::Chat(Chat {
                        server,
                        project,
                        ..chat
                    });
                }
            }
        });
    }

    pub fn composer(&self, thread: ThreadId) -> Composer {
        let mut composers = self.0.composers.borrow_mut();
        composers
            .entry(thread)
            .or_insert_with(|| Composer {
                typed: Typed::new(),
                picked: Signal::new(None),
            })
            .clone()
    }

    /// What the next message is sent with: what was picked, or what the chat
    /// or the last new chat used, if the server has that agent.
    pub fn options(&self, chat: Chat) -> Option<TurnOptions> {
        let providers = self.with(chat.server, |known| known.overview().providers.clone())?;
        let offered = |options: &TurnOptions| providers.contains(&options.model.provider);
        let of_chat = || {
            let chat = self.conversation(chat)?;
            Some(chat.exchanges.last()?.options.clone())
        };
        self.composer(chat.thread)
            .picked
            .get()
            .or_else(of_chat)
            .or_else(|| self.0.options.borrow().clone())
            .filter(offered)
            .or_else(|| Some(first_options(*providers.first()?)))
    }

    /// Not for the second half of a double tap, which meets the sheet on its
    /// way up and could give the agent more than the user meant to.
    pub fn pick(&self, chat: Chat, options: TurnOptions) {
        if self.0.opened.get().elapsed() < SETTLED {
            return;
        }
        self.composer(chat.thread).picked.set(Some(options));
    }

    /// Whether the agent would take a message now. Only Codex takes one while
    /// it works.
    pub fn takes_message(&self, chat: Chat) -> bool {
        let waits = !self.outgoing(chat.thread).is_empty();
        let conversation = self.conversation(chat);
        let running = conversation.as_ref().and_then(Conversation::running);
        !waits && running.is_none_or(|it| it.options.model.provider == Provider::Codex)
    }

    /// False if there is nothing to send, or nowhere to send it.
    pub fn send(&self, chat: Chat) -> bool {
        let composer = self.composer(chat.thread);
        let text = composer.typed.text.text().trim().to_owned();
        let Some(options) = self
            .options(chat)
            .filter(|_| !text.is_empty() && self.takes_message(chat))
        else {
            return false;
        };
        let conversation = self.conversation(chat);
        let steer = conversation
            .as_ref()
            .is_some_and(|it| it.running().is_some());
        let known = self.with(chat.server, |known| known.thread(chat.thread).is_some());
        let message = Outgoing {
            server: chat.server,
            thread: chat.thread,
            project: (known != Some(true)).then_some(chat.project),
            steer,
            new: NewTurn {
                turn: TurnId::new(),
                text,
                pictures: Vec::new(),
                options: options.clone(),
                context: None,
                fresh: false,
            },
        };
        composer.typed.text.clear();
        *self.0.options.borrow_mut() = Some(options);
        let request = send(&message);
        self.0.outbox.borrow_mut().push(message);
        // Kept before it is sent, so it is not lost if Android ends the app.
        self.save();
        self.ask(chat.server, request);
        self.change();
        true
    }

    pub fn stop(&self, chat: Chat) {
        let running = self
            .conversation(chat)
            .and_then(|it| it.running().map(|exchange| exchange.id));
        if let Some(turn) = running {
            let thread = chat.thread;
            self.ask(chat.server, Request::Interrupt { thread, turn });
        }
    }

    pub fn decide(&self, chat: Chat, request: RequestId, decision: Decision) {
        self.settle(chat, &request);
        let thread = chat.thread;
        self.ask(
            chat.server,
            Request::Decide {
                thread,
                request,
                decision,
            },
        );
    }

    pub fn answer(&self, chat: Chat, request: RequestId, answers: Answers) {
        self.settle(chat, &request);
        self.0.picks.borrow_mut().remove(&request);
        let thread = chat.thread;
        self.ask(
            chat.server,
            Request::Answer {
                thread,
                request,
                answers,
            },
        );
    }

    fn settle(&self, chat: Chat, request: &RequestId) {
        self.edit(chat.server, |known| {
            if let Some(chat) = known.chats.get_mut(&chat.thread) {
                chat.settle(request);
            }
        });
        self.change();
    }

    /// What was picked so far, and what was typed instead.
    pub fn picks(&self, request: &RequestId) -> (Signal<Picks>, Typed) {
        let mut picks = self.0.picks.borrow_mut();
        picks
            .entry(request.clone())
            .or_insert_with(|| (Signal::new(Picks::default()), Typed::new()))
            .clone()
    }

    pub fn saw(&self, request: &RequestId) {
        let mut seen = self.0.seen.borrow_mut();
        seen.entry(request.clone()).or_insert_with(Instant::now);
    }

    pub fn has_settled(&self, request: &RequestId) -> bool {
        let seen = self.0.seen.borrow();
        seen.get(request).is_some_and(|at| at.elapsed() >= SETTLED)
    }

    pub fn copy(&self, text: String) {
        self.0
            .ui
            .dispatch(move |runtime| runtime.set_clipboard_text(text));
        self.say("Copied");
    }
}

fn send(message: &Outgoing) -> Request {
    let (thread, new) = (message.thread, message.new.clone());
    if message.steer {
        Request::Steer { thread, new }
    } else {
        Request::StartTurn {
            thread,
            project: message.project,
            new,
        }
    }
}

/// On a phone nobody watches every step, so a first chat asks before it acts.
pub fn first_options(provider: Provider) -> TurnOptions {
    TurnOptions {
        model: catalog::default_choice(provider),
        runtime: RuntimeMode::ApprovalRequired,
        interaction: Default::default(),
    }
}

/// How the server lists this phone.
pub fn device_name() -> String {
    #[cfg(target_os = "android")]
    let model = android_system_properties::AndroidSystemProperties::new().get("ro.product.model");
    #[cfg(not(target_os = "android"))]
    let model: Option<String> = None;
    model
        .filter(|model| !model.trim().is_empty())
        .unwrap_or_else(|| "Phone".into())
}

/// For example `5 min ago`.
pub fn ago(at_millis: u64) -> Option<String> {
    if at_millis == 0 {
        return None;
    }
    let minutes = now_millis().saturating_sub(at_millis) / 60_000;
    Some(match minutes {
        0 => "now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "yesterday".into(),
        _ => format!("{} days ago", minutes / 1440),
    })
}
