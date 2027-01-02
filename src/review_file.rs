//! One file of a review, ready to be shown a part at a time.
use crate::code_colors::{self, Language, Piece};
use crate::review_word_marks::{Marked, changed_spans};
use butler::review_patch::DiffLayout;
use butler::review_search::{Hit, Query};
use butler_diffs::{
    Block, FileDiff, Gaps, LineRef, Metrics, Pages, ProblemKind, Reveal, Row, RowKind, RowTable,
    Side, Style, Trailing, parse_file, wrap_points,
};
use incular::prelude::*;
use std::{
    borrow::Cow,
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, HashMap},
    path::Path,
    rc::Rc,
    sync::Arc,
};

/// More of one line is not shown. It is made by a program, and laying out
/// megabytes in one row would hold the window up.
const LONGEST: usize = 5_000;

pub const LINE: u32 = 20;
pub const GAP: u32 = 24;
const METRICS: Metrics = Metrics {
    line: LINE,
    gap: GAP,
};

pub fn style(layout: DiffLayout) -> Style {
    match layout {
        DiffLayout::Stacked => Style::Unified,
        DiffLayout::Split => Style::Split,
    }
}

/// The colors of one side's lines, one after another.
#[derive(Debug, Default, PartialEq)]
struct Lines {
    ends: Vec<u32>,
    pieces: Vec<Piece>,
}

impl Lines {
    fn push(&mut self, pieces: &[Piece]) {
        self.pieces.extend_from_slice(pieces);
        self.ends.push(self.pieces.len() as u32);
    }

    fn line(&self, index: u32) -> &[Piece] {
        let index = index as usize;
        let Some(end) = self.ends.get(index) else {
            return &[];
        };
        let start = index.checked_sub(1).map_or(0, |before| self.ends[before]);
        &self.pieces[start as usize..*end as usize]
    }

    fn bytes(&self) -> usize {
        size_of_val(&*self.ends) + size_of_val(&*self.pieces)
    }
}

/// The colors of a file's code. Unchanged lines have them on the new side.
#[derive(Debug, Default, PartialEq)]
pub struct Inks {
    old: Lines,
    new: Lines,
}

impl Inks {
    /// Read the code of every hunk. This takes a while, so it is done away
    /// from the window's thread.
    pub fn of(file: &FileDiff, path: &[u8]) -> Option<Self> {
        let name = Path::new(std::str::from_utf8(path).ok()?);
        let language = Language::of_file(name)?;
        if file.text_bytes() > code_colors::LARGEST_PATCH {
            return None;
        }
        let text = |side, index| String::from_utf8_lossy(file.line(side, index));
        let mut inks = Self::default();
        for hunk in &file.hunks {
            let (mut before, mut after) = (language.reader(), language.reader());
            let blocks = file.hunk_blocks(hunk);
            // What was there reads like what is there until a line goes away.
            let goes = blocks
                .iter()
                .rposition(|block| matches!(block, Block::Change { removed, .. } if *removed > 0));
            for (place, block) in blocks.iter().enumerate() {
                match *block {
                    Block::Context { old, new, lines } => {
                        for line in 0..lines {
                            if goes.is_some_and(|last| place < last) {
                                before.line(&text(Side::Old, old + line));
                            }
                            inks.old.push(&[]);
                            inks.new.push(&after.line(&text(Side::New, new + line)));
                        }
                    }
                    Block::Change {
                        old,
                        removed,
                        new,
                        added,
                        ..
                    } => {
                        for line in old..old + removed {
                            inks.old.push(&before.line(&text(Side::Old, line)));
                        }
                        for line in new..new + added {
                            inks.new.push(&after.line(&text(Side::New, line)));
                        }
                    }
                }
            }
        }
        Some(inks)
    }

    pub fn line(&self, side: Side, index: u32) -> &[Piece] {
        match side {
            Side::Old => self.old.line(index),
            Side::New => self.new.line(index),
        }
    }

    pub fn bytes(&self) -> usize {
        self.old.bytes() + self.new.bytes()
    }
}

/// What a patch says of one file, read away from the window's thread.
#[derive(Debug)]
pub struct Parsed {
    pub diff: Arc<FileDiff>,
    /// In character cells.
    pub widest: usize,
}

impl Parsed {
    pub fn new(diff: FileDiff) -> Self {
        let widest = diff.widest();
        Self::measured(Arc::new(diff), widest)
    }

    pub fn measured(diff: Arc<FileDiff>, widest: usize) -> Self {
        let widest = widest.min(LONGEST + 32);
        Self { diff, widest }
    }

    /// A patch that Git or Butler wrote, which has to be whole.
    pub fn read(bytes: Vec<u8>) -> Option<Self> {
        let text: Arc<[u8]> = bytes.into();
        let mut problems = Vec::new();
        let length = text.len();
        let diff = parse_file(&text, 0..length, &mut problems);
        // A repository can be set up to write other names than a/ and b/.
        // Nothing here goes by the names.
        problems
            .iter()
            .all(|problem| problem.kind == ProblemKind::GitHeader)
            .then(|| Self::new(diff))
    }

