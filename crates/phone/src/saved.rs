//! What is still there when Android ends the app and it is opened again. The
//! chats themselves are the server's; tokens are in the vault.

use butler_protocol::{
    Address, DeviceId, NewTurn, Overview, ProjectId, ServerId, ThreadId, TurnOptions,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "butler.json";
/// Overrides the folder, for tests.
const FOLDER: &str = "BUTLER_PHONE_DATA";

#[derive(Debug, thiserror::Error)]
pub enum SavedError {
    #[error("Could not use the app's own files: {0}")]
    File(#[from] io::Error),
    #[error("The app's own files cannot be read: {0}")]
    Unreadable(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedServer {
    pub id: ServerId,
    pub name: String,
    pub address: Address,
    /// This phone, as the server knows it.
    pub device: DeviceId,
    /// Shown until the server can be reached.
    #[serde(default)]
    pub overview: Overview,
}

/// A message that the server has not confirmed yet.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Outgoing {
    pub server: ServerId,
    pub thread: ThreadId,
    /// Only for a thread's first message.
    pub project: Option<ProjectId>,
    /// For the agent that is working now.
    #[serde(default)]
    pub steer: bool,
    pub new: NewTurn,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Saved {
    pub servers: Vec<SavedServer>,
    pub outbox: Vec<Outgoing>,
    /// What was typed and not sent.
    pub drafts: BTreeMap<ThreadId, String>,
    /// What the last new chat started with.
    pub options: Option<TurnOptions>,
    pub project: Option<(ServerId, ProjectId)>,
    /// Whether long lines of code go on in the next row.
    pub wraps: bool,
    pub terminal_font: f32,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            outbox: Vec::new(),
            drafts: BTreeMap::new(),
            options: None,
            project: None,
            wraps: true,
            terminal_font: 12.0,
        }
    }
}

pub fn folder() -> PathBuf {
    std::env::var_os(FOLDER).map_or_else(
        || {
            incular::platform::application_data_local_directory("io.github.ferrb9579.butler")
                .unwrap_or_else(|| ".".into())
        },
        PathBuf::from,
    )
}

/// All of it or nothing, for this app alone.
pub fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    new.write_all(bytes)?;
    new.as_file().sync_all()?;
    new.persist(file)?;
    Ok(())
}

impl Saved {
    pub fn read() -> Result<Self, SavedError> {
        match fs::read(folder().join(FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(problem) => Err(problem.into()),
        }
    }

    pub fn write(&self) -> Result<(), SavedError> {
        Ok(write(&folder().join(FILE), &serde_json::to_vec(self)?)?)
    }
}
