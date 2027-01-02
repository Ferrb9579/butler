//! The rows of one file in either view, found by number.
use crate::{Block, FileDiff, Hunk, Side};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Style {
    #[default]
    Unified,
    Split,
}

/// How much of a run of hidden lines is shown, from either end.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reveal {
    pub from_start: usize,
    pub from_end: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevealFrom {
    Start,
    End,
}

impl Reveal {
    /// Show up to 100 more lines.
    pub fn more(&mut self, hidden: usize, from: RevealFrom) {
        const CHUNK: usize = 100;
        let shown = self.from_start.saturating_add(self.from_end).min(hidden);
        let amount = (hidden - shown).min(CHUNK);
        match from {
            RevealFrom::Start => self.from_start += amount,
            RevealFrom::End => self.from_end += amount,
        }
    }

    /// Lines shown at the start, still hidden, and shown at the end.
    pub fn split(self, lines: u32) -> (u32, u32, u32) {
        let clamp = |count: usize, most: u32| u32::try_from(count).unwrap_or(u32::MAX).min(most);
        let start = clamp(self.from_start, lines);
        let end = clamp(self.from_end, lines - start);
        match lines - start - end {
            0 => (lines, 0, 0),
            hidden => (start, hidden, end),
        }
    }
}

/// What comes after the last hunk.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Trailing {
    /// Nothing, or nothing that is known.
    #[default]
    None,
    /// There may be more lines.
    Unknown,
    Lines(u32),
}

/// What to do with the lines a patch leaves out.
#[derive(Clone, Copy, Debug)]
pub struct Gaps<'a> {
    /// Give each run of hidden lines a row.
    pub shown: bool,
    /// Whether the hidden lines themselves are at hand.
    pub known: bool,
    /// By the hunk below; the last entry is after every hunk.
    pub reveals: &'a BTreeMap<usize, Reveal>,
    pub trailing: Trailing,
}

static NO_REVEALS: BTreeMap<usize, Reveal> = BTreeMap::new();

impl Gaps<'static> {
    pub const HIDDEN: Self = Self {
        shown: false,
        known: false,
        reveals: &NO_REVEALS,
        trailing: Trailing::None,
    };
    /// Say how many lines are hidden, and no more.
    pub const COUNTED: Self = Self {
        shown: true,
        ..Self::HIDDEN
    };
}

