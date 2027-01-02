//! Reading a patch of any number of files, commits or sloppy hunks.
use crate::{FileChange, FileDiff, Hunk, HunkSide, names};
use memchr::memchr;
use std::{ops::Range, sync::Arc};

/// Something in the patch that was passed over or mended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Problem {
    /// Where in the patch's bytes.
    pub at: usize,
    pub kind: ProblemKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProblemKind {
    /// Text between files that belongs to none.
    UnknownText,
    GitHeader,
    HunkHeader,
    HunkLine,
    /// A hunk said another number of lines than it holds. What it holds
    /// counts.
    LineCount,
    /// A file without Git's header also has no hunk.
    NoHunks,
}

/// The files of one commit, or of a patch that names none.
#[derive(Clone, Debug, Default)]
pub struct Commit {
    /// The text before the first file: the message, in a mailed patch.
    pub preamble: Option<Range<usize>>,
    pub files: Vec<FileDiff>,
}

impl Commit {
    /// The commit a mailed patch names.
    pub fn sha<'a>(&self, text: &'a [u8]) -> Option<&'a str> {
        let preamble = &text[self.preamble.clone()?];
        let sha = preamble
            .strip_prefix(b"From ")?
            .split(|b| *b == b' ')
            .next()?;
        std::str::from_utf8(sha)
            .ok()
            .filter(|sha| !sha.is_empty() && sha.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub commits: Vec<Commit>,
    pub problems: Vec<Problem>,
}

/// Lines of a part of the text, each with its place and without its break.
#[derive(Clone)]
struct Lines<'a> {
    text: &'a [u8],
    at: usize,
    end: usize,
}

impl<'a> Lines<'a> {
    fn new(text: &'a [u8], range: Range<usize>) -> Self {
        Self {
            text,
            at: range.start,
            end: range.end,
        }
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = (usize, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= self.end {
            return None;
        }
        let start = self.at;
        let rest = &self.text[start..self.end];
        let length = memchr(b'\n', rest).unwrap_or(rest.len());
        self.at = start + length + 1;
        Some((start, &rest[..length]))
    }
}

pub fn parse_patches(text: &Arc<[u8]>) -> Parsed {
    let mut parsed = Parsed::default();
    for part in split_commits(text) {
        let commit = parse_commit(text, part, &mut parsed.problems);
        parsed.commits.push(commit);
    }
    parsed
}

fn split_commits(text: &[u8]) -> Vec<Range<usize>> {
    let boundary = |line: &[u8]| {
        line.strip_prefix(b"From ").is_some_and(|rest| {
            let sha = rest.iter().take_while(|b| b.is_ascii_hexdigit()).count();
            sha > 0 && rest.get(sha) == Some(&b' ') && rest.len() > sha + 1
        })
    };
    let starts = Lines::new(text, 0..text.len())
        .filter(|(at, line)| *at > 0 && boundary(line))
        .map(|(at, _)| at);
    split_at(0..text.len(), starts)
}

fn split_at(whole: Range<usize>, starts: impl Iterator<Item = usize>) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut from = whole.start;
    for start in starts {
        if start > from {
            parts.push(from..start);
        }
        from = start;
    }
    parts.push(from..whole.end);
    parts
}

fn parse_commit(text: &Arc<[u8]>, part: Range<usize>, problems: &mut Vec<Problem>) -> Commit {
    let mut commit = Commit::default();
    let git = Lines::new(text, part.clone()).any(|(_, line)| line.starts_with(b"diff --git"));
    let parts = if git {
        let starts = Lines::new(text, part.clone())
            .filter(|(_, line)| line.starts_with(b"diff --git"))
            .map(|(at, _)| at);
        split_at(part, starts)
    } else {
        split_plain(text, part)
    };
    for part in parts {
        let is_file = if git {
            text[part.clone()].starts_with(b"diff --git")
        } else {
            plain_header(Lines::new(text, part.clone()))
        };
        if is_file {
            commit.files.push(parse_file(text, part, problems));
        } else if commit.preamble.is_none() {
            commit.preamble = Some(part).filter(|part| !part.is_empty());
        } else {
            problems.push(Problem {
                at: part.start,
                kind: ProblemKind::UnknownText,
            });
        }
    }
    commit
}

