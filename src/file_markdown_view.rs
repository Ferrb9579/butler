//! Opt-in file Markdown surface built from the supported complete projection.
use crate::empty_workspace::{INK, MUTED};
use butler::file_markdown_source::{InlineRun, PreviewBlock, PreviewTask, TaskMarker};
use incular::{
    prelude::*,
    widgets::{
        SelectionAreaController, SelectionContainer, SelectionContainerDelegate,
        internal::{ActionPolicy, ActionSplashPolicy, ActionSurface},
    },
};
use std::{cell::RefCell, rc::Rc, time::Duration};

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
        .retain(|index, _| matches!(blocks.get(*index), Some(PreviewBlock::TaskList(_))));
    let mut previous = 0.0_f32;
    let rows = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            if let PreviewBlock::TaskList(items) = block {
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
                        task_list(items, toggle_task.clone()),
                        list_selection,
                        "\n",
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
                PreviewBlock::TaskList(_) => unreachable!("handled separately"),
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

fn task_list(items: &[PreviewTask], toggle: Option<TaskToggle>) -> Widget {
    let body = crate::typography::interface()
        .font_size(14.0)
        .line_height_absolute(22.75)
        .color(INK);
    Column::new(
        items
            .iter()
            .map(|item| {
                // Reference task checkboxes replace the 20 px list marker gutter.
                // Their following 0.35em gap is relative to the 14px body text.
                let mark = task_checkbox(item.marker, toggle.clone());
                let text = inline_text(&item.runs, body.clone());
                Row::new([
                    Widget::from(
                        Container::new()
                            .padding(EdgeInsets::only(0.0, 4.875, 4.9, 0.0))
                            .child(mark),
                    ),
                    Expanded::new(text).into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Start)
                .into()
            })
            .collect::<Vec<Widget>>(),
    )
    .spacing(4.0)
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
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
