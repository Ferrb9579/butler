//! Read the counted hunks of one committed patch for the stacked and split
//! viewers. The patch header is not used to decide which file may be opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineKind {
    Context,
    Deletion,
    Addition,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line<'a> {
    pub kind: LineKind,
    pub old: Option<u64>,
    pub new: Option<u64>,
    pub text: &'a [u8],
    pub no_newline_at_end: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hunk<'a> {
    pub old_start: u64,
    pub old_count: u64,
    pub new_start: u64,
    pub new_count: u64,
    pub heading: &'a [u8],
    pub lines: Vec<Line<'a>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FilePatch<'a> {
    pub binary: bool,
    pub mode_change: Option<ModeChange>,
    pub hunks: Vec<Hunk<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModeChange {
    pub old: u32,
    pub new: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidPatch;

pub fn parse_file_patch(bytes: &[u8]) -> Result<FilePatch<'_>, InvalidPatch> {
    if bytes.is_empty() {
        return Ok(FilePatch::default());
    }
    let mut lines = bytes
        .strip_suffix(b"\n")
        .ok_or(InvalidPatch)?
        .split(|b| *b == b'\n')
        .peekable();
    if !lines
        .next()
        .is_some_and(|line| line.starts_with(b"diff --git "))
    {
        return Err(InvalidPatch);
    }
    let mut patch = FilePatch::default();
    let mut has_metadata = false;
    let mut old_mode = None;
    let mut new_mode = None;
    let mut has_old_path = false;
    let mut has_new_path = false;
    while let Some(line) = lines.next_if(|line| !line.starts_with(b"@@ ")) {
        match line {
            [b'-', b'-', b'-', b' ', ..] if !has_old_path && !has_new_path => {
                has_old_path = true;
            }
            [b'+', b'+', b'+', b' ', ..] if has_old_path && !has_new_path => {
                has_new_path = true;
            }
            [
                b'o',
                b'l',
                b'd',
                b' ',
                b'm',
                b'o',
                b'd',
                b'e',
                b' ',
                mode @ ..,
            ] if old_mode.is_none() => {
                old_mode = Some(parse_mode(mode)?);
            }
            [
                b'n',
                b'e',
                b'w',
                b' ',
                b'm',
                b'o',
                b'd',
                b'e',
                b' ',
                mode @ ..,
            ] if new_mode.is_none() => {
                new_mode = Some(parse_mode(mode)?);
            }
            _ if line.starts_with(b"Binary files ") && line.ends_with(b" differ") => {
                patch.binary = true;
                has_metadata = true;
            }
            _ if [
                b"index ".as_slice(),
                b"new file mode ",
                b"deleted file mode ",
                b"similarity index ",
                b"dissimilarity index ",
                b"rename from ",
                b"rename to ",
                b"copy from ",
                b"copy to ",
            ]
            .iter()
            .any(|prefix| line.starts_with(prefix)) =>
            {
                has_metadata = true;
            }
            _ => return Err(InvalidPatch),
        }
    }
    patch.mode_change = match (old_mode, new_mode) {
        (Some(old), Some(new)) if old != new => Some(ModeChange { old, new }),
        (None, None) => None,
        _ => return Err(InvalidPatch),
    };
    has_metadata |= patch.mode_change.is_some();
    if has_old_path != has_new_path || lines.peek().is_none() && (has_old_path || !has_metadata) {
        return Err(InvalidPatch);
    }
    while let Some(header) = lines.next() {
        if patch.binary {
            return Err(InvalidPatch);
        }
        let (old_start, old_count, new_start, new_count, heading) = parse_header(header)?;
        let mut hunk = Hunk {
            old_start,
            old_count,
            new_start,
            new_count,
            heading,
            lines: Vec::new(),
        };
        let mut old_index = 0u64;
        let mut new_index = 0u64;
        while old_index < old_count || new_index < new_count {
            let (prefix, text) = lines
                .next()
                .and_then(<[u8]>::split_first)
                .ok_or(InvalidPatch)?;
            let (kind, old, new) = match prefix {
                b' ' => (LineKind::Context, true, true),
                b'-' => (LineKind::Deletion, true, false),
                b'+' => (LineKind::Addition, false, true),
                _ => return Err(InvalidPatch),
            };
            if old && old_index >= old_count || new && new_index >= new_count {
                return Err(InvalidPatch);
            }
            let old_number = if old {
                Some(old_start.checked_add(old_index).ok_or(InvalidPatch)?)
            } else {
                None
            };
            let new_number = if new {
                Some(new_start.checked_add(new_index).ok_or(InvalidPatch)?)
            } else {
                None
            };
            old_index += u64::from(old);
            new_index += u64::from(new);
            let no_newline_at_end = lines
                .next_if(|line| *line == b"\\ No newline at end of file")
                .is_some();
            hunk.lines.push(Line {
                kind,
                old: old_number,
                new: new_number,
                text,
                no_newline_at_end,
            });
        }
        patch.hunks.push(hunk);
    }
    Ok(patch)
}

type Header<'a> = (u64, u64, u64, u64, &'a [u8]);
fn parse_header(line: &[u8]) -> Result<Header<'_>, InvalidPatch> {
    let line = line.strip_prefix(b"@@ -").ok_or(InvalidPatch)?;
    let (old, rest) = split_at(line, b" +").ok_or(InvalidPatch)?;
    let (new, section) = split_at(rest, b" @@").ok_or(InvalidPatch)?;
    let (old_start, old_count) = range(old)?;
    let (new_start, new_count) = range(new)?;
    let heading = if section.is_empty() {
        section
    } else {
        section.strip_prefix(b" ").ok_or(InvalidPatch)?
    };
    Ok((old_start, old_count, new_start, new_count, heading))
}

