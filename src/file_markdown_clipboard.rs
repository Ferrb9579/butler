//! Clipboard projection for the supported portion of T3's rendered Markdown.
//! Visible positions are UTF-16 document offsets, not source byte indices.
use crate::file_markdown_source::{
    ColumnAlign, FILE_CHIP_PLACEHOLDER, InlineFormat, InlineRun, NestedList, PreviewBlock,
    PreviewListItem, PreviewTable, alert_label,
};
use std::{fmt::Write, ops::Range};

#[derive(Debug, PartialEq, Eq)]
pub struct Payload {
    pub text: String,
    pub html: String,
}

fn html_text(value: &str) -> String {
    let mut html = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            _ => html.push(ch),
        }
    }
    html
}

fn prose(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut at = 0;
    let mut before = None;
    while at < value.len() {
        let tail = &value[at..];
        let ch = tail.chars().next().expect("character boundary");
        let bytes = if matches!(ch, '*' | '_' | '~') {
            tail.bytes().take_while(|&b| b == ch as u8).count()
        } else {
            ch.len_utf8()
        };
        let after = tail[bytes..].chars().next();
        let between_spaces =
            before.is_some_and(char::is_whitespace) && after.is_some_and(char::is_whitespace);
        let inside_word =
            before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric);
        let escape = match ch {
            '[' | ']' | '`' => true,
            '*' => !between_spaces,
            '_' => !between_spaces && !inside_word,
            '~' => bytes >= 2 && !between_spaces,
            _ => false,
        };
        if escape {
            for character in tail[..bytes].chars() {
                output.push('\\');
                output.push(character);
            }
        } else {
            output.push_str(&tail[..bytes]);
        }
        before = Some(ch);
        at += bytes;
    }
    output
}

fn raw_slice(run: &InlineRun, bytes: Range<usize>) -> String {
    let mut text = String::new();
    let mut start = bytes.start;
    for &(at, ending) in &run.soft_breaks {
        if !bytes.contains(&at) {
            continue;
        }
        text.push_str(&run.text[start..at]);
        text.push_str(ending);
        start = at + 1;
    }
    text.push_str(&run.text[start..bytes.end]);
    text
}

