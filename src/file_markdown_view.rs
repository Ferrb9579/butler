//! Initial opt-in file Markdown surface: complete plain blocks only.
use crate::empty_workspace::{INK, MUTED};
use butler::file_markdown_source::PlainBlock;
use incular::prelude::*;

pub fn supported_extension(path: &std::path::Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
        ["md", "mdx", "markdown", "mdown", "mkd"]
            .iter()
            .any(|name| x.eq_ignore_ascii_case(name))
    })
}

pub fn view(blocks: &[PlainBlock]) -> Widget {
    let mut previous = 0.0_f32;
    let rows = blocks
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, block)| {
            // Pinned T3 ChatMarkdown typography and collapsing block margins.
            let (text, size, line, weight, color, top, bottom, heading) = match block {
                PlainBlock::Paragraph(text) => {
                    (text, 14.0, 22.75, FontWeight::W400, INK, 10.4, 10.4, false)
                }
                PlainBlock::Heading { level, text } => {
                    let size = match level {
                        1 => 20.0,
                        2 => 18.0,
                        3 => 16.0,
                        _ => 14.0,
                    };
                    (
                        text,
                        size,
                        size * 1.3,
                        FontWeight::W600,
                        if level == 6 {
                            MUTED
                        } else {
                            Color::rgba(24, 24, 27, 255)
                        },
                        20.0,
                        8.0,
                        true,
                    )
                }
            };
            let style = crate::typography::interface()
                .font_size(size)
                .font_weight(weight)
                .line_height_absolute(line)
                .color(color);
            let text = Widget::from(Text::new(text).style(style));
            let text = if heading {
                text.semantics(incular::widgets::internal::ExplicitSemantics::new(
                    SemanticRole::Heading,
                ))
            } else {
                text
            };
            let gap = if index == 0 { 0.0 } else { previous.max(top) };
            previous = bottom;
            Widget::from(
                Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(text),
            )
        })
        .collect::<Vec<_>>();
    LayoutBuilder::new(move |_, bounds| {
        SingleChildScrollView::new(Align::new(
            Alignment::TOP_CENTER,
            Container::new()
                .width(bounds.max_width().min(896.0))
                .padding(EdgeInsets::symmetric(24.0, 20.0))
                .child(Column::new(rows.clone()).cross_axis_alignment(CrossAxisAlignment::Stretch)),
        ))
        .into()
    })
    .into()
}
