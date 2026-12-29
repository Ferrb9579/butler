//! Owner-scoped local editor state. T3 v0.1.11 debounces file saves by 500ms
//! and keeps one serialized revision queue per workspace path.
use crate::{
    code_colors::{self, Language, Living},
    typography,
};
use butler::project_file_edit::{EditSnapshot, SavePhase, SaveSession};
use incular::{
    prelude::*,
    widgets::{RawScrollbar, RawScrollbarOrientation, RawScrollbarStyle},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Reload {
    #[default]
    Idle,
    Confirming,
    Requested,
    Reading,
}

#[derive(Clone)]
pub struct Editor {
    field: TextEditingController,
    focus: FocusNode,
    focused: Signal<bool>,
    queue: Rc<RefCell<SaveSession>>,
    pending: Rc<RefCell<Option<incular::runtime::TaskHandle>>>,
    revision: Signal<u64>,
    phase_revision: Signal<u64>,
    scheduled_version: Rc<Cell<u64>>,
    ready: Rc<Cell<bool>>,
    reload: Rc<Cell<Reload>>,
    on_saved: Option<Rc<dyn Fn()>>,
    /// Waits for `poll`, because the first reading of a long file takes a while.
    language: Rc<Cell<Option<Language>>>,
    colors: Rc<RefCell<Option<Living>>>,
}

/// The text as spans in its code colors.
fn painted(text: &str, colors: &mut Living) -> TextSpan {
    let lines = colors.read(text);
    let mut spans: Vec<(String, Option<Color>)> = Vec::new();
    for (line, pieces) in text.split_inclusive('\n').zip(&lines) {
        for (part, color) in code_colors::cut(line, pieces) {
            match spans.last_mut() {
                Some((text, last)) if *last == color => text.push_str(part),
                _ => spans.push((part.to_owned(), color)),
            }
        }
    }
    TextSpan::empty().children(spans.into_iter().map(|(text, color)| {
        let span = TextSpan::new(text);
        match color {
            Some(color) => span.style(TextStyle::new().color(color)),
            None => span,
        }
    }))
}

impl Editor {
    pub fn new(snapshot: EditSnapshot) -> Self {
        let queue = SaveSession::new(snapshot);
        let language = Language::of_file(&queue.target().1);
        let field = TextEditingController::new();
        field.set_text(queue.draft());
        Self {
            field,
            focus: FocusNode::new(),
            focused: Signal::new(false),
            queue: Rc::new(RefCell::new(queue)),
            pending: Default::default(),
            revision: Signal::new(0),
            phase_revision: Signal::new(0),
            scheduled_version: Default::default(),
            ready: Default::default(),
            reload: Default::default(),
            on_saved: None,
            language: Rc::new(Cell::new(language)),
            colors: Rc::default(),
        }
    }

    pub fn on_saved(mut self, notify: impl Fn() + 'static) -> Self {
        self.on_saved = Some(Rc::new(notify));
        self
    }

    pub fn place_cursor_at_line(&self, line: usize) {
        let at = self.field.with_value(|value| {
            std::iter::once(0)
                .chain(value.text.match_indices('\n').map(|(offset, _)| offset + 1))
                .take(line.max(1))
                .last()
                .unwrap_or(0)
        });
        self.field.set_selection(TextSelection::collapsed(at));
    }

    pub fn focus_open_content(&self, reveal_line: Option<usize>) {
        if self.field.selection_if_set().is_none() {
            self.place_cursor_at_line(reveal_line.unwrap_or(1));
        }
        self.focus.request_focus();
    }

    pub fn phase(&self) -> SavePhase {
        self.phase_revision.get();
        self.revision.get();
        self.queue.borrow().phase()
    }

    pub fn draft_text(&self) -> String {
        self.field.text()
    }

    pub fn markdown_source(&self) -> String {
        let draft = self.draft_text();
        self.queue
            .borrow()
            .restore_source_line_endings(&draft)
            .into_owned()
    }

    pub fn toggle_rendered_task(
        &self,
        expected: &str,
        marker: butler::file_markdown_source::TaskMarker,
    ) {
        let current = self.markdown_source();
        // A checkbox belongs to the exact projection from which it was made.
        // A late callback must not write its offset into a different edit.
        if current != expected {
            return;
        }
        let next =
            butler::file_markdown_source::set_task_checked(&current, marker.byte, !marker.checked);
        if let std::borrow::Cow::Owned(next) = next {
            let display = next.replace("\r\n", "\n");
            self.field.set_text(&display);
            self.set_contents(&display);
        }
    }

    pub fn set_contents(&self, contents: &str) {
        if self.queue.borrow().draft() == contents {
            return;
        }
        self.queue.borrow_mut().set_draft(contents);
        if self.reload.get() == Reload::Confirming || self.reload.get() == Reload::Requested {
            self.reload.set(Reload::Idle);
        }
        self.ready.set(false);
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    pub fn flush(&self) {
        if !matches!(
            self.queue.borrow().phase(),
            SavePhase::Dirty | SavePhase::Saving
        ) {
            return;
        }
        if let Some(timer) = self.pending.borrow_mut().take() {
            timer.cancel();
        }
        self.scheduled_version.set(self.revision.get());
        self.ready.set(true);
        self.notify();
    }

    pub fn poll(&self, cx: &incular::runtime::BuildContext) {
        let revision = self.revision.get();
        self.phase_revision.get();
        if let Some(language) = self.language.take() {
            let editor = self.clone();
            let text = self.field.text();
            cx.spawn_blocking(
                move || {
                    let mut colors = Living::new(language);
                    if text.len() <= code_colors::LARGEST_TEXT {
                        colors.read(&text);
                    }
                    colors
                },
                move |colors, _| {
                    editor.colors.replace(colors.ok());
                    editor.notify();
                },
            );
        }
        if self.reload.get() == Reload::Requested {
            self.reload.set(Reload::Reading);
            let (root, path) = self.queue.borrow().target();
            let session = self.clone();
            cx.spawn_blocking(
                move || butler::project_file_edit::open_edit(&root, &path),
                move |result, _| {
                    session.reload.set(Reload::Idle);
                    if session.revision.get() == revision {
                        match result {
                            Ok(Ok(snapshot)) => {
                                let updated = SaveSession::new(snapshot);
                                session.field.set_text(updated.draft());
                                *session.queue.borrow_mut() = updated;
                                session.ready.set(false);
                            }
                            Ok(Err(error)) => session
                                .queue
                                .borrow_mut()
                                .refresh_failed(format!("Could not reload: {error}")),
                            Err(_) => session
                                .queue
                                .borrow_mut()
                                .refresh_failed("Could not reload the file.".into()),
                        }
                    }
                    session.notify();
                },
            );
        }
        if self.scheduled_version.get() != revision {
            self.scheduled_version.set(revision);
            self.ready.set(false);
            if let Some(timer) = self.pending.borrow_mut().take() {
                timer.cancel();
            }
            if matches!(
                self.queue.borrow().phase(),
                SavePhase::Dirty | SavePhase::Saving
            ) {
                let editor = self.clone();
                *self.pending.borrow_mut() = Some(cx.spawn_into(
                    incular::runtime::sleep(Duration::from_millis(500)),
                    move |result, _| {
                        if result.is_ok() && editor.revision.get() == revision {
                            editor.pending.borrow_mut().take();
                            editor.ready.set(true);
                            editor.notify();
                        }
                    },
                ));
            }
        }
        if self.ready.get() {
            let request = self.queue.borrow_mut().prepare();
            if let Some(request) = request {
                self.ready.set(false);
                let editor = self.clone();
                cx.spawn_blocking(
                    move || request.run(),
                    move |result, _| {
                        match result {
                            Ok((id, result)) => {
                                let wrote = result.is_ok();
                                editor.queue.borrow_mut().complete(id, result);
                                if wrote && let Some(notify) = &editor.on_saved {
                                    notify();
                                }
                            }
                            Err(_) => editor.queue.borrow_mut().fail_interrupted(),
                        }
                        editor.notify();
                    },
                );
            }
        }
    }

    fn notify(&self) {
        self.phase_revision
            .set(self.phase_revision.get().wrapping_add(1));
    }

    pub fn view(
        &self,
        relative: &str,
        scroll: ScrollController,
        reveal: Option<usize>,
        from_markdown_link: bool,
        wrap: bool,
        reveal_positioned: Rc<Cell<bool>>,
    ) -> Widget {
        let editor = self.clone();
        let relative = relative.to_owned();
        LayoutBuilder::new(move |_, constraints| {
            editor.layout(
                &relative,
                scroll.clone(),
                reveal,
                from_markdown_link,
                wrap,
                &reveal_positioned,
                Size::new(constraints.max_width(), constraints.max_height()),
            )
        })
        .into()
    }

    fn layout(
        &self,
        relative: &str,
        scroll: ScrollController,
        reveal: Option<usize>,
        from_markdown_link: bool,
        wrap: bool,
        reveal_positioned: &Cell<bool>,
        viewport: Size,
    ) -> Widget {
        self.phase_revision.get();
        let inset = code_inset();
        use crate::empty_workspace::label;
        self.revision.get();
        let (gutter_width, show_scrollbar, geometry, flat_width) = {
            let session = self.queue.borrow();
            let draft = session.draft();
            let gutter_width = code_gutter_width(draft, inset);
            let width = (viewport.width - gutter_width - 2.0 * inset).max(1.0);
            let calculate =
                |width: f32| gutter_geometry(draft, wrap.then_some((width - CARET_INSET).max(1.0)));
            let initial = calculate(width);
            let show_scrollbar = viewport.height.is_finite()
                && code_surface_height(initial.height()) > viewport.height;
            let width = if show_scrollbar {
                (width - EDITOR_SCROLLBAR).max(1.0)
            } else {
                width
            };
            let geometry = if show_scrollbar && wrap {
                calculate(width)
            } else {
                initial
            };
            let requested = if wrap {
                width
            } else {
                unwrapped_width(draft, width)
            };
            (gutter_width, show_scrollbar, geometry, requested)
        };
        let content_height = code_surface_height(geometry.height());
        let reveal_range = reveal.and_then(|line| {
            geometry.range(if from_markdown_link {
                line.clamp(1, geometry.ranges.len())
            } else {
                line
            })
        });
        if let Some((y, height)) = reveal_range
            && !reveal_positioned.replace(true)
        {
            // Exact visual rows, including wraps, are known before the viewport
            // lays out. T3 centers a link reveal and clamps at both ends.
            let offset = if from_markdown_link {
                centered_reveal_scroll(
                    y + EDITOR_BLOCK_PADDING,
                    height,
                    viewport.height,
                    content_height,
                )
            } else {
                (y + EDITOR_BLOCK_PADDING - 40.0).max(0.0)
            };
            let _ = scroll.clone().with_initial_scroll_offset(offset);
        }
        let active_range = if self.focused.get() {
            self.field
                .selection_if_set()
                .filter(|range| range.is_collapsed())
                .and_then(|range| geometry.range(geometry.line_at(range.extent)))
        } else {
            None
        };
        // Pierre's 65% Lab foreground mix resolves to #565656 in the
        // pinned light desktop image, separate from the general UI muted ink.
        let normal_numbers =
            monospace(crate::typography::code_size()).color(crate::theme::rgba(86, 86, 86, 255));
        let numbers: Widget = if let Some((top, _)) = reveal_range.filter(|_| from_markdown_link) {
            let (before, number, after) =
                split_gutter_label(&geometry.numbers, (top / 20.0) as usize);
            RichText::new(
                TextSpan::empty().style(normal_numbers).children([
                    TextSpan::new(before),
                    TextSpan::new(number)
                        .style(TextStyle::new().color(crate::theme::rgba(32, 100, 158, 255))),
                    TextSpan::new(after),
                ]),
            )
            .align(TextAlign::End)
            .soft_wrap(false)
            .into()
        } else {
            Text::new(geometry.numbers)
                .align(TextAlign::End)
                .soft_wrap(false)
                .style(normal_numbers)
                .into()
        };
        let gutter = Container::new()
            .width(gutter_width)
            .alignment(Alignment::TOP_RIGHT)
            .padding(EdgeInsets::only(0.0, 0.0, inset + GUTTER_RULE, 0.0))
            .child(numbers);

        let editor = self.clone();
        let mut field = EditableText::new(self.field.clone())
            .center_single_line_vertically(true)
            .focus_node(self.focus.clone())
            .on_changed(move |text| editor.set_contents(text))
            .input_type(TextInputTypeHint::Multiline)
            .input_action(TextInputActionHint::Newline)
            .min_lines(Some(1))
            .max_lines(None)
            .cursor_color(crate::theme::rgba(0, 159, 255, 255))
            .cursor_width(CARET_WIDTH)
            .autocorrect(false)
            .enable_suggestions(false)
            .style(
                monospace(crate::typography::code_size())
                    .color(crate::theme::rgba(10, 10, 10, 255)),
            );
        if let Some(colors) = &mut *self.colors.borrow_mut() {
            let text = self.field.text();
            if text.len() <= code_colors::LARGEST_TEXT {
                field = field.literal_text_spans(painted(&text, colors));
            }
        }
        let field = Widget::from(field).accessibility_label(format!("Edit file: {relative}"));
        // The active-line tint belongs to the editor focus, not to an open
        // tab or a search result. This wrapper observes retained focus.
        let focused = self.focused.clone();
        let field = Focus::new(field)
            .skip_traversal(true)
            .can_request_focus(false)
            .include_semantics(false)
            .on_focus_change(move |has_focus| {
                focused.set(has_focus);
            });
        let request = self.clone();
        let primary = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        let field = CallbackShortcuts::new(field).shortcut(
            SingleActivator::new(KeyboardKey::Character("s".into()), primary).with_repeats(false),
            move || request.flush(),
        );
        // The shipped Pierre [data-line] cell owns padding-inline: 1ch.
        // Measure the zero's advance through the same face as EditableText.
        let padding = EdgeInsets::symmetric(inset, 0.0);
        let text_field: Widget = if wrap {
            Container::new().padding(padding).child(field).into()
        } else {
            // Give the editor its measured finite intrinsic width. Padding
            // scrolls with the same line content rather than the fixed gutter.
            let code = Container::new()
                .padding(padding)
                .child(SizedBox::new().width(flat_width).child(field));
            SingleChildScrollView::new(code)
                .scroll_direction(Axis::Horizontal)
                .into()
        };
        let contents = Row::new(vec![
            Widget::from(gutter).exclude_semantics(),
            Expanded::new(text_field).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Start);
        // T3's shipped light Pierre editor uses #e6f0ff under the first
        // active line and the same blue caret as the package's modified color.
        let tinted = reveal_range
            .map(|range| {
                (
                    range,
                    if from_markdown_link {
                        crate::theme::rgba(225, 237, 255, 255)
                    } else {
                        crate::theme::rgba(254, 249, 195, 255)
                    },
                )
            })
            .or_else(|| active_range.map(|range| (range, crate::theme::rgba(230, 240, 255, 255))));
        let content: Widget = if let Some(((top, height), tint)) = tinted {
            let mut layers: Vec<Widget> = vec![
                Positioned::new(Container::new().height(height).color(tint))
                    .left(0.0)
                    .right(0.0)
                    .top(top)
                    .into(),
            ];
            if from_markdown_link && reveal_range.is_some() {
                layers.push(
                    Positioned::new(
                        Container::new()
                            .width((gutter_width - GUTTER_RULE).max(0.0))
                            .height(height)
                            .color(crate::theme::rgba(213, 230, 255, 255)),
                    )
                    .left(0.0)
                    .top(top)
                    .into(),
                );
            }
            layers.push(
                Positioned::new(
                    Container::new()
                        .width(GUTTER_RULE)
                        .height(height)
                        .color(crate::theme::white()),
                )
                .left((gutter_width - GUTTER_RULE).max(0.0))
                .top(top)
                .into(),
            );
            layers.push(contents.into());
            Stack::new(layers).into()
        } else {
            contents.into()
        };
        // Pierre paints the actual file surface white, with its 8px
        // headerless block padding; unused viewport remains the panel fill.
        let surround = crate::theme::rgba(252, 252, 252, 255);
        let available_width = (viewport.width
            - if show_scrollbar {
                EDITOR_SCROLLBAR
            } else {
                0.0
            })
        .max(1.0);
        let mut file = Container::new()
            .height(content_height)
            .color(crate::theme::white())
            .padding(EdgeInsets::symmetric(0.0, EDITOR_BLOCK_PADDING))
            .child(content);
        if available_width.is_finite() {
            file = file.width(available_width);
        }
        let code = Container::new()
            .color(surround)
            .child(SingleChildScrollView::new(file).controller(scroll.clone()));
        let view: Widget = if show_scrollbar {
            let track = Container::new()
                .color(surround)
                .padding(EdgeInsets::only(0.0, 0.0, EDITOR_SCROLLBAR, 0.0))
                .child(code);
            let mut bar = RawScrollbar::new(scroll);
            bar.set_style(RawScrollbarStyle {
                thickness: EDITOR_SCROLLBAR,
                radius: Some(Radius::circular(3.0)),
                thumb_color: crate::theme::rgba(217, 217, 217, 255),
                thumb_visibility: Some(true),
                orientation: RawScrollbarOrientation::Right,
                ..Default::default()
            });
            bar.with_child(track)
        } else {
            code.into()
        };
        if let SavePhase::Failed {
            message,
            needs_reload,
        } = self.phase()
        {
            use crate::ui::{Button, ButtonStyle, ButtonVariant};
            let button = |name, action: Rc<dyn Fn()>| -> Widget {
                Button::new(name)
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .height(26.0),
                    )
                    .on_click(move || action())
                    .into()
            };
            let mut controls = Vec::new();
            let editor = self.clone();
            match (needs_reload, self.reload.get()) {
                (true, Reload::Confirming) => {
                    controls.push(button(
                        "Discard draft and reload",
                        Rc::new(move || {
                            editor.reload.set(Reload::Requested);
                            editor.notify();
                        }),
                    ));
                    let editor = self.clone();
                    controls.push(button(
                        "Keep draft",
                        Rc::new(move || {
                            editor.reload.set(Reload::Idle);
                            editor.notify();
                        }),
                    ));
                }
                (true, Reload::Idle) => controls.push(button(
                    "Reload from disk…",
                    Rc::new(move || {
                        editor.reload.set(Reload::Confirming);
                        editor.notify();
                    }),
                )),
                (false, _) => controls.push(button(
                    "Retry save",
                    Rc::new(move || {
                        let retry = editor.queue.borrow_mut().retry();
                        if retry {
                            editor.flush();
                        }
                    }),
                )),
                _ => {}
            }
            Column::new(vec![
                Widget::from(
                    Container::new()
                        .padding(EdgeInsets::symmetric(8.0, 4.0))
                        .child(
                            Column::new(vec![
                                label(
                                    &message,
                                    12.0,
                                    FontWeight::W500,
                                    crate::theme::rgba(185, 28, 28, 255),
                                ),
                                Row::new(controls).spacing(4.0).into(),
                            ])
                            .cross_axis_alignment(CrossAxisAlignment::Start),
                        ),
                ),
                Expanded::new(view).into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
        } else {
            view.into()
        }
    }
}

const GUTTER_RULE: f32 = 2.0;
const EDITOR_SCROLLBAR: f32 = 6.0;
const EDITOR_BLOCK_PADDING: f32 = 8.0;

fn code_surface_height(lines: f32) -> f32 {
    lines + 2.0 * EDITOR_BLOCK_PADDING
}
const CARET_WIDTH: f32 = 2.0;
// RenderEditable, like Flutter, reserves the explicit caret width and
// a 1px following gap before it breaks lines. The gutter must measure
// that content width, not the outer editable viewport width.
const CARET_INSET: f32 = CARET_WIDTH + 1.0;

fn split_gutter_label(numbers: &str, visual_index: usize) -> (&str, &str, &str) {
    let start = if visual_index == 0 {
        0
    } else {
        numbers
            .match_indices('\n')
            .nth(visual_index - 1)
            .map_or(numbers.len(), |(at, _)| at + 1)
    };
    let rest = &numbers[start..];
    let end = rest.find('\n').unwrap_or(rest.len());
    (&numbers[..start], &rest[..end], &rest[end..])
}

fn centered_reveal_scroll(
    top: f32,
    line_height: f32,
    viewport_height: f32,
    content_height: f32,
) -> f32 {
    if !viewport_height.is_finite() {
        return 0.0;
    }
    (top - ((viewport_height - line_height) * 0.5).max(0.0))
        .clamp(0.0, (content_height - viewport_height).max(0.0))
}

fn monospace(size: f32) -> TextStyle {
    TextStyle::new()
        .font_family(crate::typography::code_family())
        .font_size(size)
        .line_height_absolute(20.0)
        .leading_distribution(TextLeadingDistribution::Even)
}

fn code_gutter_width(text: &str, character_width: f32) -> f32 {
    let lines = text.bytes().filter(|byte| *byte == b'\n').count() + 1;
    // Pierre sets --diffs-min-number-column-width-default to total line
    // count digits in ch. Add its 2ch start, 1ch end and 2px white gap.
    (lines.ilog10() as f32 + 4.0) * character_width + GUTTER_RULE
}

fn code_inset() -> f32 {
    thread_local! {
        static WIDTH: RefCell<Option<(String, f32, f32)>> = const { RefCell::new(None) };
    }
    let (family, size) = (typography::code_family(), typography::code_size());
    WIDTH.with_borrow_mut(|cache| {
        if let Some((known, at, width)) = cache
            && *known == family
            && *at == size
        {
            return *width;
        }
        let width = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new("0").style(monospace(crate::typography::code_size())),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or(0.0);
        if width > 0.0 {
            *cache = Some((family, size, width));
        }
        width
    })
}

fn unwrapped_width(text: &str, viewport: f32) -> f32 {
    // An additional caret width avoids wrapping the last glyph on a
    // subpixel boundary. The editor, not the gutter, owns horizontal scroll.
    incular::text::TextPainter::compute_max_intrinsic_width(
        TextSpan::new(text).style(monospace(crate::typography::code_size())),
        TextDirection::Ltr,
        0.0,
        f32::INFINITY,
    )
    .map_or(viewport, |width| viewport.max(width.ceil() + CARET_INSET))
}

struct GutterGeometry {
    starts: Vec<usize>,
    numbers: String,
    ranges: Vec<(f32, f32)>,
}

impl GutterGeometry {
    fn height(&self) -> f32 {
        self.ranges.last().map_or(0.0, |(top, size)| top + size)
    }

    fn line_at(&self, byte: usize) -> usize {
        self.starts.partition_point(|&start| start <= byte)
    }

    fn range(&self, one_based: usize) -> Option<(f32, f32)> {
        self.ranges.get(one_based.checked_sub(1)?).copied()
    }
}

fn gutter_geometry(text: &str, wrap_width: Option<f32>) -> GutterGeometry {
    use incular::text::TextPainter;
    use std::fmt::Write;
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(offset, _)| offset + 1))
        .collect();
    let mut rows = Vec::new();
    if let Some(width) = wrap_width {
        let mut painter = TextPainter::with_span(
            TextSpan::new(text).style(monospace(crate::typography::code_size())),
            TextDirection::Ltr,
        );
        if painter.layout(0.0, width).is_ok()
            && let Ok(metrics) = painter.line_metrics()
        {
            rows.extend(metrics.iter().map(|line| {
                starts
                    .partition_point(|&offset| offset <= line.start)
                    .max(1)
            }));
        }
    }
    if rows.is_empty() {
        rows.extend(1..=starts.len());
    } else if rows.last().is_some_and(|line| *line < starts.len()) {
        // An empty logical line after a terminal newline still has a caret row.
        rows.push(starts.len());
    }
    let mut previous = 0;
    let mut numbers = String::with_capacity(rows.len().saturating_mul(4));
    let mut ranges = vec![(0.0, 20.0); starts.len()];
    for (row, &line) in rows.iter().enumerate() {
        if row > 0 {
            numbers.push('\n');
        }
        if line != previous {
            let _ = write!(&mut numbers, "{line}");
            ranges[line - 1] = (row as f32 * 20.0, 20.0);
            previous = line;
        } else {
            ranges[line - 1].1 += 20.0;
        }
    }
    GutterGeometry {
        starts,
        numbers,
        ranges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gutter_adds_the_digit_lane_padding_and_pinned_two_pixel_rule() {
        assert_eq!(code_gutter_width("", 8.0), 34.0);
        assert_eq!(code_gutter_width(&"line\n".repeat(90), 8.0), 42.0);
        assert_eq!(code_gutter_width(&"line\n".repeat(120), 8.0), 50.0);
    }

    #[test]
    fn requested_link_line_is_centered_and_clamped_inside_the_document() {
        assert_eq!(centered_reveal_scroll(500.0, 40.0, 400.0, 900.0), 320.0);
        assert_eq!(centered_reveal_scroll(0.0, 20.0, 400.0, 900.0), 0.0);
        assert_eq!(centered_reveal_scroll(880.0, 20.0, 400.0, 900.0), 500.0);
        assert_eq!(centered_reveal_scroll(100.0, 20.0, 400.0, 140.0), 0.0);
        assert_eq!(split_gutter_label("1\n\n2\n3", 2), ("1\n\n", "2", "\n3"));
    }

    #[test]
    fn source_code_padding_is_exactly_one_measured_monospace_character() {
        let expected = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new("0").style(monospace(crate::typography::code_size())),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap();
        assert_eq!(code_inset(), expected);
        assert!((7.0..9.0).contains(&expected));
    }

    // Windows' own code font is narrower.
    #[cfg(not(windows))]
    #[test]
    fn word_wrap_aligns_real_logical_lines_and_their_reveal_geometry() {
        let text = "First line is quite long and must wrap\nSecond line\n";
        let flat = gutter_geometry(text, None);
        assert_eq!(flat.numbers, "1\n2\n3");
        assert_eq!(flat.range(2), Some((20.0, 20.0)));
        let wrapped = gutter_geometry(text, Some(116.0));
        assert!(wrapped.numbers.starts_with("1\n\n"));
        assert!(wrapped.numbers.ends_with("2\n3"));
        assert!(wrapped.range(2).unwrap().0 > 20.0);
        assert!(unwrapped_width(text, 116.0) > 280.0);
        assert_eq!(unwrapped_width("short", 240.0), 240.0);
        assert_eq!(wrapped.range(2).unwrap().0, wrapped.range(1).unwrap().1);
    }
}
