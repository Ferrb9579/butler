//! Files and changes, cut into the lines that the phone shows. This is done
//! away from the window's thread, since a file can be long.

use butler_code::{Change, LARGEST_TEXT, Language, Piece};
use butler_diffs::{Gaps, ProblemKind, RowKind, RowTable, Side, Style, parse_file};
use butler_workspace::project_file_views::Preview;
use std::{ops::Range, path::Path, sync::Arc};

/// A longer line is cut, or laying it out would hold the screen up.
const LONGEST: usize = 2_000;
const TAB: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    Plain,
    Added,
    Removed,
    /// What was left out between two parts of a change.
    Gap,
    /// Something that Git says about the line above.
    Note,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeLine {
    pub mark: Mark,
    pub number: Option<u64>,
    /// With spaces in place of tabs.
    pub text: String,
    pub pieces: Vec<Piece>,
}

/// Lines of code, and how many columns the longest one takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Code {
    pub lines: Vec<CodeLine>,
    pub columns: usize,
}

impl Code {
    fn push(&mut self, mark: Mark, number: Option<u64>, text: &str, pieces: &[Piece]) {
        let (text, pieces) = without_tabs(text, pieces);
        for (nth, part) in parts(&text).enumerate() {
            self.columns = self.columns.max(columns(&text[part.clone()]));
            self.lines.push(CodeLine {
                mark,
                // The rest of a line that was cut has no number of its own.
                number: number.filter(|_| nth == 0),
                pieces: pieces_of(&pieces, &part),
                text: text[part].to_owned(),
            });
        }
    }

    pub fn widest_number(&self) -> u64 {
        let numbers = self.lines.iter().filter_map(|line| line.number);
        numbers.max().unwrap_or_default()
    }
}

fn columns(text: &str) -> usize {
    // Chinese, Japanese and Korean signs, and emoji, are two columns wide.
    text.chars()
        .map(|sign| if sign >= '\u{1100}' { 2 } else { 1 })
        .sum()
}

fn parts(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let end = text.floor_char_boundary(start + LONGEST);
        let part = start..end;
        start = end;
        done = end == text.len();
        Some(part)
    })
}

fn pieces_of(pieces: &[Piece], part: &Range<usize>) -> Vec<Piece> {
    let inside = pieces.iter().skip_while(|piece| piece.end <= part.start);
    let mut found = Vec::new();
    for piece in inside {
        found.push(Piece {
            end: piece.end.min(part.end) - part.start,
            ..*piece
        });
        if piece.end >= part.end {
            break;
        }
    }
    found
}

/// A tab reaches to the next column that `TAB` divides.
fn without_tabs(text: &str, pieces: &[Piece]) -> (String, Vec<Piece>) {
    if !text.contains('\t') {
        return (text.to_owned(), pieces.to_vec());
    }
    let mut wide = String::with_capacity(text.len() + 16);
    let mut moved = Vec::with_capacity(pieces.len());
    let (mut column, mut pieces) = (0, pieces.iter().peekable());
    for (at, sign) in text.char_indices() {
        while let Some(piece) = pieces.next_if(|piece| piece.end <= at) {
            let end = wide.len();
            moved.push(Piece { end, ..*piece });
        }
        if sign == '\t' {
            let width = TAB - column % TAB;
            wide.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            wide.push(sign);
            column += 1;
        }
    }
    let end = wide.len();
    moved.extend(pieces.map(|piece| Piece { end, ..*piece }));
    (wide, moved)
}

/// A file as it is on the server.
#[derive(Clone, Debug, PartialEq)]
pub struct TextFile {
    pub code: Arc<Code>,
    /// All of it, to copy, and to show Markdown as a page.
    pub text: String,
    pub bytes: u64,
    /// Only its first part came.
    pub cut: bool,
}

