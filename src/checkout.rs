//! The folder that the panels of the thread on screen work in: its worktree,
//! or the open project.

use butler::{
    projects::LocalProject,
    threads::{Conversation, Workspace},
};
use incular::prelude::Signal;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};
use uuid::Uuid;

#[derive(Clone)]
pub struct OpenCheckout {
    selected: Signal<Option<Conversation>>,
    project: Signal<Option<LocalProject>>,
    /// The name that the next thread of each project will get, so that panels
    /// opened before the first message stay with it.
    unsent: Rc<RefCell<HashMap<PathBuf, Uuid>>>,
}

impl OpenCheckout {
    pub fn new(
        selected: &Signal<Option<Conversation>>,
        project: &Signal<Option<LocalProject>>,
    ) -> Self {
        Self {
            selected: selected.clone(),
            project: project.clone(),
            unsent: Rc::default(),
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

    /// The thread on screen, started or not, and the folder it works in.
    pub fn thread(&self) -> Option<(Uuid, PathBuf)> {
        let root = self.root()?;
        let id = self
            .selected
            .get()
            .map_or_else(|| self.unsent(&root), |turn| turn.id);
        Some((id, root))
    }

    fn unsent(&self, project: &Path) -> Uuid {
        *self
            .unsent
            .borrow_mut()
            .entry(project.to_owned())
            .or_insert_with(Uuid::new_v4)
    }

    /// The thread on screen as the panels need it.
    pub fn conversation(&self) -> Option<Conversation> {
        let (id, root) = self.thread()?;
        self.selected.get().or_else(|| {
            Some(Conversation {
                id,
                workspace: Workspace::Local(root),
                prompt: String::new(),
                reply: String::new(),
                follow_ups: Vec::new(),
                worktree: None,
            })
        })
    }

    /// The name for a thread that starts now. The project's next one gets
    /// another.
    pub fn start(&self, project: Option<&Path>) -> Uuid {
        project
            .and_then(|project| self.unsent.borrow_mut().remove(project))
            .unwrap_or_else(Uuid::new_v4)
    }

    /// An action prepared for a thread still applies to what is on screen.
    pub fn shows(&self, thread: Uuid, root: &Path) -> bool {
        self.thread()
            .is_some_and(|(open, folder)| open == thread && folder == root)
    }
}
