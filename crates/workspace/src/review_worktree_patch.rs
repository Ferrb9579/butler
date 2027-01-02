//! Bounded in-memory unified patches. Only descriptor-read bytes and verified
//! commit blobs reach this formatter. It does not call Git or materialize a
//! copy of the user's files on disk.
use crate::line_edits::LineEdits;
use crate::review_index::{FileComparison, WorktreeSummary, WorktreeSummaryUnavailable};
use std::io::Write;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Edit<'a> {
    Context(&'a [u8]),
    Delete(&'a [u8]),
    Add(&'a [u8]),
}

impl Edit<'_> {
    fn changed(&self) -> bool {
        !matches!(self, Self::Context(_))
    }

    fn counts(&self) -> (usize, usize) {
        match self {
            Self::Context(_) => (1, 1),
            Self::Delete(_) => (1, 0),
            Self::Add(_) => (0, 1),
        }
    }
}

/// Produce a single patch for the existing review renderer. The path is
/// carried by its owning file row, never interpolated into the patch header.
pub fn working_patch(comparison: &FileComparison) -> Result<Vec<u8>, WorktreeSummaryUnavailable> {
    working_patch_with_whitespace(comparison, false)
}

pub fn working_patch_with_whitespace(
    comparison: &FileComparison,
    hide_whitespace: bool,
) -> Result<Vec<u8>, WorktreeSummaryUnavailable> {
    working_patch_with_context(comparison, hide_whitespace, false)
}

pub(super) fn working_patch_with_context(
    comparison: &FileComparison,
    hide_whitespace: bool,
    expanded_context: bool,
) -> Result<Vec<u8>, WorktreeSummaryUnavailable> {
    let summary = comparison.change_summary_with_whitespace(hide_whitespace)?;
    if summary == WorktreeSummary::Unchanged {
        return Ok(Vec::new());
    }
    let mut out = b"diff --git a/working-file b/working-file\n".to_vec();
    if let (Some(old), Some(new)) = (comparison.committed.as_ref(), comparison.working.as_ref()) {
        if old.executable != new.executable {
            let mode = |executable| if executable { "100755" } else { "100644" };
            writeln!(
                out,
                "old mode {}\nnew mode {}",
                mode(old.executable),
                mode(new.executable)
            )
            .unwrap();
        }
    } else if comparison.committed.is_none() {
        let mode = if comparison
            .working
            .as_ref()
            .is_some_and(|file| file.executable)
        {
            "100755"
        } else {
            "100644"
        };
        writeln!(out, "new file mode {mode}").unwrap();
    } else {
        let mode = if comparison
            .committed
            .as_ref()
            .is_some_and(|file| file.executable)
        {
            "100755"
        } else {
            "100644"
        };
        writeln!(out, "deleted file mode {mode}").unwrap();
    }

    match summary {
        WorktreeSummary::ModeOnly => return Ok(out),
        WorktreeSummary::Binary => {
            out.extend_from_slice(b"Binary files a/working-file and b/working-file differ\n");
            return Ok(out);
        }
        WorktreeSummary::Text { .. } => {}
        WorktreeSummary::Unchanged => unreachable!(),
    }
    let old = comparison
        .committed
        .as_ref()
        .map(|file| file.bytes.as_slice())
        .unwrap_or_default();
    let normalized = comparison
        .normalized_working()
        .map_err(WorktreeSummaryUnavailable::Normalization)?;
    let new = normalized.as_deref().unwrap_or_default();
    let compared = LineEdits::new(old, new, hide_whitespace);
    let edits = edits(&compared);
    if edits.iter().all(|edit| !edit.changed()) {
        // An empty file can still be added or removed.
        return Ok(out);
    }
    writeln!(
        out,
        "--- {}",
        if comparison.committed.is_some() {
            "a/working-file"
        } else {
            "/dev/null"
        }
    )
    .unwrap();
    writeln!(
        out,
        "+++ {}",
        if comparison.working.is_some() {
            "b/working-file"
        } else {
            "/dev/null"
        }
    )
    .unwrap();
    let mut first = 0;
    let mut consumed = (0, 0);
    let context = if expanded_context { edits.len() } else { 3 };
    while let Some(next) = first_change(&edits, first) {
        let start = next.saturating_sub(context).max(first);
        consumed = count(&edits[first..start], consumed);
        let mut last = next;
        while let Some(next) = first_change(&edits, last + 1) {
            if next - last > context * 2 + 1 {
                break;
            }
            last = next;
        }
        let end = (last + context + 1).min(edits.len());
        let counts = count(&edits[start..end], (0, 0));
        let range_start = |used, length| if length == 0 { used } else { used + 1 };
        writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            range_start(consumed.0, counts.0),
            counts.0,
            range_start(consumed.1, counts.1),
            counts.1
        )
        .unwrap();
        for edit in &edits[start..end] {
            let (prefix, text) = match edit {
                Edit::Context(text) => (b' ', text),
                Edit::Delete(text) => (b'-', text),
                Edit::Add(text) => (b'+', text),
            };
            out.push(prefix);
            out.extend_from_slice(text);
            if !text.ends_with(b"\n") {
                out.extend_from_slice(b"\n\\ No newline at end of file\n");
            }
        }
        consumed = (consumed.0 + counts.0, consumed.1 + counts.1);
        first = end;
    }
    Ok(out)
}

