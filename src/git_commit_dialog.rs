//! Pinned T3 Commit dialog surface. Application wiring supplies the commit
//! intent handler after an action has been reviewed and explicitly confirmed.

use crate::{
    empty_workspace::{ink_color, muted_color, page_color},
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant, OutsideDialog},
};
use butler::{
    git_action_state::format_count,
    git_commit_selection::{AllFiles, Selection},
};
use incular::{
    prelude::*,
    widgets::{ClipPath, ClipRRect, internal::ExplicitSemantics},
};
use std::rc::Rc;

fn border_color() -> Color {
    crate::theme::rgba(0, 0, 0, 13)
}
// main-C7LLcwbG.css: zinc-25, emerald-500 (success), red-500 (error).
fn surface_color() -> Color {
    crate::theme::rgba(252, 252, 252, 255)
}
fn add_color() -> Color {
    crate::theme::added(Color::rgba(0, 188, 125, 255))
}
fn remove_color() -> Color {
    crate::theme::removed(Color::rgba(251, 44, 54, 255))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Intent {
    pub files: Vec<Vec<u8>>,
    /// Nothing was left out, so files that appear meanwhile go in too.
    pub all_files: bool,
    pub message: Option<String>,
    pub on_new_branch: bool,
}

#[derive(Clone)]
pub struct Dialog {
    pub selection: Signal<Selection>,
    pub message: TextEditingController,
    pub branch: Option<String>,
    pub default_branch: bool,
}

type OpenFile = Rc<dyn Fn(&[u8])>;
type Cancel = Rc<dyn Fn()>;
type Submit = Rc<dyn Fn(Intent)>;

impl Dialog {
    pub fn new(selection: Selection, branch: Option<String>, default_branch: bool) -> Self {
        Self {
            selection: Signal::new(selection),
            message: TextEditingController::new(),
            branch,
            default_branch,
        }
    }

    fn intent(&self, on_new_branch: bool) -> Option<Intent> {
        let selection = self.selection.get();
        let all_files = selection.checkbox() == AllFiles::All;
        let files = selection
            .included()
            .map(|file| file.path.clone())
            .collect::<Vec<_>>();
        if files.is_empty() {
            return None;
        }
        let text = self.message.text();
        let message = text.trim();
        if message.contains('\0') {
            return None;
        }
        Some(Intent {
            files,
            all_files,
            message: (!message.is_empty()).then(|| message.to_owned()),
            on_new_branch,
        })
    }

    pub fn view(
        &self,
        open_file: OpenFile,
        cancel: Cancel,
        submit: Option<Submit>,
        allow_new_branch: bool,
        compact: bool,
    ) -> Widget {
        let dialog = self.clone();
        Builder::new(move |_| {
            dialog.body(
                open_file.clone(),
                cancel.clone(),
                submit.clone(),
                allow_new_branch,
                compact,
            )
        })
        .into()
    }

    fn body(
        &self,
        open_file: OpenFile,
        cancel: Cancel,
        submit: Option<Submit>,
        allow_new_branch: bool,
        compact: bool,
    ) -> Widget {
        let selection = self.selection.get();
        let branch = self.branch.as_deref().unwrap_or("(detached HEAD)");
        let mut branch_cells = vec![
            text("Branch", 14.0, muted_color(), FontWeight::W400),
            Expanded::new(text(branch, 14.0, ink_color(), FontWeight::W500)).into(),
        ];
        if self.default_branch {
            branch_cells.push(text(
                "Default branch",
                14.0,
                crate::theme::rgba(161, 98, 7, 255),
                FontWeight::W400,
            ));
        }
        let mut files_label = Vec::new();
        if selection.editing && !selection.files().is_empty() {
            let all = self.selection.clone();
            files_label.push(tick("Include all files", selection.checkbox(), move || {
                all.update(Selection::toggle_all);
            }));
        }
        files_label.push(text("Files", 14.0, muted_color(), FontWeight::W400));
        if let Some((selected, total)) = selection.counts() {
            files_label.push(text(
                &format!("({selected} of {total})"),
                14.0,
                muted_color(),
                FontWeight::W400,
            ));
        }
        let mut files_header = vec![Widget::from(Expanded::new(
            Row::new(files_label)
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
        ))];
        if !selection.files().is_empty() {
            let toggle = self.selection.clone();
            files_header.push(
                Button::new(if selection.editing { "Done" } else { "Edit" })
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(Color::TRANSPARENT)
                            .height(24.0)
                            .padding(EdgeInsets::symmetric(7.0, 0.0))
                            .text_style(
                                typography::interface()
                                    .font_size(12.0)
                                    .line_height_absolute(16.0),
                            ),
                    )
                    .on_click(move || {
                        toggle.update(|state| state.editing = !state.editing);
                    })
                    .into(),
            );
        }
        let mut grid = vec![
            Widget::from(Row::new(branch_cells).spacing(8.0)),
            Row::new(files_header)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
        ];
        if selection.files().is_empty() {
            grid.push(text("none", 14.0, ink_color(), FontWeight::W500));
        } else {
            let rows = selection
                .files()
                .iter()
                .map(|file| {
                    let path = file.path.clone();
                    let display = diagnostic_path(&path);
                    let included = selection.is_included(&path);
                    let mut row = Vec::new();
                    if selection.editing {
                        let choices = self.selection.clone();
                        let change = path.clone();
                        row.push(tick(
                            &format!("Include {display}"),
                            if included {
                                AllFiles::All
                            } else {
                                AllFiles::None
                            },
                            move || {
                                choices.update(|state| {
                                    state.toggle(&change);
                                });
                            },
                        ));
                    }
                    let open = open_file.clone();
                    let name = start_path(
                        display.clone(),
                        if included { ink_color() } else { muted_color() },
                    );
                    let detail = if included {
                        line_count_pair(file.additions, file.deletions)
                    } else {
                        Text::new("Excluded")
                            .style(mono(muted_color()))
                            .soft_wrap(false)
                            .into()
                    };
                    let title = format!("Open {display} in editor");
                    let button = Button::with_child(
                        &title,
                        Row::new([Widget::from(Expanded::new(name)), detail])
                            .spacing(12.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .into(),
                    )
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(Color::TRANSPARENT)
                            .height(20.0)
                            .padding(EdgeInsets::ZERO)
                            .alignment(Alignment::CENTER_LEFT),
                    )
                    .on_click(move || open(&path));
                    let button = Widget::from(button).semantics(
                        ExplicitSemantics::new(SemanticRole::Button)
                            .label(title)
                            .value(if included {
                                format!(
                                    "{} additions, {} deletions",
                                    file.additions, file.deletions
                                )
                            } else {
                                "Excluded".to_owned()
                            }),
                    );
                    row.push(Expanded::new(button).into());
                    Container::new()
                        .padding(EdgeInsets::symmetric(8.0, 4.0))
                        .child(
                            Row::new(row)
                                .spacing(8.0)
                                .cross_axis_alignment(CrossAxisAlignment::Center),
                        )
                        .into()
                })
                .collect::<Vec<Widget>>();
            grid.push(
                Container::new()
                    .height(176.0)
                    .padding(EdgeInsets::all(4.0))
                    .decoration(card(page_color(), 8.0))
                    .child(SingleChildScrollView::new(
                        Column::new(rows)
                            .spacing(4.0)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    ))
                    .into(),
            );
            let (added, removed) = selection.totals();
            grid.push(
                Container::new()
                    .alignment(Alignment::CENTER_RIGHT)
                    .child(line_count_pair(added, removed))
                    .into(),
            );
        }
        let summary = Container::new()
            .padding(EdgeInsets::all(12.0))
            .decoration(card(surface_color(), 12.0))
            .child(
                Column::new(grid)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            );
        let can_submit =
            submit.is_some() && !matches!(selection.checkbox(), AllFiles::Empty | AllFiles::None);
        let footer_style = || {
            ButtonStyle::new()
                .height(if compact { 32.0 } else { 28.0 })
                .padding(EdgeInsets::symmetric(9.0, 0.0))
                .text_style(
                    typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(20.0),
                )
        };
        let submit_button = |caption: &str, is_new: bool, variant: ButtonVariant| {
            let dialog = self.clone();
            let handler = submit.clone();
            let style = match variant {
                ButtonVariant::Primary => footer_style()
                    .background(crate::theme::rgba(27, 78, 216, 255))
                    .foreground(Color::WHITE),
                _ => footer_style(),
            };
            Widget::from(
                Button::new(caption)
                    .style(style.variant(variant))
                    .enabled(can_submit && (!is_new || allow_new_branch))
                    .on_click(move || {
                        if let Some(handler) = &handler
                            && let Some(intent) = dialog.intent(is_new)
                        {
                            handler(intent);
                        }
                    }),
            )
        };
        let field = Container::new()
            .padding(EdgeInsets::all(8.0))
            .decoration(card(page_color(), 8.0))
            .child(
                EditableText::new(self.message.clone())
                    .center_single_line_vertically(true)
                    .placeholder("Leave empty to auto-generate")
                    .style(typography::interface().font_size(14.0))
                    .min_lines(Some(3))
                    .max_lines(Some(5)),
            );
        let button_set = [
            Widget::from(
                Button::new("Cancel")
                    .style(footer_style())
                    .on_click(move || cancel()),
            ),
            submit_button("Commit on new branch", true, ButtonVariant::Outline),
            submit_button("Commit", false, ButtonVariant::Primary),
        ];
        let footer = if compact {
            Widget::from(
                Column::new(button_set.into_iter().rev())
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
        } else {
            Row::new(button_set)
                .spacing(8.0)
                .main_axis_alignment(MainAxisAlignment::End)
                .into()
        };
        Column::new(vec![
            text("Commit changes", 20.0, ink_color(), FontWeight::W600),
            text(
                "Review and confirm your commit. Leave the message blank to auto-generate one.",
                14.0,
                muted_color(),
                FontWeight::W400,
            ),
            summary.into(),
            text(
                "Commit message (optional)",
                14.0,
                ink_color(),
                FontWeight::W500,
            ),
            field.into(),
            footer,
        ])
        .spacing(12.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }
}

/// The Commit dialog over the workspace, once its local changes are read.
pub fn overlay(
    workspace: Widget,
    load: crate::git_commit_session::Load,
    open_file: OpenFile,
    close: Cancel,
    submit: Submit,
) -> Widget {
    use crate::git_commit_session::Load;
    if matches!(load, Load::Hidden) {
        return workspace;
    }
    let cancel = close.clone();
    dialog_shell(
        workspace,
        "Commit changes",
        512.0,
        close,
        move |compact| match &load {
            Load::Ready(dialog) => dialog.view(
                open_file.clone(),
                cancel.clone(),
                Some(submit.clone()),
                true,
                compact,
            ),
            Load::Waiting | Load::Unavailable => {
                let cancel = cancel.clone();
                let message = if matches!(load, Load::Waiting) {
                    "Reading local changes…"
                } else {
                    "Could not verify a complete list of local changes."
                };
                Column::new([
                    text("Commit changes", 20.0, ink_color(), FontWeight::W600),
                    text(message, 14.0, muted_color(), FontWeight::W400),
                    Button::new("Cancel").on_click(move || cancel()).into(),
                ])
                .spacing(12.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
            }
            Load::Hidden => SizedBox::shrink().into(),
        },
    )
}

/// T3's dialog glass, centered over a blurred workspace that takes no input.
pub fn dialog_shell(
    workspace: Widget,
    title: &str,
    max_width: f32,
    close: Cancel,
    body: impl Fn(bool) -> Widget + 'static,
) -> Widget {
    let dismiss_key = close.clone();
    let pointer_close = close.clone();
    let icon_close = close;
    let title = title.to_owned();
    let dialog_frame = LayoutBuilder::new(move |_, constraints| {
        let panel = body(constraints.max_width() < 640.0);
        let width = (constraints.max_width() - 32.0).clamp(0.0, max_width);
        let available_height = (constraints.max_height() - 32.0).max(0.0);
        let scrim =
            GestureDetector::new(Container::new().color(crate::theme::rgba(252, 252, 252, 153)))
                .behavior(incular::widgets::HitTestBehavior::Opaque)
                .on_tap({
                    let close = pointer_close.clone();
                    move || close()
                });
        // Light dialog-glass source: 16 px radius, 10% contrast border,
        // 80% background and a 0/24/64/-24 px black shadow at 65%.
        let compact = constraints.max_width() < 640.0;
        let radius = BorderRadius::circular(16.0);
        let content = Container::new()
            .width(width)
            .constraints(Constraints::new(0.0, width, 0.0, available_height))
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, crate::theme::rgba(24, 24, 27, 26)))
                    .border_radius(radius),
            )
            .child(ClipRRect::new(
                radius,
                incular::widgets::BackdropFilter::blur(
                    12.0,
                    Container::new()
                        .color(crate::theme::rgba(252, 252, 252, 204))
                        .padding(EdgeInsets::all(24.0))
                        // Only as tall as its content, until that no longer fits.
                        .child(incular::widgets::IntrinsicHeight::new(
                            SingleChildScrollView::new(panel),
                        )),
                ),
            ));
        let close_button = {
            let icon_close = icon_close.clone();
            let dimension = if compact { 36.0 } else { 32.0 };
            Button::with_child(
                "Close",
                icon("x", if compact { 18.0 } else { 16.0 }, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .padding(EdgeInsets::ZERO)
                    .fixed_size(Size::new(dimension, dimension)),
            )
            .on_click(move || icon_close())
        };
        let shadow =
            Container::new().decoration(BoxDecoration::new().border_radius(radius).box_shadow([
                BoxShadow::new(
                    Color::rgba(0, 0, 0, 166),
                    Offset::new(0.0, 24.0),
                    64.0,
                    -24.0,
                ),
            ]));
        let shadow = ClipPath::new(Path::builder().build(), shadow).custom_clipper(OutsideDialog);
        let surface = Stack::new([
            Positioned::fill(IgnorePointer::new(shadow)).into(),
            Widget::from(content),
            Positioned::new(close_button).right(8.0).top(8.0).into(),
        ])
        .clip_behavior(incular::config::Clip::None);
        let enclosed =
            GestureDetector::new(surface).behavior(incular::widgets::HitTestBehavior::Opaque);
        let shell = Widget::from(FocusScope::new(enclosed).include_semantics(false))
            .semantics(ExplicitSemantics::new(SemanticRole::Dialog).label(title.clone()));
        Stack::new([
            Widget::from(
                Focus::new(workspace.clone())
                    .can_request_focus(false)
                    .descendants_are_focusable(false)
                    .include_semantics(false),
            ),
            Widget::from(incular::widgets::BackdropFilter::blur(4.0, scrim)),
            incular::widgets::BlockSemantics::new(
                Container::new().alignment(Alignment::CENTER).child(shell),
            )
            .into(),
        ])
        .fit(incular::widgets::StackFit::Expand)
        .into()
    });
    KeyboardListener::new(dialog_frame)
        .include_semantics(false)
        .on_key(move |event| {
            if event.state.is_down() && !event.is_composing && event.code == Code::Escape {
                dismiss_key();
                true
            } else {
                false
            }
        })
        .into()
}

/// Wrapping dialog text, as a heading or a description.
pub fn paragraph(value: &str, size: f32, heading: bool) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(size)
                .font_weight(if heading {
                    FontWeight::W600
                } else {
                    FontWeight::W400
                })
                .line_height_absolute(size + 6.0)
                .color(if heading { ink_color() } else { muted_color() }),
        )
        .into()
}

