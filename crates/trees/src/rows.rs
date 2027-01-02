//! The rows that are on screen, found through stored counts.
use crate::{
    load::LoadState,
    tree::{NodeId, Tree},
};
use std::ops::Range;

#[derive(Debug)]
pub enum RowKind<'t, T> {
    File(&'t T),
    Folder {
        expanded: bool,
        has_children: bool,
        load: LoadState,
    },
}

/// One line of the tree. A chain of folders that only hold one another is one
/// row, and `id` is then its last folder.
#[derive(Debug)]
pub struct Row<'t, T> {
    tree: &'t Tree<T>,
    pub id: NodeId,
    /// The first folder of the chain, or `id` itself.
    pub head: NodeId,
    pub depth: usize,
    /// The place among its siblings, from zero.
    pub position: usize,
    pub siblings: usize,
    pub kind: RowKind<'t, T>,
}

impl<'t, T> Row<'t, T> {
    pub fn path(&self) -> Vec<u8> {
        self.tree.path(self.id)
    }

    /// The name, or all names of the chain with slashes between them.
    pub fn label(&self) -> Vec<u8> {
        let names: Vec<_> = self.chain().iter().map(|id| self.tree.name(*id)).collect();
        names.join(&b'/')
    }

    pub fn chain(&self) -> Vec<NodeId> {
        self.tree.chain(self.head)
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.kind, RowKind::Folder { .. })
    }

    pub fn is_expanded(&self) -> bool {
        matches!(self.kind, RowKind::Folder { expanded: true, .. })
    }
}

#[derive(Debug)]
pub struct Ancestor<'t, T> {
    pub row: Row<'t, T>,
    pub index: usize,
    /// The last row inside this folder.
    pub last_index: usize,
}

/// A row with the open folders it stands in, outermost first.
#[derive(Debug)]
pub struct Context<'t, T> {
    pub ancestors: Vec<Ancestor<'t, T>>,
    pub row: Row<'t, T>,
    pub index: usize,
    pub last_index: usize,
}

#[derive(Clone, Copy)]
struct Frame {
    folder: NodeId,
    position: usize,
}

impl<T> Tree<T> {
    pub fn visible_len(&self) -> usize {
        self.row_count() as usize
    }

    /// These rows, or as many of them as there are.
    pub fn rows(&self, range: Range<usize>) -> Vec<Row<'_, T>> {
        let end = range.end.min(self.visible_len());
        let mut rows = Vec::with_capacity(end.saturating_sub(range.start));
        if range.start >= end {
            return rows;
        }
        let Some(mut trail) = self.trail(range.start) else {
            return rows;
        };
        // Walk on from the first row without going back through the counts.
        while rows.len() < end - range.start {
            let depth = trail.len();
            let Some(frame) = trail.last_mut() else {
                break;
            };
            let children = self
                .folder(frame.folder)
                .map_or(&[][..], |folder| &folder.children);
            let Some(child) = children.get(frame.position).copied() else {
                trail.pop();
                continue;
            };
            let row = self.row(child, depth - 1, frame.position, children.len());
            frame.position += 1;
            if row.is_expanded() {
                trail.push(Frame {
                    folder: row.id,
                    position: 0,
                });
            }
            rows.push(row);
        }
        rows
    }

    pub fn row_at(&self, index: usize) -> Option<Row<'_, T>> {
        self.rows(index..index.checked_add(1)?).pop()
    }

    /// The folders that lead to a row, each with the child to take.
    fn trail(&self, index: usize) -> Option<Vec<Frame>> {
        let mut left = u32::try_from(index).ok()?;
        let mut folder = NodeId::ROOT;
        let mut trail = Vec::new();
        loop {
            let children = self.folder(folder)?;
            let (position, within) = children.child_at_row(&self.nodes, left)?;
            trail.push(Frame { folder, position });
            if within == 0 {
                return Some(trail);
            }
            left = within - 1;
            folder = self.row_folder(children.children[position]);
            // Deeper rows follow on from this folder's next child.
            if let Some(frame) = trail.last_mut() {
                frame.position += 1;
            }
        }
    }

    pub(crate) fn chain(&self, head: NodeId) -> Vec<NodeId> {
        let mut chain = vec![head];
        while let Some(next) = chain.last().and_then(|id| {
            self.folder(*id)
                .and_then(|folder| self.flattened_child(*id, folder))
        }) {
            chain.push(next);
        }
        chain
    }

    fn row(&self, head: NodeId, depth: usize, position: usize, siblings: usize) -> Row<'_, T> {
        let id = self.row_folder(head);
        let kind = match (self.file(id), self.folder(id)) {
            (Some(file), _) => RowKind::File(file),
            (None, folder) => RowKind::Folder {
                expanded: self.is_expanded(id),
                has_children: folder.is_some_and(|folder| !folder.children.is_empty()),
                load: self.chain_load(head),
            },
        };
        Row {
            tree: self,
            id,
            head,
            depth,
            position,
            siblings,
            kind,
        }
    }

    /// What to show for a chain: loading first, then an error.
    fn chain_load(&self, head: NodeId) -> LoadState {
        let mut shown = LoadState::Loaded;
        let mut at = Some(head);
        while let Some(folder) = at.and_then(|id| self.folder(id)) {
            let state = folder.load.state();
            match (&shown, &state) {
                (_, LoadState::Loading) => return state,
                (LoadState::Failed(_), _) | (_, LoadState::Loaded) => {}
                (LoadState::Unloaded, LoadState::Unloaded) => {}
                _ => shown = state,
            }
            at = at.and_then(|id| self.flattened_child(id, folder));
        }
        shown
    }

    /// A row with its ancestors, as needed to keep folder names in view.
    pub fn context(&self, index: usize) -> Option<Context<'_, T>> {
        let trail = self.trail(index)?;
        let total = self.visible_len();
        let last_row = |id: NodeId, index: usize| {
            (index + self.node(id).rows.max(1) as usize - 1).min(total - 1)
        };
        let mut first = 0;
        let mut found: Vec<Ancestor<'_, T>> = Vec::with_capacity(trail.len());
        for (depth, frame) in trail.iter().enumerate() {
            let folder = self.folder(frame.folder)?;
            // All but the last frame already point past the child they entered.
            let position = frame.position - usize::from(depth + 1 < trail.len());
            let at = first + folder.rows_before(&self.nodes, position) as usize;
            let row = self.row(
                folder.children[position],
                depth,
                position,
                folder.children.len(),
            );
            let last_index = last_row(row.id, at);
            found.push(Ancestor {
                row,
                index: at,
                last_index,
            });
            first = at + 1;
        }
        let own = found.pop()?;
        Some(Context {
            ancestors: found,
            row: own.row,
            index: own.index,
            last_index: own.last_index,
        })
    }

    /// The row an entry is on, or `None` inside a closed folder. Any folder of
    /// a chain answers with the chain's row.
    pub fn index_of(&self, id: NodeId) -> Option<usize> {
        if !self.contains(id) {
            return None;
        }
        let mut index = 0;
        let mut at = id;
        while at != NodeId::ROOT {
            let node = self.node(at);
            let parent = self.folder(node.parent)?;
            index += parent.rows_before(&self.nodes, node.position as usize) as usize;
            if node.parent != NodeId::ROOT && self.flattened_child(node.parent, parent).is_none() {
                if !self.is_open(node.parent, parent) {
                    return None;
                }
                index += 1;
            }
            at = node.parent;
        }
        Some(index)
    }
}
