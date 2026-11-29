//! Opt-in file Markdown surface built from the supported complete projection.
use crate::empty_workspace::{INK, MUTED, RULE};
use butler::file_markdown_source::{InlineRun, PreviewBlock, PreviewListItem, TaskMarker};
use incular::{
    prelude::*,
    widgets::{
        SelectionAreaController, SelectionContainer, SelectionContainerDelegate,
        internal::{ActionPolicy, ActionSplashPolicy, ActionSurface},
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

pub fn supported_extension(path: &std::path::Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
        ["md", "mdx", "markdown", "mdown", "mkd"]
            .iter()
            .any(|name| x.eq_ignore_ascii_case(name))
    })
}

pub type TaskToggle = Rc<dyn Fn(TaskMarker)>;

#[derive(Clone, Default)]
pub struct Selection {
    focus: FocusNode,
    area: SelectionAreaController,
    blocks: SelectionAreaController,
    lists: Rc<RefCell<std::collections::BTreeMap<usize, SelectionAreaController>>>,
}

pub fn view(
    blocks: &[PreviewBlock],
    toggle_task: Option<TaskToggle>,
    selection: Selection,
) -> Widget {
    selection
        .lists
        .borrow_mut()
        .retain(|index, _| matches!(blocks.get(*index), Some(PreviewBlock::List { .. })));
    let mut previous = 0.0_f32;
    let rows = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            if matches!(block, PreviewBlock::Rule) {
                let gap = if index == 0 { 0.0 } else { previous };
                previous = 0.0;
                return Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(Container::new().height(1.0).color(RULE))
                    .into();
            }
            if let PreviewBlock::Quote(paragraphs) = block {
                let gap = if index == 0 { 0.0 } else { previous.max(10.4) };
                previous = 10.4;
                return Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(quote(paragraphs))
                    .into();
            }
            if let PreviewBlock::List { start, items } = block {
                let gap = if index == 0 { 0.0 } else { previous.max(10.4) };
                previous = 10.4;
                let list_selection = selection
                    .lists
                    .borrow_mut()
                    .entry(index)
                    .or_default()
                    .clone();
                return Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(selection_container(
                        markdown_list(*start, items, toggle_task.clone()),
                        list_selection,
                        if items.iter().any(|item| item.loose) {
                            "\n\n"
                        } else {
                            "\n"
                        },
                    ))
                    .into();
            }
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
                PreviewBlock::List { .. } | PreviewBlock::Quote(_) | PreviewBlock::Rule => {
                    unreachable!("handled separately")
                }
            };
            let style = css_text(size, line).font_weight(weight).color(color);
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
    let contents = LayoutBuilder::new(move |_, bounds| {
        SingleChildScrollView::new(Align::new(
            Alignment::TOP_CENTER,
            Container::new()
                .width(bounds.max_width().min(896.0))
                .padding(EdgeInsets::symmetric(24.0, 20.0))
                .child(Column::new(rows.clone()).cross_axis_alignment(CrossAxisAlignment::Stretch)),
        ))
        .into()
    });
    // T3 selects DOM blocks, not the surrounding workspace. Give the
    // Markdown surface its own block-structured plain-text serialization;
    // the underlying Flutter-compatible selection default stays untouched.
    SelectableRegion::new(selection_container(
        contents.into(),
        selection.blocks,
        "\n\n",
    ))
    .focus_node(selection.focus)
    .controller(selection.area)
    .into()
}

fn selection_container(
    child: Widget,
    selection: SelectionAreaController,
    separator: &'static str,
) -> Widget {
    SelectionContainer::with_delegate(
        SelectionContainerDelegate::with_controller(selection)
            .combine_selected_content_with(move |parts| parts.join(separator)),
        child,
    )
    .into()
}

fn css_text(size: f32, line: f32) -> TextStyle {
    // CSS 2.2 §10.8.1 splits extra leading evenly above and below the glyphs.
    // Use the framework's authored even-leading mode, not an offset nudge.
    crate::typography::interface()
        .font_size(size)
        .line_height_absolute(line)
        .leading_distribution(TextLeadingDistribution::Even)
}

fn quote(paragraphs: &[Vec<InlineRun>]) -> Widget {
    let body = css_text(14.0, 22.75).color(INK);
    let line = Color::rgba(INK.red, INK.green, INK.blue, 89);
    let border = BorderDirectional::only(
        BorderSide::NONE,
        BorderSide::solid(line, 2.0),
        BorderSide::NONE,
        BorderSide::NONE,
    );
    let content: Widget = Column::new(
        paragraphs
            .iter()
            .map(|runs| inline_text(runs, body.clone()))
            .collect::<Vec<_>>(),
    )
    .spacing(10.4)
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into();
    Builder::new(move |cx| {
        let padding = EdgeInsetsDirectional::only(12.8, 0.0, 0.0, 0.0)
            .resolve(cx.text_direction().unwrap_or(TextDirection::Ltr));
        Container::new()
            .padding(padding)
            .decoration(BoxDecoration::new().directional_border(border))
            .child(content.clone())
            .into()
    })
    .into()
}

// T3 resolves the default "0. " marker with the current interface font.
// Multi-digit markers use the widest decimal number's (digits + 2)ch.
fn list_metrics() -> (f32, f32, f32) {
    thread_local! {
        static METRICS: Cell<Option<(f32, f32, f32)>> = const { Cell::new(None) };
    }
    METRICS.with(|cache| {
        if let Some(metrics) = cache.get() {
            return metrics;
        }
        crate::typography::register();
        let face = crate::typography::interface().font_size(14.0);
        let mut engine = incular::text::TextEngine::new();
        let width = |engine: &mut incular::text::TextEngine, text| {
            engine
                .layout(text, &face, None, TextAlign::Start)
                .lines
                .first()
                .map_or(0.0, |line| line.width)
        };
        let metrics = (
            width(&mut engine, "0"),
            width(&mut engine, "0. "),
            width(&mut engine, " "),
        );
        cache.set(Some(metrics));
        metrics
    })
}