/// Whether the next two lines are the `---` and `+++` of a file.
fn plain_header(mut lines: Lines<'_>) -> bool {
    let mut named = |marker: &[u8]| {
        lines.next().is_some_and(|(_, line)| {
            line.strip_prefix(marker).is_some_and(|rest| {
                rest.starts_with(b" ") | rest.starts_with(b"\t") && !rest.trim_ascii().is_empty()
            })
        })
    };
    named(b"---") && named(b"+++")
}

/// Without Git's headers, a file starts at `---` and `+++` outside a hunk. The
/// counts in hunk headers tell which lines are code that looks like that.
fn split_plain(text: &[u8], part: Range<usize>) -> Vec<Range<usize>> {
    let mut starts = Vec::new();
    let mut lines = Lines::new(text, part.clone());
    let (mut old, mut new) = (0u32, 0u32);
    loop {
        let here = lines.clone();
        let Some((at, line)) = lines.next() else {
            break;
        };
        if old > 0 || new > 0 {
            match line.first() {
                Some(b' ') => {
                    old = old.saturating_sub(1);
                    new = new.saturating_sub(1);
                }
                Some(b'-') => old = old.saturating_sub(1),
                Some(b'+') => new = new.saturating_sub(1),
                _ => {}
            }
        } else if plain_header(here) {
            starts.push(at);
            lines.next();
        } else if !starts.is_empty()
            && let Some(header) = HunkHeader::read(line)
        {
            (old, new) = (header.old.1, header.new.1);
        }
    }
    split_at(part, starts.into_iter())
}

struct HunkHeader {
    old: (u32, u32),
    new: (u32, u32),
    /// Where the heading starts in the line.
    heading: usize,
}