fn html_run(run: &InlineRun) -> String {
    let mut html = String::with_capacity(run.text.len());
    let mut plain_start = 0;
    let mut hard = run.hard_breaks.iter().copied().peekable();
    let mut soft = run.soft_breaks.iter().copied().peekable();
    loop {
        let is_hard = match (hard.peek(), soft.peek()) {
            (Some(&h), Some(&(s, _))) => h < s,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        let (at, replacement) = if is_hard {
            (hard.next().expect("peeked hard break"), "<br>")
        } else {
            soft.next().expect("peeked soft break")
        };
        html.push_str(&html_text(&run.text[plain_start..at]));
        html.push_str(replacement);
        plain_start = at + 1;
    }
    html.push_str(&html_text(&run.text[plain_start..]));
    html
}

fn utf16_byte(text: &str, units: usize) -> Option<usize> {
    let mut count = 0;
    for (at, ch) in text.char_indices() {
        if count == units {
            return Some(at);
        }
        count += ch.len_utf16();
        if count > units {
            return None;
        }
    }
    (count == units).then_some(text.len())
}

fn wrap_markdown(text: String, marker: &str) -> String {
    let inner = text.trim();
    if inner.is_empty() {
        return text;
    }
    let left = text.len() - text.trim_start().len();
    let right = text.trim_end().len();
    format!("{}{marker}{inner}{marker}{}", &text[..left], &text[right..])
}

fn wrap_inline_code(code: &str) -> String {
    let mut longest = 0;
    let mut current = 0;
    for byte in code.bytes() {
        if byte == b'`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    let fence = "`".repeat(longest + 1);
    let space_edges =
        code.starts_with(' ') && code.ends_with(' ') && code.bytes().any(|b| b != b' ');
    let pad = if space_edges || code.starts_with('`') || code.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{code}{pad}{fence}")
}

fn span_tokens(tag: InlineFormat) -> (&'static str, &'static str) {
    match tag {
        InlineFormat::Strong => ("strong", "**"),
        InlineFormat::Emphasis => ("em", "*"),
        InlineFormat::Strikethrough => ("del", "~~"),
        InlineFormat::Code => ("code", ""),
    }
}

#[derive(Default)]
struct Fragment {
    text: String,
    html: String,
}

impl Fragment {
    fn push(&mut self, child: Fragment) {
        self.text.push_str(&child.text);
        self.html.push_str(&child.html);
    }

    fn wrap_inline(mut self, style: InlineFormat) -> Self {
        let (tag, marker) = span_tokens(style);
        self.text = if style == InlineFormat::Code {
            wrap_inline_code(&self.text)
        } else {
            wrap_markdown(self.text, marker)
        };
        self.html = format!("<{tag}>{}</{tag}>", self.html);
        self
    }
}

fn inline_fragment(runs: &[InlineRun]) -> Fragment {
    let mut output = Fragment::default();
    let mut stack: Vec<((u16, InlineFormat), Fragment)> = vec![];
    let finish_top = |stack: &mut Vec<((u16, InlineFormat), Fragment)>, output: &mut Fragment| {
        if let Some((format, fragment)) = stack.pop() {
            stack
                .last_mut()
                .map_or(output, |(_, parent)| parent)
                .push(fragment.wrap_inline(format.1));
        }
    };
    for run in runs {
        let shared = stack
            .iter()
            .zip(&run.path)
            .take_while(|((style, _), next)| style == *next)
            .count();
        while stack.len() > shared {
            finish_top(&mut stack, &mut output);
        }
        for &style in &run.path[shared..] {
            stack.push((style, Fragment::default()));
        }
        let copied = if let Some(link) = &run.link
            && run.text.ends_with(FILE_CHIP_PLACEHOLDER)
        {
            Fragment {
                text: link.markdown.clone(),
                html: format!(
                    "<a href=\"{}\">{}</a>",
                    html_text(&link.target.authored_href),
                    html_text(&link.authored_label)
                ),
            }
        } else {
            let raw = raw_slice(run, 0..run.text.len());
            Fragment {
                // A copied fragment inside a shared CODE ancestor has
                // that wrapper removed, like Range.cloneContents.
                text: if run.path.iter().any(|(_, tag)| *tag == InlineFormat::Code) {
                    raw
                } else {
                    prose(&raw)
                },
                html: html_run(run),
            }
        };
        stack
            .last_mut()
            .map_or(&mut output, |(_, fragment)| fragment)
            .push(copied);
    }
    while !stack.is_empty() {
        finish_top(&mut stack, &mut output);
    }
    output
}

pub fn visible_utf16(blocks: &[PreviewBlock]) -> usize {
    let runs_len = |runs: &[InlineRun]| {
        runs.iter()
            .map(|r| r.text.encode_utf16().count())
            .sum::<usize>()
    };
    blocks
        .iter()
        .map(|block| match block {
            PreviewBlock::Paragraph(runs) | PreviewBlock::Heading { runs, .. } => runs_len(runs),
            PreviewBlock::List { items, .. } => list_units(items),
            PreviewBlock::Quote { paragraphs, .. } => {
                paragraphs.iter().map(|runs| runs_len(runs)).sum()
            }
            PreviewBlock::Rule => 0,
            PreviewBlock::Table(table) => table_units(table),
            PreviewBlock::PlainCode { contents, .. } => {
                code_contents(contents).encode_utf16().count()
            }
        })
        .sum()
}

/// Logical positions of inline widget chips in the retained selection. Incular's
/// selectable-member traversal splits text around a WidgetSpan and counts
/// only the child members; our actual chip deliberately excludes text selection.
#[derive(Clone, Debug)]
pub struct SelectionProjection {
    pub text_units: usize,
    chip_positions: Vec<usize>,
}

impl SelectionProjection {
    pub fn from_blocks(blocks: &[PreviewBlock]) -> Self {
        let mut result = Self {
            text_units: 0,
            chip_positions: Vec::new(),
        };
        for block in blocks {
            match block {
                PreviewBlock::Paragraph(runs) | PreviewBlock::Heading { runs, .. } => {
                    result.runs(runs)
                }
                PreviewBlock::Quote {
                    paragraphs: phrases,
                    ..
                } => {
                    for runs in phrases {
                        result.runs(runs);
                    }
                }
                PreviewBlock::List { items, .. } => result.list(items),
                PreviewBlock::Table(table) => {
                    for cell in table_rows(table).flatten() {
                        result.runs(cell);
                    }
                }
                PreviewBlock::PlainCode { contents, .. } => {
                    result.text_units += code_contents(contents).encode_utf16().count();
                }
                PreviewBlock::Rule => {}
            }
        }
        result
    }

    fn runs(&mut self, runs: &[InlineRun]) {
        for run in runs {
            let end = run.text.encode_utf16().count();
            if run.link.is_some() && run.text.ends_with(FILE_CHIP_PLACEHOLDER) {
                self.text_units += end - 1;
                self.chip_positions.push(self.text_units);
            } else {
                self.text_units += end;
            }
        }
    }

    fn list(&mut self, items: &[PreviewListItem]) {
        for item in items {
            self.runs(&item.runs);
            for nested in &item.nested {
                self.list(&nested.items);
            }
        }
    }

    pub fn logical_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        if range.is_empty() || range.end > self.text_units {
            return None;
        }
        let start = range.start + self.chip_positions.partition_point(|&at| at <= range.start);
        let end = range.end + self.chip_positions.partition_point(|&at| at < range.end);
        Some(start..end)
    }
}

fn item_units(item: &PreviewListItem) -> usize {
    runs_len(&item.runs)
        + item
            .nested
            .iter()
            .map(|list| list_units(&list.items))
            .sum::<usize>()
}

fn list_units(items: &[PreviewListItem]) -> usize {
    items.iter().map(item_units).sum()
}

fn serialize_list(start: Option<u64>, items: &[PreviewListItem]) -> Fragment {
    let mut result = Fragment::default();
    if let Some(first) = start {
        let _ = write!(result.html, "<ol start=\"{first}\">");
    } else {
        result.html.push_str("<ul>");
    }
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            result.text.push('\n');
        }
        let inner = inline_fragment(&item.runs);
        let bullet = start.map_or_else(
            || "- ".to_owned(),
            |first| format!("{}. ", first.saturating_add(i as u64)),
        );
        let gap = " ".repeat(bullet.len());
        result.html.push_str("<li>");
        if item.loose {
            result.html.push_str("<p>");
        }
        result.text.push_str(&bullet);
        if let Some(marker) = &item.marker {
            result.html.push(' '); // T3 strips DOM input controls from the HTML flavor.
            result
                .text
                .push_str(if marker.checked { "[x] " } else { "[ ] " });
        }
        let mut lines = inner.text.trim().split('\n');
        result.text.push_str(lines.next().unwrap_or_default());
        for line in lines {
            result.text.push('\n');
            if !line.is_empty() {
                result.text.push_str(&gap);
                result.text.push_str(line);
            }
        }
        result.html.push_str(&inner.html);
        if item.loose {
            result.html.push_str("</p>");
        }
        for nested in &item.nested {
            let child = serialize_list(nested.start, &nested.items);
            // A loose item's paragraph is a distinct block in the cloned DOM.
            if item.loose {
                result.text.push('\n');
            }
            for line in child.text.lines() {
                result.text.push('\n');
                if !line.is_empty() {
                    result.text.push_str(&gap);
                    result.text.push_str(line);
                }
            }
            result.html.push_str(&child.html);
        }
        result.html.push_str("</li>");
    }
    result
        .html
        .push_str(if start.is_some() { "</ol>" } else { "</ul>" });
    result
}

