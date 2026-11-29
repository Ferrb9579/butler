//! Byte-accurate file Markdown source utilities for the pinned T3 preview.
//! Rendering and saving are separate so source offsets cannot be guessed
//! from already-rendered text or changed by normalization.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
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
            let bytes = text.as_bytes().get(range.start..range.start + 3)?;
            matches!(bytes, b"[ ]" | b"[x]" | b"[X]").then_some(TaskMarker {
                byte: range.start,
                checked,
            })
        })
        .collect()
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
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InlineFormat {
    Strong,
    Emphasis,
    Strikethrough,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRun {
    pub text: String,
    pub style: InlineStyle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewBlock {
    Paragraph(Vec<InlineRun>),
    Heading { level: u8, runs: Vec<InlineRun> },
}

#[derive(Default)]
struct BlockBuilder {
    level: u8,
    runs: Vec<InlineRun>,
    styles: Vec<(InlineFormat, InlineStyle)>,
}

impl BlockBuilder {
    fn push_style(&mut self, format: InlineFormat) {
        let current = self
            .styles
            .last()
            .map(|(_, style)| *style)
            .unwrap_or_default();
        self.styles.push((format, current.with(format)));
    }

    fn pop_style(&mut self, format: InlineFormat) -> Option<()> {
        (self.styles.pop()?.0 == format).then_some(())
    }

    fn push_text(&mut self, text: &str) {
        let style = self
            .styles
            .last()
            .map(|(_, style)| *style)
            .unwrap_or_default();
        if let Some(last) = self.runs.last_mut().filter(|last| last.style == style) {
            last.text.push_str(text);
        } else if !text.is_empty() {
            self.runs.push(InlineRun {
                text: text.into(),
                style,
            });
        }
    }

    fn finish(self, level: u8) -> Option<PreviewBlock> {
        if self.level != level || !self.styles.is_empty() {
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

/// Render supported full documents, rather than silently dropping markup.
/// This pass supports headings and paragraphs with normal, bold, italic,
/// and struck text. Links, custom tags and more complex blocks remain source-only.
pub fn preview_blocks(text: &str) -> Option<Vec<PreviewBlock>> {
    if text.len() > 1024 * 1024 {
        return None;
    }
    let masked = mask_frontmatter(text);
    // T3 recognizes file paths, mentions, math, and custom cards in otherwise
    // ordinary source. Do not mistake them for inert text in this projection.
    if masked.contains(['@', '$', '/', '\\'])
        || masked.contains("★ Insight")
        || masked.contains("::artifact-template")
    {
        return None;
    }
    let options = Options::ENABLE_GFM
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let mut blocks = vec![];
    let mut pending = None::<BlockBuilder>;
    for (index, event) in Parser::new_ext(&masked, options).enumerate() {
        if index >= 16_384 {
            return None;
        }
        match event {
            Event::Start(Tag::Paragraph) if pending.is_none() => {
                pending = Some(BlockBuilder::default())
            }
            Event::Start(Tag::Heading { level, .. }) if pending.is_none() => {
                pending = Some(BlockBuilder {
                    level: level as u8,
                    ..Default::default()
                });
            }
            Event::Start(Tag::Strong) => pending.as_mut()?.push_style(InlineFormat::Strong),
            Event::Start(Tag::Emphasis) => pending.as_mut()?.push_style(InlineFormat::Emphasis),
            Event::Start(Tag::Strikethrough) => {
                pending.as_mut()?.push_style(InlineFormat::Strikethrough)
            }
            Event::End(TagEnd::Strong) => pending.as_mut()?.pop_style(InlineFormat::Strong)?,
            Event::End(TagEnd::Emphasis) => pending.as_mut()?.pop_style(InlineFormat::Emphasis)?,
            Event::End(TagEnd::Strikethrough) => {
                pending.as_mut()?.pop_style(InlineFormat::Strikethrough)?
            }
            Event::Text(text) => {
                if text.contains("://") || text.to_ascii_lowercase().contains("www.") {
                    return None;
                }
                pending.as_mut()?.push_text(&text);
            }
            Event::SoftBreak => pending.as_mut()?.push_text(" "),
            Event::HardBreak => pending.as_mut()?.push_text("\n"),
            Event::End(TagEnd::Paragraph) => blocks.push(pending.take()?.finish(0)?),
            Event::End(TagEnd::Heading(level)) => blocks.push(pending.take()?.finish(level as u8)?),
            _ => return None,
        }
    }
    (pending.is_none() && !blocks.is_empty()).then_some(blocks)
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
                PreviewBlock::Paragraph(vec![plain("Soft continuation.")]),
                PreviewBlock::Paragraph(vec![plain("Hard\nbreak.")]),
            ]),
        );
        for input in [
            "Plain\n\n- [ ] item",
            "Plain `inline code`",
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