fn card(color: Color, radius: f32) -> BoxDecoration {
    BoxDecoration::new()
        .color(color)
        .border(Border::new(1.0, border_color()))
        .border_radius(BorderRadius::circular(radius))
}

fn text(value: &str, size: f32, color: Color, weight: FontWeight) -> Widget {
    Text::new(value)
        .style(
            typography::interface()
                .font_size(size)
                .font_weight(weight)
                .line_height_absolute(size + 5.0)
                .color(color),
        )
        .into()
}

fn mono(color: Color) -> TextStyle {
    TextStyle::new()
        .font_family(crate::typography::code_family())
        .fallback_family(FontFamily::Monospace)
        .font_size(13.0)
        .line_height_absolute(18.0)
        .color(color)
}

fn line_count_pair(additions: u64, deletions: u64) -> Widget {
    let span = |text, color| TextSpan::new(text).style(mono(color));
    crate::typography::rich(TextSpan::empty().children([
        span(format!("+{}", format_count(additions)), add_color()),
        span(" / ".to_owned(), muted_color()),
        span(format!("-{}", format_count(deletions)), remove_color()),
    ]))
    .soft_wrap(false)
    .max_lines(Some(1))
    .into()
}

/// Pinned StartTruncatedPath uses end-isolated path text in a start
/// ellipsis container, retaining the repository-relative filename.
fn start_path(path: String, color: Color) -> Widget {
    let visible = path.clone();
    let layout = LayoutBuilder::new(move |_, constraints| {
        let style = mono(color);
        let text = truncate_start(&visible, constraints.max_width(), &style);
        Text::new(text)
            .style(style)
            .soft_wrap(false)
            .max_lines(Some(1))
            .into()
    });
    incular::widgets::RawTooltip::new(path, layout)
        .prefer_below(false)
        .into()
}

