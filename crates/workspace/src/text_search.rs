//! Finds words in the files of a project.
//!
//! ripgrep's libraries find the lines. The expression a person wrote then
//! says where in a line the words are, so that an answer never depends on
//! how the line was found.
use crate::project_file_views::{ContentResults, Index, LineMatch, Nearby};
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use std::{
    fs::File,
    io::{self, Read},
    num::NonZero,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    thread,
};

/// As much as the largest project that Butler lists, and then some.
const INPUT_BYTES: u64 = 512 * 1024 * 1024;
const FILE_BYTES: u64 = 64 * 1024 * 1024;
const RESULTS: usize = 1000;
const PER_FILE: usize = 100;
/// A longer line is generated, and looking for every match in it is slow.
const LINE_BYTES: usize = 4 * 1024 * 1024;
/// A file that is not text nearly always shows it this early.
const FIRST_BYTES: u64 = 64 * 1024;
/// What one reader takes at a time.
const SHARE: usize = 16;
/// Starting a reader costs more than it saves for fewer files than this.
const WORTH_A_READER: usize = 64;
const MOST_READERS: usize = 8;
const EXPRESSION_BYTES: usize = 1024 * 1024;

/// What to look for.
pub struct Pattern {
    words: regex::Regex,
    /// `None` for the few expressions that only make sense line by line.
    lines: Option<RegexMatcher>,
}

impl Pattern {
    pub fn new(source: &str, match_case: bool) -> Result<Self, String> {
        let words = regex::RegexBuilder::new(source)
            .case_insensitive(!match_case)
            .size_limit(EXPRESSION_BYTES)
            .build()
            .map_err(|error| format!("Invalid search pattern: {error}"))?;
        let lines = RegexMatcherBuilder::new()
            .case_insensitive(!match_case)
            .multi_line(true)
            .crlf(true)
            .size_limit(4 * EXPRESSION_BYTES)
            .build(source)
            .ok()
            // It knows no line end when the expression has one, or names the
            // beginning or end of the text, which here is that of the line.
            .filter(|lines| lines.line_terminator().is_some());
        Ok(Self { words, lines })
    }
}

/// What one file came to.
struct Found {
    rows: Vec<LineMatch>,
    incomplete: bool,
}

/// Search the file itself, not the 1 MiB preview response. T3's workspace
/// search is independent of its editable preview limit too.
pub(crate) fn search_contents(
    root: &Path,
    index: &Index,
    pattern: &Pattern,
    cancel: &AtomicBool,
) -> ContentResults {
    let shares: Vec<_> = index.paths.chunks(SHARE).collect();
    let next = AtomicUsize::new(0);
    let (rows, bytes) = (AtomicUsize::new(0), AtomicU64::new(0));
    // Shares are taken in order, so what was read is always the beginning of
    // the list, however the readers got on with it.
    let read = || {
        let mut read = Vec::new();
        let Ok(mut reader) = Reader::new(root, pattern) else {
            return read;
        };
        while !cancel.load(Ordering::Relaxed)
            && rows.load(Ordering::Relaxed) < RESULTS
            && bytes.load(Ordering::Relaxed) < INPUT_BYTES
        {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(paths) = shares.get(at) else {
                break;
            };
            for (place, path) in paths.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(found) = reader.search(path, &bytes) else {
                    continue;
                };
                rows.fetch_add(found.rows.len(), Ordering::Relaxed);
                if found.incomplete || !found.rows.is_empty() {
                    read.push((at * SHARE + place, found));
                }
            }
        }
        read
    };
    let readers = thread::available_parallelism()
        .map_or(1, NonZero::get)
        .min(MOST_READERS)
        .min(index.paths.len().div_ceil(WORTH_A_READER));
    let mut read = if readers <= 1 {
        read()
    } else {
        thread::scope(|scope| {
            let others: Vec<_> = (0..readers).map(|_| scope.spawn(read)).collect();
            others
                .into_iter()
                .flat_map(|other| other.join().expect("a reader never panics"))
                .collect()
        })
    };
    read.sort_unstable_by_key(|(place, _)| *place);

    let ended = next.load(Ordering::Relaxed) >= shares.len();
    let mut result = ContentResults {
        rows: Vec::new(),
        incomplete: index.truncated || !ended || cancel.load(Ordering::Relaxed),
    };
    for (_, found) in read {
        let room = RESULTS - result.rows.len();
        result.incomplete |= found.incomplete || found.rows.len() > room;
        result.rows.extend(found.rows.into_iter().take(room));
    }
    result
}

struct Reader<'a> {
    files: Nearby,
    pattern: &'a Pattern,
    searcher: Searcher,
    text: Vec<u8>,
}

impl<'a> Reader<'a> {
    fn new(root: &Path, pattern: &'a Pattern) -> io::Result<Self> {
        Ok(Self {
            files: Nearby::new(root)?,
            pattern,
            searcher: SearcherBuilder::new()
                .line_number(true)
                .bom_sniffing(false)
                .line_terminator(LineTerminator::crlf())
                .build(),
            text: Vec::new(),
        })
    }