fn range(bytes: &[u8]) -> Result<(u64, u64), InvalidPatch> {
    let mut parts = bytes.splitn(2, |b| *b == b',');
    let start = number(parts.next().ok_or(InvalidPatch)?)?;
    let count = parts.next().map(number).transpose()?.unwrap_or(1);
    if start == 0 && count != 0 {
        return Err(InvalidPatch);
    }
    Ok((start, count))
}

fn split_at<'a>(bytes: &'a [u8], delimiter: &[u8]) -> Option<(&'a [u8], &'a [u8])> {
    let index = bytes
        .windows(delimiter.len())
        .position(|p| p == delimiter)?;
    Some((&bytes[..index], &bytes[index + delimiter.len()..]))
}

fn parse_mode(bytes: &[u8]) -> Result<u32, InvalidPatch> {
    if bytes.len() != 6 || !bytes.iter().all(|b| matches!(b, b'0'..=b'7')) {
        return Err(InvalidPatch);
    }
    let mode = std::str::from_utf8(bytes).map_err(|_| InvalidPatch)?;
    u32::from_str_radix(mode, 8).map_err(|_| InvalidPatch)
}

fn number(bytes: &[u8]) -> Result<u64, InvalidPatch> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(InvalidPatch);
    }
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|n| n.parse().ok())
        .ok_or(InvalidPatch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines_in_each_scope_without_decoding_source_bytes() {
        let patch = parse_file_patch(b"diff --git a/file b/file\n--- a/file\n+++ b/file\n@@ -2,2 +2,3 @@ fn run\n keep\n-old\n\\ No newline at end of file\n+new\n+\tend\xff\n\\ No newline at end of file\n").unwrap();
        let hunk = &patch.hunks[0];
        assert_eq!(hunk.heading, b"fn run");
        let lanes = hunk
            .lines
            .iter()
            .map(|line| (line.old, line.new, line.no_newline_at_end))
            .collect::<Vec<_>>();
        assert_eq!(
            lanes,
            vec![
                (Some(2), Some(2), false),
                (Some(3), None, true),
                (None, Some(3), false),
                (None, Some(4), true)
            ]
        );
        assert_eq!(hunk.lines[3].text, b"\tend\xff");
    }

    #[test]
    fn supports_root_additions_rename_only_and_binary_headers() {
        let root = parse_file_patch(b"diff --git a/file b/file\n@@ -0,0 +1 @@\n+\n").unwrap();
        assert_eq!(root.hunks[0].lines[0].new, Some(1));
        assert_eq!(root.hunks[0].lines[0].old, None);
        assert_eq!(root.hunks[0].lines[0].text, b"");
        let binary =
            parse_file_patch(b"diff --git a/file b/file\nBinary files a/file and b/file differ\n")
                .unwrap();
        assert!(binary.binary);
        let rename =
            parse_file_patch(b"diff --git a/file b/other\nrename from file\nrename to other\n")
                .unwrap();
        assert!(rename.hunks.is_empty() && !rename.binary);
    }

    #[test]
    fn mode_only_changes_have_no_hunks_but_preserve_both_modes() {
        let patch =
            parse_file_patch(b"diff --git a/tool.sh b/tool.sh\nold mode 100644\nnew mode 100755\n")
                .unwrap();
        assert_eq!(
            patch.mode_change,
            Some(ModeChange {
                old: 0o100644,
                new: 0o100755
            })
        );
        assert!(patch.hunks.is_empty());
        for bytes in [
            &b"diff --git a/a b/a\nold mode 100644\n"[..],
            &b"diff --git a/a b/a\nold mode 100848\nnew mode 100755\n"[..],
        ] {
            assert_eq!(parse_file_patch(bytes), Err(InvalidPatch));
        }
    }

    #[test]
    fn rejects_unfinished_hunks_and_a_second_file() {
        for malformed in [
            &b"diff --git a/a b/a\n@@ -1,2 +1,2 @@\n unchanged\n"[..],
            &b"diff --git a/a b/a\n@@ -1 +1 @@\n+newline\n unchanged\n"[..],
            &b"diff --git a/a b/a\n"[..],
            &b"diff --git a/a b/a\n--- a/a\n+++ b/a\n"[..],
            &b"diff --git a/a b/a\nindex 10..20 100644\nunexpected patch header\n"[..],
            &b"diff --git a/a b/a\ndiff --git a/b b/b\n"[..],
            &b"diff --git a/a b/a\n@@ -1 +1 @@\n unfinished"[..],
        ] {
            assert_eq!(parse_file_patch(malformed), Err(InvalidPatch));
        }
    }
}
