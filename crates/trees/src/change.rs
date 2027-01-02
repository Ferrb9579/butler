//! Changing a tree that is on screen. Each change answers how many rows were
//! added, or taken away, by it.
use crate::{
    folder::{CHUNK_THRESHOLD, Folder},
    names::SegmentId,
    tree::{Entry, Expansion, Kind, NodeId, Order, Tree, TreeError, shown, split},
};
use std::collections::BTreeMap;

/// What to do when something already has the name.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Collision {
    #[default]
    Refuse,
    Skip,
    /// Only for a file by a file, or an empty folder by a folder.
    Replace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Moved {
    To { rows: isize },
    Stayed,
}

/// Wide folders that took new children at the end, each with how many of its
/// children are still in order.
#[derive(Default)]
struct Pending(BTreeMap<NodeId, usize>);

impl<T> Tree<T> {
    fn counted(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<(), TreeError>,
    ) -> Result<isize, TreeError> {
        let before = self.row_count();
        work(self)?;
        Ok(self.row_count() as isize - before as isize)
    }

    pub fn add_file(&mut self, path: &[u8], value: T) -> Result<isize, TreeError> {
        self.extend([Entry::File(path, value)])
    }

    pub fn add_folder(&mut self, path: &[u8]) -> Result<isize, TreeError> {
        self.extend([Entry::Folder(path)])
    }

    /// Add many at once. A wide folder is put in order once, at the end. What
    /// was added before an error stays.
    pub fn extend<P: AsRef<[u8]>>(
        &mut self,
        entries: impl IntoIterator<Item = Entry<P, T>>,
    ) -> Result<isize, TreeError> {
        self.counted(|tree| {
            let mut pending = Pending::default();
            let result = entries
                .into_iter()
                .try_for_each(|entry| tree.add(entry, &mut pending));
            tree.put_in_order(pending);
            result
        })
    }

    fn add<P: AsRef<[u8]>>(
        &mut self,
        entry: Entry<P, T>,
        pending: &mut Pending,
    ) -> Result<(), TreeError> {
        let (path, value) = match entry {
            Entry::File(path, value) => (path, Some(value)),
            Entry::Folder(path) => (path, None),
        };
        let path = path.as_ref();
        let mut names: Vec<_> = split(path).0.collect();
        let file = value.and_then(|value| Some((names.pop()?, value)));
        let mut parent = NodeId::ROOT;
        for name in names {
            let name = self.names.intern(name);
            let known = self
                .folder(parent)
                .and_then(|folder| folder.child(&self.nodes, name, true));
            parent = match known {
                Some(id) => id,
                None => {
                    let id = self.push_node(parent, name, false, Kind::Folder(Box::default()));
                    self.insert_child(parent, id, Some(pending));
                    id
                }
            };
        }
        if let Some((name, value)) = file {
            let name = self.names.intern(name);
            let taken = self
                .folder(parent)
                .and_then(|folder| folder.child(&self.nodes, name, false));
            if taken.is_some() {
                self.recount_up(parent);
                return Err(TreeError::Exists(shown(path)));
            }
            let id = self.push_node(parent, name, false, Kind::File(value));
            self.insert_child(parent, id, Some(pending));
        } else {
            if self.node(parent).explicit {
                return Err(TreeError::Exists(shown(path)));
            }
            self.nodes[parent.index()].explicit = true;
        }
        self.recount_up(parent);
        Ok(())
    }