    fn search(&mut self, path: &Path, total: &AtomicU64) -> io::Result<Found> {
        let (file, length) = self.files.open(path)?;
        self.text.clear();
        let whole = self.read(file, length);
        total.fetch_add(self.text.len() as u64, Ordering::Relaxed);
        let mut lines = Lines {
            path,
            words: &self.pattern.words,
            found: Found {
                rows: Vec::new(),
                incomplete: !whole?,
            },
        };
        let mut text = self.text.as_slice();
        if memchr::memchr(0, text).is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if lines.found.incomplete {
            // Never match a partial line: anchors and boundaries would lie.
            text = &text[..memchr::memrchr(b'\n', text).map_or(0, |at| at + 1)];
        }
        let text = text.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(text);
        match &self.pattern.lines {
            Some(pattern) => self.searcher.search_slice(pattern, text, &mut lines)?,
            None => {
                for (at, line) in text.split_inclusive(|byte| *byte == b'\n').enumerate() {
                    if !lines.read(at + 1, line)? {
                        break;
                    }
                }
            }
        }
        let found = lines.found;
        // A file that is not text has no lines to show.
        if !found.rows.is_empty() && std::str::from_utf8(text).is_err() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.text.capacity() > 8 * 1024 * 1024 {
            self.text = Vec::new();
        }
        Ok(found)
    }

    /// Whether all of the file was read. Stops early at one that is not text.
    fn read(&mut self, mut file: File, length: u64) -> io::Result<bool> {
        self.text
            .reserve(usize::try_from(length.min(FILE_BYTES) + 1).unwrap_or(0));
        (&mut file).take(FIRST_BYTES).read_to_end(&mut self.text)?;
        if memchr::memchr(0, &self.text).is_some() {
            return Ok(true);
        }
        file.take(FILE_BYTES + 1 - FIRST_BYTES)
            .read_to_end(&mut self.text)?;
        Ok(self.text.len() as u64 <= FILE_BYTES)
    }
}

struct Lines<'a> {
    path: &'a Path,
    words: &'a regex::Regex,
    found: Found,
}

impl Lines<'_> {
    /// Notes the matches in a line. Says whether there is room for more.
    fn read(&mut self, number: usize, text: &[u8]) -> io::Result<bool> {
        if text.len() > LINE_BYTES {
            self.found.incomplete = true;
            return Ok(true);
        }
        let text = std::str::from_utf8(text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let text = text
            .strip_suffix("\r\n")
            .or_else(|| text.strip_suffix('\n'))
            .unwrap_or(text);
        for hit in self.words.find_iter(text).filter(|hit| !hit.is_empty()) {
            if self.found.rows.len() == PER_FILE {
                self.found.incomplete = true;
                return Ok(false);
            }
            let (excerpt, start, end) = clipped_excerpt(text, hit.start(), hit.end());
            self.found.rows.push(LineMatch {
                path: self.path.to_owned(),
                line: number,
                excerpt,
                start,
                end,
            });
        }
        Ok(true)
    }
}

impl Sink for &mut Lines<'_> {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, line: &SinkMatch<'_>) -> io::Result<bool> {
        let number = line.line_number().and_then(|at| usize::try_from(at).ok());
        self.read(number.ok_or(io::ErrorKind::InvalidData)?, line.bytes())
    }
}

