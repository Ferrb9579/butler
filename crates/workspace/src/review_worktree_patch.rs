//! Bounded in-memory unified patches. Only descriptor-read bytes and verified
//! commit blobs reach this formatter. It does not call Git or materialize a
//! copy of the user's files on disk.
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
    let edits =
        compute_edits(old, new, hide_whitespace).ok_or(WorktreeSummaryUnavailable::LargeText)?;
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

fn compute_edits<'a>(old: &'a [u8], new: &'a [u8], hide_whitespace: bool) -> Option<Vec<Edit<'a>>> {
    let old: Vec<_> = old.split_inclusive(|b| *b == b'\n').collect();
    let new: Vec<_> = new.split_inclusive(|b| *b == b'\n').collect();
    let keys = hide_whitespace.then(|| crate::review_index::whitespace_line_ids(&old, &new));
    let equal = |i: usize, j: usize| match &keys {
        Some((old, new)) => old[i] == new[j],
        None => old[i] == new[j],
    };
    let common = old.len().min(new.len());
    let leading = (0..common).take_while(|&i| equal(i, i)).count();
    let trailing = (0..common - leading)
        .take_while(|&i| equal(old.len() - 1 - i, new.len() - 1 - i))
        .count();
    let middle_old = &old[leading..old.len() - trailing];
    let middle_new = &new[leading..new.len() - trailing];
    let mut edits = Vec::new();
    edits.extend(new[..leading].iter().copied().map(Edit::Context));
    if middle_old.is_empty() {
        edits.extend(middle_new.iter().copied().map(Edit::Add));
    } else if middle_new.is_empty() {
        edits.extend(middle_old.iter().copied().map(Edit::Delete));
    } else {
        if middle_old.len().checked_mul(middle_new.len())? > 1_000_000 {
            return None;
        }
        let stride = middle_new.len() + 1;
        let mut table = vec![0u32; (middle_old.len() + 1).checked_mul(stride)?];
        for i in (0..middle_old.len()).rev() {
            for j in (0..middle_new.len()).rev() {
                let at = i * stride + j;
                table[at] = if equal(leading + i, leading + j) {
                    table[at + stride + 1] + 1
                } else {
                    table[at + stride].max(table[at + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < middle_old.len() || j < middle_new.len() {
            if i < middle_old.len() && j < middle_new.len() && equal(leading + i, leading + j) {
                edits.push(Edit::Context(middle_new[j]));
                i += 1;
                j += 1;
            } else if i < middle_old.len()
                && (j == middle_new.len()
                    || table[(i + 1) * stride + j] >= table[i * stride + j + 1])
            {
                edits.push(Edit::Delete(middle_old[i]));
                i += 1;
            } else {
                edits.push(Edit::Add(middle_new[j]));
                j += 1;
            }
        }
    }
    edits.extend(
        new[new.len() - trailing..]
            .iter()
            .copied()
            .map(Edit::Context),
    );
    Some(edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        review_index::{Attribute, FileVersion, ReviewAttributes},
        review_patch::parse_file_patch,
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
        let patch = parse_file_patch(&bytes).unwrap();
        assert_eq!(patch.hunks[0].lines[1].text, b"beta");
        assert_eq!(patch.hunks[0].lines[1].old, Some(2));
        assert_eq!(patch.hunks[0].lines[2].text, b"gamma");
        assert_eq!(patch.hunks[0].lines[2].new, Some(2));
    }

    #[test]
    fn disjoint_changes_form_separate_hunks_and_keep_missing_newline() {
        let old = b"old\n1\n2\n3\n4\n5\n6\n7\n8\nlast\n";
        let new = b"new\n1\n2\n3\n4\n5\n6\n7\n8\nend";
        let bytes = working_patch(&comparison(Some(old), Some(new))).unwrap();
        let patch = parse_file_patch(&bytes).unwrap();
        assert_eq!(patch.hunks.len(), 2);
        assert_eq!(patch.hunks[1].new_start, 7);
        assert!(patch.hunks[1].lines.last().unwrap().no_newline_at_end);
        let added = working_patch(&comparison(None, Some(b"hello"))).unwrap();
        let patch = parse_file_patch(&added).unwrap();
        assert_eq!(patch.hunks[0].old_start, 0);
        assert_eq!(patch.hunks[0].lines[0].new, Some(1));
        assert!(patch.hunks[0].lines[0].no_newline_at_end);
    }
}