fn first_change(edits: &[Edit<'_>], start: usize) -> Option<usize> {
    edits
        .get(start..)?
        .iter()
        .position(Edit::changed)
        .map(|i| start + i)
}

fn count(edits: &[Edit<'_>], start: (usize, usize)) -> (usize, usize) {
    edits.iter().fold(start, |(old, new), edit| {
        let (a, b) = edit.counts();
        (old + a, new + b)
    })
}

/// Every line in the order a patch has it. Lines that stay are shown as they
/// are now.
fn edits<'a>(compared: &LineEdits<'a>) -> Vec<Edit<'a>> {
    let mut edits = Vec::with_capacity(compared.old.len().max(compared.new.len()));
    let mut at = 0;
    for (old, new) in &compared.changes {
        edits.extend(
            compared.new[at..new.start]
                .iter()
                .copied()
                .map(Edit::Context),
        );
        edits.extend(compared.old[old.clone()].iter().copied().map(Edit::Delete));
        edits.extend(compared.new[new.clone()].iter().copied().map(Edit::Add));
        at = new.end;
    }
    edits.extend(compared.new[at..].iter().copied().map(Edit::Context));
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        patch_lines::read,
        review_index::{Attribute, FileVersion, ReviewAttributes},
    };

    fn comparison(old: Option<&[u8]>, new: Option<&[u8]>) -> FileComparison {
        let wrap = |bytes: &[u8]| FileVersion {
            bytes: bytes.to_vec(),
            executable: false,
        };
        FileComparison {
            committed: old.map(wrap),
            working: new.map(wrap),
            attributes: ReviewAttributes {
                filter: Attribute::Unspecified,
                text: Attribute::Set,
                eol: Attribute::Named(b"crlf".to_vec()),
                encoding: Attribute::Unspecified,
                diff: Attribute::Unspecified,
            },
        }
    }

    #[test]
    fn normalized_text_patch_has_original_line_numbers_and_one_edit_each() {
        let clean = comparison(Some(b"alpha\nbeta\n"), Some(b"alpha\r\nbeta\r\n"));
        assert!(working_patch(&clean).unwrap().is_empty());
        let changed = comparison(Some(b"alpha\nbeta\n"), Some(b"alpha\r\ngamma\r\n"));
        let bytes = working_patch(&changed).unwrap();
        let patch = read(&bytes);
        assert_eq!(patch.lines[1].text, b"beta");
        assert_eq!(patch.lines[1].old, Some(2));
        assert_eq!(patch.lines[2].text, b"gamma");
        assert_eq!(patch.lines[2].new, Some(2));
    }

    #[test]
    fn disjoint_changes_form_separate_hunks_and_keep_missing_newline() {
        let old = b"old\n1\n2\n3\n4\n5\n6\n7\n8\nlast\n";
        let new = b"new\n1\n2\n3\n4\n5\n6\n7\n8\nend";
        let bytes = working_patch(&comparison(Some(old), Some(new))).unwrap();
        let patch = read(&bytes);
        assert_eq!(patch.file.hunks.len(), 2);
        assert_eq!(patch.file.hunks[1].new.start, 7);
        assert!(patch.file.hunks[1].new.no_newline);
        let added = working_patch(&comparison(None, Some(b"hello"))).unwrap();
        let patch = read(&added);
        assert_eq!(patch.file.hunks[0].old.start, 0);
        assert_eq!(patch.lines[0].new, Some(1));
        assert!(patch.file.hunks[0].new.no_newline);
    }
}
