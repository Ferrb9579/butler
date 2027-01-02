//! Agent replies as a typed Markdown tree. Unlike the file preview's
//! projection this never declines: anything it does not know stays as text,
//! because a reply has to be readable while it is still being written.

mod growing;

pub use growing::{Growing, Replies};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
};

/// Replies nest far less than this; deeper input is flattened, not recursed.
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub struck: bool,
    pub code: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListItem {
    pub checked: Option<bool>,
    /// Where the item's box stands in the source.
    pub mark: usize,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Block {
    Paragraph(Vec<Span>),
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Quote {
        alert: Option<Alert>,
        blocks: Vec<Block>,
    },
    Code {
        language: String,
        text: String,
    },
    Table {
        align: Vec<Align>,
        header: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Rule,
}

pub fn parse(source: &str) -> Vec<Block> {
    let options = Options::ENABLE_GFM
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS;
    let mut tree = Tree::default();
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        tree.at = range.start;
        tree.event(event);
    }
    tree.finish()
}

/// The text a reader sees, used for matching and for plain copies.
pub fn plain_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

enum Open {
    Root,
    Quote(Option<Alert>),
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Item(Option<bool>, usize),
}

struct Frame {
    open: Open,
    blocks: Vec<Block>,
}

struct Table {
    align: Vec<Align>,
    header: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    cells: Vec<Vec<Span>>,
}

struct Tree {
    frames: Vec<Frame>,
    /// Containers past the depth limit whose end events must be skipped.
    skipped: usize,
    spans: Vec<Span>,
    heading: Option<u8>,
    strong: usize,
    emphasis: usize,
    struck: usize,
    links: Vec<String>,
    code: Option<(String, String)>,
    table: Option<Table>,
    /// Where the current event starts in the source.
    at: usize,
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            frames: vec![Frame {
                open: Open::Root,
                blocks: Vec::new(),
            }],
            skipped: 0,
            spans: Vec::new(),
            heading: None,
            strong: 0,
            emphasis: 0,
            struck: 0,
            links: Vec::new(),
            code: None,
            table: None,
            at: 0,
        }
    }
}

impl Tree {
    fn push(&mut self, block: Block) {
        self.frames
            .last_mut()
            .expect("the root frame is never closed")
            .blocks
            .push(block);
    }

    fn text(&mut self, text: &str, code: bool) {
        let span = Span {
            text: text.to_owned(),
            style: Style {
                strong: self.strong > 0,
                emphasis: self.emphasis > 0,
                struck: self.struck > 0,
                code,
            },
            link: self.links.last().cloned(),
        };
        match self.spans.last_mut() {
            Some(last) if last.style == span.style && last.link == span.link => {
                last.text.push_str(&span.text);
            }
            _ => self.spans.push(span),
        }
    }

    fn flush(&mut self) {
        let spans = std::mem::take(&mut self.spans);
        let heading = self.heading.take();
        if spans.iter().all(|span| span.text.trim().is_empty()) {
            return;
        }
        self.push(match heading {
            Some(level) => Block::Heading { level, spans },
            None => Block::Paragraph(spans),
        });
    }

    fn open(&mut self, open: Open) {
        // Tight list items hold bare text before a nested block.
        self.flush();
        if self.frames.len() >= MAX_DEPTH {
            self.skipped += 1;
        } else {
            self.frames.push(Frame {
                open,
                blocks: Vec::new(),
            });
        }
    }

    fn close(&mut self) {
        self.flush();
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        if self.frames.len() == 1 {
            return;
        }
        let frame = self.frames.pop().expect("a container is open");
        match frame.open {
            Open::Root => {}
            Open::Quote(alert) => self.push(Block::Quote {
                alert,
                blocks: frame.blocks,
            }),
            Open::List { start, items } => self.push(Block::List { start, items }),
            Open::Item(checked, mark) => {
                let item = ListItem {
                    checked,
                    mark,
                    blocks: frame.blocks,
                };
                if let Some(Frame {
                    open: Open::List { items, .. },
                    ..
                }) = self.frames.last_mut()
                {
                    items.push(item);
                }
            }
        }
    }

