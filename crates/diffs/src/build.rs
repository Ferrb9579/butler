//! Adding lines to a file as they are read.
use crate::{Block, FileDiff, similar_offset};

impl FileDiff {
    pub(crate) fn push_context(&mut self, first_block: usize, range: std::ops::Range<u32>) {
        let (old, new) = (self.old.len() as u32, self.new.len() as u32);
        match self.blocks[first_block..].last_mut() {
            Some(Block::Context { lines, .. }) => *lines += 1,
            _ => self.blocks.push(Block::Context { old, new, lines: 1 }),
        }
        self.old.push(range.clone());
        self.new.push(range);
    }

    pub(crate) fn push_changed(
        &mut self,
        first_block: usize,
        range: std::ops::Range<u32>,
        is_new: bool,
    ) {
        if !matches!(
            self.blocks[first_block..].last(),
            Some(Block::Change { .. })
        ) {
            self.blocks.push(Block::Change {
                old: self.old.len() as u32,
                removed: 0,
                new: self.new.len() as u32,
                added: 0,
                shift: 0,
            });
        }
        if let Some(Block::Change { removed, added, .. }) = self.blocks.last_mut() {
            if is_new {
                *added += 1;
                self.added += 1;
                self.new.push(range);
            } else {
                *removed += 1;
                self.removed += 1;
                self.old.push(range);
            }
        }
    }

    pub(crate) fn align(&mut self) {
        use crate::Side::{New, Old};
        for at in 0..self.blocks.len() {
            let Block::Change {
                old,
                removed,
                new,
                added,
                ..
            } = self.blocks[at]
            else {
                continue;
            };
            if removed == added || removed == 0 || added == 0 {
                continue;
            }
            let offset = similar_offset(
                removed as usize,
                added as usize,
                |line| self.line(Old, old + line as u32),
                |line| self.line(New, new + line as u32),
            );
            if let Block::Change { shift, .. } = &mut self.blocks[at] {
                *shift = offset as u32;
            }
        }
    }
}