    pub fn bytes(&self) -> usize {
        self.diff.text_bytes() + self.diff.index_bytes()
    }
}

/// The whole file around its changes.
pub struct Around {
    pub parsed: Parsed,
    pub inks: Option<Inks>,
}

/// What is known of the lines between hunks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Between {
    Nothing,
    /// Their number.
    Count,
    /// They can be read when someone asks.
    Lines,
}

/// The rows as they were last asked for.
struct Table {
    style: Style,
    rows: Rc<RowTable>,
}

/// Cells of code in a row of text, if lines wrap.
type Wrap = Option<usize>;

pub struct ReviewFile {
    pub parsed: Arc<Parsed>,
    pub inks: Signal<Option<Rc<Inks>>>,
    between: Between,
    around: OnceCell<(Around, u32)>,
    reveals: RefCell<BTreeMap<usize, Reveal>>,
    table: RefCell<Option<Table>>,
    pages: RefCell<Option<(Wrap, Rc<RowTable>, Rc<Pages>)>>,
    marks: RefCell<HashMap<(u32, u32), Rc<Marked>>>,
    found: RefCell<Option<(Query, Rc<RowTable>, Rc<Vec<Hit>>)>>,
}

impl ReviewFile {
    pub fn new(parsed: Parsed, between: Between) -> Self {
        Self {
            parsed: Arc::new(parsed),
            inks: Signal::new(None),
            between,
            around: OnceCell::new(),
            reveals: RefCell::default(),
            table: RefCell::default(),
            pages: RefCell::default(),
            marks: RefCell::default(),
            found: RefCell::default(),
        }
    }

    pub fn diff(&self) -> &FileDiff {
        &self.parsed.diff
    }

    /// Bytes that stay in memory for this file.
    pub fn bytes(&self) -> usize {
        let around = self.around.get().map_or(0, |(around, _)| {
            around.parsed.bytes() + around.inks.as_ref().map_or(0, Inks::bytes)
        });
        let inks = self.inks.get_untracked();
        self.parsed.bytes() + inks.map_or(0, |inks| inks.bytes()) + around
    }

    /// Keep the whole file, if it is still the file of this change.
    pub fn surround(&self, around: Around) -> bool {
        let Some(after) = self.diff().lines_after(&around.parsed.diff) else {
            return false;
        };
        self.table.take();
        self.around.set((around, after)).is_ok()
    }

    pub fn is_surrounded(&self) -> bool {
        self.around.get().is_some()
    }

    /// Lines hidden at a gap, as far as is known.
    fn gap_length(&self, gap: usize) -> Option<u32> {
        match self.diff().hunks.get(gap) {
            Some(hunk) => Some(hunk.hidden_before),
            None => self.around.get().map(|(_, after)| *after),
        }
    }

    pub fn reveal(&self, gap: usize, change: impl FnOnce(&mut Reveal, usize)) {
        if let Some(length) = self.gap_length(gap) {
            let mut reveals = self.reveals.borrow_mut();
            change(reveals.entry(gap).or_default(), length as usize);
            self.table.take();
        }
    }

    pub fn rows(&self, style: Style) -> Rc<RowTable> {
        let mut kept = self.table.borrow_mut();
        if let Some(table) = kept.as_ref()
            && table.style == style
        {
            return table.rows.clone();
        }
        let reveals = self.reveals.borrow();
        let gaps = Gaps {
            shown: self.between != Between::Nothing,
            known: self.is_surrounded(),
            reveals: &reveals,
            trailing: match self.around.get() {
                _ if self.between != Between::Lines => Trailing::None,
                Some((_, after)) => Trailing::Lines(*after),
                None => Trailing::Unknown,
            },
        };
        let rows = Rc::new(RowTable::new(self.diff(), style, &gaps));
        *kept = Some(Table {
            style,
            rows: rows.clone(),
        });
        rows
    }

    pub fn pages(&self, rows: &Rc<RowTable>, wrap: Wrap) -> Rc<Pages> {
        let mut kept = self.pages.borrow_mut();
        if let Some((known, table, pages)) = kept.as_ref()
            && *known == wrap
            && Rc::ptr_eq(table, rows)
        {
            return pages.clone();
        }
        let pages = Rc::new(match wrap {
            None => Pages::even(rows, METRICS),
            Some(width) => Pages::wrapped(rows, METRICS, |row| self.text_rows(row, width)),
        });
        *kept = Some((wrap, rows.clone(), pages.clone()));
        pages
    }

    /// Rows of text that one row takes when its lines wrap.
    pub fn text_rows(&self, row: &Row, width: usize) -> u32 {
        [Side::Old, Side::New]
            .into_iter()
            .filter_map(|side| self.text(&row.kind, side))
            .map(|text| wrap_points(&text, width).len() as u32 + 1)
            .max()
            .unwrap_or(1)
    }

