//! Byte-accurate file Markdown source utilities for the pinned T3 preview.
//! Rendering and saving are separate so source offsets cannot be guessed
//! from already-rendered text or changed by normalization.
use crate::file_markdown_links::FileReference;
pub use pulldown_cmark::BlockQuoteKind as AlertKind;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskMarker {
    pub byte: usize,
    pub checked: bool,
}

/// Port the reference's leading YAML fence policy. Rust's parser uses byte
/// offsets, so every hidden byte becomes an ASCII space of the same length.
/// The source text itself is never modified by masking.
pub fn mask_frontmatter(text: &str) -> Cow<'_, str> {
    let Some((first, mut at)) = next_line(text, 0) else {
        return Cow::Borrowed(text);
    };
    let first = first.strip_prefix('\u{feff}').unwrap_or(first);
    if first.trim_end_matches([' ', '\t']) != "---" || at == first.len() {
        return Cow::Borrowed(text);
    }
    while let Some((line, next)) = next_line(text, at) {
        if matches!(line.trim_end_matches([' ', '\t']), "---" | "...") {
            let mut output = text.as_bytes().to_vec();
            for byte in &mut output[..next] {
                if !matches!(*byte, b'\r' | b'\n') {
                    *byte = b' ';
                }
            }
            return Cow::Owned(String::from_utf8(output).expect("mask preserves valid bytes"));
        }
        at = next;
    }
    Cow::Borrowed(text)
}

fn next_line(text: &str, from: usize) -> Option<(&str, usize)> {
    let rest = text.get(from..).filter(|text| !text.is_empty())?;
    if let Some(end) = rest.find(['\r', '\n']) {
        let after = if rest.as_bytes()[end] == b'\r' && rest.as_bytes().get(end + 1) == Some(&b'\n')
        {
            end + 2
        } else {
            end + 1
        };
        Some((&rest[..end], from + after))
    } else {
        Some((rest, text.len()))
    }
}

/// List checkboxes emitted by the actual GFM parser, not visually similar
/// bytes in literal paragraphs or code blocks.
pub fn task_markers(text: &str) -> Vec<TaskMarker> {
    let hidden = mask_frontmatter(text);
    Parser::new_ext(&hidden, Options::ENABLE_TASKLISTS)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            let Event::TaskListMarker(checked) = event else {
                return None;
            };
            task_marker_at(text, range.start, checked)
        })
        .collect()
}

fn task_marker_at(text: &str, byte: usize, checked: bool) -> Option<TaskMarker> {
    let bytes = text.as_bytes().get(byte..byte.checked_add(3)?)?;
    matches!((bytes, checked), (b"[ ]", false) | (b"[x]" | b"[X]", true))
        .then_some(TaskMarker { byte, checked })
}

