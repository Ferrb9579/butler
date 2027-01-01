//! Durable conversation records. The workspace binding is validated on reopen.

use crate::RealPath;
use crate::{places::Place, scratch::ScratchWorkspaces};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const RECORD_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Workspace {
    Scratch,
    Local(PathBuf),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Conversation {
    pub id: Uuid,
    pub workspace: Workspace,
    pub prompt: String,
    pub reply: String,
    #[serde(default)]
    pub follow_ups: Vec<Exchange>,
    /// A folder of the thread's own, in place of the project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<PathBuf>,
}

impl Conversation {
    /// Where a project's thread works. Scratch threads have a folder that
    /// only the store can find.
    pub fn checkout(&self) -> Option<&Path> {
        match &self.workspace {
            Workspace::Scratch => None,
            Workspace::Local(root) => Some(self.worktree.as_deref().unwrap_or(root)),
        }
    }
}

// Both record versions retain [version, { conversation fields ... }]. An
// optional, flattened display title keeps the public transcript type intact
// and lets older readers continue loading records written by this version.
#[derive(Debug, Deserialize, Serialize)]
struct StoredConversation {
    #[serde(flatten)]
    conversation: Conversation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created_at_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    archived_at_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    archive_version: Option<Uuid>,
}

impl StoredConversation {
    fn display_title(&self) -> String {
        if let Some(title) = self
            .title
            .as_deref()
            .map(trim_title)
            .filter(|title| !title.is_empty())
        {
            return title.to_owned();
        }
        self.conversation
            .prompt
            .trim()
            .lines()
            .next()
            .unwrap_or("New thread")
            .chars()
            .take(72)
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Exchange {
    pub prompt: String,
    pub reply: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThreadSummary {
    pub id: Uuid,
    pub title: String,
}

/// A persisted thread and its stable workspace binding.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecentThread {
    pub summary: ThreadSummary,
    pub workspace: Workspace,
}

/// One thread as the sidebar shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListedThread {
    pub summary: ThreadSummary,
    pub workspace: Workspace,
    pub changed_at_millis: u64,
    pub place: Place,
}

/// Archive metadata and its binding, available without opening a project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchivedThread {
    pub thread: RecentThread,
    pub archived_at_millis: u64,
    /// Older record versions did not capture an original creation time.
    pub created_at_millis: Option<u64>,
    archive_version: Option<Uuid>,
}

impl ArchivedThread {
    fn from_record(stored: &StoredConversation) -> Option<Self> {
        Some(Self {
            thread: RecentThread {
                summary: ThreadSummary {
                    id: stored.conversation.id,
                    title: stored.display_title(),
                },
                workspace: stored.conversation.workspace.clone(),
            },
            archived_at_millis: stored.archived_at_millis?,
            created_at_millis: stored.created_at_millis,
            archive_version: stored.archive_version,
        })
    }
}

enum ArchiveExpectation<'a> {
    Any,
    Version(Uuid),
    Listed(&'a ArchivedThread),
}

/// A short-lived Undo can only restore the exact archive operation from
/// which it was created, even if a thread is restored and rearchived in the
/// same millisecond. This receipt does not authorize deleting anything.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchiveReceipt {
    pub id: Uuid,
    pub workspace: Workspace,
    version: Uuid,
}

#[derive(Clone, Debug)]
pub struct ThreadStore {
    state: PathBuf,
}

impl ThreadStore {
    pub fn new(state: impl Into<PathBuf>) -> Self {
        Self {
            state: state.into(),
        }
    }