    /// Where a child belongs among the first `end` of these.
    fn place_for(&mut self, children: &[NodeId], child: NodeId) -> usize {
        if self.options.order == Order::AsGiven {
            return children.len();
        }
        self.names.prepare(self.nodes[child.index()].name);
        let Some(last) = children.last() else {
            return 0;
        };
        self.names.prepare(self.nodes[last.index()].name);
        if self.compare(child, *last).is_ge() {
            return children.len();
        }
        let (mut low, mut high) = (0, children.len());
        while low < high {
            let middle = (low + high) / 2;
            self.names
                .prepare(self.nodes[children[middle].index()].name);
            if self.compare(child, children[middle]).is_lt() {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        low
    }

    fn insert_child(&mut self, parent: NodeId, id: NodeId, pending: Option<&mut Pending>) {
        let node = self.node(id);
        let (name, is_folder, nodes, rows) = (node.name, node.is_folder(), node.nodes, node.rows);
        let Some(folder) = self.folder_mut(parent) else {
            return;
        };
        folder.learn_name(name, is_folder, id);
        folder.child_nodes += nodes;
        folder.child_rows += rows;
        let waiting = pending
            .as_ref()
            .is_some_and(|pending| pending.0.contains_key(&parent));
        let mut children = std::mem::take(&mut folder.children);
        let end = children.len();
        let place = if waiting {
            end
        } else {
            self.place_for(&children, id)
        };
        let defer = place < end && end >= CHUNK_THRESHOLD && pending.is_some();
        if waiting || defer {
            children.push(id);
            self.nodes[id.index()].position = end as u32;
            if let Some(folder) = self.folder_mut(parent) {
                folder.children = children;
                folder.drop_sums();
            }
            if let Some(pending) = pending {
                pending.0.entry(parent).or_insert(end);
            }
            return;
        }
        children.insert(place, id);
        if let Some(folder) = self.folder_mut(parent) {
            folder.children = children;
        }
        if place == end {
            self.nodes[id.index()].position = end as u32;
            self.with_folder(parent, |folder, nodes| folder.appended(nodes, rows));
        } else {
            self.renumber(parent, place);
            self.with_folder(parent, Folder::rebuild_sums);
        }
    }

    /// Sort the children that came last and merge them in from the back, so
    /// that each earlier one moves once at most.
    fn put_in_order(&mut self, pending: Pending) {
        for (parent, sorted) in pending.0 {
            let Some(folder) = self.folder_mut(parent) else {
                continue;
            };
            let mut children = std::mem::take(&mut folder.children);
            let mut added = children[sorted..].to_vec();
            for id in &added {
                self.names.prepare(self.nodes[id.index()].name);
            }
            added.sort_by(|left, right| self.compare(*left, *right));
            let mut end = sorted;
            for (index, child) in added.into_iter().enumerate().rev() {
                let place = self.place_for(&children[..end], child);
                children.copy_within(place..end, place + index + 1);
                children[place + index] = child;
                end = place;
            }
            if let Some(folder) = self.folder_mut(parent) {
                folder.children = children;
            }
            self.renumber(parent, end);
            self.with_folder(parent, Folder::rebuild_sums);
        }
    }

    fn take_child(&mut self, parent: NodeId, id: NodeId) {
        let node = self.node(id);
        let (name, is_folder, position) = (node.name, node.is_folder(), node.position as usize);
        let counts = (-i64::from(node.nodes), -i64::from(node.rows));
        if let Some(folder) = self.folder_mut(parent) {
            folder.forget_name(name, is_folder);
            folder.adjust(position, counts.0, counts.1);
            folder.children.remove(position);
        }
        self.renumber(parent, position);
        self.with_folder(parent, Folder::rebuild_sums);
    }

    /// A folder that lost its last child stays, as if it had been named.
    fn keep_emptied(&mut self, from: NodeId) {
        let mut at = from;
        while at != NodeId::ROOT
            && self
                .folder(at)
                .is_some_and(|folder| folder.children.is_empty())
        {
            self.nodes[at.index()].explicit = true;
            at = self.node(at).parent;
        }
    }

    /// Remove a file, or a folder with everything in it if `recursive`.
    pub fn remove(&mut self, path: &[u8], recursive: bool) -> Result<isize, TreeError> {
        let id = self.named(path)?;
        let full = self
            .folder(id)
            .is_some_and(|folder| !folder.children.is_empty());
        if full && !recursive {
            return Err(TreeError::NotEmpty(shown(path)));
        }
        self.counted(|tree| {
            tree.remove_node(id);
            Ok(())
        })
    }

    fn named(&self, path: &[u8]) -> Result<NodeId, TreeError> {
        if path.is_empty() {
            return Err(TreeError::Root);
        }
        self.find(path)
            .ok_or_else(|| TreeError::Missing(shown(path)))
    }

    fn remove_node(&mut self, id: NodeId) {
        let parent = self.node(id).parent;
        self.take_child(parent, id);
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            let node = &mut self.nodes[id.index()];
            if let Kind::Folder(folder) = std::mem::replace(&mut node.kind, Kind::Removed) {
                stack.extend(folder.children);
            }
            self.live -= 1;
        }
        self.keep_emptied(parent);
        self.recount_up(parent);
    }

    /// Move as `mv` does: into the destination if it is a folder, and onto
    /// that name otherwise.
    pub fn rename(
        &mut self,
        from: &[u8],
        to: &[u8],
        collision: Collision,
    ) -> Result<Moved, TreeError> {
        let id = self.named(from)?;
        let is_folder = self.node(id).is_folder();
        let (parent, name) = self.destination(id, to)?;
        if parent == self.node(id).parent && name == self.node(id).name {
            return Ok(Moved::Stayed);
        }
        let mut above = parent;
        while is_folder && above != NodeId::ROOT {
            if above == id {
                return Err(TreeError::IntoItself);
            }
            above = self.node(above).parent;
        }
        let taken = self
            .folder(parent)
            .and_then(|folder| folder.child(&self.nodes, name, is_folder));
        let before = self.row_count();
        if let Some(taken) = taken {
            match collision {
                Collision::Skip => return Ok(Moved::Stayed),
                Collision::Refuse => {
                    return Err(TreeError::Exists(shown(&self.path(taken))));
                }
                Collision::Replace
                    if self
                        .folder(taken)
                        .is_some_and(|folder| !folder.children.is_empty()) =>
                {
                    return Err(TreeError::NotEmpty(shown(&self.path(taken))));
                }
                Collision::Replace => self.remove_node(taken),
            }
        }
        let old = self.node(id).parent;
        self.take_child(old, id);
        let node = &mut self.nodes[id.index()];
        (node.parent, node.name) = (parent, name);
        self.settle_depth(id);
        self.insert_child(parent, id, None);
        self.keep_emptied(old);
        self.recount_up(old);
        if old != parent {
            self.recount_up(parent);
        }
        Ok(Moved::To {
            rows: self.row_count() as isize - before as isize,
        })
    }

    fn destination(&mut self, id: NodeId, to: &[u8]) -> Result<(NodeId, SegmentId), TreeError> {
        // A folder at the destination takes the entry in under its own name.
        let (names, _) = split(to);
        if to.is_empty() {
            return Ok((NodeId::ROOT, self.node(id).name));
        }
        let file_there = self.find(to).is_some_and(|id| !self.node(id).is_folder());
        if !file_there && let Some(folder) = self.find_folder(names.clone()) {
            return Ok((folder, self.node(id).name));
        }
        let mut names: Vec<_> = names.collect();
        let name = names.pop().unwrap_or_default();
        let parent = self
            .find_folder(names.into_iter())
            .ok_or_else(|| TreeError::MissingParent(shown(to)))?;
        Ok((parent, self.names.intern(name)))
    }

    /// A limit on open depth can open or close anything that was moved.
    fn settle_depth(&mut self, id: NodeId) {
        let depth = self.node(self.node(id).parent).depth + 1;
        if self.node(id).depth == depth {
            return;
        }
        let mut stack = vec![(id, depth)];
        while let Some((id, depth)) = stack.pop() {
            self.nodes[id.index()].depth = depth;
            if let Some(folder) = self.folder(id) {
                stack.extend(folder.children.iter().map(|child| (*child, depth + 1)));
            }
        }
        if matches!(self.options.expansion, Expansion::To(_)) {
            self.recount_all(id);
        }
    }

    /// Open or close one folder.
    pub fn set_expanded(&mut self, id: NodeId, expanded: bool) -> isize {
        if id == NodeId::ROOT || self.folder(id).is_none() || self.is_expanded(id) == expanded {
            return 0;
        }
        let before = self.row_count();
        self.choose(id, expanded);
        self.recount_up(id);
        self.row_count() as isize - before as isize
    }

    pub fn expand(&mut self, path: &[u8]) -> Result<isize, TreeError> {
        let id = self.require_folder(path)?;
        Ok(self.set_expanded(id, true))
    }

    pub fn collapse(&mut self, path: &[u8]) -> Result<isize, TreeError> {
        let id = self.require_folder(path)?;
        Ok(self.set_expanded(id, false))
    }

    /// Open or close every folder, and those still to come.
    pub fn set_all_expanded(&mut self, expanded: bool) -> isize {
        let before = self.row_count();
        self.options.expansion = if expanded {
            Expansion::Open
        } else {
            Expansion::Closed
        };
        let folders: Vec<_> = self.folder_ids().collect();
        for id in folders {
            if let Some(folder) = self.folder_mut(id) {
                folder.chosen = None;
            }
        }
        self.recount_all(NodeId::ROOT);
        self.row_count() as isize - before as isize
    }

    /// Open every closed folder above an entry, so that it has a row.
    pub fn reveal(&mut self, id: NodeId) -> Option<usize> {
        if !self.contains(id) {
            return None;
        }
        let mut at = self.node(id).parent;
        while at != NodeId::ROOT {
            self.set_expanded(at, true);
            at = self.node(at).parent;
        }
        self.index_of(id)
    }
}