impl HunkHeader {
    fn read(line: &[u8]) -> Option<Self> {
        fn range(line: &[u8], at: &mut usize) -> Option<(u32, u32)> {
            let mut number = || {
                let digits = line[*at..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let text = std::str::from_utf8(&line[*at..*at + digits]).ok()?;
                *at += digits;
                text.parse().ok()
            };
            let start = number()?;
            let mut count = 1;
            if line.get(*at) == Some(&b',') {
                *at += 1;
                let digits = line[*at..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                count = std::str::from_utf8(&line[*at..*at + digits])
                    .ok()?
                    .parse()
                    .ok()?;
                *at += digits;
            }
            Some((start, count))
        }
        let mut at = 4;
        line.starts_with(b"@@ -").then_some(())?;
        let old = range(line, &mut at)?;
        line[at..].starts_with(b" +").then_some(())?;
        at += 2;
        let new = range(line, &mut at)?;
        line[at..].starts_with(b" @@").then_some(())?;
        at += 3;
        let heading = at + usize::from(line.get(at) == Some(&b' '));
        Some(Self { old, new, heading })
    }
}

impl FileDiff {
    fn new(text: Arc<[u8]>, base: usize) -> Self {
        Self {
            text,
            path: Vec::new(),
            previous: None,
            change: FileChange::Change,
            old_mode: None,
            new_mode: None,
            old_object: None,
            new_object: None,
            binary: false,
            hunks: Vec::new(),
            blocks: Vec::new(),
            old: Vec::new(),
            new: Vec::new(),
            base,
            added: 0,
            removed: 0,
        }
    }
}

/// Read one file's part of a patch. Problems are added to the list, and what
/// can be read is.
pub fn parse_file(text: &Arc<[u8]>, part: Range<usize>, problems: &mut Vec<Problem>) -> FileDiff {
    let mut file = FileDiff::new(text.clone(), part.start);
    let mut lines = Lines::new(text, part.clone()).peekable();
    let git = text[part.clone()].starts_with(b"diff --git");
    while let Some((at, line)) = lines.next_if(|(_, line)| !line.starts_with(b"@@ ")) {
        if !read_header(&mut file, line, git) {
            problems.push(Problem {
                at,
                kind: ProblemKind::GitHeader,
            });
        }
    }
    let mut end_of_last = 0;
    while let Some((at, line)) = lines.next() {
        // What a hunk leaves behind is a mailed patch's end, or stray text.
        if !line.starts_with(b"@@ ") {
            continue;
        }
        let Some(header) = HunkHeader::read(line) else {
            problems.push(Problem {
                at,
                kind: ProblemKind::HunkHeader,
            });
            continue;
        };
        let end = at + line.len();
        let heading = (at + header.heading).min(end)..end;
        read_hunk(&mut file, &header, heading, &mut lines, problems, at);
        if let Some(hunk) = file.hunks.last_mut() {
            hunk.hidden_before = hunk.new.before().saturating_sub(end_of_last);
            end_of_last = hunk.new.after();
        }
    }
    if !git {
        if file.hunks.is_empty() {
            problems.push(Problem {
                at: part.start,
                kind: ProblemKind::NoHunks,
            });
        }
        if file
            .previous
            .as_ref()
            .is_some_and(|name| *name != file.path)
        {
            file.change = if file.hunks.is_empty() {
                FileChange::RenamePure
            } else {
                FileChange::RenameChanged
            };
        } else if let [hunk] = &file.hunks[..] {
            // Without Git's word for it, an empty side tells.
            file.change = match (hunk.old.start, hunk.new.start) {
                (0, _) => FileChange::New,
                (_, 0) => FileChange::Deleted,
                _ => FileChange::Change,
            };
        }
    }
    if !matches!(
        file.change,
        FileChange::RenamePure | FileChange::RenameChanged
    ) {
        file.previous = None;
    }
    file.align();
    file
}

/// Take in a line above the first hunk. Answers whether it made sense.
fn read_header(file: &mut FileDiff, line: &[u8], git: bool) -> bool {
    if line.starts_with(b"diff --git") {
        let Some((old, new)) = names::git_header(line) else {
            return false;
        };
        file.previous = (old != new).then_some(old);
        file.path = new;
        return true;
    }
    for (marker, is_new) in [(b"---".as_slice(), false), (b"+++", true)] {
        let Some(name) = names::marker_name(line, marker) else {
            continue;
        };
        let name = names::decode(name, git);
        if name != b"/dev/null" {
            if !is_new {
                file.previous = Some(name.clone());
            }
            file.path = name;
        }
        return true;
    }
    if !git {
        return true;
    }
    let mode = |text: &[u8]| {
        let text = std::str::from_utf8(text.trim_ascii()).ok()?;
        u32::from_str_radix(text, 8).ok()
    };
    if let Some(rest) = line.strip_prefix(b"new mode ") {
        file.new_mode = mode(rest);
    } else if let Some(rest) = line.strip_prefix(b"old mode ") {
        file.old_mode = mode(rest);
    } else if let Some(rest) = line.strip_prefix(b"new file mode ") {
        file.change = FileChange::New;
        file.new_mode = mode(rest);
    } else if let Some(rest) = line.strip_prefix(b"deleted file mode ") {
        file.change = FileChange::Deleted;
        file.old_mode = mode(rest);
    } else if let Some(rest) = line.strip_prefix(b"similarity index ") {
        file.change = if rest.starts_with(b"100%") {
            FileChange::RenamePure
        } else {
            FileChange::RenameChanged
        };
    } else if let Some(rest) = line.strip_prefix(b"index ") {
        read_index(file, rest);
    } else if let Some(rest) = after(line, [b"rename from ", b"copy from "]) {
        file.previous = Some(names::decode(rest, false));
    } else if let Some(rest) = after(line, [b"rename to ", b"copy to "]) {
        file.path = names::decode(rest, false);
    } else if line.starts_with(b"Binary files ") || line.starts_with(b"GIT binary patch") {
        file.binary = true;
    }
    true
}

fn after<'a>(line: &'a [u8], starts: [&[u8]; 2]) -> Option<&'a [u8]> {
    starts
        .into_iter()
        .find_map(|start| line.strip_prefix(start))
}

