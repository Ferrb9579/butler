//! Patches read once and shown a window at a time.
//!
//! Translated to Rust from `packages/diffs` and `apps/diffshub` of Pierre
//! (<https://github.com/pierrecomputer/pierre>, commit
//! c31665f42552237377efec6897d37cef8c83d812), Copyright Pierre Computer
//! Company, under the Apache License 2.0. See `LICENSES/` for the license.
//!
//! Changed from the original:
//! - A file keeps places in the patch's own bytes instead of copied lines.
//! - Rows are a table of runs that is searched, where Pierre walks a cursor
//!   from stored checkpoints. Hidden lines and missing final line breaks are
//!   rows of their own.
//! - The stacked view keeps removals before additions as Git wrote them. Only
//!   the split view moves a block's surplus lines to pair similar ones.
//! - Wrapped heights are counted in character cells before anything is drawn,
//!   so nothing has to be measured and corrected later.
//! - Problems in a patch are returned, not printed or thrown.
//! - Editing, highlighting workers, caches and everything of the browser are
//!   left out.
mod align;
mod build;
mod context;
pub mod hub;
mod names;
mod pages;
mod parse;
mod rows;
mod wrap;

pub use align::similar_offset;
pub use names::quoted_name;
pub use pages::{Metrics, Page, Pages};
pub use parse::{Commit, Parsed, Problem, ProblemKind, parse_file, parse_patches};
pub use rows::{Gaps, LineRef, Reveal, RevealFrom, Row, RowKind, RowTable, Style, Trailing};
pub use wrap::{TAB, cells, wrap_points};

use std::{fmt, ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Side {
    Old,
    New,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FileChange {
    #[default]
    Change,
    New,
    Deleted,
    /// Renamed or copied without any edit.
    RenamePure,
    RenameChanged,
}

/// Lines of one side that a block takes, by their place in the file's list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Block {
    Context {
        old: u32,
        new: u32,
        lines: u32,
    },
    Change {
        old: u32,
        removed: u32,
        new: u32,
        added: u32,
        /// How many of the longer side's first lines stand alone in the split
        /// view, so that similar lines are beside each other.
        shift: u32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HunkSide {
    /// The line number the header gives: the line before, if `count` is zero.
    pub start: u32,
    pub count: u32,
    /// The first line in the file's list.
    pub index: u32,
    /// The last line has no line break after it.
    pub no_newline: bool,
}

impl HunkSide {
    /// How many lines of the file come before this hunk.
    pub fn before(&self) -> u32 {
        if self.count == 0 {
            self.start
        } else {
            self.start.saturating_sub(1)
        }
    }

    pub fn after(&self) -> u32 {
        self.before().saturating_add(self.count)
    }

    /// The line number of an entry in the file's list.
    fn number(&self, index: u32) -> u32 {
        self.before() + 1 + (index - self.index)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hunk {
    pub old: HunkSide,
    pub new: HunkSide,
    /// Unchanged lines left out between the hunk above and this one.
    pub hidden_before: u32,
    /// What the header says of the code around the hunk.
    pub heading: Range<usize>,
    pub blocks: Range<usize>,
}

/// One file of a patch. The patch's bytes are shared, not copied.
#[derive(Clone)]
pub struct FileDiff {
    text: Arc<[u8]>,
    pub path: Vec<u8>,
    pub previous: Option<Vec<u8>>,
    pub change: FileChange,
    pub old_mode: Option<u32>,
    pub new_mode: Option<u32>,
    pub old_object: Option<String>,
    pub new_object: Option<String>,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
    pub blocks: Vec<Block>,
    old: Vec<Range<u32>>,
    new: Vec<Range<u32>>,
    /// Where this file starts in the bytes.
    base: usize,
    pub added: u32,
    pub removed: u32,
}

impl fmt::Debug for FileDiff {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("FileDiff")
            .field("path", &String::from_utf8_lossy(&self.path))
            .field("change", &self.change)
            .field("hunks", &self.hunks.len())
            .field("added", &self.added)
            .field("removed", &self.removed)
            .finish_non_exhaustive()
    }
}

impl FileDiff {
    /// A line without its line break, by its place in the side's list.
    pub fn line(&self, side: Side, index: u32) -> &[u8] {
        let lines = match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        lines.get(index as usize).map_or(&[], |range| {
            &self.text[self.base + range.start as usize..self.base + range.end as usize]
        })
    }

    pub fn line_count(&self, side: Side) -> u32 {
        let lines = match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        lines.len() as u32
    }

    pub fn heading(&self, hunk: &Hunk) -> &[u8] {
        &self.text[hunk.heading.clone()]
    }

    pub fn hunk_blocks(&self, hunk: &Hunk) -> &[Block] {
        &self.blocks[hunk.blocks.clone()]
    }

    /// Whether the patch has nothing to show but its names and modes.
    pub fn is_empty(&self) -> bool {
        self.hunks.is_empty()
    }

    /// The last line number on either side.
    pub fn last_number(&self) -> u32 {
        self.hunks
            .last()
            .map_or(1, |hunk| hunk.old.after().max(hunk.new.after()).max(1))
    }

    /// The line on the other side that a changed line is compared with.
    pub fn partner(&self, side: Side, index: u32) -> Option<u32> {
        let first = |block: &Block| match (side, *block) {
            (Side::Old, Block::Context { old, .. } | Block::Change { old, .. }) => old,
            (Side::New, Block::Context { new, .. } | Block::Change { new, .. }) => new,
        };
        // A block without lines on this side starts where the next one does.
        let at = self.blocks.partition_point(|block| first(block) <= index);
        let Block::Change {
            old,
            removed,
            new,
            added,
            shift,
        } = *self.blocks.get(at.checked_sub(1)?)?
        else {
            return None;
        };
        let (old_shift, new_shift) = if removed > added {
            (shift, 0)
        } else {
            (0, shift)
        };
        let (from, count, skip, to, others, other_skip) = match side {
            Side::Old => (old, removed, old_shift, new, added, new_shift),
            Side::New => (new, added, new_shift, old, removed, old_shift),
        };
        let place = (index - from).checked_sub(skip)?;
        (index - from < count && place + other_skip < others).then(|| to + other_skip + place)
    }

    /// Bytes held for this file beside the shared text.
    pub fn index_bytes(&self) -> usize {
        size_of_val(&*self.old)
            + size_of_val(&*self.new)
            + size_of_val(&*self.hunks)
            + size_of_val(&*self.blocks)
    }

    /// The size of this file's part of the patch.
    pub fn text_bytes(&self) -> usize {
        let end = |lines: &[Range<u32>]| lines.last().map_or(0, |range| range.end as usize);
        end(&self.old).max(end(&self.new))
    }

    /// The widest line, in character cells.
    pub fn widest(&self) -> usize {
        let of = |side| (0..self.line_count(side)).map(move |index| self.line(side, index));
        of(Side::Old)
            .chain(of(Side::New))
            .map(|line| cells(&String::from_utf8_lossy(line)))
            .max()
            .unwrap_or(0)
    }
}
