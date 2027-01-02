//! What one folder knows of its children, so that a row deep in a wide folder
//! is found without walking every sibling.
use crate::{
    load::LoadInfo,
    names::SegmentId,
    tree::{Node, NodeId},
};
use std::{cell::OnceCell, collections::HashMap};

const CHUNK_SHIFT: usize = 5;
const CHUNK: usize = 1 << CHUNK_SHIFT;
pub(crate) const CHUNK_THRESHOLD: usize = CHUNK * 4;
/// Below this, looking at each child beats keeping a map.
const MAP_THRESHOLD: usize = 16;

type ByName = HashMap<(SegmentId, bool), NodeId>;

#[derive(Debug, Default)]
pub(crate) struct Folder {
    pub children: Vec<NodeId>,
    by_name: OnceCell<ByName>,
    /// Rows in each run of 32 children. Only for wide folders.
    sums: Option<Vec<u32>>,
    pub child_nodes: u32,
    pub child_rows: u32,
    /// What was chosen for this folder, where it differs from the default.
    pub chosen: Option<bool>,
    pub load: LoadInfo,
}

impl Folder {
    pub fn child<T>(&self, nodes: &[Node<T>], name: SegmentId, folder: bool) -> Option<NodeId> {
        let same = |id: &&NodeId| {
            let node = &nodes[id.index()];
            node.name == name && node.is_folder() == folder
        };
        if self.children.len() < MAP_THRESHOLD {
            return self.children.iter().find(same).copied();
        }
        let by_name = self.by_name.get_or_init(|| {
            let key = |id: &NodeId| {
                let node = &nodes[id.index()];
                ((node.name, node.is_folder()), *id)
            };
            self.children.iter().map(key).collect()
        });
        by_name.get(&(name, folder)).copied()
    }

    pub fn learn_name(&mut self, name: SegmentId, folder: bool, id: NodeId) {
        if let Some(by_name) = self.by_name.get_mut() {
            by_name.insert((name, folder), id);
        }
    }

    pub fn forget_name(&mut self, name: SegmentId, folder: bool) {
        if let Some(by_name) = self.by_name.get_mut() {
            by_name.remove(&(name, folder));
        }
    }

    pub fn recount<T>(&mut self, nodes: &[Node<T>]) {
        let children = self.children.iter().map(|id| &nodes[id.index()]);
        (self.child_nodes, self.child_rows) = children.fold((0, 0), |(all, rows), node| {
            (all + node.nodes, rows + node.rows)
        });
        self.rebuild_sums(nodes);
    }

    pub fn rebuild_sums<T>(&mut self, nodes: &[Node<T>]) {
        self.sums = (self.children.len() >= CHUNK_THRESHOLD).then(|| {
            self.children
                .chunks(CHUNK)
                .map(|ids| ids.iter().map(|id| nodes[id.index()].rows).sum())
                .collect()
        });
    }

    pub fn drop_sums(&mut self) {
        self.sums = None;
    }

    /// The last child came at the end: every earlier run stays as it was.
    pub fn appended<T>(&mut self, nodes: &[Node<T>], rows: u32) {
        let run = (self.children.len() - 1) >> CHUNK_SHIFT;
        match &mut self.sums {
            None if self.children.len() >= CHUNK_THRESHOLD => self.rebuild_sums(nodes),
            None => {}
            Some(sums) if run < sums.len() => sums[run] += rows,
            Some(sums) => sums.push(rows),
        }
    }

    /// One child's counts changed by this much.
    pub fn adjust(&mut self, position: usize, nodes: i64, rows: i64) {
        let by = |value: &mut u32, delta: i64| {
            *value = u32::try_from(i64::from(*value) + delta).expect("counts stay in range");
        };
        by(&mut self.child_nodes, nodes);
        by(&mut self.child_rows, rows);
        if let Some(sums) = &mut self.sums {
            by(&mut sums[position >> CHUNK_SHIFT], rows);
        }
    }

    /// Which child holds this row of the folder, and the row within it.
    pub fn child_at_row<T>(&self, nodes: &[Node<T>], row: u32) -> Option<(usize, u32)> {
        let mut left = row;
        let mut first = 0;
        if let Some(sums) = &self.sums {
            for sum in sums {
                if left < *sum {
                    break;
                }
                left -= sum;
                first += CHUNK;
            }
        }
        for (offset, id) in self.children.get(first..)?.iter().enumerate() {
            let rows = nodes[id.index()].rows;
            if left < rows {
                return Some((first + offset, left));
            }
            left -= rows;
        }
        None
    }

    /// The rows of every sibling above this one.
    pub fn rows_before<T>(&self, nodes: &[Node<T>], position: usize) -> u32 {
        let run = position >> CHUNK_SHIFT;
        let (before, first) = match &self.sums {
            Some(sums) => (sums[..run].iter().sum(), run << CHUNK_SHIFT),
            None => (0, 0),
        };
        let near = self.children[first..position].iter();
        before + near.map(|id| nodes[id.index()].rows).sum::<u32>()
    }
}
