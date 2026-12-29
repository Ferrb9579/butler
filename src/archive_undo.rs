//! Exact transient state for the reference's grouped five-second Archive undo.
//! Persistence verifies each receipt independently; an expired or stale
//! button can never restore a newer archive operation.

use crate::threads::{ArchiveReceipt, Workspace};
use std::time::{Duration, Instant};
use uuid::Uuid;

const WINDOW: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub receipt: ArchiveReceipt,
    pub reopen_after_undo: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Notice {
    entries: Vec<Entry>,
    deadline: Option<Instant>,
    owns_shortcut: bool,
}

impl Notice {
    pub fn offer(&mut self, entry: Entry, now: Instant) {
        self.expire(now);
        self.invalidate(entry.receipt.id, &entry.receipt.workspace);
        self.entries.push(entry);
        self.deadline = now.checked_add(WINDOW);
        self.owns_shortcut = true;
    }

    pub fn invalidate(&mut self, id: Uuid, scope: &Workspace) {
        self.entries
            .retain(|row| row.receipt.id != id || &row.receipt.workspace != scope);
        if self.entries.is_empty() {
            self.deadline = None;
            self.owns_shortcut = false;
        }
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn release_shortcut(&mut self) {
        self.owns_shortcut = false;
    }

    pub fn claims_shortcut(&mut self, now: Instant) -> bool {
        self.expire(now);
        self.owns_shortcut && !self.entries.is_empty()
    }

    /// Claim the current group before starting any asynchronous restore.
    /// A duplicate activation, or one delivered after expiry, returns no work.
    pub fn take(&mut self, now: Instant) -> Vec<Entry> {
        self.expire(now);
        self.owns_shortcut = false;
        self.deadline = None;
        let mut entries = std::mem::take(&mut self.entries);
        entries.reverse();
        entries
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.entries.clear();
            self.deadline = None;
            self.owns_shortcut = false;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;
    use crate::threads::{Conversation, ThreadStore};
    use std::fs;

    #[test]
    fn repeat_archive_extends_the_group_and_undo_claims_exactly_once() {
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-archive-notice-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let scope = Workspace::Local(root.clone());
        let store = ThreadStore::new(root.join("profile"));
        let offer = |prompt: &str, reopen_after_undo| {
            let id = Uuid::new_v4();
            store
                .save(&Conversation {
                    id,
                    workspace: scope.clone(),
                    prompt: prompt.into(),
                    reply: "Fixture response".into(),
                    follow_ups: Vec::new(),
                    worktree: None,
                })
                .unwrap();
            Entry {
                receipt: store.archive_with_undo(id, &scope).unwrap().unwrap(),
                reopen_after_undo,
            }
        };
        let mut notice = Notice::default();
        let start = Instant::now();
        let first = offer("First archived", false);
        let second = offer("Second archived", true);
        notice.offer(first.clone(), start);
        assert!(notice.claims_shortcut(start));
        notice.release_shortcut();
        assert!(!notice.claims_shortcut(start));
        assert_eq!(notice.count(), 1);
        let after = start + Duration::from_secs(4);
        notice.offer(second.clone(), after);
        assert_eq!(notice.deadline(), Some(start + Duration::from_secs(9)));
        assert!(
            !notice.expire(start + WINDOW),
            "older timer must not clear a later offer"
        );
        assert_eq!(notice.count(), 2);
        assert_eq!(notice.take(start + Duration::from_secs(8)), [second, first]);
        assert!(notice.take(start + Duration::from_secs(8)).is_empty());
        let third = offer("Expires", false);
        notice.offer(third, start);
        assert!(notice.take(start + WINDOW).is_empty());
        assert_eq!(notice.count(), 0);
        fs::remove_dir_all(root).unwrap();
    }
}
