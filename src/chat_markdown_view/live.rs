//! Replies while they are written. What is finished in one keeps its widgets,
//! and its code keeps its colors, so that new words cost the same at the end
//! of a long reply as in a short one.

use super::{
    FileLinks, HIGHLIGHT_LIMIT, Page, Paper, WRAP, block, code_panel, code_text, gap, paint, row,
};
use crate::code_colors::{Language, Living};
use butler::chat_markdown::{Block, Growing, Replies};
use incular::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    mem::ManuallyDrop,
    path::PathBuf,
    rc::Rc,
};

/// Lines of code that are laid out together. Only the last ones change.
const LINES: usize = 32;
/// A window shows one thread. The others here were just left.
const REPLIES: usize = 4;

type Open = Rc<dyn Fn(PathBuf, Option<usize>)>;

/// The root and the folder of links, and what tells files of one name apart.
type Files = (PathBuf, PathBuf, Rc<HashMap<String, String>>);

/// Everything besides its words that a block's looks depend on.
#[derive(PartialEq)]
struct Around {
    theme: String,
    fonts: crate::typography::Fonts,
    wrap: bool,
    files: Option<Files>,
}

#[derive(Default)]
struct Reply {
    around: Option<Around>,
    growing: Growing<Widget>,
    codes: Codes,
    /// Opens files as the newest build of the page does.
    open: Rc<RefCell<Option<Open>>>,
}

thread_local! {
    /// Never dropped: widgets need others of Incular's own values of this
    /// thread to go, and when the thread ends those may be gone already.
    static SHOWN: RefCell<ManuallyDrop<Replies<Reply>>> =
        const { RefCell::new(ManuallyDrop::new(Replies::new(REPLIES))) };
}

pub(super) fn view(source: &str, page: &Page<'_>) -> Widget {
    SHOWN.with_borrow_mut(|shown| {
        let Reply {
            around,
            growing,
            codes,
            open,
        } = shown.find(|reply| reply.growing.grows_into(source));
        growing.read(source);
        let files = page.files.map(|files| {
            *open.borrow_mut() = Some(files.open.clone());
            let open = open.clone();
            FileLinks {
                open: Rc::new(move |path, line| {
                    let open = open.borrow().clone();
                    if let Some(open) = open {
                        open(path, line);
                    }
                }),
                ..files.for_reply(growing.blocks())
            }
        });
        let now = Around {
            theme: crate::theme::stamp(),
            fonts: crate::typography::chosen(),
            wrap: WRAP.get(),
            files: files.as_ref().map(|files| {
                let (root, folder) = (files.root.clone(), files.folder.clone());
                (root, folder, files.folders.clone())
            }),
        };
        if around.as_ref() != Some(&now) {
            *around = Some(now);
            growing.forget();
            *codes = Codes::default();
        }
        let paper = Paper {
            page: Page {
                files: files.as_ref(),
                ..*page
            },
            codes: Some(codes),
        };
        let rows = growing.make(|blocks, at| {
            codes.next.set(count(&blocks[..at]));
            row(gap(blocks, at), block(&blocks[at], &paper))
        });
        super::column(rows.to_vec())
    })
}

fn count(blocks: &[Block]) -> usize {
    let one = |block: &Block| match block {
        Block::Code { .. } => 1,
        Block::List { items, .. } => items.iter().map(|item| count(&item.blocks)).sum(),
        Block::Quote { blocks, .. } => count(blocks),
        Block::Paragraph(_) | Block::Heading { .. } | Block::Table { .. } | Block::Rule => 0,
    };
    blocks.iter().map(one).sum()
}

/// The code blocks of a reply, in the order that they stand in it.
#[derive(Default)]
pub(super) struct Codes {
    next: Cell<usize>,
    known: RefCell<Vec<Code>>,
}

