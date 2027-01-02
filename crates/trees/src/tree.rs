use crate::{
    folder::Folder,
    names::{Names, SegmentId},
};
use std::cmp::Ordering;
use thiserror::Error;

/// One file or folder, for as long as it is in the tree. Moving keeps it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId(u32);

impl NodeId {
    pub(crate) const ROOT: Self = Self(0);

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }

    fn at(index: usize) -> Self {
        Self(u32::try_from(index).expect("fewer than 2^32 nodes"))
    }
}

#[derive(Debug)]
pub(crate) enum Kind<T> {
    File(T),
    Folder(Box<Folder>),
    Removed,
}

#[derive(Debug)]
pub(crate) struct Node<T> {
    pub parent: NodeId,
    pub name: SegmentId,
    /// Top-level entries have depth 1.
    pub depth: u32,
    pub position: u32,
    /// A folder that was named itself, not only by a path through it.
    pub explicit: bool,
    /// This node and everything in it.
    pub nodes: u32,
    /// The rows this node and everything in it take now.
    pub rows: u32,
    pub kind: Kind<T>,
}

impl<T> Node<T> {
    pub fn is_folder(&self) -> bool {
        matches!(self.kind, Kind::Folder(_))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Order {
    /// Folders first, then by name without regard to case, with numbers
    /// compared as numbers.
    #[default]
    Natural,
    /// Siblings stay in the order they first appeared.
    AsGiven,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Expansion {
    #[default]
    Closed,
    Open,
    /// Folders down to this depth are open; top-level folders have depth 1.
    To(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Options {
    pub order: Order,
    pub expansion: Expansion,
    /// Show a folder that holds only another folder on one row with it.
    pub flatten: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            order: Order::Natural,
            expansion: Expansion::Closed,
            flatten: true,
        }
    }
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum TreeError {
    #[error("path already exists: \"{0}\"")]
    Exists(String),
    #[error("path does not exist: \"{0}\"")]
    Missing(String),
    #[error("the folder to move into does not exist: \"{0}\"")]
    MissingParent(String),
    #[error("not a folder: \"{0}\"")]
    NotAFolder(String),
    #[error("the folder is not empty: \"{0}\"")]
    NotEmpty(String),
    #[error("a folder cannot be moved into itself")]
    IntoItself,
    #[error("the tree itself cannot be moved or removed")]
    Root,
}

pub(crate) fn shown(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// What a tree is made of. A folder's path may end in a slash.
#[derive(Clone, Copy, Debug)]
pub enum Entry<P, T> {
    File(P, T),
    Folder(P),
}

#[derive(Debug)]
pub struct Tree<T> {
    pub(crate) options: Options,
    pub(crate) names: Names,
    pub(crate) nodes: Vec<Node<T>>,
    pub(crate) live: usize,
}

/// The names in a path, and whether it ends in a slash.
pub(crate) fn split(path: &[u8]) -> (impl Iterator<Item = &[u8]> + Clone, bool) {
    let (body, folder) = match path.strip_suffix(b"/") {
        Some(body) => (body, true),
        None => (path, false),
    };
    (body.split(|byte| *byte == b'/'), folder)
}

impl<T> Tree<T> {
    pub fn new(options: Options) -> Self {
        Self {
            options,
            names: Names::new(),
            nodes: vec![Node {
                parent: NodeId::ROOT,
                name: Names::ROOT,
                depth: 0,
                position: 0,
                explicit: false,
                nodes: 1,
                rows: 0,
                kind: Kind::Folder(Box::default()),
            }],
            live: 0,
        }
    }

    pub(crate) fn node(&self, id: NodeId) -> &Node<T> {
        &self.nodes[id.index()]
    }

    pub(crate) fn folder(&self, id: NodeId) -> Option<&Folder> {
        match &self.nodes[id.index()].kind {
            Kind::Folder(folder) => Some(folder),
            _ => None,
        }
    }

    pub(crate) fn folder_mut(&mut self, id: NodeId) -> Option<&mut Folder> {
        match &mut self.nodes[id.index()].kind {
            Kind::Folder(folder) => Some(folder),
            _ => None,
        }
    }

    /// Work on a folder that needs the other nodes too.
    pub(crate) fn with_folder<R>(
        &mut self,
        id: NodeId,
        work: impl FnOnce(&mut Folder, &[Node<T>]) -> R,
    ) -> Option<R> {
        let mut folder = match &mut self.nodes[id.index()].kind {
            Kind::Folder(folder) => std::mem::take(&mut **folder),
            _ => return None,
        };
        let result = work(&mut folder, &self.nodes);
        if let Kind::Folder(slot) = &mut self.nodes[id.index()].kind {
            **slot = folder;
        }
        Some(result)
    }

    /// Files and folders, without the tree itself.
    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    pub fn contains(&self, id: NodeId) -> bool {
        id != NodeId::ROOT
            && self
                .nodes
                .get(id.index())
                .is_some_and(|node| !matches!(node.kind, Kind::Removed))
    }

    pub fn is_folder(&self, id: NodeId) -> bool {
        self.nodes.get(id.index()).is_some_and(Node::is_folder)
    }

    pub fn file(&self, id: NodeId) -> Option<&T> {
        match &self.nodes.get(id.index())?.kind {
            Kind::File(value) => Some(value),
            _ => None,
        }
    }

    pub fn file_mut(&mut self, id: NodeId) -> Option<&mut T> {
        match &mut self.nodes.get_mut(id.index())?.kind {
            Kind::File(value) => Some(value),
            _ => None,
        }
    }

    pub fn name(&self, id: NodeId) -> &[u8] {
        self.names.value(self.node(id).name)
    }

    /// The whole path. A folder's ends in a slash.
    pub fn path(&self, id: NodeId) -> Vec<u8> {
        let mut names = Vec::with_capacity(self.node(id).depth as usize);
        let mut at = id;
        while at != NodeId::ROOT {
            names.push(self.name(at));
            at = self.node(at).parent;
        }
        names.reverse();
        let mut path = names.join(&b'/');
        if id != NodeId::ROOT && self.node(id).is_folder() {
            path.push(b'/');
        }
        path
    }

    /// The entry at a path. One ending in a slash is only ever a folder;
    /// without it, a file comes before a folder of the same name.
    pub fn find(&self, path: &[u8]) -> Option<NodeId> {
        if path.is_empty() {
            return None;
        }
        let (names, folder) = split(path);
        let names: Vec<_> = names.collect();
        let (last, parents) = names.split_last()?;
        let parent = self.find_folder(parents.iter().copied())?;
        let name = self.names.find(last)?;
        let children = self.folder(parent)?;
        let file = (!folder)
            .then(|| children.child(&self.nodes, name, false))
            .flatten();
        file.or_else(|| children.child(&self.nodes, name, true))
    }

    pub(crate) fn find_folder<'a>(
        &self,
        mut names: impl Iterator<Item = &'a [u8]>,
    ) -> Option<NodeId> {
        names.try_fold(NodeId::ROOT, |at, name| {
            let name = self.names.find(name)?;
            self.folder(at)?.child(&self.nodes, name, true)
        })
    }

    pub(crate) fn require_folder(&self, path: &[u8]) -> Result<NodeId, TreeError> {
        let id = if path.ends_with(b"/") {
            self.find(path)
        } else {
            self.find_folder(split(path).0).or_else(|| self.find(path))
        };
        let id = id.ok_or_else(|| TreeError::Missing(shown(path)))?;
        if self.node(id).is_folder() {
            Ok(id)
        } else {
            Err(TreeError::NotAFolder(shown(path)))
        }
    }

    pub(crate) fn open_by_default(&self, id: NodeId) -> bool {
        id == NodeId::ROOT
            || match self.options.expansion {
                Expansion::Open => true,
                Expansion::Closed => false,
                Expansion::To(depth) => self.node(id).depth <= depth,
            }
    }

    pub(crate) fn is_open(&self, id: NodeId, folder: &Folder) -> bool {
        folder.chosen.unwrap_or_else(|| self.open_by_default(id))
    }

    pub fn is_expanded(&self, id: NodeId) -> bool {
        self.folder(id)
            .is_some_and(|folder| self.is_open(id, folder))
    }

    /// The only child, when it is a folder that shares this folder's row.
    pub(crate) fn flattened_child(&self, id: NodeId, folder: &Folder) -> Option<NodeId> {
        if !self.options.flatten || id == NodeId::ROOT {
            return None;
        }
        match folder.children[..] {
            [only] if self.node(only).is_folder() => Some(only),
            _ => None,
        }
    }

    /// The folder that a row starting with this one opens and closes.
    pub fn row_folder(&self, id: NodeId) -> NodeId {
        let mut at = id;
        while let Some(next) = self
            .folder(at)
            .and_then(|folder| self.flattened_child(at, folder))
        {
            at = next;
        }
        at
    }

    pub(crate) fn compare(&self, left: NodeId, right: NodeId) -> Ordering {
        let (a, b) = (self.node(left), self.node(right));
        match self.options.order {
            Order::AsGiven => Ordering::Equal,
            Order::Natural => b
                .is_folder()
                .cmp(&a.is_folder())
                .then_with(|| self.names.compare(a.name, b.name)),
        }
    }

    pub(crate) fn push_node(
        &mut self,
        parent: NodeId,
        name: SegmentId,
        explicit: bool,
        kind: Kind<T>,
    ) -> NodeId {
        let id = NodeId::at(self.nodes.len());
        let depth = self.node(parent).depth + 1;
        self.nodes.push(Node {
            parent,
            name,
            depth,
            position: 0,
            explicit,
            nodes: 1,
            rows: 1,
            kind,
        });
        self.live += 1;
        id
    }

    pub(crate) fn renumber(&mut self, parent: NodeId, from: usize) {
        let Some(folder) = self.folder_mut(parent) else {
            return;
        };
        let children = std::mem::take(&mut folder.children);
        for (position, id) in children.iter().enumerate().skip(from) {
            self.nodes[id.index()].position = position as u32;
        }
        if let Some(folder) = self.folder_mut(parent) {
            folder.children = children;
        }
    }

    /// This node's counts from what its folder knows of its children.
    pub(crate) fn recount(&mut self, id: NodeId) {
        let (nodes, rows) = match self.folder(id) {
            None => (1, 1),
            Some(folder) => {
                let rows = if id == NodeId::ROOT || self.flattened_child(id, folder).is_some() {
                    folder.child_rows
                } else if self.is_open(id, folder) {
                    1 + folder.child_rows
                } else {
                    1
                };
                (1 + folder.child_nodes, rows)
            }
        };
        let node = &mut self.nodes[id.index()];
        (node.nodes, node.rows) = (nodes, rows);
    }

    /// Carry a changed count from one folder up to the root.
    pub(crate) fn recount_up(&mut self, from: NodeId) {
        let mut at = from;
        loop {
            let node = self.node(at);
            let (nodes, rows, parent, position) =
                (node.nodes, node.rows, node.parent, node.position);
            self.recount(at);
            if at == NodeId::ROOT {
                return;
            }
            let node = self.node(at);
            let delta = (
                i64::from(node.nodes) - i64::from(nodes),
                i64::from(node.rows) - i64::from(rows),
            );
            if delta != (0, 0)
                && let Some(folder) = self.folder_mut(parent)
            {
                folder.adjust(position as usize, delta.0, delta.1);
            }
            at = parent;
        }
    }

    /// Every count below and including one node, children first.
    pub(crate) fn recount_all(&mut self, from: NodeId) {
        let mut order = vec![from];
        let mut next = 0;
        while let Some(id) = order.get(next).copied() {
            if let Some(folder) = self.folder(id) {
                order.extend(
                    folder
                        .children
                        .iter()
                        .copied()
                        .filter(|id| self.node(*id).is_folder()),
                );
            }
            next += 1;
        }
        for id in order.into_iter().rev() {
            self.with_folder(id, Folder::recount);
            self.recount(id);
        }
    }

    pub(crate) fn row_count(&self) -> u32 {
        self.node(NodeId::ROOT).rows
    }

    /// The direct children, in order. `None` asks for the top level.
    pub fn children(&self, id: Option<NodeId>) -> &[NodeId] {
        self.folder(id.unwrap_or(NodeId::ROOT))
            .map_or(&[], |folder| &folder.children)
    }

    /// Every file, and every folder that holds nothing, in order.
    pub fn leaves(&self, within: Option<NodeId>) -> Vec<NodeId> {
        let mut found = Vec::new();
        let mut stack = vec![within.unwrap_or(NodeId::ROOT)];
        while let Some(id) = stack.pop() {
            match self.folder(id) {
                Some(folder) if !folder.children.is_empty() => {
                    stack.extend(folder.children.iter().rev().copied());
                }
                Some(_) if id == NodeId::ROOT || !self.node(id).explicit => {}
                _ => found.push(id),
            }
        }
        found
    }

    pub(crate) fn folder_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        (1..self.nodes.len())
            .map(NodeId::at)
            .filter(|id| self.node(*id).is_folder())
    }

    /// Every folder that has a row of its own when those above it are open.
    pub fn row_folders(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.folder_ids().filter(|id| self.row_folder(*id) == *id)
    }

    /// Folders whose state was chosen against the default, by path.
    pub fn chosen_folders(&self, expanded: bool) -> Vec<Vec<u8>> {
        self.folder_ids()
            .filter(|id| {
                self.folder(*id)
                    .is_some_and(|folder| folder.chosen == Some(expanded))
            })
            .map(|id| self.path(id))
            .collect()
    }

    /// Whether any folder is closed, seen or not.
    pub fn any_collapsed(&self) -> bool {
        self.row_folders().any(|id| !self.is_expanded(id))
    }

    pub fn has_folders(&self) -> bool {
        self.folder_ids().next().is_some()
    }
}