fn number_at(start: u64, index: usize) -> u64 {
    start.saturating_add(index as u64)
}

fn marker_gutter(start: Option<u64>, count: usize, zero: f32, sample: f32) -> f32 {
    let Some(start) = start else {
        return 20.0;
    };
    let digits = number_at(start, count.saturating_sub(1)).to_string().len();
    if digits <= 1 {
        20.0_f32.max(sample)
    } else {
        (digits + 2) as f32 * zero
    }
}

fn markdown_list(
    start: Option<u64>,
    items: &[PreviewListItem],
    toggle: Option<TaskToggle>,
) -> Widget {
    let body = css_text(14.0, 22.75).color(INK);
    let marker_style = body.clone().font_features("\"tnum\" 1");
    let (zero, sample, space) = list_metrics();
    let gutter = marker_gutter(start, items.len(), zero, sample);
    let loose = items.iter().any(|item| item.loose);
    let rows = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mark: Widget = if let Some(marker) = item.marker {
                // In the reference, the checkbox replaces the ordinary gutter
                // marker and is followed by its 0.35em inline margin.
                Container::new()
                    .padding(EdgeInsets::only(0.0, 4.875, 4.9, 0.0))
                    .child(task_checkbox(marker, toggle.clone()))
                    .into()
            } else {
                let label = start
                    .map(|start| format!("{}.", number_at(start, index)))
                    .unwrap_or_else(|| "•".into());
                incular::widgets::Semantics::new(SelectionContainer::disabled(
                    Container::new()
                        .width(gutter)
                        .padding(EdgeInsets::only(0.0, 0.0, space, 0.0))
                        .child(
                            Text::new(&label)
                                .align(TextAlign::End)
                                .style(marker_style.clone()),
                        ),
                ))
                .container(true)
                .label(label)
                .into()
            };
            let text = inline_text(&item.runs, body.clone());
            Widget::from(
                Row::new([mark, Expanded::new(text).into()])
                    .cross_axis_alignment(CrossAxisAlignment::Start),
            )
            .semantics(incular::widgets::internal::ExplicitSemantics::new(
                SemanticRole::ListItem,
            ))
        })
        .collect::<Vec<_>>();
    Widget::from(
        Column::new(rows)
            .spacing(if loose { 10.4 } else { 4.0 })
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
    )
    .semantics(incular::widgets::internal::ExplicitSemantics::new(
        SemanticRole::List,
    ))
}

fn task_checkbox(marker: TaskMarker, toggle: Option<TaskToggle>) -> Widget {
    let enabled = toggle.is_some();
    let blue = Color::rgba(0, 117, 255, 255);
    let border = if marker.checked {
        blue
    } else {
        Color::rgba(118, 118, 118, 255)
    };
    // T3 uses a real HTML checkbox. Geometry here is still subject to matched
    // native capture and platform themes, not a claim about Chromium painting.
    let check = if marker.checked {
        crate::settings_icons::icon("check", 10.0, Color::WHITE)
    } else {
        SizedBox::new().width(10.0).height(10.0).into()
    };
    let mark = Container::new()
        .width(13.0)
        .height(13.0)
        .alignment(Alignment::CENTER)
        .decoration(
            BoxDecoration::new()
                .color(if marker.checked { blue } else { Color::WHITE })
                .border(Border::new(1.0, border))
                .border_radius(BorderRadius::all(Radius::circular(2.0))),
        )
        .child(check);
    let mut surface = ActionSurface::with_child(mark)
        .label("Toggle task")
        .enabled(enabled)
        .policy(ActionPolicy {
            feedback_enabled: false,
            splash: ActionSplashPolicy::None,
            transition_duration: Duration::ZERO,
        });
    if let Some(toggle) = toggle {
        surface = surface.on_press(move || toggle(marker));
    }
    let actions = enabled
        .then_some([SemanticActionKind::Focus, SemanticActionKind::Activate])
        .into_iter()
        .flatten();
    Widget::from(surface).semantics(
        incular::widgets::internal::ExplicitSemantics::new(SemanticRole::Checkbox)
            .label("Toggle task")
            .state(SemanticState {
                enabled,
                has_enabled_state: true,
                focusable: enabled,
                checked: Some(marker.checked.into()),
                ..Default::default()
            })
            .actions(actions),
    )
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
    fn list_gutter_uses_the_last_displayed_counter_not_literal_source_numbers() {
        assert_eq!(marker_gutter(None, 20, 8.0, 21.0), 20.0);
        assert_eq!(marker_gutter(Some(1), 9, 8.0, 21.0), 21.0);
        assert_eq!(marker_gutter(Some(98), 3, 8.0, 21.0), 40.0);
        assert_eq!(number_at(98, 2), 100);
    }

    #[test]
    fn rendered_rich_spans_inherit_metrics_and_compose_format_flags() {
        let blocks = preview_blocks("**Bold _both_** ~~strike~~ normal").unwrap();
        let PreviewBlock::Paragraph(runs) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let base = css_text(14.0, 22.75);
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
            assert_eq!(
                run.style.leading_distribution,
                Some(TextLeadingDistribution::Even)
            );
            assert_eq!(run.style.color, INK);
        }
    }
}