fn truncate_start(path: &str, width: f32, style: &TextStyle) -> String {
    let measure = |value: &str| {
        incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(value).style(style.clone()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or(f32::INFINITY)
    };
    if !width.is_finite() || measure(path) <= width {
        return path.to_owned();
    }
    if width <= 0.0 || measure("…") > width {
        return String::new();
    }
    let offsets: Vec<_> = icu_segmenter::GraphemeClusterSegmenter::new()
        .segment_str(path)
        .collect();
    let first =
        offsets.partition_point(|&offset| measure(&format!("…{}", &path[offset..])) > width);
    format!(
        "…{}",
        &path[offsets.get(first).copied().unwrap_or(path.len())..]
    )
}

fn diagnostic_path(path: &[u8]) -> String {
    match std::str::from_utf8(path) {
        Ok(path) => path
            .chars()
            .flat_map(|c| {
                if c.is_control() {
                    c.escape_default().collect::<Vec<_>>()
                } else {
                    vec![c]
                }
            })
            .collect(),
        Err(_) => path
            .iter()
            .flat_map(|&byte| std::ascii::escape_default(byte))
            .map(char::from)
            .collect(),
    }
}

fn tick(label: &str, state: AllFiles, action: impl Fn() + 'static) -> Widget {
    let (checked, symbol) = match state {
        AllFiles::All => (incular::semantics::CheckedState::Checked, Some("check")),
        AllFiles::Some => (
            incular::semantics::CheckedState::Indeterminate,
            Some("minus"),
        ),
        AllFiles::None | AllFiles::Empty => (incular::semantics::CheckedState::Unchecked, None),
    };
    let mark = Container::new()
        .height(16.0)
        .width(16.0)
        .alignment(Alignment::CENTER)
        .decoration(card(
            if symbol.is_some() {
                crate::theme::rgba(27, 78, 216, 255)
            } else {
                page_color()
            },
            4.0,
        ))
        .child(
            symbol
                .map(|name| icon(name, 12.0, page_color()))
                .unwrap_or_else(|| SizedBox::shrink().into()),
        );
    let button = Button::with_child(label, mark.into())
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(16.0, 16.0))
                .padding(EdgeInsets::ZERO),
        )
        .enabled(state != AllFiles::Empty)
        .on_click(action);
    Widget::from(button).semantics(
        ExplicitSemantics::new(SemanticRole::Checkbox)
            .label(label)
            .state(SemanticState {
                checked: Some(checked),
                ..Default::default()
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_dialog_shadow_clip_keeps_the_unshifted_glass_clear() {
        use incular::rendering::FillRule;
        let hole = crate::ui::outside_dialog_path(Size::new(512.0, 576.0));
        let inside = |x, y| hole.contains(Offset::new(x, y), FillRule::NonZero);
        assert!(!inside(256.0, 288.0));
        assert!(!inside(10.0, 20.0));
        assert!(
            inside(2.0, 2.0),
            "rounded corner is outside the original box"
        );
        assert!(
            inside(240.0, 590.0),
            "shadow survives beyond the original bottom edge"
        );
        assert!(inside(-16.0, 95.0));
    }

    use butler::{
        diff_metadata::ChangeType,
        review_index::WorktreeSummary,
        workspace_branch::{WorkingFileRow, WorkingReview},
    };

    fn draft() -> Dialog {
        let review = WorkingReview {
            head: "fixture".into(),
            baseline: "fixture".into(),
            omitted: 0,
            files: [b"alpha".as_slice(), b"bravo"]
                .into_iter()
                .map(|path| WorkingFileRow {
                    untracked: false,
                    path: path.to_vec(),
                    previous_path: None,
                    summary: WorktreeSummary::Text {
                        added: 1,
                        removed: 0,
                    },
                    change: ChangeType::Change,
                })
                .collect(),
        };
        Dialog::new(
            Selection::from_review(&review).unwrap(),
            Some("main".into()),
            true,
        )
    }

    #[test]
    fn commit_intent_contains_only_selected_literal_paths_and_trimmed_message() {
        let dialog = draft();
        assert_eq!(dialog.intent(false).unwrap().message, None);
        dialog.selection.update(|files| {
            files.toggle(b"alpha");
        });
        dialog.message.set_text("  Restricted to one file  ");
        let request = dialog.intent(true).unwrap();
        assert_eq!(
            request,
            Intent {
                files: vec![b"bravo".to_vec()],
                all_files: false,
                message: Some("Restricted to one file".into()),
                on_new_branch: true
            }
        );
        dialog.selection.update(|files| {
            files.toggle(b"bravo");
        });
        assert!(dialog.intent(false).is_none());
    }

    #[test]
    fn start_truncation_keeps_the_file_name_and_whole_graphemes() {
        crate::typography::register();
        let style = mono(ink_color());
        let size = |text| {
            incular::text::TextPainter::compute_max_intrinsic_width(
                TextSpan::new(text).style(style.clone()),
                TextDirection::Ltr,
                0.0,
                f32::INFINITY,
            )
            .unwrap()
                + 0.1
        };
        let path = "a/long/parent/🧑‍💻.rs";
        assert_eq!(truncate_start(path, size("…🧑‍💻.rs"), &style), "…🧑‍💻.rs");
        assert_eq!(truncate_start(path, size(path), &style), path);
        assert_eq!(truncate_start(path, 0.0, &style), "");
    }

    #[test]
    fn escaped_diagnostic_labels_do_not_replace_the_paths_sent_to_the_callback() {
        assert_eq!(diagnostic_path(b"file\nname.rs"), "file\\nname.rs");
        assert_ne!(
            diagnostic_path(b"n\xf8t"),
            diagnostic_path("n�t".as_bytes())
        );
    }
}
