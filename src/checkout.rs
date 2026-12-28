//! The folder that the panels of the thread on screen work in: its worktree,
//! or the open project.

use butler::{
    projects::LocalProject,
    threads::{Conversation, Workspace},
};
use incular::prelude::Signal;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Clone)]
pub struct OpenCheckout {
    selected: Signal<Option<Conversation>>,
    project: Signal<Option<LocalProject>>,
}

impl OpenCheckout {
    pub fn new(
        selected: &Signal<Option<Conversation>>,
        project: &Signal<Option<LocalProject>>,
    ) -> Self {
        Self {
            selected: selected.clone(),
            project: project.clone(),
        }
    }

    pub fn root(&self) -> Option<PathBuf> {
        let project = self.project.get()?.root;
        match self.selected.get() {
            None => Some(project),
            // A thread of another project never lends its folder.
            Some(turn) if turn.workspace == Workspace::Local(project) => {
                turn.checkout().map(Path::to_owned)
            }
            Some(_) => None,
        }
    }

    /// The open thread and the folder it works in.
    pub fn thread(&self) -> Option<(Uuid, PathBuf)> {
        Some((self.selected.get()?.id, self.root()?))
    }

    /// An action prepared for a thread still applies to what is on screen.
    pub fn shows(&self, thread: Uuid, root: &Path) -> bool {
        self.thread()
            .is_some_and(|(open, folder)| open == thread && folder == root)
    }
}
