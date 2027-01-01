//! Validate a second, full-context read before revealing omitted lines.
//! A working file can change with the same HEAD: no stale update may replace
//! any currently displayed line, mode indicator or edit.
use crate::review_patch::{FilePatch, Line, LineKind};

#[derive(Debug, Eq, PartialEq)]
pub struct ContextGap<'h, 'text> {
    /// Zero is before the first hunk. The hunk count marks the trailing gap.
    pub before_hunk: usize,
    pub lines: &'h [Line<'text>],
}

pub fn expanded_gaps<'h, 'text>(
    partial: &FilePatch<'_>,
    candidate: &'h FilePatch<'text>,
) -> Option<Vec<ContextGap<'h, 'text>>> {
    if partial.binary
        || candidate.binary
        || partial.mode_change != candidate.mode_change
        || partial.hunks.is_empty()
    {
        return None;
    }
    // A successful bounded complete-context request is a single hunk.
    let [whole] = candidate.hunks.as_slice() else {
        return None;
    };
    let starts_first = |start, count| if count == 0 { start == 0 } else { start == 1 };
    if !starts_first(whole.old_start, whole.old_count)
        || !starts_first(whole.new_start, whole.new_count)
    {
        return None;
    }
    let mut gaps = Vec::new();
    let mut cursor = 0;
    for (number, hunk) in partial.hunks.iter().enumerate() {
        let first = hunk.lines.first()?;
        let missing = cursor;
        while whole.lines.get(cursor)? != first {
            if whole.lines[cursor].kind != LineKind::Context {
                return None;
            }
            cursor += 1;
        }
        if missing != cursor {
            gaps.push(ContextGap {
                before_hunk: number,
                lines: &whole.lines[missing..cursor],
            });
        }
        let end = cursor.checked_add(hunk.lines.len())?;
        if whole.lines.get(cursor..end)? != hunk.lines {
            return None;
        }
        cursor = end;
    }
    let remaining = &whole.lines[cursor..];
    if remaining.iter().any(|line| line.kind != LineKind::Context) {
        return None;
    }
    if !remaining.is_empty() {
        gaps.push(ContextGap {
            before_hunk: partial.hunks.len(),
            lines: remaining,
        });
    }
    Some(gaps)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reveal {
    pub from_start: usize,
    pub from_end: usize,
}

impl Reveal {
    pub fn reveal(&mut self, len: usize, direction: RevealDirection) {
        const CHUNK: usize = 100;
        let visible = self.from_start.saturating_add(self.from_end).min(len);
        let amount = (len - visible).min(CHUNK);
        match direction {
            RevealDirection::FromStart => self.from_start += amount,
            RevealDirection::FromEnd => self.from_end += amount,
        }
    }

    pub fn split<T>(self, lines: &[T]) -> (&[T], usize, &[T]) {
        let start = self.from_start.min(lines.len());
        let end = lines.len() - self.from_end.min(lines.len() - start);
        if start == end {
            (lines, 0, &[])
        } else {
            (&lines[..start], end - start, &lines[end..])
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevealDirection {
    FromStart,
    FromEnd,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_patch::parse_file_patch;

    const HEADER: &str = "diff --git a/x b/x\n--- a/x\n+++ b/x\n";
    const PARTIAL: &str = "@@ -2 +2 @@\n-old a\n+new a\n@@ -5 +5 @@\n-old b\n+new b\n";
    const FULL: &str =
        "@@ -1,6 +1,6 @@\n before\n-old a\n+new a\n middle a\n middle b\n-old b\n+new b\n after\n";

    #[test]
    fn hydrates_only_the_original_hunks_missing_context_with_both_numbers() {
        let partial = format!("{HEADER}{PARTIAL}");
        let full = format!("{HEADER}{FULL}");
        let partial = parse_file_patch(partial.as_bytes()).unwrap();
        let full = parse_file_patch(full.as_bytes()).unwrap();
        let gaps = expanded_gaps(&partial, &full).unwrap();
        let out: Vec<_> = gaps
            .iter()
            .map(|gap| {
                (
                    gap.before_hunk,
                    gap.lines
                        .iter()
                        .map(|line| (line.old, line.new, line.text))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            out,
            [
                (0, vec![(Some(1), Some(1), b"before".as_slice())]),
                (
                    1,
                    vec![
                        (Some(3), Some(3), b"middle a".as_slice()),
                        (Some(4), Some(4), b"middle b".as_slice())
                    ]
                ),
                (2, vec![(Some(6), Some(6), b"after".as_slice())]),
            ]
        );
    }

    #[test]
    fn stale_edits_and_mislabeled_full_hunks_are_rejected_instead_of_rendered() {
        let partial = format!("{HEADER}{PARTIAL}");
        let partial = parse_file_patch(partial.as_bytes()).unwrap();
        for candidate in [
            FULL.replace("+new a", "+a stale draft"),
            FULL.replace(" middle a", "-old middle\n+changed since list"),
            FULL.replace("@@ -1,6 +1,6", "@@ -3,6 +3,6"),
        ] {
            let candidate = format!("{HEADER}{candidate}");
            let parsed = parse_file_patch(candidate.as_bytes()).unwrap();
            assert!(expanded_gaps(&partial, &parsed).is_none());
        }
    }

    #[test]
    fn expanding_either_edge_reveals_bounded_non_overlapping_chunks() {
        let lines: Vec<_> = (1..=232).collect();
        let mut shown = Reveal::default();
        assert_eq!(shown.split(&lines), (&[][..], 232, &[][..]));
        shown.reveal(lines.len(), RevealDirection::FromEnd);
        let (before, left, after) = shown.split(&lines);
        assert!(before.is_empty());
        assert_eq!(
            (left, after.first(), after.last()),
            (132, Some(&133), Some(&232))
        );
        shown.reveal(lines.len(), RevealDirection::FromStart);
        let (before, left, after) = shown.split(&lines);
        assert_eq!((before.len(), left, after.len()), (100, 32, 100));
        shown.reveal(lines.len(), RevealDirection::FromStart);
        assert_eq!(shown.split(&lines), (lines.as_slice(), 0, &[][..]));
    }
}
