//! What the server keeps, in one SQLite file: projects, devices, and every
//! step of every thread. The command line uses it beside a running server.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use butler_agent::{AgentEvent, TurnOutcome};
use butler_protocol::{
    Alert, Concern, Device, DeviceId, Project, ProjectId, Sequence, ServerId, Step, ThreadId,
    ThreadSummary, TurnId, What,
};
use rand::Rng;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

const CODE_LIFE: Duration = Duration::from_secs(10 * 60);
/// After this many wrong codes, every open code is thrown away.
const WRONG_CODES: u32 = 5;
/// Letters and digits that are not mistaken for each other.
const CODE_LETTERS: &[u8] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LENGTH: usize = 8;

const SCHEMA: &str = "
CREATE TABLE server (id BLOB NOT NULL, wrong_codes INTEGER NOT NULL DEFAULT 0);
CREATE TABLE projects (
    id BLOB PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE,
    removed INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE codes (hash BLOB PRIMARY KEY, ends_at INTEGER NOT NULL) STRICT;
CREATE TABLE devices (
    id BLOB PRIMARY KEY, name TEXT NOT NULL, token_hash BLOB NOT NULL UNIQUE,
    paired_at INTEGER NOT NULL, seen_at INTEGER NOT NULL
) STRICT;
CREATE TABLE threads (
    id BLOB PRIMARY KEY, project BLOB NOT NULL REFERENCES projects (id), title TEXT NOT NULL,
    native_id TEXT, running BLOB, changed_at INTEGER NOT NULL
) STRICT;
CREATE TABLE steps (
    thread BLOB NOT NULL REFERENCES threads (id), sequence INTEGER NOT NULL,
    at INTEGER NOT NULL, what TEXT NOT NULL, PRIMARY KEY (thread, sequence)
) STRICT, WITHOUT ROWID;
CREATE TABLE turns (id BLOB PRIMARY KEY, thread BLOB NOT NULL REFERENCES threads (id)) STRICT;
";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Could not use the server's records: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("Could not use {}: {source}", .path.display())]
    Folder {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("A saved step cannot be read: {0}")]
    Step(#[from] serde_json::Error),
    #[error("These records were made by a newer server.")]
    Newer,
    #[error("There is no such project.")]
    NoProject,
    #[error("There is no such thread.")]
    NoThread,
    #[error("There is no such device.")]
    NoDevice,
}

type Result<T> = std::result::Result<T, StoreError>;

pub struct Store {
    database: Mutex<Connection>,
}

/// Told in a thread whose agent ended with the server.
pub const RESTARTED: &str =
    "The server restarted while the agent was working. Send a message to go on.";

/// What the hub needs to go on with a thread.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Saved {
    pub folder: PathBuf,
    pub native_id: Option<String>,
    pub running: Option<TurnId>,
}

