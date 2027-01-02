//! Folders whose contents come later. Answers to an old request are told
//! apart from the one that is awaited.
use crate::tree::{Entry, NodeId, Tree, TreeError, shown};
use std::collections::HashSet;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum LoadState {
    Unloaded,
    Loading,
    #[default]
    Loaded,
    Failed(Option<String>),
}

#[derive(Debug, Default)]
pub(crate) struct LoadInfo {
    state: LoadState,
    attempts: u64,
}

impl LoadInfo {
    pub fn state(&self) -> LoadState {
        self.state.clone()
    }
}

/// One request for a folder's contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoadTicket {
    pub folder: NodeId,
    attempt: u64,
    /// The folder was already being read, and this is that request.
    pub reused: bool,
}

impl<T> Tree<T> {
    pub fn load_state(&self, id: NodeId) -> LoadState {
        self.folder(id)
            .map_or(LoadState::Loaded, |folder| folder.load.state())
    }

    pub fn mark_unloaded(&mut self, path: &[u8]) -> Result<(), TreeError> {
        let id = self.require_folder(path)?;
        match self.folder_mut(id) {
            Some(folder) if folder.children.is_empty() => {
                folder.load.state = LoadState::Unloaded;
                Ok(())
            }
            _ => Err(TreeError::NotEmpty(shown(path))),
        }
    }

    pub fn begin_load(&mut self, id: NodeId) -> Option<LoadTicket> {
        let load = &mut self.folder_mut(id)?.load;
        let reused = load.state == LoadState::Loading;
        if !reused {
            load.attempts += 1;
            load.state = LoadState::Loading;
        }
        Some(LoadTicket {
            folder: id,
            attempt: load.attempts,
            reused,
        })
    }

    fn awaits(&self, ticket: &LoadTicket) -> bool {
        self.contains(ticket.folder)
            && self.folder(ticket.folder).is_some_and(|folder| {
                folder.load.state == LoadState::Loading && folder.load.attempts == ticket.attempt
            })
    }

    /// Put in some of a folder's contents. Each path must be inside it.
    /// Answers whether the request was still awaited.
    pub fn apply_load<P: AsRef<[u8]>>(
        &mut self,
        ticket: &LoadTicket,
        entries: Vec<Entry<P, T>>,
    ) -> Result<bool, TreeError> {
        if !self.awaits(ticket) {
            return Ok(false);
        }
        let folder = self.path(ticket.folder);
        let mut seen = HashSet::new();
        for entry in &entries {
            let (Entry::File(path, _) | Entry::Folder(path)) = entry;
            let path = path.as_ref();
            if path.len() <= folder.len() || !path.starts_with(&folder) {
                return Err(TreeError::MissingParent(shown(path)));
            }
            // All of a page or none of it.
            let (name, is_folder) = match entry {
                Entry::File(..) => (path, false),
                Entry::Folder(_) => (path.strip_suffix(b"/").unwrap_or(path), true),
            };
            let taken = self.find(path).is_some_and(|id| {
                let node = self.node(id);
                node.is_folder() == is_folder && (!is_folder || node.explicit)
            });
            if taken || !seen.insert((name, is_folder)) {
                return Err(TreeError::Exists(shown(path)));
            }
        }
        self.extend(entries)?;
        Ok(true)
    }

    pub fn finish_load(&mut self, ticket: &LoadTicket) -> bool {
        self.end_load(ticket, LoadState::Loaded)
    }

    pub fn fail_load(&mut self, ticket: &LoadTicket, problem: Option<String>) -> bool {
        self.end_load(ticket, LoadState::Failed(problem))
    }

    fn end_load(&mut self, ticket: &LoadTicket, state: LoadState) -> bool {
        let awaited = self.awaits(ticket);
        if awaited && let Some(folder) = self.folder_mut(ticket.folder) {
            folder.load.state = state;
        }
        awaited
    }
}