    /// Store the first exchange once. Never overwrite later replies on retries.
    pub fn save(&self, turn: &Conversation) -> io::Result<()> {
        validate(turn)?;
        if !turn.follow_ups.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use append for subsequent exchanges.",
            ));
        }
        self.workspace_directory(turn)?;
        let _lock = self.lock(turn.id)?;
        if let Some(saved) = self.load(turn.id)? {
            return if saved.workspace == turn.workspace
                && saved.prompt == turn.prompt
                && saved.reply == turn.reply
            {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Thread already stores a different first exchange.",
                ))
            };
        }
        // load() intentionally hides tombstones, but a retry must not
        // resurrect a conversation after deletion in another window.
        match fs::symlink_metadata(self.record(turn.id)) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Thread was deleted.",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.write(&StoredConversation {
            conversation: turn.clone(),
            title: None,
            created_at_millis: Some(epoch_millis(SystemTime::now())?),
            archived_at_millis: None,
            archive_version: None,
        })
    }

    /// Rename a saved thread in its exact workspace without altering its
    /// transcript. The title shares the record transaction and lock used by
    /// append, so concurrent message writes cannot discard the rename.
    pub fn rename(&self, id: Uuid, workspace: &Workspace, title: &str) -> io::Result<()> {
        self.set_title(id, workspace, title, true)
    }

    /// Give a thread a generated title, unless it was named meanwhile.
    pub fn suggest_title(&self, id: Uuid, workspace: &Workspace, title: &str) -> io::Result<()> {
        self.set_title(id, workspace, title, false)
    }

    fn set_title(
        &self,
        id: Uuid,
        workspace: &Workspace,
        title: &str,
        replace: bool,
    ) -> io::Result<()> {
        let title = trim_title(title);
        if title.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Thread title cannot be empty",
            ));
        }
        let _lock = self.lock(id)?;
        let mut stored = self
            .load_record(id)?
            .filter(|record| &record.conversation.workspace == workspace)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Thread not found in this workspace.",
                )
            })?;
        self.workspace_directory(&stored.conversation)?;
        if stored.display_title() == title || !replace && stored.title.is_some() {
            return Ok(());
        }
        stored.title = Some(title.to_owned());
        self.write(&stored)
    }

    /// Move one thread between active history and the archive. Workspace
    /// identity is required even if the project folder has since disappeared.
    /// An identical retry neither changes the archive timestamp nor bumps
    /// recent activity in the restored workspace.
    pub fn set_archived(&self, id: Uuid, workspace: &Workspace, archived: bool) -> io::Result<()> {
        self.change_archive(id, workspace, archived, ArchiveExpectation::Any)
            .map(|_| ())
    }

    /// The receipt exists only for a new archive, not an idempotent retry.
    pub fn archive_with_undo(
        &self,
        id: Uuid,
        workspace: &Workspace,
    ) -> io::Result<Option<ArchiveReceipt>> {
        self.change_archive(id, workspace, true, ArchiveExpectation::Any)
    }

    pub fn undo_archive(&self, receipt: &ArchiveReceipt) -> io::Result<()> {
        self.change_archive(
            receipt.id,
            &receipt.workspace,
            false,
            ArchiveExpectation::Version(receipt.version),
        )
        .map(|_| ())
    }

    /// Restore only the archive shown in the settings list. A stale row must
    /// not re-open a later archive from another window using the same profile.
    pub fn restore_archived_snapshot(&self, row: &ArchivedThread) -> io::Result<()> {
        self.change_archive(
            row.thread.summary.id,
            &row.thread.workspace,
            false,
            ArchiveExpectation::Listed(row),
        )
        .map(|_| ())
    }

    /// Permanently remove the exact archived conversation the user confirmed.
    /// A transcript-free tombstone blocks delayed initial writes at the old ID.
    /// This does not remove any worktree, project files, or provider session.
    pub fn delete_archived_snapshot(&self, row: &ArchivedThread) -> io::Result<()> {
        let id = row.thread.summary.id;
        let _lock = self.lock(id)?;
        let current = self
            .load_record(id)?
            .filter(|record| record.conversation.workspace == row.thread.workspace)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Thread not found in this workspace.",
                )
            })?;
        if ArchivedThread::from_record(&current).as_ref() != Some(row) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "This archive has already been restored or replaced.",
            ));
        }
        let tombstone = serde_json::to_vec(&(3_u8, id)).map_err(io::Error::other)?;
        self.replace_record(id, &tombstone, None)
    }

    fn change_archive(
        &self,
        id: Uuid,
        workspace: &Workspace,
        archived: bool,
        expectation: ArchiveExpectation<'_>,
    ) -> io::Result<Option<ArchiveReceipt>> {
        let _lock = self.lock(id)?;
        let mut stored = self
            .load_record(id)?
            .filter(|record| &record.conversation.workspace == workspace)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "Thread not found in this workspace.",
                )
            })?;
        let matches = match expectation {
            ArchiveExpectation::Any => true,
            ArchiveExpectation::Version(version) => {
                stored.archived_at_millis.is_some() && stored.archive_version == Some(version)
            }
            ArchiveExpectation::Listed(row) => {
                ArchivedThread::from_record(&stored).as_ref() == Some(row)
            }
        };
        if !matches {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "This archive has already been restored or replaced.",
            ));
        }
        if stored.archived_at_millis.is_some() == archived {
            return Ok(None);
        }
        let modified = fs::metadata(self.record(id))?.modified()?;
        let receipt = if archived {
            let version = Uuid::new_v4();
            stored.archived_at_millis = Some(epoch_millis(SystemTime::now())?);
            stored.archive_version = Some(version);
            Some(ArchiveReceipt {
                id,
                workspace: workspace.clone(),
                version,
            })
        } else {
            stored.archived_at_millis = None;
            stored.archive_version = None;
            None
        };
        self.write_preserving_modified(&stored, Some(modified))?;
        Ok(receipt)
    }

    /// Return exact workspace-scoped archived threads, newest archived first
    /// with the same stable descending ID tie break as the reference.
    pub fn archived(&self, workspaces: &[Workspace]) -> io::Result<Vec<ArchivedThread>> {
        if workspaces.is_empty() {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        for (_, id) in self.listed_records()? {
            match self.load_record(id) {
                Ok(Some(stored)) if workspaces.contains(&stored.conversation.workspace) => {
                    if let Some(row) = ArchivedThread::from_record(&stored) {
                        result.push(row);
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
                Err(error) => return Err(error),
            }
        }
        result.sort_unstable_by_key(|item| {
            std::cmp::Reverse((item.archived_at_millis, item.thread.summary.id))
        });
        Ok(result)
    }

    /// Append against the transcript the caller saw. Identical retries do not duplicate replies.
    pub fn append(&self, expected: &Conversation, exchange: Exchange) -> io::Result<Conversation> {
        let _lock = self.lock(expected.id)?;
        let mut stored = self.load_record(expected.id)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Conversation no longer exists.")
        })?;
        let saved = &mut stored.conversation;
        self.workspace_directory(saved)?;
        let index = expected.follow_ups.len();
        let same_prefix = saved.workspace == expected.workspace
            && saved.prompt == expected.prompt
            && saved.reply == expected.reply
            && saved.follow_ups.starts_with(&expected.follow_ups);
        if same_prefix && saved.follow_ups.get(index) == Some(&exchange) {
            return Ok(stored.conversation);
        }
        if !same_prefix || saved.follow_ups.len() != index {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Conversation has moved on. Reopen it before sending.",
            ));
        }
        saved.follow_ups.push(exchange);
        validate(saved)?;
        self.write(&stored)?;
        Ok(stored.conversation)
    }

    /// Drop everything from exchange `keep` on. The first one always stays.
    pub fn rewind(&self, expected: &Conversation, keep: usize) -> io::Result<Conversation> {
        let _lock = self.lock(expected.id)?;
        let mut stored = self.load_record(expected.id)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Conversation no longer exists.")
        })?;
        if stored.conversation.follow_ups.len() != expected.follow_ups.len() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Conversation has moved on. Reopen it before editing.",
            ));
        }
        stored
            .conversation
            .follow_ups
            .truncate(keep.saturating_sub(1));
        self.write(&stored)?;
        Ok(stored.conversation)
    }

    /// The worktree of the project's thread that changed last. Pinned T3
    /// resolvePreviousWorktreeSeed.
    pub fn latest_worktree(&self, project: &Path) -> io::Result<Option<PathBuf>> {
        let mut threads = self.listed(&[Workspace::Local(project.to_owned())])?;
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.changed_at_millis));
        for thread in threads {
            let tree = self
                .load_active(thread.summary.id)?
                .and_then(|turn| turn.worktree)
                .filter(|tree| tree.is_dir() && !crate::remote::is_remote(tree));
            if tree.is_some() {
                return Ok(tree);
            }
        }
        Ok(None)
    }

    /// Whether any saved thread, archived or not, works in this folder.
    pub fn uses_worktree(&self, path: &Path) -> io::Result<bool> {
        for (_, id) in self.listed_records()? {
            match self.load_record(id) {
                Ok(Some(stored)) if stored.conversation.worktree.as_deref() == Some(path) => {
                    return Ok(true);
                }
                Ok(_) => {}
                // It could be this one, so its folder is kept.
                Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(true),
                Err(error) => return Err(error),
            }
        }
        Ok(false)
    }

    /// Point a thread back at its project after its worktree is gone.
    pub fn leave_worktree(&self, id: Uuid) -> io::Result<()> {
        let _lock = self.lock(id)?;
        let Some(mut stored) = self.load_record(id)? else {
            return Ok(());
        };
        if stored.conversation.worktree.take().is_none() {
            return Ok(());
        }
        let modified = fs::metadata(self.record(id))?.modified()?;
        self.write_preserving_modified(&stored, Some(modified))
    }

    /// Store the answer once its turn ends. An exchange is saved before the
    /// agent replies, so a crash cannot lose the message that was sent.
    pub fn set_reply(&self, id: Uuid, exchange: usize, reply: &str) -> io::Result<Conversation> {
        let _lock = self.lock(id)?;
        let mut stored = self.load_record(id)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "Conversation no longer exists.")
        })?;
        let conversation = &mut stored.conversation;
        let saved = match exchange.checked_sub(1) {
            None => Some(&mut conversation.reply),
            Some(index) => conversation
                .follow_ups
                .get_mut(index)
                .map(|exchange| &mut exchange.reply),
        };
        let saved = saved
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Message no longer exists."))?;
        if saved != reply {
            reply.clone_into(saved);
            self.write(&stored)?;
        }
        Ok(stored.conversation)
    }

    pub(crate) fn state(&self) -> &Path {
        &self.state
    }

    pub(crate) fn lock(&self, id: Uuid) -> io::Result<File> {
        let folder = self.folder();
        fs::create_dir_all(&folder)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(folder.join(format!("{id}.lock")))?;
        lock.lock()?;
        Ok(lock)
    }

    fn write(&self, stored: &StoredConversation) -> io::Result<()> {
        self.write_preserving_modified(stored, None)
    }

    fn write_preserving_modified(
        &self,
        stored: &StoredConversation,
        modified: Option<SystemTime>,
    ) -> io::Result<()> {
        let data = serde_json::to_vec(&(2_u8, stored)).map_err(io::Error::other)?;
        if data.len() as u64 > RECORD_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Thread record is too large.",
            ));
        }
        self.replace_record(stored.conversation.id, &data, modified)
    }

    fn replace_record(
        &self,
        id: Uuid,
        data: &[u8],
        modified: Option<SystemTime>,
    ) -> io::Result<()> {
        let folder = self.folder();
        let target = self.record(id);
        let tmp = folder.join(format!(".turn-{}", Uuid::new_v4()));
        let outcome = (|| {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            file.write_all(data)?;
            if let Some(modified) = modified {
                file.set_modified(modified)?;
            }
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, target)?;
            #[cfg(unix)]
            File::open(&folder)?.sync_all()?;
            Ok(())
        })();
        if outcome.is_err() {
            let _ = fs::remove_file(tmp);
        }
        outcome
    }

    pub fn load(&self, id: Uuid) -> io::Result<Option<Conversation>> {
        self.load_record(id)
            .map(|record| record.map(|stored| stored.conversation))
    }

    pub fn load_active(&self, id: Uuid) -> io::Result<Option<Conversation>> {
        self.load_record(id).map(|record| {
            record
                .filter(|stored| stored.archived_at_millis.is_none())
                .map(|stored| stored.conversation)
        })
    }

    fn load_record(&self, id: Uuid) -> io::Result<Option<StoredConversation>> {
        let file = match File::open(self.record(id)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(RECORD_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > RECORD_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Thread record is too large.",
            ));
        }
        let (version, stored): (u8, StoredConversation) = match serde_json::from_slice(&data) {
            Ok(record) => record,
            Err(_) if serde_json::from_slice::<(u8, Uuid)>(&data).ok() == Some((3, id)) => {
                return Ok(None);
            }
            Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
        };
        let turn = &stored.conversation;
        if !(version == 2 || (version == 1 && turn.follow_ups.is_empty())) || turn.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unrecognized thread record.",
            ));
        }
        validate(turn).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(Some(stored))
    }

    fn listed_records(&self) -> io::Result<Vec<(SystemTime, Uuid)>> {
        let records = match fs::read_dir(self.folder()) {
            Ok(records) => records,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut files = Vec::new();
        for entry in records.filter_map(Result::ok) {
            if !entry.file_type().is_ok_and(|k| k.is_file()) {
                continue;
            }
            let filename = entry.file_name();
            let Some(id) = filename
                .to_str()
                .and_then(|value| value.strip_suffix(".json"))
                .and_then(|value| Uuid::parse_str(value).ok())
            else {
                continue;
            };
            let modified = entry.metadata()?.modified()?;
            files.push((modified, id));
        }
        Ok(files)
    }

    pub fn history(&self, workspace: &Workspace) -> io::Result<Vec<ThreadSummary>> {
        let mut files = self.listed_records()?;
        files.sort_unstable_by(|a, b| b.cmp(a));
        let mut list = Vec::new();
        for (_, id) in files {
            match self.load_record(id) {
                Ok(Some(stored))
                    if stored.archived_at_millis.is_none()
                        && &stored.conversation.workspace == workspace =>
                {
                    list.push(ThreadSummary {
                        id,
                        title: stored.display_title(),
                    });
                    if list.len() == 50 {
                        break;
                    }
                }
                // Ignore a file that disappeared concurrently or a damaged record.
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
                Err(e) => return Err(e),
            }
        }
        Ok(list)
    }

    /// Every active thread of these workspaces, latest change first.
    pub fn listed(&self, workspaces: &[Workspace]) -> io::Result<Vec<ListedThread>> {
        // A damaged file loses the arrangement, never the threads.
        let places = self.places().unwrap_or_default();
        let mut files = self.listed_records()?;
        files.sort_unstable_by(|a, b| b.cmp(a));
        let mut list = Vec::new();
        for (changed, id) in files {
            match self.load_record(id) {
                Ok(Some(stored))
                    if stored.archived_at_millis.is_none()
                        && workspaces.contains(&stored.conversation.workspace) =>
                {
                    list.push(ListedThread {
                        summary: ThreadSummary {
                            id,
                            title: stored.display_title(),
                        },
                        workspace: stored.conversation.workspace,
                        changed_at_millis: epoch_millis(changed)?,
                        place: places.get(&id).copied().unwrap_or_default(),
                    });
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
                Err(error) => return Err(error),
            }
        }
        Ok(list)
    }

    fn opened_marker(&self, id: Uuid) -> PathBuf {
        self.state.join("thread-recent-use").join(id.to_string())
    }

    /// Opening a saved thread updates recency without rewriting its transcript.
    pub fn mark_opened(&self, id: Uuid) -> io::Result<()> {
        let path = self.opened_marker(id);
        fs::create_dir_all(self.state.join("thread-recent-use"))?;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?
            .set_modified(SystemTime::now())
    }

    /// T3's "recent" means the latest of writing and opening, across the
    /// available workspaces, excluding the thread already open.
    pub fn recent(
        &self,
        workspaces: &[Workspace],
        current: Option<Uuid>,
        limit: usize,
    ) -> io::Result<Vec<RecentThread>> {
        if limit == 0 || workspaces.is_empty() {
            return Ok(Vec::new());
        }
        let mut files = self.listed_records()?;
        files.retain(|(_, id)| Some(*id) != current);
        for (written, id) in &mut files {
            if let Ok(opened) =
                fs::metadata(self.opened_marker(*id)).and_then(|data| data.modified())
            {
                *written = (*written).max(opened);
            }
        }
        files.sort_unstable_by(|a, b| b.cmp(a));
        let mut list = Vec::new();
        for (_, id) in files {
            match self.load_record(id) {
                Ok(Some(stored))
                    if stored.archived_at_millis.is_none()
                        && workspaces.contains(&stored.conversation.workspace) =>
                {
                    let summary = ThreadSummary {
                        id,
                        title: stored.display_title(),
                    };
                    list.push(RecentThread {
                        summary,
                        workspace: stored.conversation.workspace,
                    });
                    if list.len() == limit {
                        break;
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
                Err(error) => return Err(error),
            }
        }
        Ok(list)
    }

    pub fn workspace_directory(&self, turn: &Conversation) -> io::Result<PathBuf> {
        match &turn.workspace {
            Workspace::Scratch => ScratchWorkspaces::new(&self.state)
                .reopen(turn.id)?
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        "No scratch folder for this thread.",
                    )
                }),
            Workspace::Local(project) => {
                let path = turn.worktree.as_ref().unwrap_or(project);
                if path.real_path()? != *path || !path.is_dir() {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Project directory has changed.",
                    ))
                } else {
                    Ok(path.clone())
                }
            }
        }
    }

    fn folder(&self) -> PathBuf {
        self.state.join("threads")
    }

    fn record(&self, id: Uuid) -> PathBuf {
        self.folder().join(format!("{id}.json"))
    }
}

