//! Taking in a whole list at once.
use crate::{
    names::SegmentId,
    tree::{Entry, Kind, NodeId, Options, Order, Tree, TreeError, shown, split},
};

impl<T> Tree<T> {
    /// A tree of these entries. Neighbors that share folders are quickest,
    /// and a list in any order gives the same tree.
    pub fn build<P: AsRef<[u8]>>(
        options: Options,
        entries: impl IntoIterator<Item = Entry<P, T>>,
    ) -> Result<Self, TreeError> {
        Self::build_opened(options, entries, std::iter::empty::<&[u8]>())
    }

    /// The same, with these folders and the ones above them open. Paths that
    /// are not folders here are passed over.
    pub fn build_opened<P: AsRef<[u8]>, O: AsRef<[u8]>>(
        options: Options,
        entries: impl IntoIterator<Item = Entry<P, T>>,
        opened: impl IntoIterator<Item = O>,
    ) -> Result<Self, TreeError> {
        let mut tree = Self::new(options);
        // The folders of the entry before, which the next one mostly shares.
        let mut trail: Vec<(SegmentId, NodeId)> = Vec::new();
        for entry in entries {
            let (path, value) = match entry {
                Entry::File(path, value) => (path, Some(value)),
                Entry::Folder(path) => (path, None),
            };
            let path = path.as_ref();
            let mut names = split(path).0;
            let last = match &value {
                Some(_) => {
                    let file = path.rsplit(|byte| *byte == b'/').next().unwrap_or_default();
                    Some(file)
                }
                None => None,
            };
            let count = names.clone().count() - usize::from(last.is_some());
            let mut shared = 0;
            let mut parent = NodeId::ROOT;
            for name in names.by_ref().take(count) {
                let known = trail
                    .get(shared)
                    .filter(|(id, _)| tree.names.value(*id) == name);
                if let Some((_, id)) = known {
                    parent = *id;
                } else {
                    trail.truncate(shared);
                    let name = tree.names.intern(name);
                    parent = match tree.child(parent, name, true) {
                        Some(id) => id,
                        None => tree.attach_last(parent, name, Kind::Folder(Box::default())),
                    };
                    trail.push((name, parent));
                }
                shared += 1;
            }
            match value {
                Some(value) => {
                    let name = tree.names.intern(last.unwrap_or_default());
                    if tree.child(parent, name, false).is_some() {
                        return Err(TreeError::Exists(shown(path)));
                    }
                    tree.attach_last(parent, name, Kind::File(value));
                }
                None if tree.node(parent).explicit => {
                    return Err(TreeError::Exists(shown(path)));
                }
                None => tree.nodes[parent.index()].explicit = true,
            }
        }
        let folders: Vec<_> = std::iter::once(NodeId::ROOT)
            .chain(tree.folder_ids())
            .collect();
        if tree.options.order == Order::Natural {
            for folder in folders {
                tree.sort_children(folder);
            }
        }
        for path in opened {
            tree.open_saved(path.as_ref());
        }
        tree.recount_all(NodeId::ROOT);
        Ok(tree)
    }

    fn child(&self, parent: NodeId, name: SegmentId, folder: bool) -> Option<NodeId> {
        self.folder(parent)?.child(&self.nodes, name, folder)
    }

    fn attach_last(&mut self, parent: NodeId, name: SegmentId, kind: Kind<T>) -> NodeId {
        let id = self.push_node(parent, name, false, kind);
        let is_folder = self.node(id).is_folder();
        let mut position = 0;
        if let Some(folder) = self.folder_mut(parent) {
            position = folder.children.len();
            folder.children.push(id);
            folder.learn_name(name, is_folder, id);
        }
        self.nodes[id.index()].position = position as u32;
        id
    }

    fn sort_children(&mut self, parent: NodeId) {
        let Some(folder) = self.folder_mut(parent) else {
            return;
        };
        let mut children = std::mem::take(&mut folder.children);
        for id in &children {
            self.names.prepare(self.nodes[id.index()].name);
        }
        children.sort_by(|left, right| self.compare(*left, *right));
        if let Some(folder) = self.folder_mut(parent) {
            folder.children = children;
        }
        self.renumber(parent, 0);
    }

    /// Mark a saved folder and those above it open. Counts are left to the
    /// caller.
    pub(crate) fn open_saved(&mut self, path: &[u8]) -> bool {
        if path.is_empty() {
            return false;
        }
        let Some(mut id) = self.find_folder(split(path).0) else {
            return false;
        };
        while id != NodeId::ROOT {
            self.choose(id, true);
            id = self.node(id).parent;
        }
        true
    }

    pub(crate) fn choose(&mut self, id: NodeId, expanded: bool) {
        let by_default = self.open_by_default(id);
        if let Some(folder) = self.folder_mut(id) {
            folder.chosen = match (expanded, by_default) {
                // A move can change the default under an earlier choice.
                (true, true) => folder.chosen.filter(|open| *open),
                (false, false) => None,
                _ => Some(expanded),
            };
        }
    }
}