impl Store {
    pub fn open(folder: &Path) -> Result<Self> {
        let failed = |source| StoreError::Folder {
            path: folder.to_owned(),
            source,
        };
        fs::create_dir_all(folder).map_err(failed)?;
        // Conversations and access live here, for this user alone.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).map_err(failed)?;
        }
        let mut database = Connection::open(folder.join("server.sqlite"))?;
        database.busy_timeout(Duration::from_secs(5))?;
        database.pragma_update(None, "journal_mode", "WAL")?;
        // Full, so a step that an app has seen is still there after a power cut.
        database.pragma_update(None, "synchronous", "FULL")?;
        database.pragma_update(None, "foreign_keys", true)?;
        let change = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match change.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))? {
            0 => {
                change.execute_batch(SCHEMA)?;
                change.execute("INSERT INTO server (id) VALUES (?1)", [ServerId::new().0])?;
                change.pragma_update(None, "user_version", 1)?;
            }
            1 => {}
            _ => return Err(StoreError::Newer),
        }
        change.commit()?;
        Ok(Self {
            database: Mutex::new(database),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // SQLite rolls back what a panic left open.
        self.database.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn id(&self) -> Result<ServerId> {
        Ok(self
            .lock()
            .query_row("SELECT id FROM server", [], |row| row.get(0))
            .map(ServerId)?)
    }

    /// A number that differs whenever another program changed the records.
    pub fn outside_changes(&self) -> Result<i64> {
        Ok(self
            .lock()
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }

    pub fn add_project(&self, folder: &Path, name: Option<&str>) -> Result<Project> {
        let failed = |source| StoreError::Folder {
            path: folder.to_owned(),
            source,
        };
        let path = dunce::canonicalize(folder).map_err(failed)?;
        if !path.is_dir() {
            return Err(failed(io::ErrorKind::NotADirectory.into()));
        }
        let text = path
            .to_str()
            .ok_or_else(|| failed(io::ErrorKind::InvalidFilename.into()))?;
        let name = name.map_or_else(
            || {
                path.file_name().map_or_else(
                    || text.to_owned(),
                    |name| name.to_string_lossy().into_owned(),
                )
            },
            str::to_owned,
        );
        let id = self.lock().query_row(
            "INSERT INTO projects (id, name, path) VALUES (?1, ?2, ?3)
             ON CONFLICT (path) DO UPDATE SET name = excluded.name, removed = 0 RETURNING id",
            params![ProjectId::new().0, name, text],
            |row| row.get(0),
        )?;
        Ok(about(ProjectId(id), name, &path))
    }

    /// The folder and its threads stay; no new thread starts there.
    pub fn remove_project(&self, id: ProjectId) -> Result<()> {
        match self
            .lock()
            .execute("UPDATE projects SET removed = 1 WHERE id = ?1", [id.0])?
        {
            0 => Err(StoreError::NoProject),
            _ => Ok(()),
        }
    }

    pub fn projects(&self) -> Result<Vec<(Project, PathBuf)>> {
        let database = self.lock();
        let mut query = database.prepare_cached(
            "SELECT id, name, path FROM projects WHERE removed = 0 ORDER BY name",
        )?;
        let rows = query.query_map([], |row| {
            let folder = PathBuf::from(row.get::<_, String>(2)?);
            let project = about(ProjectId(row.get(0)?), row.get(1)?, &folder);
            Ok((project, folder))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Where a project is that was not removed.
    pub fn folder(&self, id: ProjectId) -> Result<PathBuf> {
        self.lock()
            .prepare_cached("SELECT path FROM projects WHERE id = ?1 AND removed = 0")?
            .query_row([id.0], |row| row.get::<_, String>(0))
            .optional()?
            .map(PathBuf::from)
            .ok_or(StoreError::NoProject)
    }

    /// A code that pairs one device within ten minutes.
    pub fn new_code(&self, now: u64) -> Result<String> {
        let mut random = rand::rng();
        let code: String = (0..CODE_LENGTH)
            .map(|_| {
                let place = rand::RngExt::random_range(&mut random, 0..CODE_LETTERS.len());
                char::from(CODE_LETTERS[place])
            })
            .collect();
        let ends = now + millis(CODE_LIFE);
        let mut database = self.lock();
        let change = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        change.execute("DELETE FROM codes WHERE ends_at < ?1", [signed(now)])?;
        change.execute(
            "INSERT INTO codes (hash, ends_at) VALUES (?1, ?2)",
            params![hash(&code), signed(ends)],
        )?;
        change.execute("UPDATE server SET wrong_codes = 0", [])?;
        change.commit()?;
        Ok(format!("{}-{}", &code[..4], &code[4..]))
    }

    /// Trade a code for a device and its token. `None` for a wrong code.
    pub fn pair(&self, code: &str, name: &str, now: u64) -> Result<Option<(DeviceId, String)>> {
        let code: String = code
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|letter| letter.to_ascii_uppercase())
            .collect();
        let mut database = self.lock();
        let change = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let good = change.execute(
            "DELETE FROM codes WHERE hash = ?1 AND ends_at >= ?2",
            params![hash(&code), signed(now)],
        )?;
        if good == 0 {
            let wrong: u32 = change.query_row(
                "UPDATE server SET wrong_codes = wrong_codes + 1 RETURNING wrong_codes",
                [],
                |row| row.get(0),
            )?;
            if wrong >= WRONG_CODES {
                change.execute("DELETE FROM codes", [])?;
            }
            change.commit()?;
            return Ok(None);
        }
        let mut token = [0; 32];
        rand::rng().fill_bytes(&mut token);
        let token = URL_SAFE_NO_PAD.encode(token);
        let id = DeviceId::new();
        let name: String = match name.trim() {
            "" => "Unnamed device".into(),
            name => name.chars().filter(|c| !c.is_control()).take(80).collect(),
        };
        change.execute(
            "INSERT INTO devices (id, name, token_hash, paired_at, seen_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
            params![id.0, name, hash(&token), signed(now)],
        )?;
        change.commit()?;
        Ok(Some((id, token)))
    }

    pub fn device_with(&self, token: &str, now: u64) -> Result<Option<DeviceId>> {
        Ok(self
            .lock()
            .query_row(
                "UPDATE devices SET seen_at = ?2 WHERE token_hash = ?1 RETURNING id",
                params![hash(token), signed(now)],
                |row| row.get(0),
            )
            .optional()?
            .map(DeviceId))
    }

    pub fn has_access(&self, device: DeviceId) -> Result<bool> {
        Ok(self
            .lock()
            .prepare_cached("SELECT 1 FROM devices WHERE id = ?1")?
            .exists([device.0])?)
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let database = self.lock();
        let mut query = database.prepare_cached(
            "SELECT id, name, paired_at, seen_at FROM devices ORDER BY paired_at",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Device {
                id: DeviceId(row.get(0)?),
                name: row.get(1)?,
                paired_at_millis: unsigned(row.get(2)?),
                seen_at_millis: unsigned(row.get(3)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn revoke(&self, device: DeviceId) -> Result<()> {
        match self
            .lock()
            .execute("DELETE FROM devices WHERE id = ?1", [device.0])?
        {
            0 => Err(StoreError::NoDevice),
            _ => Ok(()),
        }
    }

    pub fn threads(&self) -> Result<Vec<ThreadSummary>> {
        let database = self.lock();
        let mut query = database.prepare_cached(
            "SELECT id, project, title, running IS NOT NULL, changed_at,
                    (SELECT max(sequence) FROM steps WHERE thread = threads.id)
             FROM threads ORDER BY changed_at DESC",
        )?;
        let rows = query.query_map([], |row| {
            Ok(ThreadSummary {
                id: ThreadId(row.get(0)?),
                project: ProjectId(row.get(1)?),
                title: row.get(2)?,
                running: row.get(3)?,
                // The hub knows.
                asking: false,
                changed_at_millis: unsigned(row.get(4)?),
                last: Sequence(unsigned(row.get::<_, Option<i64>>(5)?.unwrap_or_default())),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn thread(&self, id: ThreadId) -> Result<Option<Saved>> {
        Ok(self
            .lock()
            .query_row(
                "SELECT path, native_id, running FROM threads
                 JOIN projects ON projects.id = project WHERE threads.id = ?1",
                [id.0],
                |row| {
                    Ok(Saved {
                        folder: PathBuf::from(row.get::<_, String>(0)?),
                        native_id: row.get(1)?,
                        running: row.get::<_, Option<_>>(2)?.map(TurnId),
                    })
                },
            )
            .optional()?)
    }

    /// Save the message that starts a turn, and its thread if it is the first.
    /// False if this very turn was saved before.
    pub fn begin(
        &self,
        thread: ThreadId,
        project: Option<ProjectId>,
        turn: TurnId,
        what: &What,
        title: &str,
        now: u64,
    ) -> Result<bool> {
        let mut database = self.lock();
        let change = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if change
            .prepare_cached("SELECT 1 FROM turns WHERE id = ?1")?
            .exists([turn.0])?
        {
            return Ok(false);
        }
        if !change
            .prepare_cached("SELECT 1 FROM threads WHERE id = ?1")?
            .exists([thread.0])?
        {
            let project = project.ok_or(StoreError::NoThread)?;
            if !change
                .prepare_cached("SELECT 1 FROM projects WHERE id = ?1 AND removed = 0")?
                .exists([project.0])?
            {
                return Err(StoreError::NoProject);
            }
            change.execute(
                "INSERT INTO threads (id, project, title, changed_at) VALUES (?1, ?2, ?3, ?4)",
                params![thread.0, project.0, title, signed(now)],
            )?;
        }
        change.execute(
            "INSERT INTO turns (id, thread) VALUES (?1, ?2)",
            params![turn.0, thread.0],
        )?;
        change.execute(
            "UPDATE threads SET running = ?2 WHERE id = ?1",
            params![thread.0, turn.0],
        )?;
        add(&change, thread, std::slice::from_ref(what), now)?;
        change.commit()?;
        Ok(true)
    }

    /// Save a message for the running turn. False if it was saved before.
    pub fn steer(&self, thread: ThreadId, turn: TurnId, what: &What, now: u64) -> Result<bool> {
        let mut database = self.lock();
        let change = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let new = change.execute(
            "INSERT OR IGNORE INTO turns (id, thread) VALUES (?1, ?2)",
            params![turn.0, thread.0],
        )?;
        if new == 0 {
            return Ok(false);
        }
        add(&change, thread, std::slice::from_ref(what), now)?;
        change.commit()?;
        Ok(true)
    }

    pub fn append(&self, thread: ThreadId, steps: &[What], now: u64) -> Result<()> {
        let mut database = self.lock();
        let change = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
        add(&change, thread, steps, now)?;
        for step in steps {
            match step {
                What::Agent {
                    event: AgentEvent::SessionStarted { native_id },
                } => {
                    change.execute(
                        "UPDATE threads SET native_id = ?2 WHERE id = ?1",
                        params![thread.0, native_id],
                    )?;
                }
                What::Agent {
                    event: AgentEvent::TurnFinished(_),
                } => {
                    change.execute(
                        "UPDATE threads SET running = NULL WHERE id = ?1",
                        [thread.0],
                    )?;
                }
                _ => {}
            }
        }
        change.commit()?;
        Ok(())
    }

    /// A thread's project, the project's name, and the thread's title.
    pub fn place(&self, thread: ThreadId) -> Result<Option<(ProjectId, String, String)>> {
        Ok(self
            .lock()
            .prepare_cached(
                "SELECT project, projects.name, title FROM threads
                 JOIN projects ON projects.id = project WHERE threads.id = ?1",
            )?
            .query_row([thread.0], |row| {
                Ok((ProjectId(row.get(0)?), row.get(1)?, row.get(2)?))
            })
            .optional()?)
    }

    /// The threads whose last turn ended after `since`, and how. Not the ones
    /// that the user stopped.
    pub fn endings(&self, since: u64) -> Result<Vec<Alert>> {
        let database = self.lock();
        let mut query = database.prepare_cached(
            "SELECT threads.id, project, projects.name, title FROM threads
             JOIN projects ON projects.id = project
             WHERE running IS NULL AND changed_at >= ?1 ORDER BY changed_at DESC",
        )?;
        let threads = query
            .query_map([signed(since)], |row| {
                Ok((
                    ThreadId(row.get(0)?),
                    ProjectId(row.get(1)?),
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // An agent can still tell something after its turn, but not much.
        let mut latest = database.prepare_cached(
            "SELECT at, what FROM steps WHERE thread = ?1 ORDER BY sequence DESC LIMIT 20",
        )?;
        let mut endings = Vec::new();
        for (thread, project, project_name, title) in threads {
            let mut ended = None;
            let mut rows = latest.query([thread.0])?;
            while let Some(row) = rows.next()? {
                let text = row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?;
                let what: What = serde_json::from_str(text)?;
                match (ended, what) {
                    (
                        None,
                        What::Agent {
                            event: AgentEvent::TurnFinished(outcome),
                        },
                    ) => {
                        let at = unsigned(row.get(0)?);
                        match outcome {
                            TurnOutcome::Completed => ended = Some((at, Some(Concern::Finished))),
                            TurnOutcome::Failed(_) => ended = Some((at, Some(Concern::Failed))),
                            // The step before says whose doing it was.
                            TurnOutcome::Interrupted => {
                                ended = Some((at, None));
                                continue;
                            }
                        }
                        break;
                    }
                    (None, _) => {}
                    (Some((at, _)), what) => {
                        let restarted = matches!(&what,
                            What::Agent { event: AgentEvent::Notice { text, .. } }
                                if text == RESTARTED);
                        ended = restarted.then_some((at, Some(Concern::Stopped)));
                        break;
                    }
                }
            }
            if let Some((since_millis, Some(concern))) = ended {
                endings.push(Alert {
                    thread,
                    project,
                    project_name,
                    title,
                    concern,
                    since_millis,
                });
            }
        }
        Ok(endings)
    }

    /// The next agent session of this thread starts from nothing.
    pub fn forget_session(&self, thread: ThreadId) -> Result<()> {
        self.lock().execute(
            "UPDATE threads SET native_id = NULL WHERE id = ?1",
            [thread.0],
        )?;
        Ok(())
    }

    /// Up to `most` steps after the given one, in order.
    pub fn steps(&self, thread: ThreadId, after: Sequence, most: u32) -> Result<Vec<Step>> {
        let database = self.lock();
        let mut query = database.prepare_cached(
            "SELECT sequence, at, what FROM steps WHERE thread = ?1 AND sequence > ?2
             ORDER BY sequence LIMIT ?3",
        )?;
        let mut rows = query.query(params![thread.0, signed(after.0), most])?;
        let mut steps = Vec::new();
        while let Some(row) = rows.next()? {
            steps.push(Step {
                sequence: Sequence(unsigned(row.get(0)?)),
                at_millis: unsigned(row.get(1)?),
                what: serde_json::from_str(
                    row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?,
                )?,
            });
        }
        Ok(steps)
    }
}

fn add(change: &Connection, thread: ThreadId, steps: &[What], now: u64) -> Result<()> {
    let mut insert = change.prepare_cached(
        "INSERT INTO steps (thread, sequence, at, what)
         SELECT ?1, coalesce(max(sequence), 0) + 1, ?2, ?3 FROM steps WHERE thread = ?1",
    )?;
    for step in steps {
        insert.execute(params![thread.0, signed(now), serde_json::to_string(step)?])?;
    }
    change.execute(
        "UPDATE threads SET changed_at = ?2 WHERE id = ?1",
        params![thread.0, signed(now)],
    )?;
    Ok(())
}

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

fn millis(span: Duration) -> u64 {
    u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
}

/// SQLite has signed numbers only. Times and sequences never reach the limit.
fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

fn about(id: ProjectId, name: String, folder: &Path) -> Project {
    Project {
        id,
        name,
        folder: folder.display().to_string(),
        repository: folder.join(".git").exists(),
    }
}

pub fn now() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or_default()
}
