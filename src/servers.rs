//! Servers that run agents for this app: the saved ones, their connections,
//! where a new thread should run, and Settings > Environments.
//!
//! Each project of a server also has an empty folder here, which stands for
//! it: the panels treat that like any other project's folder, and
//! `butler::remote` asks the server.

use crate::{
    agent_chat::Chat,
    empty_workspace::{ink_color, muted_color, rule_color},
    popover,
    pull_requests_page::{field, plain, problem_line, prose, row_of, say, small},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    RealPath,
    agent::session,
    profile::Provider,
    remote::{self, Fault, Host, TerminalPlace},
    terminal_worker::{PtySize, TerminalWorker},
};
use butler_protocol::{
    Address, Answered, Call, Device, DeviceId, Overview, Project, ProjectId, Request, Sequence,
    ServerId, TerminalId, ThreadId, ThreadSummary, Welcome,
    client::{self, Connection, News, RemoteProject, Status},
};
use incular::{prelude::*, runtime::BuildContext, widgets::MenuController};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};
use uuid::Uuid;

const FILE: &str = "servers.json";
/// Holds the folders that stand for the servers' projects.
const FOLDERS: &str = "servers";
/// Steps arrive far faster than frames; one repaint covers a batch.
const BATCH: Duration = Duration::from_millis(40);

/// A folder on a server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    pub server: ServerId,
    pub project: ProjectId,
}

/// The terminals that this app shows already.
type ShownTerminals = Arc<Mutex<HashSet<TerminalId>>>;

/// A server's project, behind its folder here.
#[derive(Debug)]
struct Mounted {
    remote: RemoteProject,
    /// None until the server has said so.
    about: Option<Project>,
    terminals: ShownTerminals,
    window: thread::ThreadId,
}

impl Host for Mounted {
    fn ask(&self, call: Call, progress: &dyn Fn(&str)) -> Result<serde_json::Value, Fault> {
        if thread::current().id() == self.window {
            debug_assert!(false, "the window would wait for {}", call.name());
            return Err(Fault::other("The window cannot wait for a server."));
        }
        self.remote.ask(call, progress)
    }

    fn folder(&self) -> Option<PathBuf> {
        Some(PathBuf::from(&self.about.as_ref()?.folder))
    }

    fn repository(&self) -> bool {
        self.about.as_ref().is_some_and(|about| about.repository)
    }

