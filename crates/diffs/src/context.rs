//! Showing what a patch leaves out, from a second patch of the whole file.
use crate::{Block, FileDiff, Side};

/// A block by the lines of the file, not by its place in the patch.
type Change = (u32, u32, u32, u32);

impl FileDiff {
    /// Whether `whole` is this same change with every line of the file around
    /// it, and how many lines it has after the last hunk. A file can change
    /// between two reads, and then nothing of the second one may be shown.
    pub fn lines_after(&self, whole: &Self) -> Option<u32> {
        let [all] = &whole.hunks[..] else {
            return None;
        };
        if self.binary
            || whole.binary
            || (self.old_mode, self.new_mode) != (whole.old_mode, whole.new_mode)
            || self.hunks.is_empty()
            || all.old.before() != 0
            || all.new.before() != 0
            || self.changes() != whole.changes()
        {
            return None;
        }
        for hunk in &self.hunks {
            for (side, part, other) in [
                (Side::Old, &hunk.old, &all.old),
                (Side::New, &hunk.new, &all.new),
            ] {
                let same = (0..part.count).all(|line| {
                    let place = part.before() + line;
                    place < other.count
                        && self.line(side, part.index + line) == whole.line(side, place)
                });
                if !same || part.no_newline && part.after() != other.count {
                    return None;
                }
            }
        }
        let last = self.hunks.last()?;
        let after = all.new.count.checked_sub(last.new.after())?;
        (all.old.count.checked_sub(last.old.after())? == after).then_some(after)
    }

    fn changes(&self) -> Vec<Change> {
        let mut changes: Vec<Change> = Vec::new();
        for hunk in &self.hunks {
            for block in self.hunk_blocks(hunk) {
                if let Block::Change {
                    old,
                    removed,
                    new,
                    added,
                    ..
                } = *block
                {
                    let old = hunk.old.before() + (old - hunk.old.index);
                    let new = hunk.new.before() + (new - hunk.new.index);
                    // Hunks that touch are one block in the whole file.
                    match changes.last_mut() {
                        Some(last) if (last.0 + last.1, last.2 + last.3) == (old, new) => {
                            last.1 += removed;
                            last.3 += added;
                        }
                        _ => changes.push((old, removed, new, added)),
                    }
                }
            }
        }
        changes
    }
}