    pub fn row_height(&self, row: &Row, wrap: Wrap) -> u32 {
        Pages::row_height(row, METRICS, |row| {
            wrap.map_or(1, |width| self.text_rows(row, width))
        })
    }

    /// The code of a row on one side.
    pub fn text(&self, row: &RowKind, side: Side) -> Option<Cow<'_, str>> {
        let index = match (*row, side) {
            (RowKind::Revealed { new, .. }, _) => {
                let (around, _) = self.around.get()?;
                let line = around.parsed.diff.line(Side::New, new - 1);
                return Some(shown(line));
            }
            (RowKind::Context { old, .. } | RowKind::Pair { old, .. }, Side::Old)
            | (RowKind::Removed(old), Side::Old) => old.index,
            (RowKind::Context { new, .. } | RowKind::Pair { new, .. }, Side::New)
            | (RowKind::Added(new), Side::New) => new.index,
            _ => return None,
        };
        Some(shown(self.diff().line(side, index)))
    }

    /// The code colors of a row on one side.
    pub fn colors<'a>(&'a self, inks: Option<&'a Inks>, row: &RowKind, side: Side) -> &'a [Piece] {
        let line =
            |side, LineRef { index, .. }| inks.map_or(&[][..], |inks| inks.line(side, index));
        match (*row, side) {
            (RowKind::Context { new, .. }, _) => line(Side::New, new),
            (RowKind::Pair { old, .. } | RowKind::Removed(old), Side::Old) => line(Side::Old, old),
            (RowKind::Pair { new, .. } | RowKind::Added(new), Side::New) => line(Side::New, new),
            (RowKind::Revealed { new, .. }, _) => {
                let around = self
                    .around
                    .get()
                    .and_then(|(around, _)| around.inks.as_ref());
                around.map_or(&[], |inks| inks.line(Side::New, new - 1))
            }
            _ => &[],
        }
    }

    /// The words that changed in a line that was edited.
    pub fn words(&self, side: Side, index: u32) -> Option<Rc<Marked>> {
        let other = self.diff().partner(side, index)?;
        let pair = match side {
            Side::Old => (index, other),
            Side::New => (other, index),
        };
        let mut kept = self.marks.borrow_mut();
        if kept.len() > 4096 {
            kept.clear();
        }
        let marks = kept.entry(pair).or_insert_with(|| {
            let text = |side, index| String::from_utf8_lossy(self.diff().line(side, index));
            Rc::new(changed_spans(
                &text(Side::Old, pair.0),
                &text(Side::New, pair.1),
            ))
        });
        Some(marks.clone())
    }

    /// The matches in this file, in the order they are shown.
    pub fn find(&self, query: &Query, rows: &Rc<RowTable>, limit: usize) -> Rc<Vec<Hit>> {
        let mut kept = self.found.borrow_mut();
        if let Some((known, table, hits)) = kept.as_ref()
            && known == query
            && Rc::ptr_eq(table, rows)
        {
            return hits.clone();
        }
        let split = matches!(&*self.table.borrow(), Some(table) if table.style == Style::Split);
        let mut hits = Vec::new();
        for row in rows.rows(0..rows.len()) {
            for side in [Side::Old, Side::New] {
                let same = matches!(row.kind, RowKind::Context { .. } | RowKind::Revealed { .. });
                if hits.len() >= limit || same && !split && side == Side::Old {
                    continue;
                }
                let Some((number, text)) = number(&row.kind, side).zip(self.text(&row.kind, side))
                else {
                    continue;
                };
                hits.extend(
                    query
                        .line_ranges(&text, limit - hits.len())
                        .into_iter()
                        .map(|range| Hit {
                            side,
                            line: number,
                            range,
                        }),
                );
            }
        }
        let hits = Rc::new(hits);
        *kept = Some((query.clone(), rows.clone(), hits.clone()));
        hits
    }
}

fn shown(line: &[u8]) -> Cow<'_, str> {
    if line.len() <= LONGEST {
        return String::from_utf8_lossy(line);
    }
    let text = String::from_utf8_lossy(&line[..LONGEST]);
    let text = text.trim_end_matches('\u{fffd}');
    format!("{text}… {} more bytes", line.len() - LONGEST).into()
}

/// The line number of a row on one side.
pub fn number(row: &RowKind, side: Side) -> Option<u32> {
    match (*row, side) {
        (RowKind::Revealed { old, .. }, Side::Old) => Some(old),
        (RowKind::Revealed { new, .. }, Side::New) => Some(new),
        (RowKind::Context { old, .. } | RowKind::Pair { old, .. }, Side::Old)
        | (RowKind::Removed(old), Side::Old) => Some(old.number),
        (RowKind::Context { new, .. } | RowKind::Pair { new, .. }, Side::New)
        | (RowKind::Added(new), Side::New) => Some(new.number),
        _ => None,
    }
}