    fn event(&mut self, event: Event<'_>) {
        if let Some((_, text)) = &mut self.code {
            match event {
                Event::Text(part) => text.push_str(&part),
                Event::End(TagEnd::CodeBlock) => {
                    let (language, mut text) = self.code.take().expect("matched above");
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    self.push(Block::Code { language, text });
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.text(&text, false),
            Event::Code(text) => self.text(&text, true),
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.text("\n", false),
            // Markup is shown as written; replies never run it.
            Event::Html(text) | Event::InlineHtml(text) => self.text(&text, false),
            Event::InlineMath(text) | Event::DisplayMath(text) => self.text(&text, true),
            Event::FootnoteReference(name) => self.text(&format!("[{name}]"), false),
            Event::Rule => self.push(Block::Rule),
            Event::TaskListMarker(done) => {
                if self.skipped == 0
                    && let Some(Frame {
                        open: Open::Item(checked, mark),
                        ..
                    }) = self.frames.last_mut()
                {
                    *checked = Some(done);
                    *mark = self.at;
                }
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { level, .. } => {
                self.flush();
                self.heading = Some(level as u8);
            }
            Tag::BlockQuote(kind) => self.open(Open::Quote(kind.map(|kind| match kind {
                BlockQuoteKind::Note => Alert::Note,
                BlockQuoteKind::Tip => Alert::Tip,
                BlockQuoteKind::Important => Alert::Important,
                BlockQuoteKind::Warning => Alert::Warning,
                BlockQuoteKind::Caution => Alert::Caution,
            }))),
            Tag::CodeBlock(kind) => {
                self.flush();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::List(start) => self.open(Open::List {
                start,
                items: Vec::new(),
            }),
            Tag::Item => self.open(Open::Item(None, 0)),
            Tag::Table(columns) => {
                self.flush();
                self.table = Some(Table {
                    align: columns
                        .into_iter()
                        .map(|column| match column {
                            Alignment::None | Alignment::Left => Align::Start,
                            Alignment::Center => Align::Center,
                            Alignment::Right => Align::End,
                        })
                        .collect(),
                    header: Vec::new(),
                    rows: Vec::new(),
                    cells: Vec::new(),
                });
            }
            Tag::Emphasis => self.emphasis += 1,
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.struck += 1,
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.links.push(dest_url.into_string());
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::HtmlBlock => self.flush(),
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item => self.close(),
            TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.struck = self.struck.saturating_sub(1),
            TagEnd::Link | TagEnd::Image => {
                self.links.pop();
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                if let Some(table) = &mut self.table {
                    table.cells.push(cell);
                }
            }
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    table.header = std::mem::take(&mut table.cells);
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    table.rows.push(std::mem::take(&mut table.cells));
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.push(Block::Table {
                        align: table.align,
                        header: table.header,
                        rows: table.rows,
                    });
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush();
        while self.frames.len() > 1 {
            self.close();
        }
        self.frames
            .pop()
            .map(|frame| frame.blocks)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Span {
        Span {
            text: text.into(),
            ..Span::default()
        }
    }

    #[test]
    fn a_typical_reply_keeps_its_structure() {
        let blocks = parse(
            "## Done\n\nChanged **two** files in [src](https://example.com):\n\n1. `a.rs`\n   ```rust\n   fn a() {}\n   ```\n2. b\n   - [x] nested\n\n> [!WARNING]\n> Careful\n\n---\n",
        );
        assert_eq!(
            blocks[0],
            Block::Heading {
                level: 2,
                spans: vec![text("Done")]
            }
        );
        let Block::Paragraph(spans) = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert!(spans[1].style.strong && spans[1].text == "two");
        assert_eq!(spans[3].link.as_deref(), Some("https://example.com"));
        let Block::List {
            start: Some(1),
            items,
        } = &blocks[2]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            items[0].blocks[1],
            Block::Code {
                language: "rust".into(),
                text: "fn a() {}".into()
            }
        );
        assert!(
            matches!(&items[1].blocks[1], Block::List { start: None, items }
            if items[0].checked == Some(true))
        );
        assert!(
            matches!(&blocks[3], Block::Quote { alert: Some(Alert::Warning), blocks }
            if blocks == &[Block::Paragraph(vec![text("Careful")])])
        );
        assert_eq!(blocks[4], Block::Rule);
    }

    #[test]
    fn tables_carry_alignment_and_formatted_cells() {
        let blocks = parse("| a | b |\n|:-:|--:|\n| `x` | [y](z) |\n");
        let Block::Table {
            align,
            header,
            rows,
        } = &blocks[0]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(align, &[Align::Center, Align::End]);
        assert_eq!(header[1], [text("b")]);
        assert!(rows[0][0][0].style.code);
        assert_eq!(rows[0][1][0].link.as_deref(), Some("z"));
    }

    #[test]
    fn a_reply_that_is_still_being_written_is_always_readable() {
        let source = "Look:\n\n```rust\nfn main() {\n    let x = 1;\n```\n\n- **bold\n  > quote\n\n| a | b |\n|--|--|\n| 1 |";
        for end in 0..=source.len() {
            if source.is_char_boundary(end) {
                parse(&source[..end]);
            }
        }
        assert_eq!(
            parse("```rust\nfn main"),
            [Block::Code {
                language: "rust".into(),
                text: "fn main".into()
            }]
        );
    }

    #[test]
    fn hostile_nesting_and_markup_stay_inert_text() {
        let deep = format!("{}x", "> ".repeat(500));
        assert!(!parse(&deep).is_empty());
        assert_eq!(
            parse("<script>alert(1)</script>"),
            [Block::Paragraph(vec![text("<script>alert(1)</script>")])]
        );
    }
}