    fn open_terminal(
        &self,
        thread: Uuid,
        place: TerminalPlace,
        size: PtySize,
    ) -> io::Result<TerminalWorker> {
        let id = TerminalId::new();
        let worker = self
            .remote
            .open_terminal(id, ThreadId(thread), place, size.into())?;
        let mut shown = self
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        shown.insert(id);
        Ok(worker)
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Saved {
    id: ServerId,
    name: String,
    address: Address,
    /// This computer, as the server knows it.
    device: DeviceId,
    token: String,
}

#[derive(Debug, thiserror::Error)]
enum SaveError {
    #[error("Could not save the server: {0}")]
    Io(#[from] io::Error),
    #[error("Could not read the saved servers: {0}")]
    Unreadable(#[from] serde_json::Error),
    #[error("No local profile.")]
    NoProfile,
}

struct Known {
    saved: Saved,
    connection: Option<Connection>,
    status: Status,
    overview: Overview,
    /// Asked for again after pairing anew.
    followed: HashMap<ThreadId, Sequence>,
    devices: Vec<Device>,
    problem: Option<String>,
    /// Goes up when its projects may have changed without this app.
    epoch: u64,
}

type Paired = (Address, Result<Welcome, String>);
type Heard = (ServerId, News);
type Picked = Rc<dyn Fn(Place)>;

struct Inner {
    folder: Option<PathBuf>,
    terminals: ShownTerminals,
    all: RefCell<Vec<Known>>,
    changed: Signal<u64>,
    place: Signal<Option<Place>>,
    /// Threads of the servers that this app has too.
    here: RefCell<HashSet<ThreadId>>,
    news: (async_channel::Sender<Heard>, async_channel::Receiver<Heard>),
    listening: Cell<bool>,
    paired: (
        async_channel::Sender<Paired>,
        async_channel::Receiver<Paired>,
    ),
    awaiting: Cell<bool>,
    pairing: Signal<bool>,
    problem: Signal<Option<String>>,
    address: TextEditingController,
    code: TextEditingController,
    menu: MenuController,
    picked: RefCell<Option<Picked>>,
}

#[derive(Clone)]
pub struct Servers(Rc<Inner>);

impl Servers {
    pub fn new(folder: Option<PathBuf>) -> Self {
        let (saved, problem) = match folder
            .as_ref()
            .map_or(Ok(Vec::new()), |folder| read(folder))
        {
            Ok(saved) => (saved, None),
            Err(problem) => (Vec::new(), Some(problem.to_string())),
        };
        let servers = Self(Rc::new(Inner {
            folder: folder.map(|folder| folder.real_path().unwrap_or(folder)),
            terminals: Arc::default(),
            all: RefCell::default(),
            changed: Signal::new(0),
            place: Signal::new(None),
            here: RefCell::default(),
            news: async_channel::unbounded(),
            listening: Cell::new(false),
            paired: async_channel::unbounded(),
            awaiting: Cell::new(false),
            pairing: Signal::new(false),
            problem: Signal::new(problem),
            address: TextEditingController::new(),
            code: TextEditingController::new(),
            menu: MenuController::new(),
            picked: RefCell::default(),
        }));
        if let Some(home) = servers.home() {
            remote::declare(&home);
        }
        for saved in saved {
            servers.keep(saved);
        }
        servers
    }

    fn home(&self) -> Option<PathBuf> {
        Some(self.0.folder.as_ref()?.join(FOLDERS))
    }

    /// The folder that stands for a server's project, made when it is first
    /// needed. It keeps its name when the project gets another.
    fn folder(&self, place: Place, name: &str) -> io::Result<PathBuf> {
        let home = self.home().ok_or(io::ErrorKind::NotFound)?;
        let outer = home
            .join(place.server.to_string())
            .join(place.project.to_string());
        if let Ok(entries) = fs::read_dir(&outer) {
            for entry in entries {
                let path = entry?.path();
                if path.is_dir() {
                    return Ok(path);
                }
            }
        }
        let plain: String = name
            .chars()
            .map(|letter| match letter {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
                letter if letter.is_control() => '-',
                letter => letter,
            })
            .take(80)
            .collect();
        let plain = plain.trim_matches(['.', ' ']);
        let folder = outer.join(if plain.is_empty() { "project" } else { plain });
        fs::create_dir_all(&folder)?;
        Ok(folder)
    }

    /// Lets the panels ask the server about its projects.
    fn mount(&self, known: &Known) {
        let (Some(connection), Some(home)) = (&known.connection, self.home()) else {
            return;
        };
        let server = known.saved.id;
        let mounted = |project: ProjectId, about: Option<Project>| {
            Arc::new(Mounted {
                remote: connection.project(project),
                about,
                terminals: self.0.terminals.clone(),
                window: thread::current().id(),
            })
        };
        // Those that were there when this app was last open.
        let earlier = fs::read_dir(home.join(server.to_string()));
        for entry in earlier.into_iter().flatten().flatten() {
            let id = entry.file_name().to_str().and_then(|id| id.parse().ok());
            let Some(project) = id.map(ProjectId) else {
                continue;
            };
            let about = known.overview.projects.iter().find(|it| it.id == project);
            if about.is_none()
                && let Ok(folder) = self.folder(Place { server, project }, "")
            {
                remote::mount(&folder, mounted(project, None));
            }
        }
        for about in &known.overview.projects {
            let place = Place {
                server,
                project: about.id,
            };
            match self.folder(place, &about.name) {
                Ok(folder) => remote::mount(&folder, mounted(about.id, Some(about.clone()))),
                Err(problem) => {
                    self.0.problem.set(Some(format!(
                        "Could not make a folder for {}: {problem}",
                        about.name
                    )));
                }
            }
        }
    }

    /// The folder here that stands for this project.
    pub fn root(&self, place: Place) -> Option<PathBuf> {
        self.0.changed.get();
        let name = self.with(place.server, |known| {
            let mut projects = known.overview.projects.iter();
            projects
                .find(|project| project.id == place.project)
                .map_or(String::new(), |project| project.name.clone())
        });
        self.folder(place, &name.unwrap_or_default()).ok()
    }

    /// The server that a folder stands for a project of.
    pub fn name_of(&self, root: &Path) -> Option<String> {
        let place = self.place_of(root)?;
        self.with(place.server, |known| known.saved.name.clone())
    }

    /// What a server's project is called in the sidebar.
    pub fn title(&self, place: Place) -> String {
        self.with(place.server, |known| {
            let mut projects = known.overview.projects.iter();
            let project = projects.find(|project| project.id == place.project);
            let name = project.map_or("Project", |project| &project.name);
            format!("{name} · {}", known.saved.name)
        })
        .unwrap_or_else(|| "Project on a server".into())
    }

    /// The server's project that a folder stands for.
    pub fn place_of(&self, root: &Path) -> Option<Place> {
        let inside = root.strip_prefix(self.home()?).ok()?;
        let mut parts = inside.iter().map(|part| part.to_str()?.parse().ok());
        Some(Place {
            server: ServerId(parts.next()??),
            project: ProjectId(parts.next()??),
        })
    }

    /// Changes when the panels should read a server's project again: after
    /// its connection came back, and when an agent there has finished.
    pub fn epoch(&self, root: &Path) -> u64 {
        self.0.changed.get();
        self.place_of(root)
            .and_then(|place| self.with(place.server, |known| known.epoch))
            .unwrap_or_default()
    }

    /// The thread's terminals on the server that this app does not show yet:
    /// opened before it was closed, or by another device.
    pub fn more_terminals(
        &self,
        root: &Path,
        thread: Uuid,
        size: PtySize,
    ) -> Vec<(TerminalPlace, TerminalWorker)> {
        self.0.changed.get();
        let Some(place) = self.place_of(root) else {
            return Vec::new();
        };
        let mut shown = self
            .0
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.with(place.server, |known| {
            let (Some(connection), Status::Connected) = (&known.connection, &known.status) else {
                return Vec::new();
            };
            let remote = connection.project(place.project);
            known
                .overview
                .terminals
                .iter()
                .filter(|it| it.thread.0 == thread && it.project == place.project)
                .filter_map(|it| {
                    if !shown.insert(it.id) {
                        return None;
                    }
                    Some((it.place, remote.show_terminal(it.id, size.into()).ok()?))
                })
                .collect()
        })
        .unwrap_or_default()
    }

    fn keep(&self, saved: Saved) {
        let connection = match session::runtime() {
            Ok(runtime) => {
                let _inside = runtime.enter();
                Some(Connection::keep(
                    saved.address.clone(),
                    saved.token.clone(),
                    saved.id,
                    self.0.news.0.clone(),
                ))
            }
            Err(problem) => {
                self.0.problem.set(Some(problem.to_string()));
                None
            }
        };
        let mut known = Known {
            saved,
            connection,
            status: Status::Connecting,
            overview: Overview::default(),
            followed: HashMap::new(),
            devices: Vec::new(),
            problem: None,
            epoch: 0,
        };
        let mut all = self.0.all.borrow_mut();
        if let Some(at) = all
            .iter()
            .position(|other| other.saved.id == known.saved.id)
        {
            let old = all.remove(at);
            known.epoch = old.epoch + 1;
            known.overview = old.overview;
            known.followed = old.followed;
            if let Some(connection) = &known.connection {
                for (&thread, &after) in &known.followed {
                    connection.request(Request::Follow { thread, after });
                }
            }
        }
        self.mount(&known);
        all.push(known);
    }

    fn save(&self) -> Result<(), SaveError> {
        let folder = self.0.folder.as_ref().ok_or(SaveError::NoProfile)?;
        let all = self.0.all.borrow();
        let saved: Vec<_> = all.iter().map(|known| &known.saved).collect();
        fs::create_dir_all(folder)?;
        // A named temporary file is private from the start. It holds what
        // lets this computer in.
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(&serde_json::to_vec_pretty(&saved)?)?;
        file.as_file().sync_all()?;
        file.persist(folder.join(FILE))
            .map_err(|error| error.error)?;
        Ok(())
    }

    fn change(&self) {
        self.0
            .changed
            .update(|count| *count = count.wrapping_add(1));
    }

    /// Runs on every build of the window.
    pub fn poll(&self, cx: &BuildContext, heard: impl Fn(Vec<Heard>) + 'static) {
        self.0.changed.get();
        if !self.0.listening.replace(true) {
            let receive = self.0.news.1.clone();
            let servers = self.clone();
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
                    servers.0.listening.set(false);
                    if let Ok(Some(batch)) = batch {
                        for (server, news) in &batch {
                            servers.note(*server, news);
                        }
                        heard(batch);
                    }
                    servers.change();
                },
            );
        }
        if !self.0.awaiting.replace(true) {
            let (receive, servers) = (self.0.paired.1.clone(), self.clone());
            cx.spawn_into(
                async move { receive.recv().await.ok() },
                move |paired, _| {
                    servers.0.awaiting.set(false);
                    if let Ok(Some((address, result))) = paired {
                        servers.finish_pairing(address, result);
                    }
                    servers.change();
                },
            );
        }
    }

    fn note(&self, server: ServerId, news: &News) {
        let mut all = self.0.all.borrow_mut();
        let Some(known) = all.iter_mut().find(|known| known.saved.id == server) else {
            return;
        };
        match news {
            News::Status(status) => {
                known.status = status.clone();
                known.epoch += u64::from(*status == Status::Connected);
                if *status == Status::Connected
                    && let Some(connection) = &known.connection
                {
                    connection.request(Request::Devices);
                }
            }
            News::Overview(overview) => {
                let working =
                    |overview: &Overview| overview.threads.iter().filter(|it| it.running).count();
                known.epoch += u64::from(working(overview) < working(&known.overview));
                let about_projects = known.overview.projects != overview.projects;
                known.overview = overview.clone();
                if about_projects {
                    known.epoch += 1;
                    self.mount(known);
                }
                let picked = self.0.place.get();
                if picked.is_some_and(|place| {
                    place.server == server
                        && !overview
                            .projects
                            .iter()
                            .any(|project| project.id == place.project)
                }) {
                    self.0.place.set(None);
                }
            }
            News::Answered(_, Answered::Devices { devices }) => {
                known.devices.clone_from(devices);
                known.problem = None;
            }
            News::Answered(Request::Revoke { .. }, Answered::Done) => {
                if let Some(connection) = &known.connection {
                    connection.request(Request::Devices);
                }
            }
            News::Failed(Request::Devices | Request::Revoke { .. }, problem) => {
                known.problem = Some(problem.clone());
            }
            News::Step(..) | News::Answered(..) | News::Failed(..) => {}
        }
    }

    fn with<T>(&self, server: ServerId, look: impl FnOnce(&Known) -> T) -> Option<T> {
        let all = self.0.all.borrow();
        all.iter().find(|known| known.saved.id == server).map(look)
    }

    /// Kept until the server can be reached.
    pub fn request(&self, server: ServerId, request: Request) {
        self.with(server, |known| {
            if let Some(connection) = &known.connection {
                connection.request(request);
            }
        });
    }

    pub fn follow(&self, server: ServerId, thread: ThreadId, after: Sequence) {
        let mut all = self.0.all.borrow_mut();
        if let Some(known) = all.iter_mut().find(|known| known.saved.id == server) {
            known.followed.insert(thread, after);
            if let Some(connection) = &known.connection {
                connection.request(Request::Follow { thread, after });
            }
        }
    }

    /// Whether nothing more will come from this server.
    pub fn gone(&self, server: ServerId) -> bool {
        self.with(server, |known| matches!(known.status, Status::Refused(_)))
            .unwrap_or(true)
    }

    pub fn providers(&self, server: ServerId) -> Vec<Provider> {
        self.with(server, |known| known.overview.providers.clone())
            .unwrap_or_default()
    }

    /// Where the next thread runs; none is this computer.
    pub fn place(&self) -> Option<Place> {
        self.0.place.get()
    }

    pub fn on_picked(&self, picked: impl Fn(Place) + 'static) {
        *self.0.picked.borrow_mut() = Some(Rc::new(picked));
    }

    pub fn set_known(&self, thread: ThreadId, here: bool) {
        let mut all = self.0.here.borrow_mut();
        if here {
            all.insert(thread);
        } else {
            all.remove(&thread);
        }
    }

    fn pair(&self, device: &str) {
        let address = match self.0.address.text().parse::<Address>() {
            Ok(address) => address,
            Err(problem) => {
                self.0.problem.set(Some(problem.to_string()));
                return;
            }
        };
        let runtime = match session::runtime() {
            Ok(runtime) => runtime,
            Err(problem) => {
                self.0.problem.set(Some(problem.to_string()));
                return;
            }
        };
        self.0.problem.set(None);
        self.0.pairing.set(true);
        let (code, device) = (self.0.code.text(), device.to_owned());
        let send = self.0.paired.0.clone();
        runtime.spawn(async move {
            let paired = client::pair(&address, &code, &device)
                .await
                .map_err(|problem| problem.to_string());
            let _ = send.send((address, paired)).await;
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
        self.keep(Saved {
            id: welcome.server,
            name: welcome.name,
            address,
            device: welcome.device,
            token,
        });
        self.0.code.clear();
        self.0.address.clear();
        if let Err(problem) = self.save() {
            self.0.problem.set(Some(problem.to_string()));
        }
    }

    /// This computer forgets the server, and asks it to do the same.
    fn remove(&self, server: ServerId) {
        self.with(server, |known| {
            if let Some(connection) = &known.connection {
                let device = known.saved.device;
                connection.request(Request::Revoke { device });
            }
        });
        if let Some(home) = self.home() {
            remote::unmount_below(&home.join(server.to_string()));
        }
        // Dropped last, so the request above still goes out.
        self.0
            .all
            .borrow_mut()
            .retain(|known| known.saved.id != server);
        if self.place().is_some_and(|place| place.server == server) {
            self.0.place.set(None);
        }
        if let Err(problem) = self.save() {
            self.0.problem.set(Some(problem.to_string()));
        }
        self.change();
    }

    /// Under the message box: where a new thread will run, or where this one
    /// does. Nothing without a server.
    pub fn line(&self, place: Option<Place>, choosing: bool) -> Option<Widget> {
        self.0.changed.get();
        if choosing {
            if self.0.all.borrow().is_empty() {
                return None;
            }
            return Some(self.picker(place));
        }
        let place = place?;
        let (name, status) = self
            .with(place.server, |known| {
                (label(known, place.project), state(&known.status))
            })
            .unwrap_or_else(|| ("A server that was removed".into(), "Not connected".into()));
        Some(
            Container::new()
                .padding(EdgeInsets::symmetric(7.0, 4.0))
                .child(
                    Row::new([
                        icon("server", 12.0, muted_color()),
                        Flexible::new(say(&name, 12.0, FontWeight::W500, muted_color())).into(),
                        say(&status, 12.0, FontWeight::W400, muted_color()),
                    ])
                    .spacing(6.0)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into(),
        )
    }

    fn picker(&self, place: Option<Place>) -> Widget {
        let mut choices = vec![(None, "This computer".to_owned())];
        for known in self.0.all.borrow().iter() {
            for project in &known.overview.projects {
                let place = Place {
                    server: known.saved.id,
                    project: project.id,
                };
                choices.push((Some(place), label(known, project.id)));
            }
        }
        let current = choices
            .iter()
            .find(|(choice, _)| *choice == place)
            .map_or("This computer", |(_, name)| name)
            .to_owned();
        let glyph = |place: Option<Place>| {
            if place.is_some() { "server" } else { "monitor" }
        };
        let menu = self.0.menu.clone();
        let trigger = Button::with_child(
            format!("Runs on: {current}"),
            Row::new([
                icon(glyph(place), 12.0, muted_color()),
                say(&current, 12.0, FontWeight::W400, muted_color()),
                icon("chevron-down", 12.0, muted_color()),
            ])
            .spacing(5.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(24.0)
                .padding(EdgeInsets::symmetric(7.0, 0.0)),
        )
        .on_click(popover::toggle(&menu));
        let size = Size::new(280.0, 8.0 + 28.0 * choices.len().min(10) as f32);
        let servers = self.clone();
        popover::panel(&menu, size, trigger.into(), move || {
            let rows = choices.iter().map(|(choice, name)| {
                let mut line = vec![
                    icon(glyph(*choice), 14.0, muted_color()),
                    Expanded::new(say(name, 13.0, FontWeight::W400, ink_color())).into(),
                ];
                if *choice == place {
                    line.push(icon("check", 14.0, ink_color()));
                }
                let (servers, choice) = (servers.clone(), *choice);
                Button::with_child(
                    name.clone(),
                    Row::new(line)
                        .spacing(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .into(),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .background(Color::TRANSPARENT)
                        .height(28.0)
                        .padding(EdgeInsets::symmetric(8.0, 0.0)),
                )
                .on_click(move || {
                    servers.0.menu.close();
                    servers.0.place.set(choice);
                    let picked = servers.0.picked.borrow().clone();
                    if let Some((picked, place)) = picked.zip(choice) {
                        picked(place);
                    }
                })
                .into()
            });
            Container::new()
                .padding(EdgeInsets::all(4.0))
                .child(SingleChildScrollView::new(
                    Column::new(rows.collect::<Vec<Widget>>())
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                ))
                .into()
        })
    }

    /// Settings > Environments.
    pub fn view(&self, chat: &Chat, device: &str) -> Widget {
        self.0.changed.get();
        let mut parts = vec![prose(
            "A server runs agents on a computer of your own, and carries on while this app is closed.",
        )];
        parts.extend(
            self.0
                .all
                .borrow()
                .iter()
                .map(|known| self.card(known, chat)),
        );
        parts.push(self.form(device));
        column(parts, 16.0)
    }

    fn card(&self, known: &Known, chat: &Chat) -> Widget {
        let id = known.saved.id;
        let servers = self.clone();
        let mut parts = vec![
            Row::new([
                icon("server", 16.0, ink_color()),
                Expanded::new(say(&known.saved.name, 14.0, FontWeight::W500, ink_color())).into(),
                Button::with_child(
                    format!("Remove {}", known.saved.name),
                    say("Remove", 13.0, FontWeight::W500, ink_color()),
                )
                .style(plain())
                .on_click(move || servers.remove(id))
                .into(),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
            small(&format!(
                "{} · {}",
                state(&known.status),
                known.saved.address
            )),
        ];
        match &known.status {
            Status::Lost { problem } => parts.push(problem_line(problem)),
            Status::Refused(refusal) => parts.push(problem_line(&refusal.to_string())),
            Status::Connecting | Status::Connected => {}
        }
        if known.status == Status::Connected {
            let names = |names: Vec<&str>, none: &str| {
                if names.is_empty() {
                    none.to_owned()
                } else {
                    names.join(", ")
                }
            };
            let projects = known.overview.projects.iter();
            let agents = known.overview.providers.iter();
            parts.push(small(&format!(
                "Projects: {}",
                names(
                    projects.map(|project| project.name.as_str()).collect(),
                    "none yet; add one with butler-server project add",
                )
            )));
            parts.push(small(&format!(
                "Agents: {}",
                names(
                    agents.map(|agent| agent.label()).collect(),
                    "none installed"
                )
            )));
        }
        let away: Vec<_> = {
            let here = self.0.here.borrow();
            let threads = known.overview.threads.iter();
            threads.filter(|it| !here.contains(&it.id)).collect()
        };
        if !away.is_empty() {
            parts.push(title("Started on another device"));
            parts.extend(
                away.into_iter()
                    .take(20)
                    .map(|thread| self.away(id, thread, &known.overview.projects, chat)),
            );
        }
        if !known.devices.is_empty() {
            parts.push(title("Devices with access"));
            parts.extend(
                known
                    .devices
                    .iter()
                    .map(|device| self.device(known, device)),
            );
        }
        if let Some(problem) = &known.problem {
            parts.push(problem_line(problem));
        }
        boxed(parts)
    }

    fn away(
        &self,
        server: ServerId,
        thread: &ThreadSummary,
        projects: &[Project],
        chat: &Chat,
    ) -> Widget {
        let place = Place {
            server,
            project: thread.project,
        };
        let project = projects
            .iter()
            .find(|project| project.id == thread.project)
            .map_or("", |project| &project.name);
        let state = if thread.running { " · working" } else { "" };
        let (servers, chat) = (self.clone(), chat.clone());
        let (id, name) = (thread.id, thread.title.clone());
        line_with(
            &thread.title,
            &format!("{project}{state}"),
            Button::with_child(
                format!("Open {} here", thread.title),
                say("Open here", 13.0, FontWeight::W500, ink_color()),
            )
            .style(plain())
            .on_click(move || {
                if let Err(problem) = chat.open_remote(place, id, &name) {
                    servers.0.problem.set(Some(problem.to_string()));
                }
            })
            .into(),
        )
    }

    fn device(&self, known: &Known, device: &Device) -> Widget {
        let when = i64::try_from(device.seen_at_millis)
            .ok()
            .and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
            .map(|at| {
                at.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("last connected %b %-d, %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        if device.id == known.saved.device {
            return line_with(&device.name, "This computer", SizedBox::new().into());
        }
        let (servers, server, id) = (self.clone(), known.saved.id, device.id);
        line_with(
            &device.name,
            &when,
            Button::with_child(
                format!("Take away access from {}", device.name),
                say("Take away access", 13.0, FontWeight::W500, ink_color()),
            )
            .style(plain())
            .on_click(move || servers.request(server, Request::Revoke { device: id }))
            .into(),
        )
    }

    fn form(&self, device: &str) -> Widget {
        let pairing = self.0.pairing.get();
        let (servers, device) = (self.clone(), device.to_owned());
        let mut parts = vec![
            say("Add a server", 14.0, FontWeight::W500, ink_color()),
            prose(
                "On the server, run “butler-server pair” and type the code here. Reach it through Tailscale: whoever gets in can run commands there.",
            ),
            field(
                &self.0.address,
                "Server address",
                "Address, for example my-server:4100",
                32.0,
                None,
            ),
            field(
                &self.0.code,
                "Pairing code",
                "Code, for example ABCD-2345",
                32.0,
                None,
            ),
            row_of(vec![
                Button::new(if pairing { "Connecting…" } else { "Connect" })
                    .style(plain())
                    .enabled(!pairing)
                    .on_click(move || servers.pair(&device))
                    .into(),
            ]),
        ];
        if let Some(problem) = self.0.problem.get() {
            parts.push(problem_line(&problem));
        }
        boxed(parts)
    }
}

fn read(folder: &Path) -> Result<Vec<Saved>, SaveError> {
    match fs::read(folder.join(FILE)) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

fn label(known: &Known, project: ProjectId) -> String {
    known
        .overview
        .projects
        .iter()
        .find(|known| known.id == project)
        .map_or_else(
            || known.saved.name.clone(),
            |project| format!("{} · {}", known.saved.name, project.name),
        )
}

fn state(status: &Status) -> String {
    match status {
        Status::Connecting => "Connecting…",
        Status::Connected => "Connected",
        Status::Lost { .. } => "Trying to reach it again…",
        Status::Refused(_) => "No access",
    }
    .into()
}

fn title(text: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::from_ltrb(0.0, 8.0, 0.0, 0.0))
        .child(say(text, 12.0, FontWeight::W500, muted_color()))
        .into()
}

fn line_with(name: &str, detail: &str, action: Widget) -> Widget {
    Row::new([
        Expanded::new(say(name, 13.0, FontWeight::W400, ink_color())).into(),
        say(detail, 12.0, FontWeight::W400, muted_color()),
        action,
    ])
    .spacing(8.0)
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}

fn column(parts: Vec<Widget>, gap: f32) -> Widget {
    Column::new(parts)
        .spacing(gap)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn boxed(parts: Vec<Widget>) -> Widget {
    Container::new()
        .padding(EdgeInsets::all(16.0))
        .decoration(
            BoxDecoration::new()
                .border(Border::new(1.0, rule_color()))
                .border_radius(BorderRadius::circular(12.0)),
        )
        .child(column(parts, 8.0))
        .into()
}
