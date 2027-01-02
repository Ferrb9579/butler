//! Which lines of a file changed. The comparing itself is `imara-diff`'s,
//! which stays quick however long the file is and however much of it changed.
use imara_diff::{Algorithm, Diff, InternedInput};
use std::ops::Range;

/// Lines compared by a number that is the same for lines counted as equal.
#[derive(Clone, Copy, Default)]
struct Line<'a> {
    id: usize,
    text: &'a [u8],
}

impl PartialEq for Line<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}
impl Eq for Line<'_> {}
impl std::hash::Hash for Line<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}
impl AsRef<[u8]> for Line<'_> {
    fn as_ref(&self) -> &[u8] {
        self.text
    }
}

/// Two texts by line, each with its line break, and where they differ.
pub struct LineEdits<'a> {
    pub old: Vec<&'a [u8]>,
    pub new: Vec<&'a [u8]>,
    /// Lines taken out and the lines put in their place, in order.
    pub changes: Vec<(Range<usize>, Range<usize>)>,
}

impl<'a> LineEdits<'a> {
    pub fn new(old: &'a [u8], new: &'a [u8], hide_whitespace: bool) -> Self {
        let lines = |text: &'a [u8]| -> Vec<&'a [u8]> {
            text.split_inclusive(|byte| *byte == b'\n').collect()
        };
        let (old, new) = (lines(old), lines(new));
        let changes = if hide_whitespace {
            let (old_ids, new_ids) = crate::review_index::whitespace_line_ids(&old, &new);
            let named = |ids: Vec<usize>, lines: &[&'a [u8]]| -> Vec<Line<'a>> {
                ids.into_iter()
                    .zip(lines)
                    .map(|(id, text)| Line { id, text })
                    .collect()
            };
            compare(named(old_ids, &old), named(new_ids, &new))
        } else {
            compare(old.clone(), new.clone())
        };
        Self { old, new, changes }
    }

    /// How many lines were added and removed.
    pub fn totals(&self) -> (usize, usize) {
        self.changes
            .iter()
            .fold((0, 0), |(added, removed), (old, new)| {
                (added + new.len(), removed + old.len())
            })
    }
}

fn compare<T: Default + std::hash::Hash + Eq + AsRef<[u8]>>(
    old: Vec<T>,
    new: Vec<T>,
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut input = InternedInput::default();
    input.update_before(old.into_iter());
    input.update_after(new.into_iter());
    let mut diff = Diff::compute(Algorithm::Myers, &input);
    // Move each change to where a person would say it is, as Git does.
    diff.postprocess_lines(&input);
    let wide = |range: Range<u32>| range.start as usize..range.end as usize;
    diff.hunks()
        .map(|hunk| (wide(hunk.before), wide(hunk.after)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_any_size_is_compared() {
        let text = |lines: usize, every: usize| -> Vec<u8> {
            let line = |n: usize| match n % every {
                0 => format!("other {n}\n"),
                _ => format!("line {n}\n"),
            };
            (0..lines).map(line).collect::<String>().into_bytes()
        };
        let (old, few, all) = (text(20_000, 20_001), text(20_000, 100), text(20_000, 1));
        assert_eq!(LineEdits::new(&old, &few, false).totals(), (199, 199));
        assert_eq!(LineEdits::new(&old, &all, false).totals(), (19_999, 19_999));
    }

    #[test]
    fn lines_outside_the_changes_are_the_same() {
        let (old, new) = (b"a\nb \n\nc\nd".as_slice(), b"a\nb\n\nx\nc\nd\n".as_slice());
        for hide in [false, true] {
            let edits = LineEdits::new(old, new, hide);
            let (mut left, mut right) = (0, 0);
            for (gone, come) in &edits.changes {
                assert_eq!(gone.start - left, come.start - right);
                (left, right) = (gone.end, come.end);
            }
            assert_eq!(edits.old.len() - left, edits.new.len() - right);
            // Without white space only the added line is left.
            assert_eq!(edits.totals(), if hide { (1, 0) } else { (3, 2) });
        }
    }
}
