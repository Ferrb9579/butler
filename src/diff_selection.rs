//! Selection state for the right-panel diff scope, matching T3's per-thread store.
//! Local thread UUIDs are already scoped to this profile; remote thread
//! identities must be qualified by their environment when added.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DiffSelection {
    Changes {
        base_ref: Option<String>,
    },
    Uncommitted,
    Commit {
        sha: String,
        base_ref: Option<String>,
    },
    Turn {
        run_id: String,
        file_path: Option<String>,
        reveal_request_id: u64,
    },
    ToolCall {
        source_thread_id: String,
        item_id: String,
        revision: String,
    },
}

impl Default for DiffSelection {
    fn default() -> Self {
        Self::Changes { base_ref: None }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct DiffSelections {
    selections: BTreeMap<Uuid, DiffSelection>,
    base_refs: BTreeMap<Uuid, String>,
}

impl DiffSelections {
    pub fn selected(&self, thread: Uuid) -> DiffSelection {
        self.selections.get(&thread).cloned().unwrap_or_default()
    }

    pub fn base_ref(&self, thread: Uuid) -> Option<&str> {
        match self.selections.get(&thread) {
            Some(DiffSelection::Changes { base_ref } | DiffSelection::Commit { base_ref, .. }) => {
                base_ref.as_deref()
            }
            _ => self.base_refs.get(&thread).map(String::as_str),
        }
    }

    fn remember_base_ref(&mut self, thread: Uuid, base_ref: Option<String>) {
        if let Some(base_ref) = base_ref {
            self.base_refs.insert(thread, base_ref);
        } else {
            self.base_refs.remove(&thread);
        }
    }

    pub fn select_changes(&mut self, thread: Uuid) {
        let base_ref = self.base_ref(thread).map(str::to_owned);
        self.remember_base_ref(thread, base_ref.clone());
        self.selections
            .insert(thread, DiffSelection::Changes { base_ref });
    }

    pub fn select_uncommitted(&mut self, thread: Uuid) {
        let base_ref = self.base_ref(thread).map(str::to_owned);
        self.remember_base_ref(thread, base_ref);
        self.selections.insert(thread, DiffSelection::Uncommitted);
    }

    pub fn select_base_ref(&mut self, thread: Uuid, base_ref: Option<&str>) {
        let base_ref = base_ref
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned);
        self.remember_base_ref(thread, base_ref.clone());
        self.selections
            .insert(thread, DiffSelection::Changes { base_ref });
    }

    pub fn select_commit(&mut self, thread: Uuid, sha: String) {
        let base_ref = self.base_ref(thread).map(str::to_owned);
        self.remember_base_ref(thread, base_ref.clone());
        self.selections
            .insert(thread, DiffSelection::Commit { sha, base_ref });
    }

    pub fn select_turn(&mut self, thread: Uuid, run_id: String, file_path: Option<String>) {
        let reveal_request_id = match self.selections.get(&thread) {
            Some(DiffSelection::Turn {
                reveal_request_id, ..
            }) => reveal_request_id.wrapping_add(1),
            _ => 1,
        };
        self.selections.insert(
            thread,
            DiffSelection::Turn {
                run_id,
                file_path,
                reveal_request_id,
            },
        );
    }

    pub fn reconcile_turn(&mut self, thread: Uuid, newest_first: &[String]) {
        let Some(DiffSelection::Turn { run_id, .. }) = self.selections.get_mut(&thread) else {
            return;
        };
        if let Some(latest) = newest_first.first()
            && !newest_first.contains(run_id)
        {
            run_id.clone_from(latest);
        }
    }

    pub fn select_tool_call(
        &mut self,
        thread: Uuid,
        source_thread_id: String,
        item_id: String,
        revision: String,
    ) {
        self.selections.insert(
            thread,
            DiffSelection::ToolCall {
                source_thread_id,
                item_id,
                revision,
            },
        );
    }

    pub fn remove_thread(&mut self, thread: Uuid) {
        self.selections.remove(&thread);
        self.base_refs.remove(&thread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_from_changes_survives_other_scopes_and_reload_but_not_thread_removal() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut state = DiffSelections::default();
        assert_eq!(state.selected(a), DiffSelection::default());
        state.select_base_ref(a, Some("  main  "));
        state.select_uncommitted(a);
        assert_eq!(state.selected(a), DiffSelection::Uncommitted);
        state.select_tool_call(a, "source".into(), "tool".into(), "revision".into());
        state.select_commit(a, "hash".into());
        assert_eq!(
            state.selected(a),
            DiffSelection::Commit {
                sha: "hash".into(),
                base_ref: Some("main".into())
            }
        );
        assert_eq!(state.base_ref(b), None);
        let mut state: DiffSelections =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        state.select_changes(a);
        assert_eq!(
            state.selected(a),
            DiffSelection::Changes {
                base_ref: Some("main".into())
            }
        );
        state.select_base_ref(a, Some(" \t"));
        state.select_uncommitted(a);
        assert_eq!(state.base_ref(a), None);
        state.select_base_ref(a, Some("origin/main"));
        state.remove_thread(a);
        assert_eq!(state.selected(a), DiffSelection::default());
        assert_eq!(state.base_ref(a), None);
    }

    #[test]
    fn revisiting_a_turn_reveals_the_same_file_again_and_reconciliation_keeps_the_request() {
        let thread = Uuid::from_u128(1);
        let mut state = DiffSelections::default();
        state.select_turn(thread, "old".into(), Some("src/lib.rs".into()));
        state.select_turn(thread, "old".into(), Some("src/lib.rs".into()));
        state.reconcile_turn(thread, &[]);
        assert_eq!(
            state.selected(thread),
            DiffSelection::Turn {
                run_id: "old".into(),
                file_path: Some("src/lib.rs".into()),
                reveal_request_id: 2
            }
        );
        state.reconcile_turn(thread, &["latest".into(), "old".into()]);
        assert!(
            matches!(state.selected(thread), DiffSelection::Turn { run_id, .. } if run_id == "old")
        );
        state.reconcile_turn(thread, &["latest".into()]);
        assert_eq!(
            state.selected(thread),
            DiffSelection::Turn {
                run_id: "latest".into(),
                file_path: Some("src/lib.rs".into()),
                reveal_request_id: 2
            }
        );
    }
}
