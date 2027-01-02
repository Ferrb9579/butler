//! Rows in small groups with known heights, so that a list of any length can
//! show the few that are on screen.
use crate::{Row, RowTable};
use std::ops::Range;

/// Heights in whole pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metrics {
    pub line: u32,
    pub gap: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    pub rows: Range<u32>,
    pub top: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Pages {
    starts: Vec<(u32, u32)>,
    rows: u32,
    height: u32,
}

impl Pages {
    pub const ROWS: u32 = 16;

    /// Every line takes one row of text.
    pub fn even(table: &RowTable, metrics: Metrics) -> Self {
        let mut gaps = table.gap_rows().peekable();
        let mut pages = Self::default();
        let mut row = 0;
        while row < table.len() {
            let end = (row + Self::ROWS).min(table.len());
            let mut height = (end - row) * metrics.line;
            while gaps.next_if(|gap| *gap < end).is_some() {
                height = height - metrics.line + metrics.gap;
            }
            pages.push(row, height);
            row = end;
        }
        pages.rows = table.len();
        pages
    }

    /// Lines wrap. `lines` answers how many rows of text one takes.
    pub fn wrapped(table: &RowTable, metrics: Metrics, mut lines: impl FnMut(&Row) -> u32) -> Self {
        let mut pages = Self::default();
        let (mut first, mut height) = (0, 0);
        for (at, row) in (0..).zip(table.rows(0..table.len())) {
            if at > first && (at - first == Self::ROWS || height >= Self::ROWS * metrics.line) {
                pages.push(first, height);
                (first, height) = (at, 0);
            }
            height += Self::row_height(&row, metrics, &mut lines);
        }
        if first < table.len() {
            pages.push(first, height);
        }
        pages.rows = table.len();
        pages
    }

    pub fn row_height(row: &Row, metrics: Metrics, mut lines: impl FnMut(&Row) -> u32) -> u32 {
        match row.kind {
            crate::RowKind::Gap { .. } => metrics.gap,
            _ => metrics.line * lines(row).max(1),
        }
    }

    fn push(&mut self, row: u32, height: u32) {
        self.starts.push((row, self.height));
        self.height += height;
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn page(&self, index: usize) -> Option<Page> {
        let (row, top) = *self.starts.get(index)?;
        let (next, bottom) = self
            .starts
            .get(index + 1)
            .copied()
            .unwrap_or((self.rows, self.height));
        Some(Page {
            rows: row..next,
            top,
            height: bottom - top,
        })
    }

    pub fn page_of_row(&self, row: u32) -> usize {
        self.starts
            .partition_point(|(first, _)| *first <= row)
            .saturating_sub(1)
    }

    pub fn page_at(&self, top: u32) -> usize {
        self.starts
            .partition_point(|(_, first)| *first <= top)
            .saturating_sub(1)
    }
}
