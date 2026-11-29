//! Bounded, owner-scoped loading for the read-only Commit review surface.

use crate::git_commit_dialog::Dialog;
use butler::{
    git_commit_selection::Selection,
    workspace_branch::{WorkingScope, git_action_facts, review_worktree_changes},
};
use incular::{prelude::*, runtime::BuildContext};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub thread: Uuid,
    pub root: PathBuf,
    pub workspace_revision: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Request {
    target: Target,
    nonce: u64,
}

#[derive(Clone)]
pub enum Load {
    Hidden,
    Waiting,
    Unavailable,
    Ready(Rc<Dialog>),
}

#[derive(Clone)]
struct Snapshot {
    selection: Selection,
    branch: Option<String>,
    default_branch: bool,
}

type Read = Arc<dyn Fn(&Path) -> Option<Snapshot> + Send + Sync>;

struct State {
    target: Option<Request>,
    generation: u64,
    busy: bool,
    load: Load,
}

impl Default for State {
    fn default() -> Self {
        Self {
            target: None,
            generation: 0,
            busy: false,
            load: Load::Hidden,
        }
    }
}

impl State {
    fn select(&mut self, target: Option<Request>) {
        if self.target != target {
            self.target = target;
            self.generation = self.generation.wrapping_add(1);
            self.load = if self.target.is_some() {
                Load::Waiting
            } else {
                Load::Hidden
            };
        }
    }

    fn receive(&mut self, generation: u64, result: Option<Snapshot>) {
        self.busy = false;
        if self.generation != generation {
            return;
        }
        self.load = result.map_or(Load::Unavailable, |loaded| {
            Load::Ready(Rc::new(Dialog::new(
                loaded.selection,
                loaded.branch,
                loaded.default_branch,
            )))
        });
    }
}

#[derive(Clone)]
pub struct Session {
    active: Signal<Option<Request>>,
    nonce: Rc<Cell<u64>>,
    revision: Signal<u64>,
    state: Rc<RefCell<State>>,
    reader: Read,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            active: Signal::new(None),
            nonce: Rc::default(),
            revision: Signal::new(0),
            state: Rc::default(),
            reader: Arc::new(|root| {
                // Both API calls are local and read-only. No hooks, commands
                // from repository settings, or provider calls are admitted.
                let facts = git_action_facts(root)?;
                let review = review_worktree_changes(root, WorkingScope::Uncommitted, None)?;
                if review.head != facts.head
                    || butler::workspace_branch::named(root) != facts.branch
                {
                    return None;
                }
                let selection = Selection::from_review(&review)?;
                Some(Snapshot {
                    selection,
                    branch: facts.branch,
                    default_branch: facts.default_ref,
                })
            }),
        }
    }
}

impl Session {
    #[cfg(test)]
    pub fn with_test_services(mut self, services: &crate::diff_panel::ReviewServices) -> Self {
        let facts = services.action_facts.clone();
        let review = services.worktree.clone();
        self.reader = Arc::new(move |root| {
            let facts = facts(root)?;
            let review = review(root, WorkingScope::Uncommitted, None, false)?;
            if review.head != facts.head {
                return None;
            }
            Some(Snapshot {
                selection: Selection::from_review(&review)?,
                branch: facts.branch,
                default_branch: facts.default_ref,
            })
        });
        self
    }

    pub fn open(&self, target: Target) {
        let nonce = self.nonce.get().wrapping_add(1);
        self.nonce.set(nonce);
        self.active.set(Some(Request { target, nonce }));
    }

    pub fn close(&self) {
        self.active.set(None);
    }

    pub fn is_open(&self) -> bool {
        self.active.get().is_some()
    }

    /// Unlike a file-editor tab, a confirmation draft is not portable to
    /// another thread/root or another saved workspace revision.
    pub fn poll(&self, cx: &BuildContext, current: Option<&Target>) -> Load {
        self.revision.get();
        let requested = self.active.get();
        let observed = requested.as_ref().map(|request| &request.target) == current;
        if !observed && requested.is_some() {
            self.close();
        }
        let mut state = self.state.borrow_mut();
        state.select(if observed { requested } else { None });
        if !state.busy
            && matches!(state.load, Load::Waiting)
            && let Some(target) = state.target.clone()
        {
            let reader = self.reader.clone();
            let revision = self.revision.clone();
            let generation = state.generation;
            // Set the busy ticket before starting asynchronous work.
            state.busy = true;
            let target_state = self.state.clone();
            let _ = cx.spawn_blocking(
                move || reader(&target.target.root),
                move |result, _| {
                    target_state
                        .borrow_mut()
                        .receive(generation, result.ok().flatten());
                    revision.set(revision.get().wrapping_add(1));
                },
            );
        }
        state.load.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_commit_preview_cannot_mount_in_a_different_workspace() {
        let target = |revision, nonce| Request {
            target: Target {
                thread: Uuid::nil(),
                root: "/fixture/project".into(),
                workspace_revision: revision,
            },
            nonce,
        };
        let mut state = State::default();
        state.select(Some(target(1, 1)));
        let before = state.generation;
        state.busy = true;
        state.select(Some(target(2, 2)));
        state.receive(before, None);
        assert!(matches!(state.load, Load::Waiting));
        assert!(!state.busy);
        state.select(None);
        assert!(matches!(state.load, Load::Hidden));
        state.select(Some(target(2, 2)));
        let last = state.generation;
        state.select(Some(target(2, 3)));
        state.receive(last, None);
        assert!(
            matches!(state.load, Load::Waiting),
            "reopening the same target must start a fresh review"
        );
    }
}