fn epoch_millis(time: SystemTime) -> io::Result<u64> {
    let milliseconds = time
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    u64::try_from(milliseconds).map_err(io::Error::other)
}

// ECMAScript trim(), including BOM and excluding NEXT LINE, which Rust's
// Unicode whitespace otherwise treats differently.
fn trim_title(title: &str) -> &str {
    title.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

fn validate(turn: &Conversation) -> io::Result<()> {
    if turn.id.is_nil()
        || turn.prompt.trim().is_empty()
        || turn
            .follow_ups
            .iter()
            .any(|exchange| exchange.prompt.trim().is_empty())
        || matches!(&turn.workspace, Workspace::Local(path) if !Path::new(path).is_absolute())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Incomplete conversation.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-threads-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn archive_is_scoped_reversible_and_does_not_touch_activity_or_transcript() {
        use std::time::Duration;
        let tmp = Temp::new();
        let folder = tmp.0.join("checkout");
        fs::create_dir(&folder).unwrap();
        let state = tmp.0.join("profile");
        let store = ThreadStore::new(&state);
        let thread = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Local(folder.clone()),
            prompt: "Archived fixture".into(),
            reply: "Keep this reply verbatim.".into(),
            follow_ups: vec![],
            worktree: None,
        };
        store.save(&thread).unwrap();
        store
            .rename(thread.id, &thread.workspace, "A saved name")
            .unwrap();
        let path = store.record(thread.id);
        let activity = UNIX_EPOCH + Duration::from_secs(10_000);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(activity)
            .unwrap();
        let original = fs::read(&path).unwrap();
        assert_eq!(
            store
                .set_archived(thread.id, &Workspace::Scratch, true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound,
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        store
            .set_archived(thread.id, &thread.workspace, true)
            .unwrap();
        let archived = fs::read(&path).unwrap();
        store
            .set_archived(thread.id, &thread.workspace, true)
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), archived);
        let reopened = ThreadStore::new(&state);
        assert_eq!(reopened.load(thread.id).unwrap(), Some(thread.clone()));
        assert!(reopened.history(&thread.workspace).unwrap().is_empty());
        let only = std::slice::from_ref(&thread.workspace);
        assert!(reopened.recent(only, None, 5).unwrap().is_empty());
        assert!(reopened.archived(&[Workspace::Scratch]).unwrap().is_empty());
        let rows = reopened.archived(only).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].thread.summary.title, "A saved name");
        assert_eq!(rows[0].thread.workspace, thread.workspace);
        assert!(rows[0].created_at_millis.unwrap() <= rows[0].archived_at_millis);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), activity);
        // Archive lists are profile data. Restoring does not touch the project
        // or refuse to reveal the record merely because the checkout was moved.
        fs::remove_dir(&folder).unwrap();
        reopened
            .set_archived(thread.id, &thread.workspace, false)
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), activity);
        assert!(reopened.archived(only).unwrap().is_empty());
        assert_eq!(
            reopened.history(&thread.workspace).unwrap()[0].id,
            thread.id
        );
    }

    #[test]
    fn deleting_only_the_confirmed_archive_blocks_stale_writes_and_keeps_project_files() {
        let tmp = Temp::new();
        let folder = tmp.0.join("project");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("keep.txt");
        fs::write(&path, b"unchanged").unwrap();
        let state = tmp.0.join("profile");
        let store = ThreadStore::new(&state);
        let thread = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Local(folder),
            prompt: "Private fixture prompt".into(),
            reply: "Private fixture reply".into(),
            follow_ups: vec![],
            worktree: None,
        };
        let other = Conversation {
            id: Uuid::new_v4(),
            ..thread.clone()
        };
        store.save(&thread).unwrap();
        store.save(&other).unwrap();
        let workspace = std::slice::from_ref(&thread.workspace);
        store
            .archive_with_undo(thread.id, &thread.workspace)
            .unwrap();
        let stale = store.archived(workspace).unwrap().remove(0);
        store.restore_archived_snapshot(&stale).unwrap();
        assert!(store.delete_archived_snapshot(&stale).is_err());
        assert_eq!(store.load_active(thread.id).unwrap(), Some(thread.clone()));
        let receipt = store
            .archive_with_undo(thread.id, &thread.workspace)
            .unwrap()
            .unwrap();
        let current = store.archived(workspace).unwrap().remove(0);
        assert!(store.delete_archived_snapshot(&stale).is_err());
        store.delete_archived_snapshot(&current).unwrap();
        let reopened = ThreadStore::new(&state);
        assert_eq!(reopened.load(thread.id).unwrap(), None);
        assert_eq!(reopened.load_active(thread.id).unwrap(), None);
        assert!(reopened.archived(workspace).unwrap().is_empty());
        assert!(reopened.save(&thread).is_err());
        assert!(reopened.undo_archive(&receipt).is_err());
        assert!(
            reopened
                .append(
                    &thread,
                    Exchange {
                        prompt: "Retry".into(),
                        reply: "Not saved".into()
                    }
                )
                .is_err()
        );
        assert_eq!(reopened.load(other.id).unwrap(), Some(other));
        assert_eq!(fs::read(path).unwrap(), b"unchanged");
        let recorded: (u8, Uuid) =
            serde_json::from_slice(&fs::read(reopened.record(thread.id)).unwrap()).unwrap();
        assert_eq!(recorded, (3, thread.id));
    }

    #[test]
    fn undo_token_cannot_restore_an_archive_that_was_replaced() {
        let tmp = Temp::new();
        let root = tmp.0.join("root");
        fs::create_dir(&root).unwrap();
        let workspace = Workspace::Local(root);
        let store = ThreadStore::new(tmp.0.join("profile"));
        let original = Conversation {
            id: Uuid::new_v4(),
            workspace: workspace.clone(),
            prompt: "Keep source history".into(),
            reply: "Keep exact bytes".into(),
            follow_ups: vec![],
            worktree: None,
        };
        store.save(&original).unwrap();
        let before = fs::read(store.record(original.id)).unwrap();
        let prior = store
            .archive_with_undo(original.id, &workspace)
            .unwrap()
            .unwrap();
        assert!(
            store
                .archive_with_undo(original.id, &workspace)
                .unwrap()
                .is_none()
        );
        let old_row = store
            .archived(std::slice::from_ref(&workspace))
            .unwrap()
            .remove(0);
        store.set_archived(original.id, &workspace, false).unwrap();
        let latest = store
            .archive_with_undo(original.id, &workspace)
            .unwrap()
            .unwrap();
        assert_ne!(prior, latest);
        assert_eq!(
            store
                .restore_archived_snapshot(&old_row)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists,
        );
        assert_eq!(
            store.undo_archive(&prior).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(store.load_active(original.id).unwrap(), None);
        store.undo_archive(&latest).unwrap();
        assert_eq!(
            store.undo_archive(&latest).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(store.record(original.id)).unwrap(), before);
        assert_eq!(store.load_active(original.id).unwrap(), Some(original));
    }

    #[test]
    fn older_json_records_archive_without_inventing_creation_time() {
        let tmp = Temp::new();
        let store = ThreadStore::new(tmp.0.join("legacy-profile"));
        fs::create_dir_all(store.folder()).unwrap();
        let records = [Uuid::from_u128(8), Uuid::from_u128(7), Uuid::from_u128(9)];
        for (id, ts) in records.into_iter().zip([1_u64, 2, 2]) {
            let record = serde_json::json!([1, {
                "id": id,
                "workspace": "Scratch",
                "prompt": "Old session",
                "reply": "Old reply",
            }]);
            fs::write(store.record(id), serde_json::to_vec(&record).unwrap()).unwrap();
            let mut loaded = store.load_record(id).unwrap().unwrap();
            assert_eq!(loaded.created_at_millis, None);
            loaded.archived_at_millis = Some(ts);
            store.write(&loaded).unwrap();
        }
        let archive = store.archived(&[Workspace::Scratch]).unwrap();
        assert_eq!(
            archive
                .iter()
                .map(|row| row.thread.summary.id)
                .collect::<Vec<_>>(),
            [records[2], records[1], records[0]],
        );
        assert!(archive.iter().all(|row| row.created_at_millis.is_none()));
    }

    #[test]
    fn recent_threads_honor_opening_and_writing_then_exclude_hidden_workspaces() {
        use std::time::{Duration, UNIX_EPOCH};
        let tmp = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-recent-{}", Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let alpha = tmp.join("alpha");
        let beta = tmp.join("beta");
        let hidden = tmp.join("hidden");
        for folder in [&alpha, &beta, &hidden] {
            fs::create_dir(folder).unwrap();
        }
        let store = ThreadStore::new(tmp.join("profile"));
        let make = |title: &str, folder: PathBuf, time| {
            let id = Uuid::new_v4();
            store
                .save(&Conversation {
                    id,
                    workspace: Workspace::Local(folder),
                    prompt: title.into(),
                    reply: "Fixture reply".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
            File::options()
                .write(true)
                .open(store.record(id))
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(time))
                .unwrap();
            id
        };
        let old = make("Older saved thread", alpha.clone(), 1_000);
        let newer = make("Newer written thread", beta.clone(), 2_000);
        let hidden_id = make("Unregistered", hidden, 3_000);
        let workspace_filter = [Workspace::Local(alpha), Workspace::Local(beta)];
        store.mark_opened(old).unwrap();
        store.mark_opened(hidden_id).unwrap();
        let list = store.recent(&workspace_filter, None, 12).unwrap();
        assert_eq!(
            list.iter().map(|row| row.summary.id).collect::<Vec<_>>(),
            [old, newer]
        );
        assert_eq!(
            store.recent(&workspace_filter, Some(old), 1).unwrap()[0]
                .summary
                .id,
            newer
        );
        assert_eq!(store.load(old).unwrap().unwrap().reply, "Fixture reply");
        assert!(store.recent(&workspace_filter, None, 0).unwrap().is_empty());
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn scratch_roundtrip_reuses_directory_without_rewriting_a_turn() {
        let tmp = Temp::new();
        let state = tmp.0.join("profile");
        let store = ThreadStore::new(&state);
        let mut turn = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Scratch,
            prompt: "Quoted: «bonjour»\nSecond line".into(),
            reply: "Offline result".into(),
            follow_ups: vec![],
            worktree: None,
        };
        assert!(store.save(&turn).is_err()); // draft has not claimed a directory
        assert_eq!(store.load(turn.id).unwrap(), None);
        let folder = ScratchWorkspaces::new(&state)
            .prepare(turn.id, "2026-11-24", &turn.prompt)
            .unwrap();
        store.save(&turn).unwrap();
        let reopened = ThreadStore::new(&state);
        assert_eq!(reopened.load(turn.id).unwrap(), Some(turn.clone()));
        assert_eq!(
            reopened.history(&Workspace::Scratch).unwrap(),
            [ThreadSummary {
                id: turn.id,
                title: "Quoted: «bonjour»".into(),
            }]
        );
        assert_eq!(reopened.workspace_directory(&turn).unwrap(), folder);
        reopened.save(&turn).unwrap();
        turn.reply = "A different reply".into();
        assert_eq!(
            reopened.save(&turn).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn migrates_v1_and_serializes_follow_ups_without_losing_prior_messages() {
        let tmp = Temp::new();
        let project = tmp.0.join("project");
        fs::create_dir(&project).unwrap();
        let store = ThreadStore::new(tmp.0.join("profile"));
        fs::create_dir_all(store.folder()).unwrap();
        let id = Uuid::new_v4();
        let workspace = Workspace::Local(project.real_path().unwrap());
        let legacy = serde_json::json!([1, {
            "id": id, "workspace": workspace, "prompt": "First", "reply": "Original reply",
        }]);
        fs::write(store.record(id), serde_json::to_vec(&legacy).unwrap()).unwrap();
        let original = store.load(id).unwrap().unwrap();
        assert!(original.follow_ups.is_empty());
        let second = Exchange {
            prompt: "Second".into(),
            reply: "New reply".into(),
        };
        let updated = store.append(&original, second.clone()).unwrap();
        assert_eq!(updated.follow_ups, [second.clone()]);
        assert_eq!(store.append(&original, second).unwrap(), updated);
        let third = Exchange {
            prompt: "Third".into(),
            reply: "Third reply".into(),
        };
        assert_eq!(
            store.append(&original, third.clone()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(store.load(id).unwrap().unwrap(), updated);
        let latest = store.append(&updated, third).unwrap();
        store.save(&original).unwrap();
        assert_eq!(store.load(id).unwrap(), Some(latest));
        assert!(fs::read_dir(project).unwrap().next().is_none());
    }

    #[test]
    fn renames_legacy_records_without_changing_the_transcript() {
        let tmp = Temp::new();
        let project = tmp.0.join("project");
        fs::create_dir(&project).unwrap();
        let workspace = Workspace::Local(project.real_path().unwrap());
        let store = ThreadStore::new(tmp.0.join("profile"));
        fs::create_dir_all(store.folder()).unwrap();

        for version in [1, 2] {
            let id = Uuid::new_v4();
            let old_second = Exchange {
                prompt: "Second".into(),
                reply: "Second reply".into(),
            };
            let mut legacy = serde_json::json!([version, {
                "id": id, "workspace": workspace, "prompt": "Untouched original\nMore", "reply": "First reply"
            }]);
            if version == 2 {
                legacy[1]["follow_ups"] = serde_json::json!([old_second]);
            }
            let old_record = serde_json::to_vec(&legacy).unwrap();
            fs::write(store.record(id), &old_record).unwrap();
            let before = store.load(id).unwrap().unwrap();
            let assert_title = |title: &str| {
                let history = store.history(&workspace).unwrap();
                assert_eq!(
                    history.iter().find(|item| item.id == id).unwrap().title,
                    title
                );
            };
            assert_title("Untouched original");
            store
                .rename(id, &workspace, "   Untouched original  ")
                .unwrap();
            assert_eq!(fs::read(store.record(id)).unwrap(), old_record);

            assert_eq!(
                store
                    .rename(id, &Workspace::Scratch, "Foreign")
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::NotFound
            );
            let blank = store.rename(id, &workspace, " \u{feff}\t").unwrap_err();
            assert_eq!(blank.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(blank.to_string(), "Thread title cannot be empty");
            assert_eq!(fs::read(store.record(id)).unwrap(), old_record);

            let title = "Independent title 🦋".repeat(5);
            store
                .rename(id, &workspace, &format!("\u{feff} {title}\u{a0}"))
                .unwrap();
            assert_eq!(store.load(id).unwrap(), Some(before.clone()));
            assert_title(&title); // Not limited to the default 72-character teaser.
            let renamed = fs::read(store.record(id)).unwrap();
            let compatible: (u8, Conversation) = serde_json::from_slice(&renamed).unwrap();
            assert_eq!(compatible, (2, before.clone()));
            let metadata: serde_json::Value = serde_json::from_slice(&renamed).unwrap();
            assert_eq!(metadata[1]["title"], title);

            store
                .rename(id, &workspace, &format!("  {title}  "))
                .unwrap();
            assert_eq!(fs::read(store.record(id)).unwrap(), renamed);
            if version == 1 {
                store.save(&before).unwrap();
                assert_eq!(fs::read(store.record(id)).unwrap(), renamed);
            }
            let after = store
                .append(
                    &before,
                    Exchange {
                        prompt: "Another exchange".into(),
                        reply: "Another reply".into(),
                    },
                )
                .unwrap();
            assert_eq!(after.prompt, before.prompt);
            assert_eq!(after.reply, before.reply);
            assert!(after.follow_ups.starts_with(&before.follow_ups));
            assert_eq!(after.follow_ups.len(), before.follow_ups.len() + 1);
            assert_title(&title);
            assert!(
                !store
                    .history(&Workspace::Scratch)
                    .unwrap()
                    .iter()
                    .any(|item| item.id == id)
            );
        }
    }

    #[test]
    fn concurrent_rename_and_append_retain_both_changes() {
        let tmp = Temp::new();
        let project = tmp.0.join("project");
        fs::create_dir(&project).unwrap();
        let workspace = Workspace::Local(project.real_path().unwrap());
        let store = ThreadStore::new(tmp.0.join("profile"));
        let original = Conversation {
            id: Uuid::new_v4(),
            workspace: workspace.clone(),
            prompt: "Original".into(),
            reply: "Original reply".into(),
            follow_ups: vec![],
            worktree: None,
        };
        store.save(&original).unwrap();
        let step = Exchange {
            prompt: "Following".into(),
            reply: "Following reply".into(),
        };
        let starting = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let rename = scope.spawn(|| {
                starting.wait();
                store.rename(original.id, &workspace, "My title").unwrap();
            });
            starting.wait();
            store.append(&original, step.clone()).unwrap();
            rename.join().unwrap();
        });
        assert_eq!(store.load(original.id).unwrap().unwrap().follow_ups, [step]);
        assert_eq!(store.history(&workspace).unwrap()[0].title, "My title");
    }

    #[test]
    fn named_project_uses_its_existing_folder_read_only() {
        let tmp = Temp::new();
        let root = tmp.0.join("project");
        fs::create_dir(&root).unwrap();
        let state = tmp.0.join("profile");
        let store = ThreadStore::new(&state);
        let turn = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Local(root.real_path().unwrap()),
            prompt: "First".into(),
            reply: "Second".into(),
            follow_ups: vec![],
            worktree: None,
        };
        store.save(&turn).unwrap();
        assert!(store.history(&Workspace::Scratch).unwrap().is_empty());
        assert_eq!(store.history(&turn.workspace).unwrap()[0].id, turn.id);
        assert_eq!(store.load(turn.id).unwrap(), Some(turn));
        assert!(!state.join("scratch").exists());
        assert!(fs::read_dir(root).unwrap().next().is_none());
    }
}