impl TextFile {
    pub fn new(path: &str, preview: Preview) -> Self {
        let Preview {
            text,
            byte_length,
            truncated,
        } = preview;
        let plain: Vec<&str> = text.lines().collect();
        let colors = Language::of_file(Path::new(path))
            .filter(|_| text.len() <= LARGEST_TEXT)
            .map(|language| language.read(&plain.join("\n")));
        let mut code = Code::default();
        for (at, line) in plain.iter().enumerate() {
            let pieces = colors.as_ref().and_then(|colors| colors.get(at));
            let pieces = pieces.map_or(&[][..], |pieces| &pieces[..]);
            code.push(Mark::Plain, Some(at as u64 + 1), line, pieces);
        }
        Self {
            code: Arc::new(code),
            text,
            bytes: byte_length,
            cut: truncated,
        }
    }
}

/// What changed in one file.
#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    Lines(Arc<Code>),
    Binary,
    /// Only whether it can be run, for example.
    NoLines,
}

#[derive(Debug, thiserror::Error)]
#[error("The server sent changes that cannot be read.")]
pub struct Unreadable;

impl Patch {
    pub fn new(path: &str, bytes: &[u8]) -> Result<Self, Unreadable> {
        if bytes.is_empty() {
            return Ok(Self::NoLines);
        }
        let mut problems = Vec::new();
        let file = parse_file(&bytes.into(), 0..bytes.len(), &mut problems);
        // The names in the patch are not used, so they may be of any kind.
        if problems.iter().any(|at| at.kind != ProblemKind::GitHeader) {
            return Err(Unreadable);
        }
        if file.binary {
            return Ok(Self::Binary);
        }
        if file.is_empty() {
            return Ok(Self::NoLines);
        }
        let language = Language::of_file(Path::new(path)).filter(|_| bytes.len() <= LARGEST_TEXT);
        let text = |side, index| {
            let text = String::from_utf8_lossy(file.line(side, index)).into_owned();
            text.strip_suffix('\r').map(str::to_owned).unwrap_or(text)
        };
        let mut code = Code::default();
        let rows = RowTable::new(&file, Style::Unified, &Gaps::COUNTED);
        let rows: Vec<_> = rows.rows(0..rows.len()).collect();
        for hunk in rows.chunk_by(|one, next| one.hunk == next.hunk) {
            let lines: Vec<_> = hunk
                .iter()
                .filter_map(|row| match row.kind {
                    RowKind::Context { new, .. } => {
                        Some((Change::Kept, text(Side::New, new.index)))
                    }
                    RowKind::Added(new) => Some((Change::Added, text(Side::New, new.index))),
                    RowKind::Removed(old) => Some((Change::Removed, text(Side::Old, old.index))),
                    _ => None,
                })
                .collect();
            let colors = language.map(|language| language.read_change(&lines));
            let mut colors = colors.unwrap_or_default().into_iter();
            let mut lines = lines.iter();
            for row in hunk {
                let (mark, number) = match row.kind {
                    RowKind::Context { new, .. } => (Mark::Plain, new.number),
                    RowKind::Added(new) => (Mark::Added, new.number),
                    RowKind::Removed(old) => (Mark::Removed, old.number),
                    RowKind::Gap { .. } => {
                        let heading = String::from_utf8_lossy(file.heading(&file.hunks[row.hunk]));
                        code.push(Mark::Gap, None, heading.trim(), &[]);
                        continue;
                    }
                    RowKind::NoNewline { .. } => {
                        code.push(Mark::Note, None, "No line break at the end", &[]);
                        continue;
                    }
                    // Only in a split view, or with more of the file at hand.
                    RowKind::Pair { .. } | RowKind::Revealed { .. } => continue,
                };
                let Some((_, text)) = lines.next() else {
                    break;
                };
                let pieces = colors.next().unwrap_or_default();
                code.push(mark, Some(number.into()), text, &pieces);
            }
        }
        Ok(Self::Lines(Arc::new(code)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> TextFile {
        let preview = Preview {
            text: text.into(),
            byte_length: text.len() as u64,
            truncated: false,
        };
        TextFile::new(path, preview)
    }

    /// The colored parts, as they would be painted.
    fn painted(line: &CodeLine) -> Vec<(&str, bool)> {
        butler_code::cut(&line.text, &line.pieces)
            .map(|(part, inks)| (part, inks.is_some()))
            .collect()
    }

    #[test]
    fn tabs_become_spaces_and_colors_stay_on_their_words() {
        let file = file("a.go", "\treturn 1\n\nx\ty");
        let lines = &file.code.lines;
        assert_eq!(lines[0].text, "    return 1");
        let colored: String = painted(&lines[0])
            .into_iter()
            .filter(|(_, colored)| *colored)
            .map(|(part, _)| part.trim())
            .collect();
        assert!(colored.starts_with("return"), "{colored}");
        assert_eq!(lines[1].text, "");
        assert_eq!(lines[2].text, "x   y");
        assert_eq!(lines[2].number, Some(3));
        assert_eq!(file.code.columns, 12);
    }

    #[test]
    fn a_very_long_line_goes_on_in_the_next_row() {
        let long = "é".repeat(LONGEST);
        let file = file("a.txt", &format!("{long}\nend"));
        let lines = &file.code.lines;
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].number, Some(1));
        assert_eq!(lines[1].number, None);
        assert_eq!(format!("{}{}", lines[0].text, lines[1].text), long);
        assert_eq!(lines[2].number, Some(2));
    }

    #[test]
    fn a_change_shows_old_and_new_lines_with_their_numbers() {
        let patch = b"diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n\
            @@ -10,3 +10,3 @@ fn work() {\n let a = 1;\n-let b = 2;\n+let b = 3;\n let c = 4;\n\
            \\ No newline at end of file\n";
        let Patch::Lines(code) = Patch::new("a.rs", patch).unwrap() else {
            panic!("no lines");
        };
        let shown: Vec<_> = code
            .lines
            .iter()
            .map(|line| (line.mark, line.number, line.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (Mark::Gap, None, "fn work() {"),
                (Mark::Plain, Some(10), "let a = 1;"),
                (Mark::Removed, Some(11), "let b = 2;"),
                (Mark::Added, Some(11), "let b = 3;"),
                (Mark::Plain, Some(12), "let c = 4;"),
                (Mark::Note, None, "No line break at the end"),
            ]
        );
        assert!(painted(&code.lines[2]).iter().any(|(_, colored)| *colored));
        assert!(Patch::new("a.rs", b"nonsense\n").is_err());
        assert_eq!(Patch::new("a.rs", b"").unwrap(), Patch::NoLines);
    }

    /// `BUTLER_SPEED_CODE` names files, between colons.
    /// `cargo test --release -p butler-phone -- --ignored --nocapture speed_`
    #[test]
    #[ignore = "prints measurements"]
    fn speed_code() {
        use std::time::Instant;
        let names = std::env::var_os("BUTLER_SPEED_CODE").unwrap_or_else(|| file!().into());
        for path in std::env::split_paths(&names) {
            let text =
                std::fs::read_to_string(&path).unwrap_or_else(|_| "let a = 1;\n".repeat(999));
            let name = path.file_name().unwrap().to_string_lossy();
            let lines: Vec<_> = text.lines().collect();
            let mut patch = format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n");
            for (at, part) in lines.as_chunks::<20>().0.iter().enumerate() {
                let first = at * 20 + 1;
                patch += &format!("@@ -{first},3 +{first},3 @@\n {}\n", part[0]);
                patch += &format!("-{}\n+{} \n {}\n", part[1], part[1], part[2]);
            }
            let mut times = [(); 5].map(|()| {
                let began = Instant::now();
                file(&name, &text);
                let read = began.elapsed();
                Patch::new(&name, patch.as_bytes()).unwrap();
                (read, began.elapsed() - read)
            });
            times.sort_unstable();
            let (read, change) = times[2];
            let count = lines.len();
            eprintln!("PHONE {name}, {count} lines: {read:.1?}, a change of it {change:.1?}");
        }
    }
}
