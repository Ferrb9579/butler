//! Read-only metadata for a checked Git index. Paths are stored as bytes;
//! inspecting a conflict never picks one of the merge stages implicitly.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexEntry {
    pub mode: u32,
    pub oid: String,
    pub stage: u8,
    pub path: Vec<u8>,
}

/// Parse the built-in `git ls-files --stage -z` format. Only a complete
/// response is suitable for review: a truncated record is not a deletion.
fn review_path(path: &[u8]) -> bool {
    !path
        .split(|b| *b == b'/')
        .any(|part| matches!(part, b"" | b"." | b".." | b".git"))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorktreeInventory {
    pub index: Vec<IndexEntry>,
    pub untracked: Vec<Vec<u8>>,
}

pub fn parse_untracked(raw: &[u8]) -> Option<Vec<Vec<u8>>> {
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let fields = raw.strip_suffix(b"\0")?;
    fields
        .split(|b| *b == 0)
        .map(|path| {
            // Git appends a slash for a nested non-indexed repo. Preserve the
            // slash as an explicit directory marker; do not traverse it.
            let checked = path.strip_suffix(b"/").unwrap_or(path);
            review_path(checked).then(|| path.to_vec())
        })
        .collect()
}

pub fn parse_index(raw: &[u8]) -> Option<Vec<IndexEntry>> {
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let raw = raw.strip_suffix(b"\0")?;
    let mut entries = Vec::new();
    for record in raw.split(|b| *b == 0) {
        let tab = record.iter().position(|b| *b == b'\t')?;
        let path = &record[tab + 1..];
        if !review_path(path) {
            return None;
        }
        let mut fields = record[..tab].split(|byte| *byte == b' ');
        let mode = match fields.next()? {
            b"100644" => 0o100644,
            b"100755" => 0o100755,
            b"120000" => 0o120000,
            b"160000" => 0o160000,
            _ => return None,
        };
        let oid = std::str::from_utf8(fields.next()?).ok()?;
        if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let stage = match fields.next()? {
            [stage @ b'0'..=b'3'] => stage - b'0',
            _ => return None,
        };
        if fields.next().is_some() {
            return None;
        }
        entries.push(IndexEntry {
            path: path.to_vec(),
            mode,
            oid: oid.to_ascii_lowercase(),
            stage,
        });
    }
    Some(entries)
}

/// What Git noted of a file when it last looked at it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexTimes<'a> {
    pub mode: u32,
    pub oid: &'a str,
    pub stage: u8,
    pub path: &'a [u8],
    /// Seconds and nanoseconds.
    pub ctime: (i64, i64),
    pub mtime: (i64, i64),
    pub inode: u32,
    pub size: u32,
}