fn clipped_excerpt(text: &str, start: usize, end: usize) -> (String, usize, usize) {
    const MAX: usize = 512;
    if text.len() <= MAX {
        return (text.to_owned(), start, end);
    }
    let mut left = start.saturating_sub(48);
    while !text.is_char_boundary(left) {
        left -= 1;
    }
    let mut right = (left + MAX).min(text.len());
    while !text.is_char_boundary(right) {
        right -= 1;
    }
    let prefix = if left > 0 { "…" } else { "" };
    let suffix = if right < text.len() { "…" } else { "" };
    (
        format!("{prefix}{}{suffix}", &text[left..right]),
        prefix.len() + start - left,
        prefix.len() + end.min(right) - left,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RealPath, project_file_views::index_local};
    use std::{fs, path::PathBuf};

    fn project() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().real_path().unwrap();
        (folder, root)
    }

    fn search(root: &Path, pattern: &Pattern) -> ContentResults {
        let index = index_local(root).unwrap();
        search_contents(root, &index, pattern, &AtomicBool::new(false))
    }

    /// The same search done the slow and obvious way.
    fn read_line_by_line(text: &str, words: &regex::Regex) -> Vec<(usize, usize, usize)> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        text.split_inclusive('\n')
            .enumerate()
            .flat_map(|(at, line)| {
                let line = line.strip_suffix('\n').unwrap_or(line);
                let line = line.strip_suffix('\r').unwrap_or(line);
                words
                    .find_iter(line)
                    .filter(|hit| !hit.is_empty())
                    .map(|hit| (at + 1, hit.start(), hit.end()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn every_kind_of_expression_finds_what_reading_line_by_line_finds() {
        let (_folder, root) = project();
        let pieces = [
            "foo", "Foo", "bar", " ", "  ", "é", "ß", "K", "x1", "_", "(", "-", "\t", "日本", "",
        ];
        let mut number = 7_u64;
        let mut pick = |most: usize| {
            number = number
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(number >> 33).unwrap() % most
        };
        for round in 0..24 {
            let end = ["\n", "\r\n"][round % 2];
            let mut text = String::from(if round % 5 == 0 { "\u{feff}" } else { "" });
            for _ in 0..pick(12) {
                for _ in 0..pick(6) {
                    text.push_str(pieces[pick(pieces.len())]);
                }
                text.push_str(end);
            }
            if round % 3 == 0 {
                text.push_str("foo bar");
            }
            fs::write(root.join("a.txt"), &text).unwrap();
            for source in [
                "foo",
                r"\bfoo\b",
                r"^foo",
                r"bar$",
                r"^$",
                r"^\s*foo",
                r"foo\s+bar",
                r"[^a]",
                r"\W+",
                r"\Afoo",
                r"bar\z",
                r"foo|\n",
                r"o\nb",
                r"(?m)^.*$",
                r"(?s)f.*r",
                r"k",
                r"é|ß",
                r"\x{65e5}.",
                r"x?",
            ] {
                for match_case in [true, false] {
                    let Ok(pattern) = Pattern::new(source, match_case) else {
                        panic!("{source} is a fair question");
                    };
                    let found = search(&root, &pattern);
                    assert!(!found.incomplete);
                    let found: Vec<_> = found
                        .rows
                        .iter()
                        .map(|row| (row.line, row.start, row.end))
                        .collect();
                    let wanted = read_line_by_line(&text, &pattern.words);
                    assert_eq!(found, wanted, "{source} in {text:?}");
                }
            }
        }
    }

    #[test]
    fn many_readers_answer_in_the_order_of_the_list() {
        let (_folder, root) = project();
        for file in 0..900 {
            let folder = root.join(format!("part-{:02}", file / 30));
            fs::create_dir_all(&folder).unwrap();
            let text = if file % 3 == 0 {
                "a needle\n"
            } else {
                "nothing\n"
            };
            fs::write(folder.join(format!("{file:03}.txt")), text).unwrap();
        }
        let pattern = Pattern::new("needle", true).unwrap();
        let found = search(&root, &pattern);
        assert!(!found.incomplete);
        let names: Vec<_> = found.rows.iter().map(|row| row.path.clone()).collect();
        assert_eq!(names.len(), 300);
        assert!(names.is_sorted());

        // With too much to show, the beginning of the list is what is shown.
        for file in 0..900 {
            let path = root.join(format!("part-{:02}/{file:03}.txt", file / 30));
            fs::write(path, "needle\nneedle\n").unwrap();
        }
        let found = search(&root, &pattern);
        assert!(found.incomplete);
        assert_eq!(found.rows.len(), RESULTS);
        let last = &found.rows[RESULTS - 1];
        assert_eq!(
            (last.path.as_path(), last.line),
            (Path::new("part-16/499.txt"), 2)
        );
    }

    #[test]
    fn a_file_shows_its_first_hundred_matches_and_only_if_it_is_text() {
        let (_folder, root) = project();
        fs::write(root.join("many.txt"), "x x\n".repeat(51)).unwrap();
        fs::write(root.join("latin.txt"), b"x\n\xe9\n").unwrap();
        let late = [&b"x\n".repeat(50_000)[..], b"\0"].concat();
        fs::write(root.join("late.bin"), late).unwrap();
        let found = search(&root, &Pattern::new("x", true).unwrap());
        assert!(found.incomplete);
        assert_eq!(found.rows.len(), PER_FILE);
        assert!(
            found
                .rows
                .iter()
                .all(|row| row.path == Path::new("many.txt"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_became_a_link_is_not_searched() {
        let (_folder, root) = project();
        let (_other, outside) = project();
        fs::create_dir(root.join("notes")).unwrap();
        fs::write(root.join("notes/a.txt"), "needle\n").unwrap();
        fs::write(root.join("b.txt"), "needle\n").unwrap();
        fs::write(outside.join("a.txt"), "needle and a secret\n").unwrap();
        let index = index_local(&root).unwrap();
        fs::remove_dir_all(root.join("notes")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("notes")).unwrap();
        fs::remove_file(root.join("b.txt")).unwrap();
        std::os::unix::fs::symlink(outside.join("a.txt"), root.join("b.txt")).unwrap();
        let pattern = Pattern::new("needle", true).unwrap();
        let found = search_contents(&root, &index, &pattern, &AtomicBool::new(false));
        assert!(found.rows.is_empty());
    }
}