/// A line by its place in the side's list, and its number in the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LineRef {
    pub index: u32,
    pub number: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowKind {
    Context {
        old: LineRef,
        new: LineRef,
    },
    /// An unchanged line that the patch leaves out, by its numbers.
    Revealed {
        old: u32,
        new: u32,
    },
    Removed(LineRef),
    Added(LineRef),
    /// Both sides of a change, beside each other in the split view.
    Pair {
        old: LineRef,
        new: LineRef,
    },
    /// The lines above have no line break at the end of the file.
    NoNewline {
        old: bool,
        new: bool,
    },
    Gap {
        /// The hunk below, or the number of hunks.
        before: usize,
        /// Unknown after the last hunk.
        hidden: Option<u32>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    /// The hunk this row is in or above.
    pub hunk: usize,
    pub kind: RowKind,
}

/// Rows in a line that differ only by counting on.
#[derive(Clone, Copy, Debug)]
struct Run {
    first: u32,
    hunk: u32,
    kind: RowKind,
}

#[derive(Clone, Debug, Default)]
pub struct RowTable {
    runs: Vec<Run>,
    len: u32,
}

fn on(line: LineRef, by: u32) -> LineRef {
    LineRef {
        index: line.index + by,
        number: line.number + by,
    }
}

impl RowTable {
    pub fn new(file: &FileDiff, style: Style, gaps: &Gaps<'_>) -> Self {
        let mut table = Self::default();
        let mut above = (0, 0);
        for (at, hunk) in file.hunks.iter().enumerate() {
            let hidden = hunk.hidden_before;
            table.gap(at, above, Some(hidden).filter(|lines| *lines > 0), gaps);
            table.hunk(file, style, at, hunk);
            above = (hunk.old.after(), hunk.new.after());
        }
        if !file.hunks.is_empty() {
            let at = file.hunks.len();
            match gaps.trailing {
                Trailing::None | Trailing::Lines(0) => {}
                Trailing::Lines(lines) => table.gap(at, above, Some(lines), gaps),
                Trailing::Unknown => {
                    if gaps.shown {
                        table.push(
                            at,
                            1,
                            RowKind::Gap {
                                before: at,
                                hidden: None,
                            },
                        );
                    }
                }
            }
        }
        table
    }

    fn push(&mut self, hunk: usize, rows: u32, kind: RowKind) {
        if rows > 0 {
            self.runs.push(Run {
                first: self.len,
                hunk: hunk as u32,
                kind,
            });
            self.len += rows;
        }
    }

    fn gap(&mut self, before: usize, above: (u32, u32), lines: Option<u32>, gaps: &Gaps<'_>) {
        let Some(lines) = lines else {
            return;
        };
        let mut reveal = gaps.reveals.get(&before).copied().unwrap_or_default();
        // A note about one line takes the same room as the line.
        if lines == 1 {
            reveal.from_start = 1;
        }
        let (start, hidden, end) = if gaps.known {
            reveal.split(lines)
        } else {
            (0, lines, 0)
        };
        let revealed = |skip: u32| RowKind::Revealed {
            old: above.0 + skip + 1,
            new: above.1 + skip + 1,
        };
        self.push(before, start, revealed(0));
        if gaps.shown && hidden > 0 {
            let hidden = Some(hidden);
            self.push(before, 1, RowKind::Gap { before, hidden });
        }
        self.push(before, end, revealed(lines - end));
    }

    fn hunk(&mut self, file: &FileDiff, style: Style, at: usize, hunk: &Hunk) {
        let blocks = file.hunk_blocks(hunk);
        let old_line = |index| LineRef {
            index,
            number: hunk.old.number(index),
        };
        let new_line = |index| LineRef {
            index,
            number: hunk.new.number(index),
        };
        let old_end = hunk.old.index + hunk.old.count;
        let new_end = hunk.new.index + hunk.new.count;
        for block in blocks {
            match *block {
                Block::Context { old, new, lines } => {
                    let kind = RowKind::Context {
                        old: old_line(old),
                        new: new_line(new),
                    };
                    self.push(at, lines, kind);
                    let (old, new) = (
                        hunk.old.no_newline && old + lines == old_end,
                        hunk.new.no_newline && new + lines == new_end,
                    );
                    if old || new {
                        self.push(at, 1, RowKind::NoNewline { old, new });
                    }
                }
                Block::Change {
                    old,
                    removed,
                    new,
                    added,
                    shift,
                } => {
                    let old_open = hunk.old.no_newline && removed > 0 && old + removed == old_end;
                    let new_open = hunk.new.no_newline && added > 0 && new + added == new_end;
                    if style == Style::Unified {
                        self.push(at, removed, RowKind::Removed(old_line(old)));
                        self.push(
                            at,
                            u32::from(old_open),
                            RowKind::NoNewline {
                                old: true,
                                new: false,
                            },
                        );
                        self.push(at, added, RowKind::Added(new_line(new)));
                        self.push(
                            at,
                            u32::from(new_open),
                            RowKind::NoNewline {
                                old: false,
                                new: true,
                            },
                        );
                        continue;
                    }
                    let pairs = removed.min(added);
                    let (old_shift, new_shift) = if removed > added {
                        (shift, 0)
                    } else {
                        (0, shift)
                    };
                    self.push(at, old_shift, RowKind::Removed(old_line(old)));
                    self.push(at, new_shift, RowKind::Added(new_line(new)));
                    let kind = RowKind::Pair {
                        old: old_line(old + old_shift),
                        new: new_line(new + new_shift),
                    };
                    self.push(at, pairs, kind);
                    let (old_done, new_done) = (old_shift + pairs, new_shift + pairs);
                    self.push(
                        at,
                        removed - old_done,
                        RowKind::Removed(old_line(old + old_done)),
                    );
                    self.push(
                        at,
                        added - new_done,
                        RowKind::Added(new_line(new + new_done)),
                    );
                    if old_open || new_open {
                        let (old, new) = (old_open, new_open);
                        self.push(at, 1, RowKind::NoNewline { old, new });
                    }
                }
            }
        }
    }

    pub fn len(&self) -> u32 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn rows(&self, range: Range<u32>) -> impl Iterator<Item = Row> + '_ {
        let end = range.end.min(self.len);
        let mut run = self
            .runs
            .partition_point(|run| run.first <= range.start)
            .saturating_sub(1);
        (range.start..end).map(move |row| {
            if self.runs.get(run + 1).is_some_and(|next| next.first <= row) {
                run += 1;
            }
            self.runs[run].at(row)
        })
    }

    pub fn row(&self, row: u32) -> Option<Row> {
        self.rows(row..row.saturating_add(1)).next()
    }

    /// The gap rows, which are of another height than lines.
    pub fn gap_rows(&self) -> impl Iterator<Item = u32> + '_ {
        self.runs
            .iter()
            .filter(|run| matches!(run.kind, RowKind::Gap { .. }))
            .map(|run| run.first)
    }

    /// The row that shows a line of the file, if any does.
    pub fn row_of(&self, side: Side, number: u32) -> Option<u32> {
        // Line numbers only grow from run to run, on each side by itself.
        let first = |run: &Run| match (side, run.kind) {
            (Side::Old, RowKind::Context { old, .. } | RowKind::Pair { old, .. }) => {
                Some(old.number)
            }
            (Side::New, RowKind::Context { new, .. } | RowKind::Pair { new, .. }) => {
                Some(new.number)
            }
            (Side::Old, RowKind::Revealed { old, .. }) => Some(old),
            (Side::New, RowKind::Revealed { new, .. }) => Some(new),
            (Side::Old, RowKind::Removed(line)) | (Side::New, RowKind::Added(line)) => {
                Some(line.number)
            }
            _ => None,
        };
        let mut found = None;
        for (at, run) in self.runs.iter().enumerate() {
            match first(run) {
                Some(start) if start > number => break,
                Some(start) => found = Some((at, number - start)),
                None => {}
            }
        }
        let (at, by) = found?;
        let end = self.runs.get(at + 1).map_or(self.len, |run| run.first);
        let row = self.runs[at].first + by;
        (row < end).then_some(row)
    }
}

impl Run {
    fn at(&self, row: u32) -> Row {
        let by = row - self.first;
        let kind = match self.kind {
            RowKind::Context { old, new } => RowKind::Context {
                old: on(old, by),
                new: on(new, by),
            },
            RowKind::Pair { old, new } => RowKind::Pair {
                old: on(old, by),
                new: on(new, by),
            },
            RowKind::Revealed { old, new } => RowKind::Revealed {
                old: old + by,
                new: new + by,
            },
            RowKind::Removed(line) => RowKind::Removed(on(line, by)),
            RowKind::Added(line) => RowKind::Added(on(line, by)),
            kind @ (RowKind::NoNewline { .. } | RowKind::Gap { .. }) => kind,
        };
        Row {
            hunk: self.hunk as usize,
            kind,
        }
    }
}
