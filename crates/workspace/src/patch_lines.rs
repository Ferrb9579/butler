//! Patches as plain lists of lines, for tests to look into.
use butler_diffs::{Gaps, Row, RowKind, RowTable, Side, Style, parse_file};
use std::sync::Arc;

#[derive(Debug, Eq, PartialEq)]
pub struct Line {
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: Vec<u8>,
}

pub struct Patch {
    pub file: butler_diffs::FileDiff,
    pub lines: Vec<Line>,
}

/// One file's patch. Anything wrong in it fails the test.
pub fn read(bytes: &[u8]) -> Patch {
    let text: Arc<[u8]> = bytes.into();
    let mut problems = Vec::new();
    let file = parse_file(&text, 0..text.len(), &mut problems);
    assert_eq!(problems, [], "{}", String::from_utf8_lossy(bytes));
    let rows = RowTable::new(&file, Style::Unified, &Gaps::HIDDEN);
    let line = |Row { kind, .. }| {
        let (old, new, side, index) = match kind {
            RowKind::Context { old, new } => {
                (Some(old.number), Some(new.number), Side::New, new.index)
            }
            RowKind::Removed(old) => (Some(old.number), None, Side::Old, old.index),
            RowKind::Added(new) => (None, Some(new.number), Side::New, new.index),
            _ => return None,
        };
        let text = file.line(side, index).to_vec();
        Some(Line { old, new, text })
    };
    let lines = rows.rows(0..rows.len()).filter_map(line).collect();
    Patch { file, lines }
}