fn read_index(file: &mut FileDiff, rest: &[u8]) {
    let Ok(rest) = std::str::from_utf8(rest) else {
        return;
    };
    let objects = rest.split_whitespace().next().unwrap_or_default();
    if let Some((old, new)) = objects.split_once("..") {
        let object = |id: &str| {
            (!id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
        };
        file.old_object = object(old);
        file.new_object = object(new);
    }
}

fn read_hunk<'a>(
    file: &mut FileDiff,
    header: &HunkHeader,
    heading: Range<usize>,
    lines: &mut std::iter::Peekable<Lines<'a>>,
    problems: &mut Vec<Problem>,
    at: usize,
) {
    let first_block = file.blocks.len();
    let side = |(start, count): (u32, u32), index: usize| HunkSide {
        start,
        count,
        index: index as u32,
        no_newline: false,
    };
    let mut old = side(header.old, file.old.len());
    let mut new = side(header.new, file.new.len());
    let (mut old_read, mut new_read) = (0, 0);
    let mut last = None;
    while let Some((at, line)) = lines.next_if(|(_, line)| !line.starts_with(b"@@ ")) {
        if old_read >= old.count && new_read >= new.count {
            let body = matches!(line.first(), Some(b' ' | b'+' | b'-'))
                // `-- ` above Git's version ends a mailed patch.
                && line != b"-- "
                && line != b"--";
            if !body && !line.starts_with(b"\\") {
                break;
            }
        }
        let start = (at - file.base) as u32 + 1;
        let range = start..start + line.len().saturating_sub(1) as u32;
        match line.first() {
            Some(b' ') => {
                file.push_context(first_block, range);
                old_read += 1;
                new_read += 1;
            }
            Some(sign @ (b'-' | b'+')) => {
                let is_new = *sign == b'+';
                file.push_changed(first_block, range, is_new);
                old_read += u32::from(!is_new);
                new_read += u32::from(is_new);
            }
            Some(b'\\') => {
                old.no_newline |= matches!(last, Some(b' ' | b'-'));
                new.no_newline |= matches!(last, Some(b' ' | b'+'));
                continue;
            }
            // Blank lines at the end part two commits of a mailed patch.
            None | Some(b'\r') if lines.clone().all_blank() => break,
            _ => {
                problems.push(Problem {
                    at,
                    kind: ProblemKind::HunkLine,
                });
                continue;
            }
        }
        last = line.first().copied();
    }
    if (old_read, new_read) != (old.count, new.count) {
        problems.push(Problem {
            at,
            kind: ProblemKind::LineCount,
        });
        // The header's place in the file holds. A side without lines names the
        // line before it, and one with lines names its first.
        for (side, read) in [(&mut old, old_read), (&mut new, new_read)] {
            side.start = side.before() + u32::from(read > 0);
            side.count = read;
        }
    }
    file.hunks.push(Hunk {
        old,
        new,
        hidden_before: 0,
        heading,
        blocks: first_block..file.blocks.len(),
    });
}

trait AllBlank {
    fn all_blank(self) -> bool;
}

impl<'a> AllBlank for std::iter::Peekable<Lines<'a>> {
    /// Whether only blank lines come before the next hunk.
    fn all_blank(self) -> bool {
        self.take_while(|(_, line)| !line.starts_with(b"@@ "))
            .all(|(_, line)| line.trim_ascii().is_empty())
    }
}
