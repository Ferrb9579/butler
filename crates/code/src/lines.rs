//! Reading code line by line, with bat's grammars and Oniguruma. This is for
//! the languages that `trees` has no grammar for.

use crate::{LONGEST_LINE, PAINTS, Piece, Pieces};
use std::{
    sync::{LazyLock, mpsc},
    thread,
};
use syntect::{
    highlighting::{HighlightIterator, HighlightState, Highlighter},
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
};

pub static GRAMMARS: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Where the reading of a text stands after some of its lines.
#[derive(Clone, PartialEq)]
struct Reader {
    grammar: ParseState,
    paint: HighlightState,
}

impl Reader {
    fn new(syntax: &SyntaxReference) -> Self {
        Self {
            grammar: ParseState::new(syntax),
            paint: HighlightState::new(&Highlighter::new(&PAINTS.theme), ScopeStack::new()),
        }
    }

    /// `line` comes without its line break.
    fn line(&mut self, line: &str) -> Pieces {
        if line.len() > LONGEST_LINE {
            return Pieces::default();
        }
        let line = format!("{line}\n");
        let Ok(steps) = self.grammar.parse_line(&line, &GRAMMARS) else {
            return Pieces::default();
        };
        let painter = Highlighter::new(&PAINTS.theme);
        let mut pieces: Vec<Piece> = Vec::new();
        for (style, part) in HighlightIterator::new(&mut self.paint, &steps, &line, &painter) {
            let inks = PAINTS.ink(style.foreground);
            let start = pieces.last().map_or(0, |piece| piece.end);
            let end = (start + part.len()).min(line.len() - 1);
            match pieces.last_mut() {
                Some(last) if last.inks == inks || start == end => last.end = end,
                _ => pieces.push(Piece { end, inks }),
            }
        }
        if pieces.iter().all(|piece| piece.inks.is_none()) {
            return Pieces::default();
        }
        pieces.into()
    }
}

struct ReadLine {
    text: String,
    after: Reader,
}

/// A text that is being edited. A change reads again only from its first line
/// to where the reading meets the old one.
pub struct Lines {
    syntax: &'static SyntaxReference,
    lines: Vec<ReadLine>,
}

impl Lines {
    pub fn new(syntax: &'static SyntaxReference) -> Self {
        Self {
            syntax,
            lines: Vec::new(),
        }
    }

    /// Brings `pieces`, one for each line that was read, up to `text`, and
    /// says how many lines at its beginning are as they were.
    pub fn read(&mut self, text: &str, pieces: &mut Vec<Pieces>) -> usize {
        let wanted = text.split('\n').collect::<Vec<_>>();
        let same = |(line, text): &(&ReadLine, &&str)| line.text == **text;
        let head = self.lines.iter().zip(&wanted).take_while(same).count();
        let tail = self.lines[head..]
            .iter()
            .rev()
            .zip(wanted[head..].iter().rev())
            .take_while(same)
            .count();
        let mut old = self.lines.split_off(head);
        let end = old.split_off(old.len() - tail);
        let mut painted = pieces.split_off(head);
        let painted = painted.split_off(painted.len() - tail);
        // What the old reading knew where the unchanged end begins.
        let known = old.last().map(|line| line.after.clone());
        let mut reader = self
            .lines
            .last()
            .map_or_else(|| Reader::new(self.syntax), |line| line.after.clone());
        let known = known.unwrap_or_else(|| reader.clone());
        let push = |reader: &mut Reader, text: &str| {
            let found = reader.line(text);
            let after = reader.clone();
            let text = text.to_owned();
            (ReadLine { text, after }, found)
        };
        for text in &wanted[head..wanted.len() - tail] {
            let (line, found) = push(&mut reader, text);
            self.lines.push(line);
            pieces.push(found);
        }
        let mut meets = reader == known;
        for (line, found) in end.into_iter().zip(painted) {
            if meets {
                self.lines.push(line);
                pieces.push(found);
            } else {
                let (read, found) = push(&mut reader, &line.text);
                meets = reader == line.after;
                self.lines.push(read);
                pieces.push(found);
            }
        }
        head
    }
}

type Answer = (Vec<Pieces>, usize);

/// The same on a thread of its own. What Oniguruma remembers of a line cannot
/// go to another thread, but an editor is made on one and used on another.
pub struct Apart {
    texts: mpsc::Sender<String>,
    answers: mpsc::Receiver<Answer>,
}

impl Apart {
    pub fn new(syntax: &'static SyntaxReference) -> Self {
        let (texts, asked) = mpsc::channel::<String>();
        let (answer, answers) = mpsc::channel();
        // It ends when this is dropped. Should the computer have no thread
        // left, nobody answers, and the code stays plain.
        let _ = thread::Builder::new()
            .name("butler-code-colors".into())
            .spawn(move || {
                let mut lines = Lines::new(syntax);
                let mut pieces = Vec::new();
                for text in asked {
                    let kept = lines.read(&text, &mut pieces);
                    if answer.send((pieces.clone(), kept)).is_err() {
                        return;
                    }
                }
            });
        Self { texts, answers }
    }

    /// As `Lines::read` does.
    pub fn read(&mut self, text: &str, pieces: &mut Vec<Pieces>) -> usize {
        let _ = self.texts.send(text.to_owned());
        let (found, kept) = self.answers.recv().unwrap_or_default();
        *pieces = found;
        pieces.resize(text.split('\n').count(), Pieces::default());
        kept
    }
}
