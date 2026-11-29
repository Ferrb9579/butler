//! Off-thread committed diff data for the native pane. A completion can
//! never display under a different thread, repository, scope or refresh.
use butler::diff_selection::DiffSelection;
use butler::threads::{Conversation, Workspace};
use butler::workspace_branch::{CommitDiff, commit_diff};
use incular::{prelude::Signal, runtime::BuildContext};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    thread: Uuid,
    root: PathBuf,
    sha: String,
    ignore_whitespace: bool,
    request: u64,
}

pub fn committed_target(
    visible: bool,
    selected: Option<&Conversation>,
    registered: Option<&Path>,
    scope: &DiffSelection,
    ignore_whitespace: bool,
    request: u64,
) -> Option<Target> {
    if !visible {
        return None;
    }
    let thread = selected?;
    let Workspace::Local(root) = &thread.workspace else {
        return None;
    };
    if registered != Some(root.as_path()) {
        return None;
    }
    let DiffSelection::Commit { sha, .. } = scope else {
        return None;
    };
    Some(Target {
        thread: thread.id,
        root: root.clone(),
        sha: sha.clone(),
        ignore_whitespace,
        request,
    })
}

#[derive(Clone, Default)]
pub enum Load {
    #[default]
    Hidden,
    Waiting,
    Ready(Rc<CommitDiff>),
    Unavailable,
}

#[derive(Default)]
struct State {
    target: Option<Target>,
    generation: u64,
    busy: bool,
    load: Load,
}

impl State {
    fn select(&mut self, target: Option<Target>) {
        if self.target != target {
            self.load = if target.is_some() {
                Load::Waiting
            } else {
                Load::Hidden
            };
            self.target = target;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn complete(&mut self, generation: u64, result: Option<CommitDiff>) {
        self.busy = false;
        if generation == self.generation {
            self.load = result.map_or(Load::Unavailable, |diff| Load::Ready(Rc::new(diff)));
        }
    }
}

#[derive(Clone)]
pub struct CommitLookup {
    state: Rc<RefCell<State>>,
    revision: Signal<u64>,
}

impl Default for CommitLookup {
    fn default() -> Self {
        Self {
            state: Rc::default(),
            revision: Signal::new(0),
        }
    }
}

impl CommitLookup {
    pub fn poll(&self, cx: &BuildContext, target: Option<Target>) -> Load {
        self.revision.get();
        let mut state = self.state.borrow_mut();
        state.select(target);
        if !state.busy
            && matches!(state.load, Load::Waiting)
            && let Some(target) = state.target.clone()
        {
            let generation = state.generation;
            let next = self.clone();
            state.busy = true;
            let _ = cx.spawn_blocking(
                move || commit_diff(&target.root, &target.sha, target.ignore_whitespace),
                move |result, _| {
                    next.state
                        .borrow_mut()
                        .complete(generation, result.ok().flatten());
                    next.revision.set(next.revision.get().wrapping_add(1));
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
    fn scopes_and_stale_replies_are_isolated_when_the_same_tab_reopens() {
        let id = Uuid::from_u128(42);
        let root = Path::new("/test-project");
        let selected = Conversation {
            id,
            workspace: Workspace::Local(root.to_owned()),
            prompt: String::new(),
            reply: String::new(),
            follow_ups: Vec::new(),
        };
        let scope = DiffSelection::Commit {
            sha: "a".repeat(40),
            base_ref: None,
        };
        assert!(committed_target(false, Some(&selected), Some(root), &scope, false, 0).is_none());
        assert!(
            committed_target(
                true,
                Some(&selected),
                Some(Path::new("/different")),
                &scope,
                false,
                0
            )
            .is_none()
        );
        assert!(
            committed_target(
                true,
                Some(&selected),
                Some(root),
                &DiffSelection::Uncommitted,
                false,
                0
            )
            .is_none()
        );
        let target = committed_target(true, Some(&selected), Some(root), &scope, false, 0);
        let mut state = State::default();
        state.select(target.clone());
        let old = state.generation;
        assert!(matches!(state.load, Load::Waiting));
        state.busy = true;
        state.select(None);
        assert!(matches!(state.load, Load::Hidden));
        state.select(target);
        let current = state.generation;
        assert_ne!(old, current);
        state.complete(old, None);
        assert!(matches!(state.load, Load::Waiting));
        assert!(!state.busy);
        state.complete(current, None);
        assert!(matches!(state.load, Load::Unavailable));
    }
}