impl Codes {
    /// The next block of the reply.
    pub(super) fn panel(&self, language: &str, text: &str, page: &Page<'_>) -> Widget {
        let at = self.next.replace(self.next.get() + 1);
        let mut known = self.known.borrow_mut();
        let colored = text.len() <= HIGHLIGHT_LIMIT;
        if known
            .get(at)
            .is_none_or(|code| !code.goes_on(language, text, colored))
        {
            let wrap = known.get(at).map(|code| code.wrap.clone());
            known.truncate(at);
            known.push(Code::new(language, colored, wrap));
        }
        let code = known.last_mut().expect("one is there or was just added");
        code.read(text);
        let parts = code.parts.clone();
        let last = code.last.clone();
        code_panel(language, text, code.wrap.clone(), page, move |wrap| {
            let parts = parts.iter().map(|part| part.widget(wrap));
            let last = std::iter::once(code_text(&last, wrap));
            super::column(parts.chain(last).collect())
        })
    }
}

type Pieces = Vec<(String, Color)>;

/// Lines that are followed by others.
struct Part {
    pieces: Pieces,
    /// Where the next part begins in the text.
    end: usize,
    /// Not wrapped, and wrapped.
    shown: RefCell<[Option<Widget>; 2]>,
}

impl Part {
    fn widget(&self, wrap: bool) -> Widget {
        self.shown.borrow_mut()[usize::from(wrap)]
            .get_or_insert_with(|| code_text(&self.pieces, wrap))
            .clone()
    }
}

/// A code block, as far as it is written.
struct Code {
    language: String,
    wrap: Signal<bool>,
    text: String,
    colored: bool,
    living: Option<Living>,
    /// All but the last lines. New words can color earlier ones otherwise, and
    /// then these begin anew from there.
    parts: Vec<Rc<Part>>,
    last: Pieces,
}

impl Code {
    fn new(language: &str, colored: bool, wrap: Option<Signal<bool>>) -> Self {
        Self {
            language: language.to_owned(),
            wrap: wrap.unwrap_or_else(|| Signal::new(WRAP.get())),
            text: String::new(),
            colored,
            living: Language::named(language)
                .filter(|_| colored)
                .map(Living::new),
            parts: Vec::new(),
            last: Pieces::new(),
        }
    }

    /// The lines of it that are complete, with their ends.
    fn complete(&self) -> &str {
        &self.text[..self.text.rfind('\n').map_or(0, |end| end + 1)]
    }

    fn goes_on(&self, language: &str, text: &str, colored: bool) -> bool {
        let mut read = self.complete();
        if text.len() < read.len() {
            // The end before a closing fence is not part of the text.
            read = read.strip_suffix('\n').unwrap_or(read);
        }
        self.language == language && self.colored == colored && text.starts_with(read)
    }

    fn read(&mut self, text: &str) {
        let before = self.complete().matches('\n').count();
        let (inks, kept) = match &mut self.living {
            Some(living) => {
                living.read(text);
                (living.pieces(), living.kept().min(before))
            }
            None => (&[][..], before),
        };
        self.parts.truncate(kept / LINES);
        let start = self.parts.last().map_or(0, |part| part.end);
        let first = self.parts.len() * LINES;
        let lines: Vec<_> = text[start..].split('\n').collect();
        // The last part has an end that is still open, or a line too few.
        let whole = lines.len().saturating_sub(2) / LINES;
        let mut end = start;
        for at in 0..=whole {
            let until = if at == whole {
                lines.len()
            } else {
                (at + 1) * LINES
            };
            let mut pieces = Pieces::new();
            for line in at * LINES..until {
                if line > at * LINES {
                    paint(&mut pieces, "\n", &[]);
                }
                let inks = inks.get(first + line).map_or(&[][..], |inks| &inks[..]);
                paint(&mut pieces, lines[line], inks);
                end += lines[line].len() + 1;
            }
            if at == whole {
                self.last = pieces;
            } else {
                self.parts.push(Rc::new(Part {
                    pieces,
                    end,
                    shown: RefCell::default(),
                }));
            }
        }
        text.clone_into(&mut self.text);
    }

    fn pieces(&self) -> Pieces {
        let mut whole = Pieces::new();
        for part in &self.parts {
            whole.extend_from_slice(&part.pieces);
            paint(&mut whole, "\n", &[]);
        }
        whole.extend_from_slice(&self.last);
        whole
    }
}

