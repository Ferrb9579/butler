//! Projects that are on a server. In the app each one stands in an empty
//! folder of its own. What this crate is asked about such a folder is asked
//! of the server instead, so the app's panels treat both kinds alike, and one
//! that forgets to ask finds an empty folder, never another computer's files.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    fmt, io,
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use crate::{
    calls::Call,
    terminal_worker::{PtySize, TerminalWorker},
};
use uuid::Uuid;

/// Why a server could not do what it was asked.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct Fault {
    pub kind: FaultKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FaultKind {
    NotFound,
    /// Something else is there now, such as a file that changed.
    Changed,
    Denied,
    Invalid,
    /// The server was not reached, or was lost before it answered.
    Unreachable,
    Other,
}

impl Fault {
    pub fn new(kind: FaultKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn other(message: impl ToString) -> Self {
        Self::new(FaultKind::Other, message.to_string())
    }
}

impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Self {
        let kind = match error.kind() {
            io::ErrorKind::NotFound => FaultKind::NotFound,
            io::ErrorKind::AlreadyExists => FaultKind::Changed,
            io::ErrorKind::PermissionDenied => FaultKind::Denied,
            io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => FaultKind::Invalid,
            _ => FaultKind::Other,
        };
        Self::new(kind, error.to_string())
    }
}

impl From<Fault> for io::Error {
    fn from(fault: Fault) -> Self {
        let kind = match fault.kind {
            FaultKind::NotFound => io::ErrorKind::NotFound,
            FaultKind::Changed => io::ErrorKind::AlreadyExists,
            FaultKind::Denied => io::ErrorKind::PermissionDenied,
            FaultKind::Invalid => io::ErrorKind::InvalidData,
            FaultKind::Unreachable => io::ErrorKind::NotConnected,
            FaultKind::Other => io::ErrorKind::Other,
        };
        Self::new(kind, fault.message)
    }
}

/// One kind of question to a server, and what comes back.
pub trait Ask: Into<Call> {
    type Answer: Serialize + DeserializeOwned;

    /// On the computer that has the project.
    fn run(self, work: &Work<'_>) -> Result<Self::Answer, Fault>;
}

/// Where a call is carried out.
pub struct Work<'a> {
    pub root: &'a Path,
    pub programs: &'a butler_agent::program::Programs,
    /// Takes the line to show while it runs.
    pub progress: &'a dyn Fn(&str),
}

/// The way to one project on a server.
pub trait Host: fmt::Debug + Send + Sync {
    /// Waits for the answer, so never on the window's thread.
    fn ask(&self, call: Call, progress: &dyn Fn(&str)) -> Result<serde_json::Value, Fault>;

    /// Where the project is on the server, as far as is known.
    fn folder(&self) -> Option<PathBuf> {
        None
    }

    /// Whether it is a Git repository, as far as is known.
    fn repository(&self) -> bool {
        false
    }

    fn open_terminal(
        &self,
        _thread: Uuid,
        _place: TerminalPlace,
        _size: PtySize,
    ) -> io::Result<TerminalWorker> {
        Err(gone().into())
    }
}

/// Where an app shows a terminal.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalPlace {
    Drawer,
    Panel,
}

fn gone() -> Fault {
    Fault::new(
        FaultKind::Unreachable,
        "This computer is not connected to that server any more.",
    )
}

/// Who answers for a folder.
#[derive(Clone)]
pub enum Reach {
    /// This computer.
    Here,
    There(Arc<dyn Host>),
}

#[derive(Default)]
struct Registry {
    /// Every project of a server stands somewhere below one of these.
    homes: Vec<PathBuf>,
    hosts: HashMap<PathBuf, Arc<dyn Host>>,
}

static REGISTRY: RwLock<Option<Registry>> = RwLock::new(None);

/// A folder below which nothing is this computer's own, mounted or not.
pub fn declare(home: &Path) {
    let mut registry = REGISTRY.write().unwrap_or_else(PoisonError::into_inner);
    let homes = &mut registry.get_or_insert_default().homes;
    if !homes.iter().any(|known| known == home) {
        homes.push(home.to_owned());
    }
}

pub fn mount(root: &Path, host: Arc<dyn Host>) {
    let mut registry = REGISTRY.write().unwrap_or_else(PoisonError::into_inner);
    let hosts = &mut registry.get_or_insert_default().hosts;
    hosts.insert(root.to_owned(), host);
}

pub fn unmount_below(home: &Path) {
    let mut registry = REGISTRY.write().unwrap_or_else(PoisonError::into_inner);
    if let Some(registry) = registry.as_mut() {
        registry.hosts.retain(|root, _| !root.starts_with(home));
    }
}

/// Whether this folder only stands for one on a server.
pub fn is_remote(root: &Path) -> bool {
    let registry = REGISTRY.read().unwrap_or_else(PoisonError::into_inner);
    registry.as_ref().is_some_and(|registry| {
        registry.hosts.contains_key(root)
            || registry.homes.iter().any(|home| root.starts_with(home))
    })
}

#[derive(Debug)]
struct Gone;

impl Host for Gone {
    fn ask(&self, _: Call, _: &dyn Fn(&str)) -> Result<serde_json::Value, Fault> {
        Err(gone())
    }
}

pub fn reach(root: &Path) -> Reach {
    let registry = REGISTRY.read().unwrap_or_else(PoisonError::into_inner);
    let Some(registry) = registry.as_ref() else {
        return Reach::Here;
    };
    if let Some(host) = registry.hosts.get(root) {
        return Reach::There(host.clone());
    }
    if registry.homes.iter().any(|home| root.starts_with(home)) {
        return Reach::There(Arc::new(Gone));
    }
    Reach::Here
}

/// Whether Git keeps this folder's history. Never waits for a server.
pub fn is_repository(root: &Path) -> bool {
    match reach(root) {
        Reach::There(host) => host.repository(),
        Reach::Here => std::fs::symlink_metadata(root.join(".git"))
            .is_ok_and(|entry| entry.is_dir() || entry.is_file()),
    }
}

/// Where a folder really is, to show and to copy.
pub fn real_folder(root: &Path) -> PathBuf {
    match reach(root) {
        Reach::There(host) => host.folder().unwrap_or_else(|| root.to_owned()),
        Reach::Here => root.to_owned(),
    }
}

pub fn ask_host<A: Ask>(
    host: &dyn Host,
    call: A,
    progress: &dyn Fn(&str),
) -> Result<A::Answer, Fault> {
    let answer = host.ask(call.into(), progress)?;
    serde_json::from_value(answer)
        .map_err(|_| Fault::other("The server's answer could not be read. Update the older one."))
}

/// `None` for a folder of this computer, which the caller then reads itself.
pub(crate) fn ask<A: Ask>(
    root: &Path,
    call: impl FnOnce() -> Result<A, Fault>,
) -> Option<Result<A::Answer, Fault>> {
    match reach(root) {
        Reach::Here => None,
        Reach::There(host) => Some(call().and_then(|call| ask_host(&*host, call, &|_| ()))),
    }
}

/// A path in a project as every computer can read it.
pub(crate) fn wire(path: &Path) -> Result<String, Fault> {
    let parts: Option<Vec<_>> = path
        .components()
        .map(|part| match part {
            std::path::Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect();
    parts
        .map(|parts| parts.join("/"))
        .ok_or_else(|| crate::project_file_views::invalid_path().into())
}