fn table_rows(table: &PreviewTable) -> impl Iterator<Item = &[Vec<InlineRun>]> {
    std::iter::once(table.header.as_slice()).chain(table.rows.iter().map(Vec::as_slice))
}

fn table_units(table: &PreviewTable) -> usize {
    table_rows(table).flatten().map(|runs| runs_len(runs)).sum()
}

fn table_inline_markdown(text: &str) -> String {
    let mut output = String::new();
    let mut break_space = false;
    for ch in text.trim().chars() {
        if ch == '\n' {
            if !break_space {
                output.push(' ');
            }
            break_space = true;
        } else {
            if ch == '|' {
                output.push('\\');
            }
            output.push(ch);
            break_space = false;
        }
    }
    output
}

fn serialize_table(table: &PreviewTable) -> Fragment {
    let mut result = Fragment {
        text: String::new(),
        html: "<table><thead>".into(),
    };
    let mut lines = Vec::with_capacity(table.rows.len() + 2);
    for (i, row) in table_rows(table).enumerate() {
        let tag = if i == 0 { "th" } else { "td" };
        if i == 1 {
            result.html.push_str("<tbody>");
        }
        result.html.push_str("<tr>");
        let cells = row
            .iter()
            .enumerate()
            .map(|(column, runs)| {
                let inline = inline_fragment(runs);
                let style = match table.alignment.get(column) {
                    Some(ColumnAlign::Left) => " style=\"text-align:left\"",
                    Some(ColumnAlign::Center) => " style=\"text-align:center\"",
                    Some(ColumnAlign::Right) => " style=\"text-align:right\"",
                    _ => "",
                };
                let _ = write!(result.html, "<{tag}{style}>{}</{tag}>", inline.html);
                table_inline_markdown(&inline.text)
            })
            .collect::<Vec<_>>();
        result.html.push_str("</tr>");
        lines.push(format!("| {} |", cells.join(" | ")));
        if i == 0 {
            result.html.push_str("</thead>");
            let separator = table
                .alignment
                .iter()
                .map(|align| match align {
                    ColumnAlign::Center => ":---:",
                    ColumnAlign::Right => "---:",
                    _ => "---",
                })
                .collect::<Vec<_>>()
                .join(" | ");
            lines.push(format!("| {separator} |"));
        }
    }
    if !table.rows.is_empty() {
        result.html.push_str("</tbody>");
    }
    result.html.push_str("</table>");
    result.text = lines.join("\n");
    result
}

pub fn table_copy_markdown(table: &PreviewTable) -> String {
    serialize_table(table).text
}