/// The colors of a block that was just written here, and whether its lines
/// were wrapped, so that a finished reply need not be read once more.
pub(super) fn finished(language: &str, text: &str) -> Option<(Pieces, bool)> {
    let theme = crate::theme::stamp();
    SHOWN.with_borrow(|shown| {
        let mut replies = shown.iter().filter(|reply| {
            let around = reply.around.as_ref();
            around.is_some_and(|around| around.theme == theme)
        });
        replies.find_map(|reply| {
            let known = reply.codes.known.borrow();
            let same = |code: &&Code| code.language == language && code.text == text;
            let code = known.iter().find(same)?;
            Some((code.pieces(), code.wrap.get()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        painted_letters::{Letter, difference, letters},
        thread_details::ClipboardWriter,
    };
    use incular::runtime::Runtime;

    fn reply() -> String {
        let code = "fn a() {\n    let b = \"c\"; // d\n}\n".repeat(25);
        format!(
            "# Title\n\nWords with `code` and [a link](https://example.com).\n\n1. one\n   ```rust\n   let a = 1;\n   ```\n2. two\n\n```rust\n{code}```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n> [!TIP]\n> Tip\n\n```ts\n/* one\ntwo */ const a = 1;\n\n```\n\nEnd.\n"
        )
    }

    fn seen(view: Widget) -> Vec<Letter> {
        let size = Size::new(500.0, 2_600.0);
        let page = Directionality::new(TextDirection::Ltr, SingleChildScrollView::new(view));
        let mut runtime = Runtime::new(page.into()).unwrap();
        let (display, _) = runtime.run_frame(Constraints::tight(size)).unwrap();
        letters(&display, size)
    }

    #[test]
    fn a_reply_looks_the_same_while_it_is_written_as_when_it_is_read_back() {
        crate::typography::register();
        let clipboard = ClipboardWriter::default();
        let files = FileLinks {
            root: "/work".into(),
            folder: PathBuf::new(),
            open: Rc::new(|_, _| {}),
            folders: Rc::default(),
        };
        let page = Page {
            clipboard: &clipboard,
            files: Some(&files),
            tasks: None,
        };
        let source = reply();
        let mut end = 0;
        while end < source.len() {
            end = (end + 37).min(source.len());
            let written = &source[..end];
            let live = seen(super::super::view(written, true, &page));
            let read = seen(super::super::view(written, false, &page));
            let differs = difference(&read, &live);
            assert!(differs.is_none(), "{differs:?} in {written:?}");
        }
    }

    #[test]
    fn code_is_colored_on_from_where_it_was_and_keeps_its_wrapping() {
        let source = "/* a\nb */ let c = \"d\";\n".repeat(60);
        let mut code = Code::new("rust", true, None);
        for end in 0..=source.len() {
            let text = &source[..end];
            assert!(code.goes_on("rust", text, true));
            code.read(text);
            if end % 97 == 0 || end == source.len() {
                let whole: String = code.pieces().into_iter().map(|(text, _)| text).collect();
                assert_eq!(whole, text);
                let plain = |pieces: Pieces| {
                    let colors = pieces.into_iter().flat_map(|(text, color)| {
                        let letters: Vec<_> = text.chars().map(|one| (one, color)).collect();
                        letters
                    });
                    let words = colors.filter(|(letter, _)| !letter.is_whitespace());
                    words.collect::<Vec<_>>()
                };
                let fresh = super::super::highlight("rust", text);
                assert_eq!(plain(code.pieces()), plain(fresh));
            }
        }
        // A closing fence takes the last line end away again.
        let closed = source.strip_suffix('\n').unwrap();
        assert!(code.goes_on("rust", closed, true));
        code.read(closed);
        assert_eq!(code.parts.len(), 3);
        assert!(!code.goes_on("rust", &closed[1..], true));
        assert!(!code.goes_on("ts", closed, true));
    }

    #[test]
    fn a_finished_reply_takes_the_colors_over() {
        let clipboard = ClipboardWriter::default();
        let page = Page {
            clipboard: &clipboard,
            files: None,
            tasks: None,
        };
        let text = "let taken_over = 1;";
        assert!(finished("rust", text).is_none());
        view(&format!("```rust\n{text}\n```"), &page);
        let (pieces, wrap) = finished("rust", text).unwrap();
        assert_eq!(pieces, super::super::highlight("rust", text));
        assert_eq!(wrap, WRAP.get());
    }
}
