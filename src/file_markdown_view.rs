//! Opt-in file Markdown surface built from the supported complete projection.
use crate::empty_workspace::{INK, MUTED};
use butler::file_markdown_source::{InlineRun, PreviewBlock};
use incular::prelude::*;

pub fn supported_extension(path: &std::path::Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
        ["md", "mdx", "markdown", "mdown", "mkd"]
            .iter()
            .any(|name| x.eq_ignore_ascii_case(name))
    })
}

pub fn view(blocks: &[PreviewBlock]) -> Widget {
    let mut previous = 0.0_f32;
    let rows = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            // Pinned T3 ChatMarkdown typography and collapsing block margins.
            let (runs, size, line, weight, color, top, bottom, heading) = match block {
                PreviewBlock::Paragraph(runs) => {
                    (runs, 14.0, 22.75, FontWeight::W400, INK, 10.4, 10.4, false)
                }
                PreviewBlock::Heading { level, runs } => {
                    let size = match *level {
                        1 => 20.0,
                        2 => 18.0,
                        3 => 16.0,
                        _ => 14.0,
                    };
                    (
                        runs,
                        size,
                        size * 1.3,
                        FontWeight::W600,
                        if *level == 6 {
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
            let text = inline_text(runs, style);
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

fn inline_text(runs: &[InlineRun], base: TextStyle) -> Widget {
    if runs.iter().all(|run| run.style == Default::default()) {
        return Text::new(runs.iter().map(|run| run.text.as_str()).collect::<String>())
            .style(base)
            .into();
    }
    RichText::new(inline_span(runs, base)).into()
}

fn inline_span(runs: &[InlineRun], base: TextStyle) -> TextSpan {
    let spans = runs.iter().map(|run| {
        let mut style = TextStyle::new();
        if run.style.strong {
            style = style.font_weight(FontWeight::W700);
        }
        if run.style.emphasis {
            style = style.font_style(FontStyle::Italic);
        }
        if run.style.struck {
            style = style.decoration(TextDecoration::LINE_THROUGH);
        }
        TextSpan::new(&run.text).style(style)
    });
    TextSpan::empty().style(base).children(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler::file_markdown_source::preview_blocks;

    #[test]
    fn rendered_rich_spans_inherit_metrics_and_compose_format_flags() {
        let blocks = preview_blocks("**Bold _both_** ~~strike~~ normal").unwrap();
        let PreviewBlock::Paragraph(runs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let base = crate::typography::interface()
            .font_size(14.0)
            .line_height_absolute(22.75);
        let ink = base.clone().color(INK);
        let painted = inline_span(runs, ink).flatten(&TextStyle::new());
        let span = |text| painted.iter().find(|run| run.text == text).unwrap();
        assert_eq!(span("Bold ").style.weight, FontWeight::W700);
        assert_eq!(span("both").style.weight, FontWeight::W700);
        assert_eq!(span("both").style.style, FontStyle::Italic);
        assert_eq!(
            span("strike").style.decoration,
            Some(TextDecoration::LINE_THROUGH)
        );
        assert_eq!(span(" normal").style.weight, FontWeight::W400);
        assert_eq!(span(" normal").style.style, FontStyle::Normal);
        for run in &painted {
            assert_eq!(run.style.family, base.family);
            assert_eq!(run.style.size, 14.0);
            assert_eq!(run.style.line_height, base.line_height);
            assert_eq!(run.style.color, INK);
        }
    }
}