pub fn table_copy_csv(table: &PreviewTable) -> String {
    let csv_cell = |runs: &[InlineRun]| {
        let source = runs.iter().map(|run| run.text.as_str()).collect::<String>();
        let value = source.split_whitespace().collect::<Vec<_>>().join(" ");
        if value.contains(['"', ',']) {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value
        }
    };
    table_rows(table)
        .map(|row| {
            row.iter()
                .map(|runs| csv_cell(runs))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn code_contents(value: &str) -> &str {
    value.strip_suffix('\n').unwrap_or(value)
}

pub fn full_document(blocks: &[PreviewBlock]) -> Option<Payload> {
    let mut blocks_text = Vec::with_capacity(blocks.len());
    let mut html = String::from("<meta charset=\"utf-8\">");
    for block in blocks {
        let text = match block {
            PreviewBlock::Paragraph(runs) => {
                let inner = inline_fragment(runs);
                write!(html, "<p>{}</p>", inner.html).ok()?;
                inner.text.trim().to_owned()
            }
            PreviewBlock::Heading { level, runs } => {
                if !(1..=6).contains(level) {
                    return None;
                }
                let inner = inline_fragment(runs);
                write!(html, "<h{level}>{}</h{level}>", inner.html).ok()?;
                format!("{} {}", "#".repeat(*level as usize), inner.text.trim())
            }
            PreviewBlock::Quote { alert, paragraphs } => {
                if let Some(kind) = alert {
                    let label = alert_label(*kind);
                    write!(html, r#"<div role="note" data-markdown-alert="{}"><p data-markdown-alert-label="">{label}</p>"#, label.to_ascii_lowercase()).ok()?;
                } else {
                    html.push_str("<blockquote>");
                }
                let mut prose = Vec::with_capacity(paragraphs.len());
                for runs in paragraphs {
                    let inner = inline_fragment(runs);
                    write!(html, "<p>{}</p>", inner.html).ok()?;
                    prose.push(inner.text.trim().to_owned());
                }
                html.push_str(if alert.is_some() {
                    "</div>"
                } else {
                    "</blockquote>"
                });
                let body = prose.join("\n\n");
                let marked = if let Some(kind) = alert {
                    let marker = format!("[!{}]", alert_label(*kind).to_ascii_uppercase());
                    if body.is_empty() {
                        marker
                    } else {
                        format!("{marker}\n{body}")
                    }
                } else {
                    body
                };
                marked
                    .split('\n')
                    .map(|line| {
                        if line.is_empty() {
                            ">".to_owned()
                        } else {
                            format!("> {line}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            PreviewBlock::Rule => {
                html.push_str("<hr>");
                "---".into()
            }
            PreviewBlock::List { start, items } => {
                let copied = serialize_list(*start, items);
                html.push_str(&copied.html);
                copied.text
            }
            PreviewBlock::Table(table) => {
                let copied = serialize_table(table);
                html.push_str(&copied.html);
                copied.text
            }
            PreviewBlock::PlainCode { contents, .. } => {
                let code = code_contents(contents);
                write!(html, "<pre><code>{}</code></pre>", html_text(code)).ok()?;
                // T3's general selection copies displayed code verbatim,
                // distinct from serializing a whole code block as a fence.
                code.to_owned()
            }
        };
        if !text.is_empty() {
            blocks_text.push(text);
        }
    }
    let text = blocks_text.join("\n\n");
    if text.is_empty() {
        None
    } else {
        Some(Payload { text, html })
    }
}

fn runs_len(runs: &[InlineRun]) -> usize {
    runs.iter().map(|run| run.text.encode_utf16().count()).sum()
}

fn relative_range(selection: &Range<usize>, offset: usize, length: usize) -> Option<Range<usize>> {
    let start = selection.start.max(offset);
    let end = selection.end.min(offset + length);
    (start < end).then(|| start - offset..end - offset)
}

fn clip_runs(runs: &[InlineRun], range: &Range<usize>) -> Vec<InlineRun> {
    let mut offset = 0;
    runs.iter()
        .filter_map(|run| {
            let length = run.text.encode_utf16().count();
            let selected = relative_range(range, offset, length);
            offset += length;
            let selected = selected?;
            let start = utf16_byte(&run.text, selected.start)?;
            let end = utf16_byte(&run.text, selected.end)?;
            let soft_breaks = run
                .soft_breaks
                .iter()
                .filter_map(|&(at, source)| {
                    (start..end).contains(&at).then(|| (at - start, source))
                })
                .collect();
            let hard_breaks = run
                .hard_breaks
                .iter()
                .filter_map(|&at| (start..end).contains(&at).then(|| at - start))
                .collect();
            Some(InlineRun {
                text: run.text[start..end].to_owned(),
                soft_breaks,
                hard_breaks,
                ..run.clone()
            })
        })
        .collect()
}

fn payload_from_fragment(inner: Fragment) -> Option<Payload> {
    let text = inner.text.trim().to_owned();
    (!text.is_empty()).then(|| Payload {
        text,
        html: format!("<meta charset=\"utf-8\">{}", inner.html),
    })
}

/// Like DOM Range.cloneContents, a range inside one block does not copy
/// the outer block tag. When all selected nodes share an inline ancestor,
/// it is the containing element rather than part of the clone.
fn inline_selection(runs: &[InlineRun], range: &Range<usize>) -> Option<Payload> {
    let mut clipped = clip_runs(runs, range);
    if runs_len(&clipped) != range.len() {
        return None;
    }
    let first = clipped.first()?;
    let shared = clipped.iter().fold(first.path.len(), |shared, run| {
        first.path[..shared]
            .iter()
            .zip(&run.path)
            .take_while(|(a, b)| a == b)
            .count()
    });
    if first.path[..shared]
        .iter()
        .any(|(_, style)| *style == InlineFormat::Code)
    {
        // T3's selection collector reads Range.toString() directly inside
        // one code element; a literal backtick is not a Markdown escape.
        let mut fragment = Fragment::default();
        for run in &clipped {
            fragment.text.push_str(&raw_slice(run, 0..run.text.len()));
            fragment.html.push_str(&html_run(run));
        }
        return (!fragment.text.is_empty()).then(|| Payload {
            text: fragment.text,
            html: format!("<meta charset=\"utf-8\">{}", fragment.html),
        });
    }
    for run in &mut clipped {
        run.path.drain(..shared);
    }
    payload_from_fragment(inline_fragment(&clipped))
}

fn clip_list(start: Option<u64>, items: &[PreviewListItem], range: &Range<usize>) -> NestedList {
    let mut offset = 0;
    let mut first = None;
    let items = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let length = item_units(item);
            let selected = relative_range(range, offset, length);
            offset += length;
            let selected = selected?;
            first.get_or_insert(i);
            let mut at = runs_len(&item.runs);
            let runs = relative_range(&selected, 0, at)
                .map(|part| clip_runs(&item.runs, &part))
                .unwrap_or_default();
            let nested = item
                .nested
                .iter()
                .filter_map(|list| {
                    let length = list_units(&list.items);
                    let part = relative_range(&selected, at, length);
                    at += length;
                    Some(clip_list(list.start, &list.items, &part?))
                })
                .collect();
            Some(PreviewListItem {
                runs,
                nested,
                ..item.clone()
            })
        })
        .collect();
    NestedList {
        start: start.map(|start| start.saturating_add(first.unwrap_or(0) as u64)),
        items,
    }
}

fn clip_table(table: &PreviewTable, range: &Range<usize>) -> PreviewTable {
    let mut offset = 0;
    let mut rows = table_rows(table).filter_map(|row| {
        let mut touched = false;
        let row = row
            .iter()
            .map(|cell| {
                let length = runs_len(cell);
                let selected = relative_range(range, offset, length);
                offset += length;
                if let Some(selected) = selected {
                    touched = true;
                    clip_runs(cell, &selected)
                } else {
                    vec![]
                }
            })
            .collect();
        touched.then_some(row)
    });
    PreviewTable {
        alignment: table.alignment.clone(),
        header: rows.next().unwrap_or_default(),
        rows: rows.collect(),
    }
}

fn clip_block(block: &PreviewBlock, range: &Range<usize>) -> PreviewBlock {
    match block {
        PreviewBlock::Paragraph(runs) => PreviewBlock::Paragraph(clip_runs(runs, range)),
        PreviewBlock::Heading { level, runs } => PreviewBlock::Heading {
            level: *level,
            runs: clip_runs(runs, range),
        },
        PreviewBlock::Quote { alert, paragraphs } => {
            let mut offset = 0;
            PreviewBlock::Quote {
                alert: *alert,
                paragraphs: paragraphs
                    .iter()
                    .filter_map(|runs| {
                        let length = runs_len(runs);
                        let selected = relative_range(range, offset, length);
                        offset += length;
                        Some(clip_runs(runs, &selected?))
                    })
                    .collect(),
            }
        }
        PreviewBlock::List { start, items } => {
            let list = clip_list(*start, items, range);
            PreviewBlock::List {
                start: list.start,
                items: list.items,
            }
        }
        PreviewBlock::PlainCode { language, contents } => {
            let text = code_contents(contents);
            let contents = utf16_byte(text, range.start)
                .zip(utf16_byte(text, range.end))
                .and_then(|(start, end)| text.get(start..end))
                .unwrap_or_default();
            PreviewBlock::PlainCode {
                language: language.clone(),
                contents: format!("{contents}\n"),
            }
        }
        PreviewBlock::Table(table) => PreviewBlock::Table(clip_table(table, range)),
        PreviewBlock::Rule => PreviewBlock::Rule,
    }
}

fn table_row_fragment(
    table: &PreviewTable,
    row: &[Vec<InlineRun>],
    header: bool,
    range: &Range<usize>,
) -> Option<Fragment> {
    let mut offset = 0;
    let mut copied = 0;
    let mut fragment = Fragment::default();
    let tag = if header { "th" } else { "td" };
    for (column, cell) in row.iter().enumerate() {
        let length = runs_len(cell);
        // Empty cells crossed in the interior have no selectable text but
        // remain real DOM cells in the copied HTML fragment.
        let selected = relative_range(range, offset, length).or_else(|| {
            (length == 0 && range.start < offset && offset < range.end).then_some(0..0)
        });
        if let Some(selected) = selected {
            let clipped = clip_runs(cell, &selected);
            let included = runs_len(&clipped);
            if included != selected.len() {
                return None;
            }
            copied += included;
            let cell = inline_fragment(&clipped);
            fragment.text.push_str(&cell.text);
            let align = match table.alignment[column] {
                ColumnAlign::Start => "",
                ColumnAlign::Left => r#" style="text-align: left;""#,
                ColumnAlign::Center => r#" style="text-align: center;""#,
                ColumnAlign::Right => r#" style="text-align: right;""#,
            };
            let _ = write!(fragment.html, "<{tag}{align}>{}</{tag}>", cell.html);
        }
        offset += length;
    }
    (copied == range.len()).then_some(fragment)
}

fn same_table_row_selection(
    table: &PreviewTable,
    row: &[Vec<InlineRun>],
    header: bool,
    range: &Range<usize>,
) -> Option<Payload> {
    let mut offset = 0;
    for cell in row {
        let length = runs_len(cell);
        if range.start >= offset && range.end <= offset + length {
            return inline_selection(cell, &(range.start - offset..range.end - offset));
        }
        offset += length;
    }
    // A browser Range wholly across a single row clones only the cells.
    // T3 serializes those contents without a table wrapper or separators.
    payload_from_fragment(table_row_fragment(table, row, header, range)?)
}

fn inside_table(table: &PreviewTable, range: &Range<usize>) -> Option<Payload> {
    let mut offset = 0;
    let mut copied = 0;
    let mut pieces = Vec::new();
    for (index, row) in table_rows(table).enumerate() {
        let length = row.iter().map(|runs| runs_len(runs)).sum::<usize>();
        if range.start >= offset && range.end <= offset + length {
            return same_table_row_selection(
                table,
                row,
                index == 0,
                &(range.start - offset..range.end - offset),
            );
        }
        if let Some(part) = relative_range(range, offset, length) {
            copied += part.len();
            pieces.push((
                index == 0,
                table_row_fragment(table, row, index == 0, &part)?,
            ));
        }
        offset += length;
    }
    if copied != range.len() || pieces.len() < 2 {
        return None;
    }
    // A range crossing body rows omits its common TBODY ancestor. If it
    // crosses from header to body instead, preserve those two sections,
    // not the common TABLE ancestor and not a manufactured Markdown table.
    let crosses_sections = pieces[0].0 && pieces.iter().any(|(header, _)| !*header);
    let mut output = Fragment::default();
    let mut body = false;
    for (header, part) in pieces {
        if crosses_sections {
            if header {
                output.html.push_str("<thead>");
            } else if !body {
                output.html.push_str("<tbody>");
                body = true;
            }
        }
        output.text.push_str(&part.text);
        let _ = write!(output.html, "<tr>{}</tr>", part.html);
        if crosses_sections && header {
            output.html.push_str("</thead>");
        }
    }
    if crosses_sections && body {
        output.html.push_str("</tbody>");
    }
    payload_from_fragment(output)
}

fn inside_block(block: &PreviewBlock, range: &Range<usize>) -> Option<Payload> {
    match block {
        PreviewBlock::Paragraph(runs) | PreviewBlock::Heading { runs, .. } => {
            inline_selection(runs, range)
        }
        PreviewBlock::Quote { paragraphs, .. } => {
            let mut offset = 0;
            for runs in paragraphs {
                let length = runs_len(runs);
                if range.start >= offset && range.end <= offset + length {
                    return inline_selection(runs, &(range.start - offset..range.end - offset));
                }
                offset += length;
            }
            let candidate = clip_block(block, range);
            if visible_utf16(std::slice::from_ref(&candidate)) != range.len() {
                return None;
            }
            let PreviewBlock::Quote {
                paragraphs: clipped,
                ..
            } = candidate
            else {
                return None;
            };
            full_document(
                &clipped
                    .into_iter()
                    .map(PreviewBlock::Paragraph)
                    .collect::<Vec<_>>(),
            )
        }
        PreviewBlock::List { items, .. } => {
            let mut offset = 0;
            for item in items {
                let length = runs_len(&item.runs);
                if range.start >= offset && range.end <= offset + length {
                    return inline_selection(
                        &item.runs,
                        &(range.start - offset..range.end - offset),
                    );
                }
                offset += length;
                for child in &item.nested {
                    let length = list_units(&child.items);
                    if range.start >= offset && range.end <= offset + length {
                        let nested = PreviewBlock::List {
                            start: child.start,
                            items: child.items.clone(),
                        };
                        return inside_block(&nested, &(range.start - offset..range.end - offset));
                    }
                    offset += length;
                }
            }
            let candidate = clip_block(block, range);
            if visible_utf16(std::slice::from_ref(&candidate)) != range.len() {
                return None;
            }
            full_document(&[candidate])
        }
        PreviewBlock::PlainCode { contents, .. } => {
            let text = code_contents(contents);
            let bytes = utf16_byte(text, range.start)?..utf16_byte(text, range.end)?;
            let selected = text.get(bytes)?;
            (!selected.is_empty()).then(|| Payload {
                text: selected.to_owned(),
                html: format!("<meta charset=\"utf-8\">{}", html_text(selected)),
            })
        }
        PreviewBlock::Table(table) => inside_table(table, range),
        PreviewBlock::Rule => None,
    }
}

/// Reconstruct supported Markdown structure starting from a genuine focused
/// selection, without copying the file, its YAML, or unselected text.
pub fn range_selection(blocks: &[PreviewBlock], mut range: Range<usize>) -> Option<Payload> {
    if range.start > range.end {
        std::mem::swap(&mut range.start, &mut range.end);
    }
    if range.is_empty() || range.end > visible_utf16(blocks) {
        return None;
    }
    let mut offset = 0;
    let mut clipped = vec![];
    for block in blocks {
        let length = visible_utf16(std::slice::from_ref(block));
        if length == 0 {
            if matches!(block, PreviewBlock::Rule) && range.start < offset && offset < range.end {
                clipped.push(PreviewBlock::Rule);
            }
            continue;
        }
        if range.start >= offset && range.end <= offset + length {
            return inside_block(block, &(range.start - offset..range.end - offset));
        }
        if let Some(selected) = relative_range(&range, offset, length) {
            let fragment = clip_block(block, &selected);
            if visible_utf16(std::slice::from_ref(&fragment)) != selected.len() {
                return None;
            }
            clipped.push(fragment);
        }
        offset += length;
    }
    full_document(&clipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_markdown_source::preview_blocks;

    #[test]
    fn native_fixture_serialization_preserves_markup_and_crlf_soft_breaks_not_yaml() {
        let blocks = preview_blocks("---\r\nhidden: Topazine\r\n---\r\n# Plain heading\r\n\r\nSoft\r\nline joins.\r\n\r\nSecond block.\r\n").unwrap();
        let payload = full_document(&blocks).unwrap();
        assert_eq!(
            payload.text,
            "# Plain heading\n\nSoft\r\nline joins.\n\nSecond block."
        );
        assert_eq!(
            payload.html,
            "<meta charset=\"utf-8\"><h1>Plain heading</h1><p>Soft\r\nline joins.</p><p>Second block.</p>"
        );
        assert!(!payload.html.contains("Topazine"));
        let hard = preview_blocks("Hard  \r\nBreak").unwrap();
        assert_eq!(
            full_document(&hard).unwrap().html,
            "<meta charset=\"utf-8\"><p>Hard<br>Break</p>"
        );
    }

    #[test]
    fn github_alert_reconstructs_its_marker_but_partial_body_copy_stays_literal() {
        let source = "> [!WARNING]\r\n> **Keep** the fixture.\r\n>\r\n> Another paragraph.\r\n";
        let blocks = preview_blocks(source).unwrap();
        let copied = full_document(&blocks).unwrap();
        assert_eq!(
            copied.text,
            "> [!WARNING]\n> **Keep** the fixture.\n>\n> Another paragraph."
        );
        assert!(copied.html.contains(r#"<div role="note" data-markdown-alert="warning"><p data-markdown-alert-label="">Warning</p>"#));
        assert!(
            copied
                .html
                .contains("<p><strong>Keep</strong> the fixture.</p>")
        );
        let selected = range_selection(&blocks, 1..4).unwrap();
        assert_eq!(selected.text, "eep");
        assert!(!selected.html.contains("data-markdown-alert"));
    }

    #[test]
    fn selection_inside_one_body_row_copies_cells_without_inventing_a_table() {
        let blocks =
            preview_blocks("| Name | Value |\n| --- | ---: |\n| Alpha | Beta |\n> irrelevant")
                .unwrap();
        let selected = range_selection(&blocks, 11..16).unwrap();
        assert_eq!(selected.text, "phaBe");
        assert_eq!(
            selected.html,
            r#"<meta charset="utf-8"><td>pha</td><td style="text-align: right;">Be</td>"#,
        );
        assert_eq!(range_selection(&blocks, 11..14).unwrap().text, "pha");
        assert!(
            full_document(&blocks)
                .unwrap()
                .text
                .contains("| --- | ---: |")
        );
    }

    #[test]
    fn inside_table_copy_keeps_rows_or_sections_without_inventing_a_table() {
        let blocks =
            preview_blocks("| Name | Value |\n| --- | ---: |\n| Alpha | Beta |\n| Gamma | Delta |")
                .unwrap();
        let rows = range_selection(&blocks, 11..25).unwrap();
        assert_eq!(rows.text, "phaBetaGammaDe");
        assert_eq!(
            rows.html,
            r#"<meta charset="utf-8"><tr><td>pha</td><td style="text-align: right;">Beta</td></tr><tr><td>Gamma</td><td style="text-align: right;">De</td></tr>"#
        );
        let sections = range_selection(&blocks, 2..14).unwrap();
        assert_eq!(sections.text, "meValueAlpha");
        let empty =
            preview_blocks("| First | Empty | Third |\n| --- | --- | --- |\n| Alpha | | Beta |")
                .unwrap();
        let selected = range_selection(&empty, 17..22).unwrap();
        assert_eq!(selected.text, "phaBe");
        assert_eq!(
            selected.html,
            r#"<meta charset="utf-8"><td>pha</td><td></td><td>Be</td>"#
        );
        assert_eq!(
            sections.html,
            r#"<meta charset="utf-8"><thead><tr><th>me</th><th style="text-align: right;">Value</th></tr></thead><tbody><tr><td>Alpha</td></tr></tbody>"#
        );
    }

    #[test]
    fn literal_inline_code_uses_minimal_fences_and_respects_selection_scope() {
        let blocks = preview_blocks("Run **`cargo test`** with `` a`b `` and `<tag>`.").unwrap();
        let whole = full_document(&blocks).unwrap();
        assert_eq!(whole.text, "Run **`cargo test`** with ``a`b`` and `<tag>`.");
        assert!(
            whole
                .html
                .contains("<strong><code>cargo test</code></strong>")
        );
        assert!(whole.html.contains("<code>&lt;tag&gt;</code>"));
        let inside = range_selection(&blocks, 10..14).unwrap();
        assert_eq!(inside.text, "test");
        assert!(!inside.html.contains("<code>"));
        let crossing = range_selection(&blocks, 2..9).unwrap();
        assert_eq!(crossing.text, "n **`cargo`**");
        assert!(
            crossing
                .html
                .contains("<strong><code>cargo</code></strong>")
        );
        assert_eq!(wrap_inline_code(" spaced "), "`  spaced  `");
        assert_eq!(wrap_inline_code("`x"), "`` `x ``");
        let literal = preview_blocks("Text `` a`b `` end").unwrap();
        let selected = range_selection(&literal, 5..8).unwrap();
        assert_eq!(selected.text, "a`b");
        assert_eq!(selected.html, r#"<meta charset="utf-8">a`b"#);
    }

    #[test]
    fn a_selected_file_chip_uses_its_authored_markdown_without_copying_the_placeholder() {
        let blocks = preview_blocks("Use [notes.md](./notes.md#L4) today.").unwrap();
        let payload = full_document(&blocks).unwrap();
        assert_eq!(payload.text, "Use [notes.md](./notes.md#L4) today.");
        assert!(
            payload
                .html
                .contains("<a href=\"./notes.md#L4\">notes.md</a>")
        );
        let selection = SelectionProjection::from_blocks(&blocks);
        assert_eq!(selection.text_units + 1, visible_utf16(&blocks));
        assert_eq!(selection.logical_range(0..10).unwrap(), 0..11);
        assert_eq!(
            range_selection(&blocks, 4..5).unwrap().text,
            "[notes.md](./notes.md#L4)"
        );
    }

    #[test]
    fn table_menu_payloads_preserve_displayed_alignment_quotes_and_empty_cells() {
        let blocks = preview_blocks(
            r#"| Name | Amount |
| --- | ---: |
| **a,b** | 12 |
| "Q" | |"#,
        )
        .unwrap();
        let [PreviewBlock::Table(table)] = blocks.as_slice() else {
            panic!("table");
        };
        assert_eq!(
            table_copy_markdown(table),
            r#"| Name | Amount |
| --- | ---: |
| **a,b** | 12 |
| "Q" |  |"#
        );
        assert_eq!(
            table_copy_csv(table),
            "Name,Amount\n\"a,b\",12\n\"\"\"Q\"\"\","
        );
        assert!(
            full_document(&blocks)
                .unwrap()
                .html
                .contains("<th style=\"text-align:right\">Amount</th>")
        );
        assert_eq!(range_selection(&blocks, 10..13).unwrap().text, "a,b");
    }

    #[test]
    fn nested_copy_reconstructs_indents_but_partial_child_copy_excludes_parents() {
        let blocks = preview_blocks("- Parent\n  1. Child\n  2. [x] Next\n- Peer").unwrap();
        let payload = full_document(&blocks).unwrap();
        assert!(payload.html.contains("<li>Parent<ol start=\"1\">"));
        assert_eq!(payload.text, "- Parent\n  1. Child\n  2. [x] Next\n- Peer");
        assert_eq!(
            range_selection(&blocks, 6..15).unwrap().text,
            "1. Child\n2. [x] Next"
        );
    }

    #[test]
    fn partial_list_copies_its_displayed_ordinal_and_never_adjacent_unselected_items() {
        let blocks = preview_blocks("10. First\n11. [x] Second\n12. Third\n\nAfter.").unwrap();
        let payload = range_selection(&blocks, 5..22).unwrap();
        assert_eq!(payload.text, "11. [x] Second\n12. Third\n\nAfter.");
        assert!(
            payload
                .html
                .starts_with("<meta charset=\"utf-8\"><ol start=\"11\">")
        );
        assert!(!payload.html.contains("input"));
        assert!(!payload.html.contains("First"));
        assert_eq!(range_selection(&blocks, 5..11).unwrap().text, "Second");
    }

    #[test]
    fn clipped_inline_subtree_omits_its_common_ancestor_but_keeps_nested_markup() {
        let blocks = preview_blocks("**bold _both_** then **later**").unwrap();
        assert_eq!(range_selection(&blocks, 0..9).unwrap().text, "bold *both*");
        assert_eq!(range_selection(&blocks, 15..20).unwrap().text, "later");
        assert_eq!(
            range_selection(&blocks, 0..19).unwrap().text,
            "**bold *both*** then **late**"
        );
    }

    #[test]
    fn nested_format_raw_code_and_utf16_partial_ranges_keep_their_own_scope() {
        let blocks = preview_blocks(
            "## Header\n\nEmoji 😀 before **bold _both_** and ~~lost~~.\n\n```text\n  <x>\n```",
        )
        .unwrap();
        let all = full_document(&blocks).unwrap();
        assert_eq!(
            all.text,
            "## Header\n\nEmoji 😀 before **bold *both*** and ~~lost~~.\n\n  <x>"
        );
        assert!(all.html.contains("<strong>bold <em>both</em></strong>"));
        assert!(all.html.ends_with("<pre><code>  &lt;x&gt;</code></pre>"));
        assert_eq!(range_selection(&blocks, 12..14).unwrap().text, "😀");
        assert!(range_selection(&blocks, 13..14).is_none());
        assert_eq!(
            range_selection(&blocks, 1..8).unwrap().text,
            "## eader\n\nEm"
        );
    }
}