/// Changes a single validated marker in the original source, preserving the
/// byte order mark, line endings, other list items and formatting.
pub fn set_task_checked(text: &str, byte: usize, checked: bool) -> Cow<'_, str> {
    let Some(end) = byte.checked_add(3) else {
        return Cow::Borrowed(text);
    };
    if !matches!(
        text.as_bytes().get(byte..end),
        Some(b"[ ]" | b"[x]" | b"[X]")
    ) {
        return Cow::Borrowed(text);
    }
    let replacement = if checked { b'x' } else { b' ' };
    if text.as_bytes()[byte + 1] == replacement {
        return Cow::Borrowed(text);
    }
    let mut output = text.as_bytes().to_vec();
    output[byte + 1] = replacement;
    Cow::Owned(String::from_utf8(output).expect("only an ASCII marker changed"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub strong: bool,
    pub emphasis: bool,
    pub struck: bool,
    pub code: bool,
}

impl InlineStyle {
    fn with(self, format: InlineFormat) -> Self {
        match format {
            InlineFormat::Strong => Self {
                strong: true,
                ..self
            },
            InlineFormat::Emphasis => Self {
                emphasis: true,
                ..self
            },
            InlineFormat::Strikethrough => Self {
                struck: true,
                ..self
            },
            InlineFormat::Code => Self { code: true, ..self },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineFormat {
    Strong,
    Emphasis,
    Strikethrough,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRun {
    pub text: String,
    pub style: InlineStyle,
    pub path: Vec<(u16, InlineFormat)>,
    // Soft breaks are a visible space but DOM clipboard serialization uses
    // the source's actual line ending within the cloned text node.
    pub soft_breaks: Vec<(usize, &'static str)>,
    pub hard_breaks: Vec<usize>,
    pub link: Option<InlineFileLink>,
}

pub const FILE_CHIP_PLACEHOLDER: char = '\u{fffc}';

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineFileLink {
    pub target: FileReference,
    pub from_workspace_root: bool,
    pub authored_label: String,
    pub markdown: String,
}

struct LinkBuilder {
    target: FileReference,
    label: String,
    source: String,
}

pub fn alert_label(kind: AlertKind) -> &'static str {
    match kind {
        AlertKind::Note => "Note",
        AlertKind::Tip => "Tip",
        AlertKind::Important => "Important",
        AlertKind::Warning => "Warning",
        AlertKind::Caution => "Caution",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewBlock {
    Paragraph(Vec<InlineRun>),
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
    },
    List {
        start: Option<u64>,
        items: Vec<PreviewListItem>,
    },
    Quote {
        alert: Option<AlertKind>,
        paragraphs: Vec<Vec<InlineRun>>,
    },
    Rule,
    PlainCode {
        language: String,
        contents: String,
    },
    Table(PreviewTable),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnAlign {
    Start,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewTable {
    pub alignment: Vec<ColumnAlign>,
    pub header: Vec<Vec<InlineRun>>,
    pub rows: Vec<Vec<Vec<InlineRun>>>,
}

#[derive(Default)]
struct TableRowBuilder {
    header: bool,
    cells: Vec<Vec<InlineRun>>,
    active: Option<BlockBuilder>,
}

struct TableBuilder {
    alignment: Vec<ColumnAlign>,
    header: Option<Vec<Vec<InlineRun>>>,
    rows: Vec<Vec<Vec<InlineRun>>>,
    active: Option<TableRowBuilder>,
}

impl TableBuilder {
    fn new(columns: Vec<Alignment>) -> Option<Self> {
        if columns.is_empty() || columns.len() > 64 {
            return None;
        }
        let alignment = columns
            .into_iter()
            .map(|column| match column {
                Alignment::None => ColumnAlign::Start,
                Alignment::Left => ColumnAlign::Left,
                Alignment::Center => ColumnAlign::Center,
                Alignment::Right => ColumnAlign::Right,
            })
            .collect();
        Some(Self {
            alignment,
            header: None,
            rows: Vec::new(),
            active: None,
        })
    }
    fn event(&mut self, event: Event<'_>, raw: &str) -> Option<()> {
        match event {
            Event::Start(Tag::TableHead) if self.active.is_none() && self.header.is_none() => {
                self.active = Some(TableRowBuilder {
                    header: true,
                    ..Default::default()
                });
            }
            Event::Start(Tag::TableRow) if self.active.is_none() && self.header.is_some() => {
                if self.rows.len() >= 320 {
                    return None;
                }
                self.active = Some(TableRowBuilder::default());
            }
            Event::Start(Tag::TableCell) => {
                let row = self.active.as_mut()?;
                if row.active.is_some() || row.cells.len() >= self.alignment.len() {
                    return None;
                }
                row.active = Some(BlockBuilder::default());
            }
            Event::End(TagEnd::TableCell) => {
                let row = self.active.as_mut()?;
                let cell = row.active.take()?;
                if !cell.styles.is_empty() || cell.runs.iter().any(|run| run.link.is_some()) {
                    return None; // inline widgets inside tables remain a separate state
                }
                row.cells.push(cell.runs);
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                let row = self.active.take()?;
                if row.active.is_some()
                    || row.cells.len() != self.alignment.len()
                    || row.header != matches!(event, Event::End(TagEnd::TableHead))
                {
                    return None;
                }
                if row.header {
                    self.header = Some(row.cells);
                } else {
                    self.rows.push(row.cells);
                }
            }
            Event::Start(Tag::Link { .. }) => return None, // inline chips in tables are a separate state
            event => inline_event(self.active.as_mut()?.active.as_mut()?, event, raw)?,
        }
        Some(())
    }

    fn finish(self) -> Option<PreviewTable> {
        if self.active.is_some() {
            return None;
        }
        Some(PreviewTable {
            alignment: self.alignment,
            header: self.header?,
            rows: self.rows,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewListItem {
    pub marker: Option<TaskMarker>,
    pub runs: Vec<InlineRun>,
    pub loose: bool,
    pub nested: Vec<NestedList>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedList {
    pub start: Option<u64>,
    pub items: Vec<PreviewListItem>,
}

#[derive(Default)]
struct BlockBuilder {
    level: u8,
    runs: Vec<InlineRun>,
    styles: Vec<((u16, InlineFormat), InlineStyle)>,
    sequence: u16,
    link: Option<LinkBuilder>,
}

impl BlockBuilder {
    fn push_style(&mut self, format: InlineFormat) {
        let current = self
            .styles
            .last()
            .map(|(_, style)| *style)
            .unwrap_or_default();
        self.sequence = self.sequence.checked_add(1).expect("event limit");
        self.styles
            .push(((self.sequence, format), current.with(format)));
    }

    fn pop_style(&mut self, format: InlineFormat) -> Option<()> {
        (self.styles.pop()?.0.1 == format).then_some(())
    }

    fn push_text(&mut self, text: &str) {
        let style = self
            .styles
            .last()
            .map(|(_, style)| *style)
            .unwrap_or_default();
        if let Some(last) = self.runs.last_mut().filter(|last| {
            last.link.is_none()
                && last.style == style
                && last.path.len() == self.styles.len()
                && last
                    .path
                    .iter()
                    .eq(self.styles.iter().map(|(format, _)| format))
        }) {
            last.text.push_str(text);
        } else if !text.is_empty() {
            self.runs.push(InlineRun {
                text: text.into(),
                style,
                path: self.styles.iter().map(|(format, _)| *format).collect(),
                soft_breaks: vec![],
                hard_breaks: vec![],
                link: None,
            });
        }
    }

    fn push_soft_break(&mut self, raw: &str) {
        self.push_text(" ");
        let run = self.runs.last_mut().expect("soft break is visible");
        let ending = if raw.contains("\r\n") {
            "\r\n"
        } else if raw.contains('\r') {
            "\r"
        } else {
            "\n"
        };
        run.soft_breaks.push((run.text.len() - 1, ending));
    }

    fn push_hard_break(&mut self) {
        self.push_text("\n");
        let run = self.runs.last_mut().expect("hard break is selectable");
        run.hard_breaks.push(run.text.len() - 1);
    }

    fn finish_link(&mut self) -> Option<()> {
        let link = self.link.take()?;
        let names_file = link.target.label_names_file(&link.label);
        self.push_file_chip(link.target, false, link.label, link.source, names_file);
        Some(())
    }

    fn push_file_chip(
        &mut self,
        target: FileReference,
        from_workspace_root: bool,
        authored_label: String,
        markdown: String,
        chip_only: bool,
    ) {
        let visible = if chip_only {
            FILE_CHIP_PLACEHOLDER.to_string()
        } else {
            format!("{authored_label} {FILE_CHIP_PLACEHOLDER}")
        };
        self.runs.push(InlineRun {
            text: visible,
            style: self
                .styles
                .last()
                .map(|(_, style)| *style)
                .unwrap_or_default(),
            path: self.styles.iter().map(|(token, _)| *token).collect(),
            soft_breaks: vec![],
            hard_breaks: vec![],
            link: Some(InlineFileLink {
                target,
                from_workspace_root,
                authored_label,
                markdown,
            }),
        });
    }

    fn finish(self, level: u8) -> Option<PreviewBlock> {
        if self.level != level || !self.styles.is_empty() || self.link.is_some() {
            return None;
        }
        Some(if level == 0 {
            PreviewBlock::Paragraph(self.runs)
        } else {
            PreviewBlock::Heading {
                level,
                runs: self.runs,
            }
        })
    }
}

#[derive(Default)]
struct ListItemBuilder {
    marker: Option<TaskMarker>,
    body: BlockBuilder,
    loose_paragraph: Option<bool>,
    nested: Vec<NestedList>,
}

struct ListFrame {
    start: Option<u64>,
    items: Vec<PreviewListItem>,
    active: Option<ListItemBuilder>,
}

impl ListFrame {
    fn new(start: Option<u64>) -> Self {
        Self {
            start,
            items: Vec::new(),
            active: None,
        }
    }
}

impl ListItemBuilder {
    fn start_paragraph(&mut self) -> Option<()> {
        if self.loose_paragraph.is_some() || !self.body.runs.is_empty() || !self.nested.is_empty() {
            return None;
        }
        self.loose_paragraph = Some(true);
        Some(())
    }

    fn end_paragraph(&mut self) -> Option<()> {
        if self.loose_paragraph != Some(true) || !self.body.styles.is_empty() {
            return None;
        }
        self.loose_paragraph = Some(false);
        Some(())
    }

    fn inline(&mut self) -> Option<&mut BlockBuilder> {
        (self.loose_paragraph != Some(false) && self.nested.is_empty()).then_some(&mut self.body)
    }

    fn finish(self) -> Option<PreviewListItem> {
        if self.loose_paragraph == Some(true)
            || !self.body.styles.is_empty()
            || self.body.link.is_some()
        {
            return None;
        }
        Some(PreviewListItem {
            marker: self.marker,
            runs: self.body.runs,
            loose: self.loose_paragraph.is_some(),
            nested: self.nested,
        })
    }
}

fn inline_event(block: &mut BlockBuilder, event: Event<'_>, raw: &str) -> Option<()> {
    if let Some(link) = block.link.as_mut() {
        match event {
            Event::Text(text) if !text.chars().any(char::is_control) => link.label.push_str(&text),
            Event::End(TagEnd::Link) => block.finish_link()?,
            _ => return None,
        }
        return Some(());
    }
    match event {
        Event::Start(Tag::Link {
            link_type: LinkType::Inline,
            dest_url,
            title,
            ..
        }) if title.is_empty() && raw.starts_with('[') && raw.contains("](") => {
            block.link = Some(LinkBuilder {
                target: FileReference::parse(&dest_url)?,
                label: String::new(),
                source: raw.into(),
            });
        }
        Event::Start(Tag::Strong) => block.push_style(InlineFormat::Strong),
        Event::Start(Tag::Emphasis) => block.push_style(InlineFormat::Emphasis),
        Event::Start(Tag::Strikethrough) => block.push_style(InlineFormat::Strikethrough),
        Event::End(TagEnd::Strong) => block.pop_style(InlineFormat::Strong)?,
        Event::End(TagEnd::Emphasis) => block.pop_style(InlineFormat::Emphasis)?,
        Event::End(TagEnd::Strikethrough) => block.pop_style(InlineFormat::Strikethrough)?,
        Event::Text(text) => {
            // T3 interprets paths, mentions, math, and custom cards in prose.
            // These characters inside literal code are not prose markup.
            if text.contains(['@', '$', '/', '\\'])
                || text.contains("★ Insight")
                || text.contains("::artifact-template")
                || text.to_ascii_lowercase().contains("www.")
            {
                return None;
            }
            block.push_text(&text);
        }
        Event::Code(code) => {
            let token = code.trim();
            // Leave possible implicit file chips on the source route. T3
            // only treats a no-position token as a path when it has a
            // separator; ordinary dotted identifiers stay monospace.
            let position = token.rsplit_once(':').is_some_and(|(prefix, tail)| {
                !prefix.is_empty() && !tail.is_empty() && tail.bytes().all(|c| c.is_ascii_digit())
            });
            let possible_chip = !token.contains('`')
                && (!token.chars().any(char::is_whitespace)
                    || token.starts_with('/')
                    || token.as_bytes().get(1) == Some(&b':'))
                && (token.contains(['/', '\\']) || position);
            if possible_chip {
                // The narrow, workspace-relative subset of T3's inline code
                // links shares the same bounded path parser as explicit links.
                // Bare subpaths name workspace files; ./ and ../ stay
                // relative to the current Markdown document.
                if token.contains(['#', '?']) {
                    return None;
                }
                let normalized = token.replace('\\', "/");
                let target = FileReference::parse(&normalized)?;
                let from_workspace_root = normalized.contains('/')
                    && !normalized.starts_with("./")
                    && !normalized.starts_with("../");
                block.push_file_chip(
                    target,
                    from_workspace_root,
                    code.to_string(),
                    format!("`{code}`"),
                    true,
                );
                return Some(());
            }
            if code.chars().any(|c| c.is_control() && c != '\t') {
                return None;
            }
            block.push_style(InlineFormat::Code);
            block.push_text(&code);
            block.pop_style(InlineFormat::Code)?;
        }
        Event::SoftBreak => block.push_soft_break(raw),
        Event::HardBreak => block.push_hard_break(),
        _ => return None,
    }
    Some(())
}

/// Render supported full documents, rather than silently dropping markup.
/// An unsupported Markdown construct keeps the whole document in source view
/// rather than silently removing tokens or guessing at file destinations.
pub fn preview_blocks(text: &str) -> Option<Vec<PreviewBlock>> {
    if text.len() > 1024 * 1024 {
        return None;
    }
    let masked = mask_frontmatter(text);
    let options = Options::ENABLE_GFM
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let mut blocks = vec![];
    let mut pending = None::<BlockBuilder>;
    let mut lists: Vec<ListFrame> = Vec::new();
    let mut quote = None::<(Option<AlertKind>, Vec<Vec<InlineRun>>)>;
    let mut code = None::<(String, String)>;
    let mut table = None::<TableBuilder>;
    for (index, (event, range)) in Parser::new_ext(&masked, options)
        .into_offset_iter()
        .enumerate()
    {
        if index >= 16_384 {
            return None;
        }
        let raw = masked.get(range.clone()).unwrap_or_default();
        if let Some(active) = table.as_mut() {
            if matches!(event, Event::End(TagEnd::Table)) {
                blocks.push(PreviewBlock::Table(table.take()?.finish()?));
            } else {
                active.event(event, raw)?;
            }
        } else if let Some((_, contents)) = code.as_mut() {
            match event {
                Event::Text(item) => contents.push_str(&item),
                Event::End(TagEnd::CodeBlock) => {
                    let (language, contents) = code.take()?;
                    blocks.push(PreviewBlock::PlainCode { language, contents });
                }
                _ => return None,
            }
        } else if let Some(frame) = lists.last_mut() {
            match event {
                Event::Start(Tag::List(start)) if frame.active.is_some() => {
                    let active = frame.active.as_ref()?;
                    if active.loose_paragraph == Some(true)
                        || !active.body.styles.is_empty()
                        || lists.len() >= 24
                    {
                        return None;
                    }
                    lists.push(ListFrame::new(start));
                }
                Event::Start(Tag::Item) if frame.active.is_none() => {
                    frame.active = Some(ListItemBuilder::default());
                }
                Event::End(TagEnd::Item) => frame.items.push(frame.active.take()?.finish()?),
                Event::End(TagEnd::List(ordered)) if frame.active.is_none() => {
                    let done = lists.pop()?;
                    if done.items.is_empty() || done.start.is_some() != ordered {
                        return None;
                    }
                    if let Some(parent) = lists.last_mut() {
                        parent.active.as_mut()?.nested.push(NestedList {
                            start: done.start,
                            items: done.items,
                        });
                    } else {
                        blocks.push(PreviewBlock::List {
                            start: done.start,
                            items: done.items,
                        });
                    }
                }
                event => {
                    let active = frame.active.as_mut()?;
                    match event {
                        Event::Start(Tag::Paragraph) => active.start_paragraph()?,
                        Event::End(TagEnd::Paragraph) => active.end_paragraph()?,
                        Event::TaskListMarker(checked)
                            if active.marker.is_none()
                                && active.body.runs.is_empty()
                                && active.nested.is_empty() =>
                        {
                            active.marker = Some(task_marker_at(text, range.start, checked)?);
                        }
                        event => inline_event(active.inline()?, event, raw)?,
                    }
                }
            }
        } else if let Some((kind, paragraphs)) = quote.as_mut() {
            match event {
                Event::Start(Tag::Paragraph) if pending.is_none() => {
                    pending = Some(BlockBuilder::default());
                }
                Event::End(TagEnd::Paragraph) => {
                    let PreviewBlock::Paragraph(runs) = pending.take()?.finish(0)? else {
                        return None;
                    };
                    paragraphs.push(runs);
                }
                Event::End(TagEnd::BlockQuote(closed)) if pending.is_none() && closed == *kind => {
                    let (alert, paragraphs) = quote.take()?;
                    if alert.is_none() && paragraphs.is_empty() {
                        return None;
                    }
                    blocks.push(PreviewBlock::Quote { alert, paragraphs });
                }
                event => inline_event(pending.as_mut()?, event, raw)?,
            }
        } else {
            match event {
                Event::Start(Tag::Table(aligns)) if pending.is_none() => {
                    table = Some(TableBuilder::new(aligns)?);
                }
                Event::Start(Tag::CodeBlock(kind)) if pending.is_none() => {
                    let language = match kind {
                        CodeBlockKind::Indented => "text".into(),
                        CodeBlockKind::Fenced(info) if info.is_empty() => "text".into(),
                        CodeBlockKind::Fenced(info)
                            if matches!(
                                info.to_ascii_lowercase().as_str(),
                                "text" | "txt" | "plain" | "plaintext"
                            ) =>
                        {
                            info.into_string()
                        }
                        CodeBlockKind::Fenced(_) => return None,
                    };
                    code = Some((language, String::new()));
                }
                Event::Rule if pending.is_none() => blocks.push(PreviewBlock::Rule),
                Event::Start(Tag::BlockQuote(alert)) if pending.is_none() => {
                    quote = Some((alert, Vec::new()))
                }
                Event::Start(Tag::List(start)) if pending.is_none() => {
                    lists.push(ListFrame::new(start))
                }
                Event::Start(Tag::Paragraph) if pending.is_none() => {
                    pending = Some(BlockBuilder::default());
                }
                Event::Start(Tag::Heading { level, .. }) if pending.is_none() => {
                    pending = Some(BlockBuilder {
                        level: level as u8,
                        ..Default::default()
                    });
                }
                Event::End(TagEnd::Paragraph) => blocks.push(pending.take()?.finish(0)?),
                Event::End(TagEnd::Heading(level)) => {
                    blocks.push(pending.take()?.finish(level as u8)?)
                }
                event => inline_event(pending.as_mut()?, event, raw)?,
            }
        }
    }
    (pending.is_none() && quote.is_none() && lists.is_empty() && !blocks.is_empty())
        .then_some(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_rendering_preserves_block_boundaries_and_declines_mixed_features() {
        let input = "---\na: b\n---\n## Heading\n\nSoft\ncontinuation.\n\nHard  \nbreak.";
        assert_eq!(
            preview_blocks(input),
            Some(vec![
                PreviewBlock::Heading {
                    level: 2,
                    runs: vec![plain("Heading")]
                },
                PreviewBlock::Paragraph(vec![InlineRun {
                    soft_breaks: vec![(4, "\n")],
                    ..plain("Soft continuation.")
                }]),
                PreviewBlock::Paragraph(vec![InlineRun {
                    hard_breaks: vec![4],
                    ..plain("Hard\nbreak.")
                }]),
            ]),
        );
        for input in [
            "Unsupported file `/tmp/inline.rs:42`",
            "[click](https://example.com)",
            "<img src=x>",
            "https://example.com",
        ] {
            assert_eq!(preview_blocks(input), None, "{input}");
        }
    }

    fn plain(text: &str) -> InlineRun {
        InlineRun {
            text: text.into(),
            style: InlineStyle::default(),
            path: vec![],
            soft_breaks: vec![],
            hard_breaks: vec![],
            link: None,
        }
    }

    #[test]
    fn inline_styles_compose_and_end_at_their_own_boundaries() {
        let blocks =
            preview_blocks("## **Strong** heading\n\nBase **bold _both_ bold** ~~struck~~ end.")
                .expect("supported Markdown");
        let PreviewBlock::Heading { level: 2, runs } = &blocks[0] else {
            panic!("expected h2");
        };
        assert_eq!(runs[0].text, "Strong");
        assert!(runs[0].style.strong);
        assert_eq!(runs[1], plain(" heading"));
        let PreviewBlock::Paragraph(runs) = &blocks[1] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            "Base bold both bold struck end."
        );
        assert_eq!(runs.iter().filter(|r| r.style.strong).count(), 3);
        assert!(
            runs.iter()
                .any(|r| r.text == "both" && r.style.strong && r.style.emphasis)
        );
        assert!(runs.iter().any(|r| r.text == "struck" && r.style.struck));
        assert_eq!(runs.last(), Some(&plain(" end.")));
    }

    #[test]
    fn task_list_projection_keeps_checked_states_original_marker_offsets_and_inline_format() {
        let text = "\u{feff}---\r\npath: /hidden/char-é\r\n---\r\n# Title\r\n\r\n- [ ] **First**\r\n\r\n- [X] Second\r\n";
        let blocks = preview_blocks(text).unwrap();
        let PreviewBlock::List { start: None, items } = &blocks[1] else {
            panic!("expected task list");
        };
        assert_eq!(
            items[0].marker,
            Some(TaskMarker {
                byte: text.find("[ ]").unwrap(),
                checked: false
            })
        );
        assert_eq!(
            items[1].marker,
            Some(TaskMarker {
                byte: text.find("[X]").unwrap(),
                checked: true
            })
        );
        assert_eq!(items[0].runs[0].text, "First");
        assert!(items[0].runs[0].style.strong);
        assert_eq!(items[1].runs, vec![plain("Second")]);
        assert!(preview_blocks("1. [ ] Tight\n2. [x] Again\n").is_some());
        for unsupported in ["- [ ] First paragraph\n\n  second paragraph"] {
            assert!(preview_blocks(unsupported).is_none(), "{unsupported}");
        }
    }

    #[test]
    fn quote_paragraphs_and_rules_remain_distinct_and_alerts_are_not_silently_flattened() {
        let doc = preview_blocks("> Words continue\n> on the next line.\n>\n> A second paragraph.\n\n***\n\nAfter the rule.").unwrap();
        assert_eq!(
            doc,
            [
                PreviewBlock::Quote {
                    alert: None,
                    paragraphs: vec![
                        vec![InlineRun {
                            soft_breaks: vec![(14, "\n")],
                            ..plain("Words continue on the next line.")
                        }],
                        vec![plain("A second paragraph.")]
                    ]
                },
                PreviewBlock::Rule,
                PreviewBlock::Paragraph(vec![plain("After the rule.")]),
            ]
        );
        let alert = preview_blocks("> [!NOTE]\n> GitHub alert").unwrap();
        assert_eq!(
            alert,
            [PreviewBlock::Quote {
                alert: Some(AlertKind::Note),
                paragraphs: vec![vec![plain("GitHub alert")]]
            }]
        );
        assert!(preview_blocks("> Nested\n> > quote").is_none());
    }

    #[test]
    fn nested_markdown_keeps_ordered_starts_task_offsets_and_sibling_depth() {
        let source = "1. Parent\n\n   3. [x] Child\n      - Leaf\n   4. Next child\n2. Peer\n";
        let blocks = preview_blocks(source).unwrap();
        let [
            PreviewBlock::List {
                start: Some(1),
                items,
            },
        ] = blocks.as_slice()
        else {
            panic!("top level");
        };
        let [child] = items[0].nested.as_slice() else {
            panic!("one nested ordered list");
        };
        assert_eq!(child.start, Some(3));
        assert_eq!(
            child.items[0].marker.unwrap().byte,
            source.find("[x]").unwrap()
        );
        assert_eq!(child.items[0].nested[0].items[0].runs[0].text, "Leaf");
        assert_eq!(child.items[1].runs[0].text, "Next child");
        assert_eq!(items[1].runs[0].text, "Peer");
    }

    #[test]
    fn mixed_ordered_list_keeps_the_reference_start_and_task_offsets() {
        let input = "98. First\n99. [x] Marked\n1. Third\n";
        let result = preview_blocks(input).unwrap();
        let [PreviewBlock::List { start, items }] = result.as_slice() else {
            panic!("expected exactly one list");
        };
        assert_eq!(*start, Some(98));
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].runs, vec![plain("First")]);
        assert_eq!(items[1].marker.unwrap().byte, input.find("[x]").unwrap());
        assert_eq!(items[2].runs, vec![plain("Third")]);
        assert!(items.iter().all(|item| !item.loose));
    }

    #[test]
    fn markdown_local_link_keeps_source_and_maps_visible_file_chip_to_one_placeholder() {
        let source = "See [notes.md](./notes.md#L14) or [Read next](../spec.md).";
        let blocks = preview_blocks(source).unwrap();
        let [PreviewBlock::Paragraph(runs)] = blocks.as_slice() else {
            panic!("paragraph");
        };
        let chips = runs
            .iter()
            .filter(|run| run.link.is_some())
            .collect::<Vec<_>>();
        assert_eq!(chips[0].text, FILE_CHIP_PLACEHOLDER.to_string());
        assert_eq!(
            chips[0].link.as_ref().unwrap().markdown,
            "[notes.md](./notes.md#L14)"
        );
        assert_eq!(
            chips[0].link.as_ref().unwrap().target.chip_label(),
            "notes.md · L14"
        );
        assert_eq!(chips[1].text, format!("Read next {FILE_CHIP_PLACEHOLDER}"));
        assert!(preview_blocks("[web](https://example.test)").is_none());
    }

    #[test]
    fn only_plain_inline_code_enters_the_selectable_projection() {
        let blocks = preview_blocks("Before **`cargo test`** and `` a`b ``.").unwrap();
        let [PreviewBlock::Paragraph(runs)] = blocks.as_slice() else {
            panic!("one paragraph");
        };
        let code = runs.iter().filter(|run| run.style.code).collect::<Vec<_>>();
        assert_eq!(code[0].text, "cargo test");
        assert!(code[0].style.strong);
        assert_eq!(code[1].text, "a`b");
        for (input, from_root, path, line) in [
            ("`./notes.md`", false, "docs/notes.md", None),
            ("`notes.md:23`", false, "docs/notes.md", Some(23)),
            ("`src/notes.md:18`", true, "src/notes.md", Some(18)),
        ] {
            let blocks = preview_blocks(input).unwrap();
            let [PreviewBlock::Paragraph(runs)] = blocks.as_slice() else {
                panic!()
            };
            let chip = runs[0].link.as_ref().unwrap();
            assert_eq!(chip.from_workspace_root, from_root);
            let target = if from_root {
                chip.target.resolve_in(std::path::Path::new(""))
            } else {
                chip.target.resolve(std::path::Path::new("docs/guide.md"))
            }
            .unwrap();
            assert_eq!(target.path, std::path::Path::new(path));
            assert_eq!(target.line, line);
            assert_eq!(chip.markdown, input);
        }
        assert!(preview_blocks("Try `/host/notes.md` before continuing.").is_none());
        assert!(preview_blocks("Try `object.property` before continuing.").is_some());
    }

    #[test]
    fn gfm_table_projection_keeps_alignment_empty_cells_and_inline_runs() {
        let blocks = preview_blocks("| Name | Cost | Info |\n| :--- | ---: | :---: |\n| **One** | 12 | |\n| Two | 3 | Yes |").unwrap();
        let [PreviewBlock::Table(table)] = blocks.as_slice() else {
            panic!("one table");
        };
        assert_eq!(
            table.alignment,
            [ColumnAlign::Left, ColumnAlign::Right, ColumnAlign::Center]
        );
        assert_eq!(table.header[0][0].text, "Name");
        assert!(table.rows[0][0][0].style.strong);
        assert!(table.rows[0][2].is_empty());
        assert_eq!(table.rows[1][2][0].text, "Yes");
    }

    #[test]
    fn plain_code_fences_keep_literal_characters_and_reject_unimplemented_languages_or_titles() {
        let input = "First\n\n```plaintext\n$ echo /local/@value\n    a line  \n\n```\n\nLast";
        assert_eq!(
            preview_blocks(input).unwrap(),
            [
                PreviewBlock::Paragraph(vec![plain("First")]),
                PreviewBlock::PlainCode {
                    language: "plaintext".into(),
                    contents: "$ echo /local/@value\n    a line  \n\n".into()
                },
                PreviewBlock::Paragraph(vec![plain("Last")]),
            ]
        );
        assert!(preview_blocks("```rust\nlet item = 1;\n```").is_none());
        assert!(preview_blocks("```text title=x.md\nwait\n```").is_none());
        assert!(preview_blocks("Ordinary /absolute/path").is_none());
    }

    #[test]
    fn yaml_mask_preserves_crlf_bare_cr_unicode_byte_offsets_and_exact_final_fence() {
        let text = "\u{feff}--- \t\r\nname: 🧪é\r...\r# Body\n- [ ] task\n";
        let masked = mask_frontmatter(text);
        assert_eq!(masked.len(), text.len());
        assert_eq!(masked.find("[ ]"), text.find("[ ]"));
        assert_eq!(masked.matches('\r').count(), text.matches('\r').count());
        assert!(masked.ends_with("# Body\n- [ ] task\n"));
        assert!(!masked.contains("name:"));
        for malformed in [
            "---\nnone\n",
            "---\nvalue\n----\n",
            "# title\n---\nvalue\n---\n",
        ] {
            assert_eq!(mask_frontmatter(malformed), malformed);
        }
    }

    #[test]
    fn parsed_checkbox_changes_only_the_original_marker_after_multibyte_source() {
        let text = "---\nsecret: 🔸\n---\n# Résumé\n\n- [ ] First\r\n- [X] Second\r\n\n```md\n- [ ] literal\n```\n";
        let markers = task_markers(text);
        assert_eq!(
            markers,
            [
                TaskMarker {
                    byte: text.find("[ ]").unwrap(),
                    checked: false
                },
                TaskMarker {
                    byte: text.find("[X]").unwrap(),
                    checked: true
                }
            ]
        );
        let next = set_task_checked(text, markers[0].byte, true);
        assert_eq!(next, text.replacen("[ ] First", "[x] First", 1));
        assert_eq!(
            set_task_checked(text, markers[1].byte, false),
            text.replacen("[X] Second", "[ ] Second", 1)
        );
        assert_eq!(set_task_checked(text, usize::MAX, true), text);
        assert_eq!(
            set_task_checked(text, text.find('é').unwrap() + 1, true),
            text
        );
    }
}
