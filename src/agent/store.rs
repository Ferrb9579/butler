//! What a saved thread needs beyond its transcript text: the provider
//! session to resume, the controls it uses, and each turn's activity.

use super::{Turn, TurnOptions, TurnOutcome, Usage};
use butler_protocol::{NewTurn, ProjectId, Sequence, ServerId, TurnId};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
};
use uuid::Uuid;

const VERSION: u8 = 1;
const UNSENT: &str = "unsent";
const RECORD_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentThread {
    pub options: TurnOptions,
    /// Set once the provider has opened its own conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_id: Option<String>,
    /// The transcript exchange at which these turns begin. Threads imported
    /// from an earlier version can have older, text-only exchanges.
    #[serde(default)]
    pub first_exchange: usize,
    pub turns: Vec<Turn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// The agent has to be told the conversation so far when it next starts,
    /// because it was cut back or copied from another thread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recap: bool,
    /// Set for a thread whose agent works on a server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<Remote>,
}

/// Where a thread's agent works, and how much of its work is in the turns.
/// Saved with them, so what is still missing can be asked for.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Remote {
    pub server: ServerId,
    pub project: ProjectId,
    pub seen: Sequence,
    /// The newest turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnId>,
    /// A message that the server has not confirmed. It is sent again until
    /// the server's own steps show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsent: Option<NewTurn>,
}

impl Remote {
    pub fn new(server: ServerId, project: ProjectId) -> Self {
        Self {
            server,
            project,
            seen: Sequence::default(),
            turn: None,
            unsent: None,
        }
    }
}

impl AgentThread {
    pub fn new(options: TurnOptions, first_exchange: usize) -> Self {
        Self {
            options,
            native_id: None,
            first_exchange,
            turns: Vec::new(),
            usage: None,
            recap: false,
            remote: None,
        }
    }

    /// Keep the first `exchanges` of the conversation, for an agent that no
    /// longer remembers them.
    pub fn cut(&mut self, exchanges: usize) {
        self.turns
            .truncate(exchanges.saturating_sub(self.first_exchange));
        self.first_exchange = self.first_exchange.min(exchanges);
        self.native_id = None;
        self.usage = None;
        self.recap = true;
    }

    pub fn turn(&self, exchange: usize) -> Option<&Turn> {
        self.turns.get(exchange.checked_sub(self.first_exchange)?)
    }
}

#[derive(Serialize)]
struct Record<'a> {
    version: u8,
    #[serde(flatten)]
    thread: &'a AgentThread,
}

#[derive(Deserialize)]
struct Loaded {
    version: u8,
    #[serde(flatten)]
    thread: AgentThread,
}

#[derive(Clone, Debug)]
pub struct AgentStore {
    folder: PathBuf,
}

impl AgentStore {
    pub fn new(profile: impl Into<PathBuf>) -> Self {
        Self {
            folder: profile.into().join("thread-agents"),
        }
    }

    pub fn save(&self, id: Uuid, thread: &AgentThread) -> io::Result<()> {
        let data = serde_json::to_vec(&Record {
            version: VERSION,
            thread,
        })
        .map_err(io::Error::other)?;
        fs::create_dir_all(&self.folder)?;
        let staged = self.folder.join(format!(".{}", Uuid::new_v4()));
        let written = File::create_new(&staged)
            .and_then(|mut file| {
                file.write_all(&data)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&staged, self.path(id)));
        if written.is_err() {
            let _ = fs::remove_file(staged);
        }
        written?;
        self.note_unsent(id, thread)
    }

    /// A turn that was running when Butler closed is loaded as interrupted,
    /// unless a server carried on with it.
    pub fn load(&self, id: Uuid) -> io::Result<Option<AgentThread>> {
        let file = match File::open(self.path(id)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(RECORD_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > RECORD_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Thread activity is too large.",
            ));
        }
        let mut loaded: Loaded = serde_json::from_slice(&data)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if loaded.version != VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unrecognized thread activity.",
            ));
        }
        if loaded.thread.remote.is_none() {
            for turn in &mut loaded.thread.turns {
                let at = turn.started_at_millis;
                turn.finish(&TurnOutcome::Interrupted, at);
            }
        }
        Ok(Some(loaded.thread))
    }

    pub fn has(&self, id: Uuid) -> bool {
        self.path(id).is_file()
    }

    /// Threads with a message that their server has not confirmed. Each has an
    /// empty file of its own, so they are found without reading every thread.
    pub fn unsent(&self) -> io::Result<Vec<Uuid>> {
        let files = match fs::read_dir(self.folder.join(UNSENT)) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        files
            .map(|file| Ok(file?.file_name().to_string_lossy().parse().ok()))
            .filter_map(Result::transpose)
            .collect()
    }

    fn note_unsent(&self, id: Uuid, thread: &AgentThread) -> io::Result<()> {
        let Some(remote) = &thread.remote else {
            return Ok(());
        };
        let note = self.folder.join(UNSENT).join(id.to_string());
        if remote.unsent.is_some() {
            fs::create_dir_all(self.folder.join(UNSENT))?;
            fs::write(note, "")
        } else {
            match fs::remove_file(note) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        }
    }

    pub fn delete(&self, id: Uuid) -> io::Result<()> {
        let _ = fs::remove_file(self.folder.join(UNSENT).join(id.to_string()));
        match fs::remove_file(self.path(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn path(&self, id: Uuid) -> PathBuf {
        self.folder.join(format!("{id}.json"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;
    use crate::agent::{InteractionMode, Provider, RuntimeMode, TurnState, catalog};

    #[test]
    fn saved_sessions_reopen_with_unfinished_turns_interrupted() {
        let folder = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-agent-store-{}", Uuid::new_v4()));
        let store = AgentStore::new(&folder);
        let id = Uuid::new_v4();
        assert_eq!(store.load(id).unwrap(), None);
        let mut thread = AgentThread::new(
            TurnOptions {
                model: catalog::default_choice(Provider::Claude),
                runtime: RuntimeMode::ApprovalRequired,
                interaction: InteractionMode::Default,
            },
            1,
        );
        thread.native_id = Some("native".into());
        thread.turns.push(Turn::started(40));
        store.save(id, &thread).unwrap();
        let loaded = store.load(id).unwrap().unwrap();
        assert_eq!(loaded.native_id.as_deref(), Some("native"));
        assert_eq!(loaded.turn(0), None);
        assert_eq!(loaded.turn(1).unwrap().state, TurnState::Interrupted);
        // The server may have carried on with this one.
        let project = ProjectId::new();
        thread.remote = Some(Remote::new(ServerId::new(), project));
        store.save(id, &thread).unwrap();
        assert_eq!(store.load(id).unwrap().as_ref(), Some(&thread));
        assert!(store.unsent().unwrap().is_empty());
        let new = NewTurn {
            turn: TurnId::new(),
            text: "Hi".into(),
            pictures: vec![],
            options: thread.options.clone(),
            context: None,
            fresh: false,
        };
        thread.remote.as_mut().unwrap().unsent = Some(new);
        store.save(id, &thread).unwrap();
        assert_eq!(store.unsent().unwrap(), [id]);
        thread.remote.as_mut().unwrap().unsent = None;
        store.save(id, &thread).unwrap();
        assert!(store.unsent().unwrap().is_empty());
        store.delete(id).unwrap();
        store.delete(id).unwrap();
        assert_eq!(store.load(id).unwrap(), None);
        fs::remove_dir_all(folder).unwrap();
    }
}
