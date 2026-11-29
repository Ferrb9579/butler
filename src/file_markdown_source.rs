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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlainBlock {
    Paragraph(String),
    Heading { level: u8, text: String },
}

/// This tranche displays only content it can represent faithfully. Reject
/// mixed documents as a whole instead of silently dropping unsupported nodes.
pub fn plain_blocks(text: &str) -> Option<Vec<PlainBlock>> {
    if text.len() > 1024 * 1024
        || text.contains(['@', '$', '/', '\\'])
        || text.contains("★ Insight")
        || text.contains("::artifact-template")
    {
        return None;
    }
    let masked = mask_frontmatter(text);
    let options = Options::ENABLE_GFM
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let mut blocks = vec![];
    let mut pending = None::<(u8, String)>;
    for (index, (event, _)) in Parser::new_ext(&masked, options)
        .into_offset_iter()
        .enumerate()
    {
        if index >= 16_384 {
            return None;
        }
        match event {
            Event::Start(Tag::Paragraph) if pending.is_none() => pending = Some((0, String::new())),
            Event::Start(Tag::Heading { level, .. }) if pending.is_none() => {
                pending = Some((level as u8, String::new()));
            }
            Event::Text(text) => {
                if text.contains("://") || text.to_ascii_lowercase().contains("www.") {
                    return None;
                }
                pending.as_mut()?.1.push_str(&text)
            }
            Event::SoftBreak => pending.as_mut()?.1.push(' '),
            Event::HardBreak => pending.as_mut()?.1.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => {
                let (level, text) = pending.take()?;
                if level == 0 {
                    blocks.push(PlainBlock::Paragraph(text));
                } else {
                    blocks.push(PlainBlock::Heading { level, text });
                }
            }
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
            plain_blocks(input),
            Some(vec![
                PlainBlock::Heading {
                    level: 2,
                    text: "Heading".into()
                },
                PlainBlock::Paragraph("Soft continuation.".into()),
                PlainBlock::Paragraph("Hard\nbreak.".into()),
            ]),
        );
        for input in [
            "Plain\n\n- [ ] item",
            "Plain **bold**",
            "[click](https://example.com)",
            "<img src=x>",
            "https://example.com",
        ] {
            assert_eq!(plain_blocks(input), None, "{input}");
        }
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