/// Reads `git ls-files --stage --debug -z`. Git does not promise that format,
/// so whatever is not understood gives nothing at all.
pub fn parse_index_times(raw: &[u8]) -> Option<Vec<IndexTimes<'_>>> {
    fn line<'a>(rest: &mut &'a [u8], name: &str) -> Option<&'a str> {
        let end = rest.iter().position(|byte| *byte == b'\n')?;
        let line = std::str::from_utf8(&rest[..end]).ok()?;
        *rest = &rest[end + 1..];
        line.trim_start().strip_prefix(name)
    }
    fn time(text: &str) -> Option<(i64, i64)> {
        let (seconds, nanos) = text.trim().split_once(':')?;
        Some((seconds.parse().ok()?, nanos.parse().ok()?))
    }
    let mut entries = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let end = rest.iter().position(|byte| *byte == 0)?;
        let (entry, after) = (&rest[..end], &rest[end + 1..]);
        rest = after;
        let tab = entry.iter().position(|byte| *byte == b'\t')?;
        let mut head = std::str::from_utf8(&entry[..tab]).ok()?.split(' ');
        let mode = u32::from_str_radix(head.next()?, 8).ok()?;
        let (oid, stage) = (head.next()?, head.next()?.parse().ok()?);
        let ctime = time(line(&mut rest, "ctime:")?)?;
        let mtime = time(line(&mut rest, "mtime:")?)?;
        let (_, inode) = line(&mut rest, "dev:")?.split_once("ino:")?;
        line(&mut rest, "uid:")?;
        let (size, _) = line(&mut rest, "size:")?.split_once("flags:")?;
        entries.push(IndexTimes {
            mode,
            oid,
            stage,
            path: &entry[tab + 1..],
            ctime,
            mtime,
            inode: inode.trim().parse().ok()?,
            size: size.trim().parse().ok()?,
        });
    }
    Some(entries)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Attribute {
    Unspecified,
    Set,
    Unset,
    Named(Vec<u8>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewAttributes {
    pub filter: Attribute,
    pub text: Attribute,
    pub eol: Attribute,
    pub encoding: Attribute,
    pub diff: Attribute,
}

/// Attributes are declarations only. Their presence never authorizes
/// invoking Git filters or diff drivers while reading a working file.
pub fn parse_review_attribute_batch<'a>(
    raw: &[u8],
    paths: impl IntoIterator<Item = &'a [u8]>,
) -> Option<Vec<ReviewAttributes>> {
    let mut items = raw.strip_suffix(b"\0")?.split(|b| *b == 0);
    let attrs: Option<Vec<_>> = paths
        .into_iter()
        .map(|path| {
            let mut read = |expected: &[u8]| {
                if items.next()? != path || items.next()? != expected {
                    return None;
                }
                Some(match items.next()? {
                    b"unspecified" => Attribute::Unspecified,
                    b"set" => Attribute::Set,
                    b"unset" => Attribute::Unset,
                    value => Attribute::Named(value.to_vec()),
                })
            };
            Some(ReviewAttributes {
                filter: read(b"filter")?,
                text: read(b"text")?,
                eol: read(b"eol")?,
                encoding: read(b"working-tree-encoding")?,
                diff: read(b"diff")?,
            })
        })
        .collect();
    if items.next().is_some() { None } else { attrs }
}

/// Immutable original and descriptor-read working copy. A missing file is
/// distinct from a denied/unsupported read, which the caller must not count
/// as a deletion. No repository filters have transformed the bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileVersion {
    pub executable: bool,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileComparison {
    pub committed: Option<FileVersion>,
    pub working: Option<FileVersion>,
    pub attributes: ReviewAttributes,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewNormalizationUnsupported {
    Filter,
    Encoding,
}

/// What `text=auto` goes by: bytes that look like text, and whole line ends
/// of Windows. The rules are those of Git's `convert.c`.
struct AutoText {
    text: bool,
    windows_ends: bool,
}

impl AutoText {
    fn of(bytes: &[u8]) -> Self {
        let (mut printable, mut other) = (0_usize, 0_usize);
        let (mut zero, mut lone_return, mut windows_ends) = (false, false, false);
        for (place, byte) in bytes.iter().enumerate() {
            match byte {
                b'\r' if bytes.get(place + 1) == Some(&b'\n') => windows_ends = true,
                b'\r' => lone_return = true,
                b'\n' => {}
                0x08 | b'\t' | 0x0c | 0x1b => printable += 1,
                0 => zero = true,
                1..=31 | 127 => other += 1,
                _ => printable += 1,
            }
        }
        // An old editor's mark for the end of a file.
        if bytes.last() == Some(&0x1a) {
            other -= 1;
        }
        Self {
            text: !zero && !lone_return && other <= printable >> 7,
            windows_ends,
        }
    }
}

impl FileComparison {
    /// Compare `text` or explicit `eol` checkin bytes. Keep the original
    /// buffer unchanged and let explicit -text take precedence over eol.
    /// With `text=auto`, a file that was committed with Windows line ends
    /// keeps them, and one that is not text stays as it is.
    pub fn normalized_working(
        &self,
    ) -> Result<Option<std::borrow::Cow<'_, [u8]>>, ReviewNormalizationUnsupported> {
        use self::{Attribute::*, ReviewNormalizationUnsupported::*};
        use std::borrow::Cow;
        let Some(working) = self.working.as_ref() else {
            return Ok(None);
        };
        if matches!(self.attributes.filter, Set | Named(_)) {
            return Err(Filter);
        }
        if matches!(self.attributes.encoding, Set | Named(_)) {
            return Err(Encoding);
        }
        let normalize = match &self.attributes.text {
            Set => true,
            Unset => false,
            Named(value) if value == b"auto" => {
                let kept = self.committed.as_ref().is_some_and(|old| {
                    let old = AutoText::of(&old.bytes);
                    old.text && old.windows_ends
                });
                !kept && AutoText::of(&working.bytes).text
            }
            _ => {
                matches!(&self.attributes.eol, Named(value) if matches!(value.as_slice(), b"lf" | b"crlf"))
            }
        };
        let bytes = working.bytes.as_slice();
        if !normalize || !bytes.windows(2).any(|pair| pair == b"\r\n") {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let joined = bytes
            .iter()
            .enumerate()
            .filter_map(|(i, byte)| {
                (*byte != b'\r' || bytes.get(i + 1) != Some(&b'\n')).then_some(*byte)
            })
            .collect();
        Ok(Some(Cow::Owned(joined)))
    }

    pub fn is_content_modified(&self) -> Result<bool, ReviewNormalizationUnsupported> {
        let working = self.normalized_working()?;
        Ok(self.committed.as_ref().map(|old| old.bytes.as_slice()) != working.as_deref())
    }
}
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorktreeSummary {
    Unchanged,
    ModeOnly,
    Binary,
    Text { added: usize, removed: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorktreeSummaryUnavailable {
    Normalization(ReviewNormalizationUnsupported),
    NamedDiffDriver,
}

impl FileComparison {
    /// Totals for bounded plain working-copy diffs; not a substitute for a
    /// complete text patch. Declared filters or custom diff drivers cannot
    /// be used by this read-only backend.
    pub fn change_summary(&self) -> Result<WorktreeSummary, WorktreeSummaryUnavailable> {
        self.change_summary_with_whitespace(false)
    }

    pub fn change_summary_with_whitespace(
        &self,
        hide_whitespace: bool,
    ) -> Result<WorktreeSummary, WorktreeSummaryUnavailable> {
        use self::{Attribute::*, WorktreeSummary::*};
        let current = self
            .normalized_working()
            .map_err(WorktreeSummaryUnavailable::Normalization)?;
        let base = self.committed.as_ref().map(|old| old.bytes.as_slice());
        if base == current.as_deref() {
            return Ok(
                if self.committed.as_ref().map(|v| v.executable)
                    != self.working.as_ref().map(|v| v.executable)
                {
                    ModeOnly
                } else {
                    Unchanged
                },
            );
        }
        let old = base.unwrap_or_default();
        let new = current.as_deref().unwrap_or_default();
        let binary = |bytes: &[u8]| bytes[..bytes.len().min(8000)].contains(&0);
        match self.attributes.diff {
            Unset => return Ok(Binary),
            Named(_) => return Err(WorktreeSummaryUnavailable::NamedDiffDriver),
            Unspecified if binary(old) || binary(new) => return Ok(Binary),
            _ => {}
        }
        let (added, removed) =
            crate::line_edits::LineEdits::new(old, new, hide_whitespace).totals();
        if added == 0
            && removed == 0
            && let (Some(before), Some(after)) = (&self.committed, &self.working)
        {
            return Ok(if before.executable == after.executable {
                Unchanged
            } else {
                ModeOnly
            });
        }
        Ok(Text { added, removed })
    }
}

// Git -w compares equal text lines regardless of the ASCII whitespace
// within them (including a final line terminator). It does not join lines
// or ignore inserted blank rows. Keep original bytes for patch emission.
pub(crate) fn whitespace_line_ids(old: &[&[u8]], new: &[&[u8]]) -> (Vec<usize>, Vec<usize>) {
    use std::collections::HashMap;
    let mut ids = HashMap::<Vec<u8>, usize>::new();
    let mut index = |lines: &[&[u8]]| {
        lines
            .iter()
            .map(|line| {
                let compact = line
                    .iter()
                    .copied()
                    .filter(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
                    .collect();
                let unique = ids.len();
                *ids.entry(compact).or_insert(unique)
            })
            .collect()
    };
    (index(old), index(new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflict_stages_and_non_utf8_index_paths_are_lossless() {
        let oid = "a".repeat(40);
        let mut records = format!("100644 {oid} 1\tconflict\0").into_bytes();
        records.extend(format!("100644 {oid} 2\tconflict\0").as_bytes());
        records.extend(format!("160000 {oid} 0\tsubmodule\0").as_bytes());
        records.extend(format!("100755 {oid} 0\t").as_bytes());
        records.extend(b"tab\tpath\xff\0");
        let entries = parse_index(&records).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.stage).collect::<Vec<_>>(),
            [1, 2, 0, 0]
        );
        assert_eq!(entries[2].mode, 0o160000);
        assert_eq!(entries[3].path, b"tab\tpath\xff");
        records.pop();
        assert!(parse_index(&records).is_none());
        for path in ["", "/root", "a//b", "../b", "x/.git/HEAD"] {
            assert!(parse_index(format!("100644 {oid} 0\t{path}\0").as_bytes()).is_none());
        }
    }

    #[test]
    fn nested_directory_marker_is_not_confused_with_a_file_or_outside_path() {
        assert_eq!(
            parse_untracked(b"one\ttwo\0nested/\0").unwrap(),
            vec![b"one\ttwo".to_vec(), b"nested/".to_vec()]
        );
        assert!(parse_untracked(b"x/../\0").is_none());
        assert!(parse_untracked(b"missing sentinel").is_none());
    }

    #[test]
    fn attribute_records_are_bound_to_ordered_literal_paths() {
        let raw = b"one\tfile\0filter\0driver\0one\tfile\0text\0set\0one\tfile\0eol\0lf\0one\tfile\0working-tree-encoding\0unspecified\0one\tfile\0diff\0unset\0";
        let path = b"one\tfile".as_slice();
        let other = b"-other\nraw-\xff".as_slice();
        let second = b"-other\nraw-\xff\0filter\0unspecified\0-other\nraw-\xff\0text\0unset\0-other\nraw-\xff\0eol\0unspecified\0-other\nraw-\xff\0working-tree-encoding\0unspecified\0-other\nraw-\xff\0diff\0set\0";
        let joined = [raw.as_slice(), second.as_slice()].concat();
        let batch = parse_review_attribute_batch(&joined, [path, other]).unwrap();
        let attrs = &batch[0];
        assert_eq!(attrs.filter, Attribute::Named(b"driver".to_vec()));
        assert_eq!(attrs.text, Attribute::Set);
        assert_eq!(attrs.eol, Attribute::Named(b"lf".to_vec()));
        assert_eq!(attrs.diff, Attribute::Unset);
        assert_eq!(batch[1].diff, Attribute::Set);
        assert!(parse_review_attribute_batch(&joined, [path]).is_none());
        assert!(parse_review_attribute_batch(&joined, [other, path]).is_none());
        assert!(parse_review_attribute_batch(&joined[..joined.len() - 2], [path, other]).is_none());
    }

    #[test]
    fn automatic_text_is_what_git_would_add() {
        let version = |bytes: &[u8]| FileVersion {
            executable: false,
            bytes: bytes.to_vec(),
        };
        let long = b"word\r\n".repeat(200);
        let cases: [(&[u8], &[u8]); 9] = [
            (b"a\nb\n", b"a\r\nc\r\n"),
            (b"a\r\nb\r\n", b"a\r\nc\r\n"),
            (b"a\nb\n", b"a\r\nlone\rc\r\n"),
            (b"a\nb\n", b"a\r\nzero\0\r\n"),
            (b"a\nb\n", b"a\r\nbell\x07\r\n"),
            (b"a\nb\n", b"a\r\nend\r\n\x1a"),
            (b"a\0\r\n", b"now text\r\n"),
            (b"plain\n", &long),
            (b"plain\n", b""),
        ];
        let folder = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(folder.path())
                .args(["-c", "core.autocrlf=false", "-c", "core.safecrlf=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
            output.stdout
        };
        git(&["init", "-q"]);
        for (place, (old, new)) in cases.into_iter().enumerate() {
            let name = format!("file{place}");
            let attributes = folder.path().join(".gitattributes");
            let _ = std::fs::remove_file(&attributes);
            std::fs::write(folder.path().join(&name), old).unwrap();
            git(&["add", &name]);
            std::fs::write(&attributes, "* text=auto\n").unwrap();
            std::fs::write(folder.path().join(&name), new).unwrap();
            git(&["add", &name]);
            let expected = git(&["show", &format!(":{name}")]);
            let file = FileComparison {
                committed: Some(version(old)),
                working: Some(version(new)),
                attributes: ReviewAttributes {
                    text: Attribute::Named(b"auto".to_vec()),
                    filter: Attribute::Unspecified,
                    eol: Attribute::Unspecified,
                    encoding: Attribute::Unspecified,
                    diff: Attribute::Unspecified,
                },
            };
            let found = file.normalized_working().unwrap().unwrap();
            assert_eq!(found.as_ref(), expected.as_slice(), "{name}");
        }
    }

    #[test]
    fn edit_totals_preserve_newline_and_trim_large_unchanged_context() {
        let totals =
            |old: &[u8], new: &[u8]| crate::line_edits::LineEdits::new(old, new, false).totals();
        assert_eq!(totals(b"a\nb", b"a\nb\n"), (1, 1));
        assert_eq!(totals(b"a\nold\nend\n", b"a\nnew\nend\n"), (1, 1));
        assert_eq!(totals(b"", b"a\n"), (1, 0));
        assert_eq!(totals(b"a\n", b""), (0, 1));
        let prefix = b"same\n".repeat(5_000);
        let mut old = prefix.clone();
        let mut new = prefix;
        old.extend(b"old\n");
        new.extend(b"new\n");
        assert_eq!(totals(&old, &new), (1, 1));
        assert_eq!(
            totals(&b"x\n".repeat(1001), &b"y\n".repeat(1001)),
            (1001, 1001)
        );
    }

    #[test]
    fn times_of_the_index_are_read_whole_or_not_at_all() {
        let raw = b"100755 abc 0\ta b\n.sh\0  ctime: 12:34\n  mtime: 56:0\n  \
            dev: 65024\tino: 7\n  uid: 0\tgid: 0\n  size: 9\tflags: 0\n";
        let found = parse_index_times(raw).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].mode, found[0].oid), (0o100755, "abc"));
        assert_eq!(found[0].path, b"a b\n.sh");
        assert_eq!((found[0].ctime, found[0].mtime), ((12, 34), (56, 0)));
        assert_eq!((found[0].inode, found[0].size), (7, 9));
        assert!(parse_index_times(&raw[..raw.len() - 4]).is_none());
        assert!(parse_index_times(b"100644 abc 0\ta\0  changed: 1\n").is_none());
    }
}
