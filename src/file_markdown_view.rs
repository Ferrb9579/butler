//! Opt-in file Markdown surface built from the supported complete projection.
use crate::{
    empty_workspace::{ink_color, muted_color, rule_color},
    thread_details::ClipboardWriter,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::file_markdown_links::LocalTarget;
use butler::file_markdown_source::{
    AlertKind, ColumnAlign, FILE_CHIP_PLACEHOLDER, InlineFileLink, InlineRun, PreviewBlock,
    PreviewListItem, PreviewTable, TaskMarker, alert_label,
};
use incular::{
    prelude::*,
    widgets::{
        MenuController, RawMenuAnchor, SelectionAreaController, SelectionContainer,
        SelectionContainerDelegate,
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

// Default light ChatMarkdown paints the foreground at 90% over the
// observed #fcfcfc file-preview surface. Headings retain full contrast.
pub(crate) fn markdown_ink_color() -> Color {
    crate::theme::rgba(47, 47, 49, 255)
}

pub fn supported_extension(path: &std::path::Path) -> bool {
    path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
        ["md", "mdx", "markdown", "mdown", "mkd"]
            .iter()
            .any(|name| x.eq_ignore_ascii_case(name))
    })
}

pub type TaskToggle = Rc<dyn Fn(TaskMarker)>;

#[derive(Clone)]
pub struct LinkContext {
    pub markdown_file: std::path::PathBuf,
    pub open: Rc<dyn Fn(LocalTarget)>,
}

#[derive(Clone, Default)]
pub struct Selection {
    focus: FocusNode,
    area: SelectionAreaController,
    blocks: SelectionAreaController,
    lists: Rc<RefCell<std::collections::BTreeMap<usize, SelectionAreaController>>>,
    code_wrap: Rc<RefCell<std::collections::BTreeMap<usize, Signal<bool>>>>,
    task_focus: Rc<RefCell<std::collections::BTreeMap<usize, TaskFocus>>>,
    selected_root: Rc<Cell<bool>>,
    tables: Rc<RefCell<std::collections::BTreeMap<usize, TableControls>>>,
    table_copy_wake: TableCopyWake,
}

impl Selection {
    pub fn poll_table_copy(&self, cx: &incular::runtime::BuildContext) {
        self.table_copy_wake.0.get();
        for controls in self.tables.borrow().values() {
            controls.feedback.observe(cx);
        }
    }
}

#[derive(Clone)]
struct TableControls {
    menu: MenuController,
    keyboard: TableMenuKeyboard,
    feedback: TableCopyFeedback,
    horizontal: ScrollController,
}

impl TableControls {
    fn new(wake: TableCopyWake) -> Self {
        Self {
            menu: MenuController::new(),
            keyboard: TableMenuKeyboard::default(),
            feedback: TableCopyFeedback::new(wake),
            horizontal: ScrollController::new(),
        }
    }
}

#[derive(Clone, Default)]
struct TableMenuKeyboard {
    trigger: FocusNode,
    items: [FocusNode; 2],
    first: Rc<Cell<Option<usize>>>,
}

#[derive(Clone)]
struct TableCopyWake(Signal<u64>);

impl Default for TableCopyWake {
    fn default() -> Self {
        Self(Signal::new(0))
    }
}

#[derive(Clone)]
struct TableCopyFeedback {
    wake: TableCopyWake,
    revision: Rc<Cell<u64>>,
    copied: Signal<bool>,
    pending: Rc<RefCell<Option<std::sync::mpsc::Receiver<bool>>>>,
    task: Rc<RefCell<Option<incular::runtime::TaskHandle>>>,
    deadline: Rc<RefCell<Option<incular::animation::scheduler::FrameDeadlineHandle>>>,
}

impl TableCopyFeedback {
    fn new(wake: TableCopyWake) -> Self {
        Self {
            wake,
            revision: Default::default(),
            copied: Signal::new(false),
            pending: Default::default(),
            task: Default::default(),
            deadline: Default::default(),
        }
    }

    fn start(&self, clipboard: &ClipboardWriter, text: String) {
        self.pending
            .replace(Some(clipboard.write_with_receipt(text)));
        self.revision.set(self.revision.get().wrapping_add(1));
        self.wake.0.update(|value| *value = value.wrapping_add(1));
    }

    fn observe(&self, cx: &incular::runtime::BuildContext) {
        use std::time::Duration;
        let revision = self.revision.get();
        let Some(receipt) = self.pending.borrow_mut().take() else {
            return;
        };
        let current = self.revision.clone();
        let copied = self.copied.clone();
        let deadline = self.deadline.clone();
        let task = cx.spawn_blocking(
            move || {
                receipt
                    .recv_timeout(Duration::from_secs(1))
                    .unwrap_or(false)
            },
            move |result, _| {
                if !matches!(result, Ok(true)) || current.get() != revision {
                    return;
                }
                copied.set(true);
                let expire = copied.clone();
                let at = incular::core::time::Instant::now() + Duration::from_millis(1200);
                let handle =
                    incular::animation::scheduler::schedule_frame_deadline(at, move |_| {
                        expire.set(false);
                    });
                deadline.replace(Some(handle));
            },
        );
        self.task.replace(Some(task));
    }
}

#[derive(Clone, Default)]
struct TaskFocus {
    node: FocusNode,
    space_down: Rc<Cell<bool>>,
}

pub fn view(
    blocks: Rc<Vec<PreviewBlock>>,
    toggle_task: Option<TaskToggle>,
    selection: Selection,
    clipboard: ClipboardWriter,
    links: LinkContext,
) -> Widget {
    selection
        .lists
        .borrow_mut()
        .retain(|index, _| matches!(blocks.get(*index), Some(PreviewBlock::List { .. })));
    selection
        .code_wrap
        .borrow_mut()
        .retain(|index, _| matches!(blocks.get(*index), Some(PreviewBlock::PlainCode { .. })));
    fn task_offsets_for(
        items: &[PreviewListItem],
        offsets: &mut std::collections::BTreeSet<usize>,
    ) {
        for item in items {
            if let Some(marker) = item.marker {
                offsets.insert(marker.byte);
            }
            for nested in &item.nested {
                task_offsets_for(&nested.items, offsets);
            }
        }
    }
    let mut task_offsets = std::collections::BTreeSet::new();
    for block in blocks.iter() {
        if let PreviewBlock::List { items, .. } = block {
            task_offsets_for(items, &mut task_offsets);
        }
    }
    selection
        .task_focus
        .borrow_mut()
        .retain(|byte, _| task_offsets.contains(byte));
    selection
        .tables
        .borrow_mut()
        .retain(|index, _| matches!(blocks.get(*index), Some(PreviewBlock::Table(_))));
    let mut previous = 0.0_f32;
    let rows = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            if let PreviewBlock::Table(table) = block {
                // The equally specific table rule in T3 index.css follows
                // :first-child / :last-child, so its 0.65rem always applies.
                let gap = previous.max(10.4);
                previous = 10.4;
                let controls = selection
                    .tables
                    .borrow_mut()
                    .entry(index)
                    .or_insert_with(|| TableControls::new(selection.table_copy_wake.clone()))
                    .clone();
                return Container::new()
                    .padding(EdgeInsets::only(
                        0.0,
                        gap,
                        0.0,
                        if index + 1 == blocks.len() { 10.4 } else { 0.0 },
                    ))
                    .child(markdown_table(table, controls, clipboard.clone()))
                    .into();
            }
            if let PreviewBlock::PlainCode { language, contents } = block {
                let gap = if index == 0 { 0.0 } else { previous.max(10.4) };
                previous = 10.4;
                let wrapped = selection
                    .code_wrap
                    .borrow_mut()
                    .entry(index)
                    .or_insert_with(|| Signal::new(true))
                    .clone();
                return Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(plain_code(language, contents, wrapped, clipboard.clone()))
                    .into();
            }
            if matches!(block, PreviewBlock::Rule) {
                let gap = if index == 0 { 0.0 } else { previous };
                previous = 0.0;
                return Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(Container::new().height(1.0).color(rule_color()))
                    .into();
            }
            if let PreviewBlock::Quote { alert, paragraphs } = block {
                let margin = if alert.is_some() { 4.0 } else { 10.4 };
                let gap = if index == 0 {
                    0.0
                } else {
                    previous.max(margin)
                };
                previous = margin;
                return Container::new()
                    .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
                    .child(quote(*alert, paragraphs, &links))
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
                        markdown_list(
                            *start,
                            items,
                            toggle_task.clone(),
                            &selection.task_focus,
                            (0, 0),
                            &links,
                        ),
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
                PreviewBlock::Paragraph(runs) => (
                    runs,
                    14.0,
                    22.75,
                    FontWeight::W400,
                    markdown_ink_color(),
                    10.4,
                    10.4,
                    false,
                ),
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
                            muted_color()
                        } else {
                            crate::theme::rgba(24, 24, 27, 255)
                        },
                        20.0,
                        8.0,
                        true,
                    )
                }
                PreviewBlock::List { .. }
                | PreviewBlock::Quote { .. }
                | PreviewBlock::Rule
                | PreviewBlock::PlainCode { .. }
                | PreviewBlock::Table(_) => {
                    unreachable!("handled separately")
                }
            };
            let style = css_text(size, line).font_weight(weight).color(color);
            let text = inline_text(runs, style, &links);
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
    // Keep selection geometry and document scope in Incular; the clipboard
    // payload is authored by the rendered-Markdown surface, as in T3.
    let area = selection.area.clone();
    let root = selection.selected_root.clone();
    let pointer_root = root.clone();
    let region = SelectableRegion::new(selection_container(
        contents.into(),
        selection.blocks,
        "\n\n",
    ))
    .focus_node(selection.focus)
    .controller(selection.area);
    let target = Listener::new(region).on_pointer_down(move |_| pointer_root.set(false));
    let projection = blocks;
    let offsets = butler::file_markdown_clipboard::SelectionProjection::from_blocks(&projection);
    Focus::new(target)
        .can_request_focus(false)
        .skip_traversal(true)
        .include_semantics(false)
        .on_key_event(move |_, event| {
            use butler::file_markdown_clipboard::{full_document, range_selection};
            if !event.state.is_down() || event.is_composing {
                return KeyEventResult::Ignored;
            }
            let mods = event.modifiers;
            let primary = if cfg!(target_os = "macos") {
                mods.meta() && !mods.ctrl()
            } else {
                mods.ctrl() && !mods.meta()
            };
            let command = primary && !mods.alt() && !mods.shift();
            if command && event.code == Code::KeyA {
                root.set(true);
                return KeyEventResult::Ignored; // Default Select All drives actual highlight geometry.
            }
            if command && event.code == Code::KeyC {
                let Some(selected) = area.selection().range else {
                    return KeyEventResult::Ignored;
                };
                let start = selected.start_offset.min(selected.end_offset);
                let end = selected.start_offset.max(selected.end_offset);
                if end > offsets.text_units || start == end {
                    return KeyEventResult::Ignored;
                }
                let payload = if root.get() && start == 0 && end == offsets.text_units {
                    full_document(&projection)
                } else {
                    offsets
                        .logical_range(start..end)
                        .and_then(|range| range_selection(&projection, range))
                };
                if let Some(payload) = payload {
                    clipboard.write_markdown_selection(payload);
                    return KeyEventResult::Handled;
                }
                return KeyEventResult::Ignored;
            }
            if matches!(
                event.code,
                Code::ArrowDown
                    | Code::ArrowUp
                    | Code::ArrowLeft
                    | Code::ArrowRight
                    | Code::Home
                    | Code::End
                    | Code::PageUp
                    | Code::PageDown
                    | Code::Escape
                    | Code::Tab
            ) {
                root.set(false);
            }
            KeyEventResult::Ignored
        })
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

fn markdown_table(
    source: &PreviewTable,
    controls: TableControls,
    clipboard: ClipboardWriter,
) -> Widget {
    use incular::widgets::{
        RawScrollbar, RawScrollbarOrientation, RawScrollbarStyle, TableBorder, TableColumnWidth,
        TableRow,
    };
    let columns = source.alignment.len();
    let flow = std::iter::once(&source.header).chain(&source.rows);
    let side = BorderSide::solid(
        crate::theme::rgba(rule_color().red, rule_color().green, rule_color().blue, 153),
        1.0,
    );
    let border = TableBorder {
        bottom: side,
        horizontal_inside: side,
        ..TableBorder::default()
    };
    let mut minimum = vec![0.0_f32; columns];
    let rows = flow
        .enumerate()
        .map(|(row, cells)| {
            let header = row == 0;
            let cells = cells
                .iter()
                .enumerate()
                .map(|(index, runs)| {
                    let left = if index == 0 { 0.0 } else { 12.0 };
                    let right = if index + 1 == columns { 0.0 } else { 12.0 };
                    let y = if header { 8.8 } else { 7.2 };
                    // T3's default light foreground at 90% opacity on
                    // the #fcfcfc file surface (#2f2f31 in the native capture).
                    let style = css_text(14.0, 22.75)
                        .color(markdown_ink_color())
                        .font_weight(if header {
                            FontWeight::W600
                        } else {
                            FontWeight::W400
                        });
                    let span = inline_span(runs, style);
                    let mut measure =
                        incular::text::TextPainter::with_span(span.clone(), TextDirection::Ltr);
                    if measure.layout(0.0, f32::INFINITY).is_ok() {
                        let intrinsic = measure.min_intrinsic_width().unwrap_or(0.0);
                        minimum[index] = minimum[index].max((intrinsic + left + right).min(384.0));
                    }
                    let align = match source.alignment[index] {
                        ColumnAlign::Start => TextAlign::Start,
                        ColumnAlign::Left => TextAlign::Left,
                        ColumnAlign::Center => TextAlign::Center,
                        ColumnAlign::Right => TextAlign::Right,
                    };
                    let text: Widget = RichText::new(span).align(align).into();
                    let text = if header {
                        incular::widgets::ExcludeSemantics::new(text).into()
                    } else {
                        text
                    };
                    let cell: Widget = Container::new()
                        // A collapsed CSS bottom border occupies one pixel of
                        // row height in addition to padding and line height.
                        .padding(EdgeInsets::only(left, y, right, y + 1.0))
                        .child(text)
                        .into();
                    if header {
                        let label = runs.iter().map(|run| run.text.as_str()).collect::<String>();
                        incular::widgets::Semantics::new(cell)
                            .container(true)
                            .role(SemanticRole::ColumnHeader)
                            .label(label)
                            .into()
                    } else {
                        cell
                    }
                })
                .collect::<Vec<_>>();
            TableRow::new(cells)
        })
        .collect::<Vec<_>>();
    let table_width = minimum.iter().sum::<f32>();
    let table = Table::from_rows(rows)
        .expect("validated GFM table row lengths")
        .default_column_width(TableColumnWidth::minimum(
            TableColumnWidth::maximum(TableColumnWidth::Intrinsic, TableColumnWidth::Flex(1.0)),
            TableColumnWidth::Fixed(384.0),
        ))
        .border(border);
    let table: Widget = table.into();
    let horizontal = controls.horizontal.clone();
    let scroll = LayoutBuilder::new(move |_, bounds| {
        let width = bounds.max_width();
        let view = SingleChildScrollView::new(
            Container::new()
                .width(width.max(table_width))
                .child(table.clone()),
        )
        .scroll_direction(Axis::Horizontal)
        .controller(horizontal.clone());
        if table_width > width {
            let mut bar = RawScrollbar::new(horizontal.clone());
            bar.set_style(RawScrollbarStyle {
                thickness: 6.0,
                radius: Some(Radius::circular(999.0)),
                thumb_color: crate::theme::rgba(
                    muted_color().red,
                    muted_color().green,
                    muted_color().blue,
                    153,
                ),
                thumb_visibility: Some(true),
                orientation: RawScrollbarOrientation::Bottom,
                ..Default::default()
            });
            bar.with_child(view)
        } else {
            view.into()
        }
    });
    let copy_menu = table_copy_menu(
        source,
        controls.menu,
        controls.keyboard,
        controls.feedback,
        clipboard,
    );
    Column::new([
        Widget::from(scroll),
        Container::new()
            .padding(EdgeInsets::only(0.0, 2.0, 0.0, 0.0))
            .alignment(Alignment::CENTER_RIGHT)
            // T3's -mx-1 footer extends four logical pixels past the prose.
            .child(SelectionContainer::disabled(
                incular::widgets::Transform::translation(Offset::new(4.0, 0.0), copy_menu),
            ))
            .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn table_copy_menu(
    source: &PreviewTable,
    menu: MenuController,
    keyboard: TableMenuKeyboard,
    feedback: TableCopyFeedback,
    clipboard: ClipboardWriter,
) -> Widget {
    let open = menu.clone();
    let close = menu.clone();
    let initial = keyboard.first.clone();
    let trigger_keys = keyboard.clone();
    let open_by_key = menu.clone();
    let open_focus = keyboard.clone();
    let markdown = butler::file_markdown_clipboard::table_copy_markdown(source);
    let csv = butler::file_markdown_clipboard::table_copy_csv(source);
    let trigger_status = feedback.clone();
    let popup_status = feedback.clone();
    let trigger = Builder::new(move |_| {
        let copied = trigger_status.copied.get();
        let open = open.clone();
        let initial = initial.clone();
        Button::with_child(
            if copied { "Copied" } else { "Copy table" },
            crate::settings_icons::icon(if copied { "check" } else { "copy" }, 12.0, muted_color()),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .fixed_size(Size::new(24.0, 24.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(move || {
            initial.set(None);
            open.open(None);
        })
        .into()
    });
    // The icon and popup caption can change while the pointer stays over
    // the same anchor. Retain the tooltip's hover session across that change.
    let trigger = incular::widgets::RawTooltip::with_builder(trigger, move || {
        let status = popup_status.clone();
        Builder::new(move |_| {
            let label = if status.copied.get() {
                "Copied"
            } else {
                "Copy table"
            };
            Container::new()
                .padding(EdgeInsets::symmetric(8.0, 4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::white())
                        .border(Border::new(1.0, rule_color()))
                        .border_radius(BorderRadius::circular(6.0))
                        .box_shadow([BoxShadow::new(
                            Color::rgba(0, 0, 0, 13),
                            Offset::new(0.0, 4.0),
                            6.0,
                            -1.0,
                        )]),
                )
                .child(
                    Text::new(label)
                        .style(css_text(12.0, 16.5).color(crate::theme::rgba(24, 24, 27, 255))),
                )
                .into()
        })
        .into()
    })
    .trigger_mode(incular::widgets::RawTooltipTriggerMode::Manual)
    .wait_duration(std::time::Duration::from_millis(600))
    .prefer_below(false)
    .vertical_offset(16.0)
    .ignore_pointer(true)
    .enable_tap_to_dismiss(false)
    .exclude_from_semantics(true);
    let trigger = Focus::new(trigger)
        .node(keyboard.trigger.clone())
        .include_semantics(false)
        .skip_traversal(true)
        .on_key_event(move |_, event| {
            if !event.state.is_down() || event.is_composing {
                return KeyEventResult::Ignored;
            }
            let index = match event.code {
                Code::ArrowDown => 0,
                Code::ArrowUp => 1,
                Code::Enter | Code::NumpadEnter | Code::Space
                    if trigger_keys.trigger.has_primary_focus() =>
                {
                    0
                }
                _ => return KeyEventResult::Ignored,
            };
            if open_by_key.is_open() {
                trigger_keys.items[index].request_focus();
            } else {
                trigger_keys.first.set(Some(index));
                open_by_key.open(None);
            }
            KeyEventResult::Handled
        });
    RawMenuAnchor::new(menu, move |_, info| {
        // T3 MenuPopup uses a 10rem minimum width, two 28px desktop
        // rows, 4px inset on each edge, and a one-pixel border.
        const HEIGHT: f32 = 66.0;
        let width = (info.overlay_size.width - 32.0).clamp(1.0, 160.0);
        let option = |index: usize, name: &'static str, contents: String| {
            let focused = Signal::new(false);
            let focus_state = focused.clone();
            let local_keys = keyboard.clone();
            let pointer_close = close.clone();
            let key_close = close.clone();
            let copy = clipboard.clone();
            let status = feedback.clone();
            let restore = keyboard.trigger.clone();
            let activate = Rc::new(move || {
                status.start(&copy, contents.clone());
                pointer_close.close();
                restore.request_focus();
            });
            let pointer = activate.clone();
            let semantic_activate = activate.clone();
            let semantic_focus = keyboard.items[index].clone();
            let row = Builder::new(move |_| {
                let pointer = pointer.clone();
                Button::new(name)
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .background(if focused.get() {
                                crate::theme::rgba(244, 244, 245, 255)
                            } else {
                                Color::TRANSPARENT
                            })
                            .fixed_size(Size::new((width - 10.0).max(1.0), 28.0))
                            .padding(EdgeInsets::symmetric(7.0, 0.0))
                            .alignment(Alignment::CENTER_LEFT)
                            .border_radius(4.0)
                            .text_style(css_text(14.0, 20.0)),
                    )
                    .on_click(move || pointer())
                    .into()
            });
            let row =
                incular::widgets::Semantics::new(incular::widgets::ExcludeSemantics::new(row))
                    .container(true)
                    .role(SemanticRole::MenuItem)
                    .label(name)
                    .focusable(true)
                    .on_focus(move || semantic_focus.request_focus())
                    .on_tap(move || semantic_activate());
            Focus::new(row)
                .node(keyboard.items[index].clone())
                .include_semantics(false)
                .on_focus_change(move |has_focus| {
                    focus_state.set(has_focus);
                })
                .on_key_event(move |_, event| {
                    if !event.state.is_down() || event.is_composing {
                        return KeyEventResult::Ignored;
                    }
                    match event.code {
                        Code::ArrowDown | Code::ArrowUp => {
                            local_keys.items[1 - index].request_focus();
                        }
                        Code::Home => local_keys.items[0].request_focus(),
                        Code::End => local_keys.items[1].request_focus(),
                        Code::Enter | Code::NumpadEnter | Code::Space => activate(),
                        Code::Escape => {
                            key_close.close();
                            local_keys.trigger.request_focus();
                        }
                        _ => return KeyEventResult::Ignored,
                    }
                    KeyEventResult::Handled
                })
        };
        let glass = Container::new()
            .width(width)
            .height(HEIGHT)
            .padding(EdgeInsets::all(4.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(255, 255, 255, 213))
                    .border(Border::new(1.0, crate::theme::rgba(24, 24, 27, 26)))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(Column::new([
                Widget::from(option(0, "Copy as Markdown", markdown.clone())),
                option(1, "Copy as CSV", csv.clone()).into(),
            ]));
        use incular::rendering::{ColorFilter, ImageFilter};
        let filter = ImageFilter::compose(
            ImageFilter::color(ColorFilter::saturation(1.14)),
            ImageFilter::blur(12.0, 12.0),
        );
        let backdrop = incular::widgets::BackdropFilter::image_filter(filter, glass)
            .expect("supported blur and color-filter composition");
        let panel = Container::new()
            .width(width)
            .height(HEIGHT)
            .decoration(
                BoxDecoration::new()
                    .border_radius(BorderRadius::circular(8.0))
                    .box_shadow([BoxShadow::new(
                        Color::rgba(0, 0, 0, 140),
                        Offset::new(0.0, 16.0),
                        40.0,
                        -18.0,
                    )]),
            )
            .child(ClipRRect::new(8.0, backdrop));
        let dismiss = close.clone();
        let panel = TapRegion::new(SelectionContainer::disabled(panel))
            .group_id(info.tap_region_group_id.clone())
            .on_tap_outside(move |_| dismiss.close());
        let x = (info.anchor_rect.origin.x + info.anchor_rect.size.width - width)
            .clamp(4.0, (info.overlay_size.width - width - 4.0).max(4.0));
        let below = info.anchor_rect.origin.y + info.anchor_rect.size.height + 4.0;
        let y = if below + HEIGHT + 4.0 <= info.overlay_size.height {
            below
        } else {
            (info.anchor_rect.origin.y - HEIGHT - 4.0).max(4.0)
        };
        Stack::new([Positioned::new(panel).left(x).top(y).width(width)]).into()
    })
    .on_open(move || {
        if let Some(index) = open_focus.first.take() {
            open_focus.items[index].request_focus();
        }
    })
    .child(trigger)
    .into()
}

fn code_display_text(contents: &str) -> &str {
    contents.strip_suffix('\n').unwrap_or(contents)
}

fn plain_code(
    language: &str,
    contents: &str,
    wrapped: Signal<bool>,
    clipboard: ClipboardWriter,
) -> Widget {
    let language = language.to_owned();
    let payload = code_display_text(contents).to_owned();
    Builder::new(move |_| {
        let wrap = wrapped.get();
        let toggle = wrapped.clone();
        let mono =
            |size| css_text(size, size * 1.375).font_family(crate::typography::code_family());
        let button_style = || {
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(24.0, 24.0))
                .padding(EdgeInsets::ZERO)
        };
        let wrap_control = Button::with_child(
            if wrap {
                "Disable line wrap"
            } else {
                "Wrap lines"
            },
            crate::settings_icons::icon("text-wrap", 12.0, muted_color()),
        )
        .style(button_style().background(if wrap {
            crate::theme::rgba(228, 228, 231, 255)
        } else {
            Color::TRANSPARENT
        }))
        .on_click(move || toggle.update(|wrap| *wrap = !*wrap));
        let copy_payload = payload.clone();
        let action = clipboard.clone();
        let copy = Button::with_child(
            "Copy code",
            crate::settings_icons::icon("copy", 12.0, muted_color()),
        )
        .style(button_style())
        .on_click(move || action.write(copy_payload.clone()));
        let header = Container::new()
            .padding(EdgeInsets::only(12.0, 6.0, 6.0, 0.0))
            .child(
                Row::new([
                    Widget::from(Expanded::new(SelectionContainer::disabled(
                        Text::new(language.clone()).style(mono(10.0).color(muted_color())),
                    ))),
                    wrap_control.into(),
                    SizedBox::new().width(2.0).into(),
                    copy.into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let text = Text::new(payload.clone())
            .soft_wrap(wrap)
            .style(mono(13.0).color(ink_color()));
        let content = if wrap {
            Widget::from(text)
        } else {
            SingleChildScrollView::new(text)
                .scroll_direction(Axis::Horizontal)
                .into()
        };
        Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(244, 244, 245, 255))
                    .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 179)))
                    .border_radius(BorderRadius::all(Radius::circular(8.0))),
            )
            .child(
                Column::new([
                    Widget::from(header),
                    Container::new()
                        .padding(EdgeInsets::symmetric(14.4, 12.8))
                        .child(content)
                        .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    })
    .into()
}

pub(crate) fn css_text(size: f32, line: f32) -> TextStyle {
    // CSS 2.2 §10.8.1 splits extra leading evenly above and below the glyphs.
    // Use the framework's authored even-leading mode, not an offset nudge.
    crate::typography::interface()
        .font_size(size)
        .line_height_absolute(line)
        .leading_distribution(TextLeadingDistribution::Even)
}

fn quote(alert: Option<AlertKind>, paragraphs: &[Vec<InlineRun>], links: &LinkContext) -> Widget {
    let body = css_text(14.0, 22.75).color(markdown_ink_color());
    let mut paragraphs = paragraphs
        .iter()
        .map(|runs| inline_text(runs, body.clone(), links))
        .collect::<Vec<_>>();
    let (line, start_padding) = if let Some(kind) = alert {
        // The exact shipped alert classes use these light Tailwind tokens
        // from the v0.1.11 CSS bundle (border at 70%, title fully opaque).
        let (icon, [r, g, b], [tr, tg, tb]) = match kind {
            AlertKind::Note => ("info", [43, 127, 255], [21, 93, 252]),
            AlertKind::Tip => ("lightbulb", [0, 188, 125], [0, 153, 102]),
            AlertKind::Important => ("message-square-warning", [173, 70, 255], [152, 16, 250]),
            AlertKind::Warning => ("triangle-alert", [254, 154, 0], [225, 113, 0]),
            AlertKind::Caution => ("octagon-alert", [251, 44, 54], [231, 0, 11]),
        };
        let title = crate::theme::rgba(tr, tg, tb, 255);
        let label = Row::new([
            crate::settings_icons::icon(icon, 14.0, title),
            SizedBox::new().width(6.0).into(),
            Text::new(alert_label(kind))
                .style(body.clone().font_weight(FontWeight::W500).color(title))
                .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center);
        paragraphs.insert(0, SelectionContainer::disabled(label).into());
        (crate::theme::rgba(r, g, b, 179), 12.0)
    } else {
        (
            crate::theme::rgba(
                markdown_ink_color().red,
                markdown_ink_color().green,
                markdown_ink_color().blue,
                89,
            ),
            12.8,
        )
    };
    let border = BorderDirectional::only(
        BorderSide::NONE,
        BorderSide::solid(line, 2.0),
        BorderSide::NONE,
        BorderSide::NONE,
    );
    let content: Widget = Column::new(paragraphs)
        .spacing(10.4)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into();
    Builder::new(move |cx| {
        let padding = EdgeInsetsDirectional::only(start_padding, 0.0, 0.0, 0.0)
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

fn lower_alpha(mut ordinal: u64) -> String {
    if ordinal == 0 {
        return ordinal.to_string();
    }
    let mut reversed = Vec::with_capacity(8);
    while ordinal != 0 {
        ordinal -= 1;
        reversed.push(b'a' + (ordinal % 26) as u8);
        ordinal /= 26;
    }
    reversed.into_iter().rev().map(char::from).collect()
}

fn lower_roman(mut ordinal: u64) -> String {
    if !(1..=3999).contains(&ordinal) {
        return ordinal.to_string();
    }
    let mut out = String::new();
    for (value, token) in [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ] {
        while ordinal >= value {
            ordinal -= value;
            out.push_str(token);
        }
    }
    out
}

fn marker_label(start: Option<u64>, index: usize, depths: (u8, u8)) -> String {
    if let Some(start) = start {
        let n = number_at(start, index);
        let label = match depths.1 {
            0 => n.to_string(),
            1 => lower_alpha(n),
            _ => lower_roman(n),
        };
        format!("{label}.")
    } else {
        match depths.0 {
            0 => "•",
            1 => "◦",
            _ => "▪",
        }
        .into()
    }
}

fn markdown_list(
    start: Option<u64>,
    items: &[PreviewListItem],
    toggle: Option<TaskToggle>,
    focus_states: &RefCell<std::collections::BTreeMap<usize, TaskFocus>>,
    depths: (u8, u8),
    links: &LinkContext,
) -> Widget {
    let body = css_text(14.0, 22.75).color(markdown_ink_color());
    let marker_style = body.clone().font_features("\"tnum\" 1");
    let (zero, sample, space) = list_metrics();
    let gutter = marker_gutter(start, items.len(), zero, sample);
    let loose = items.iter().any(|item| item.loose);
    let sibling_margin = if loose { 10.4_f32 } else { 4.0_f32 };
    let child_depths = (
        depths.0 + u8::from(start.is_none()),
        depths.1 + u8::from(start.is_some()),
    );
    let rows = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mark: Widget = if let Some(marker) = item.marker {
                // In the reference, the checkbox replaces the ordinary gutter
                // marker and is followed by its 0.35em inline margin.
                Container::new()
                    // The GFM input is followed by one ordinary text space
                    // as well as its CSS 0.35em inline-end margin.
                    .padding(EdgeInsets::only(0.0, 4.875, 4.9 + space, 0.0))
                    .child(task_checkbox(
                        marker,
                        toggle.clone(),
                        focus_states
                            .borrow_mut()
                            .entry(marker.byte)
                            .or_default()
                            .clone(),
                    ))
                    .into()
            } else {
                let label = marker_label(start, index, depths);
                incular::widgets::Semantics::new(SelectionContainer::disabled(
                    Container::new()
                        .width(gutter)
                        .padding(EdgeInsets::only(0.0, 0.0, space, 0.0))
                        .child(incular::widgets::ExcludeSemantics::new(
                            Text::new(&label)
                                .align(TextAlign::End)
                                .style(marker_style.clone()),
                        )),
                ))
                .container(true)
                .label(label)
                .into()
            };
            let text = inline_text(&item.runs, body.clone(), links);
            let row = Widget::from(
                Row::new([mark, Expanded::new(text).into()])
                    .cross_axis_alignment(CrossAxisAlignment::Start),
            );
            let item_view = if item.nested.is_empty() {
                row
            } else {
                let children = item.nested.iter().map(|child| {
                    markdown_list(
                        child.start,
                        &child.items,
                        toggle.clone(),
                        focus_states,
                        child_depths,
                        links,
                    )
                });
                let content: Widget = Column::new(children.collect::<Vec<_>>())
                    .spacing(10.4)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into();
                let nested = Builder::new(move |cx| {
                    let padding = EdgeInsetsDirectional::only(gutter, 10.4, 0.0, 0.0)
                        .resolve(cx.text_direction().unwrap_or(TextDirection::Ltr));
                    Container::new()
                        .padding(padding)
                        .child(content.clone())
                        .into()
                });
                Column::new([row, nested.into()])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into()
            };
            let semantic_item = item_view.semantics(
                incular::widgets::internal::ExplicitSemantics::new(SemanticRole::ListItem),
            );
            // A list at the end of the previous item contributes its 0.65rem
            // block-end margin, collapsed with the following item's margin.
            // Do not add both, or each completed nested level drifts by 4px.
            let gap = if index == 0 {
                0.0
            } else if items[index - 1].nested.is_empty() {
                sibling_margin
            } else {
                sibling_margin.max(10.4)
            };
            Widget::from(Padding::new(
                EdgeInsets::only(0.0, gap, 0.0, 0.0),
                semantic_item,
            ))
        })
        .collect::<Vec<_>>();
    Widget::from(Column::new(rows).cross_axis_alignment(CrossAxisAlignment::Stretch)).semantics(
        incular::widgets::internal::ExplicitSemantics::new(SemanticRole::List),
    )
}

fn task_checkbox(marker: TaskMarker, toggle: Option<TaskToggle>, focus: TaskFocus) -> Widget {
    let enabled = toggle.is_some();
    let blue = crate::theme::rgba(0, 117, 255, 255);
    let border = if marker.checked {
        blue
    } else {
        crate::theme::rgba(118, 118, 118, 255)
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
                .color(if marker.checked {
                    blue
                } else {
                    crate::theme::white()
                })
                .border(Border::new(1.0, border))
                .border_radius(BorderRadius::all(Radius::circular(2.0))),
        )
        .child(check);
    let Some(toggle) = toggle else {
        return incular::widgets::Semantics::new(mark)
            .container(true)
            .role(SemanticRole::Checkbox)
            .label("Toggle task")
            .enabled(false)
            .focusable(false)
            .checked(marker.checked)
            .into();
    };
    let pointer_toggle = toggle.clone();
    let pointer_focus = focus.node.clone();
    let gesture = GestureDetector::new(mark).on_tap(move || {
        pointer_focus.request_focus();
        pointer_toggle(marker);
    });
    let keyboard_toggle = toggle.clone();
    let down = focus.space_down.clone();
    let blur = down.clone();
    let keyboard = Focus::new(gesture)
        .node(focus.node.clone())
        .include_semantics(false)
        .on_focus_change(move |focused| {
            if !focused {
                blur.set(false);
            }
        })
        .on_key_event(move |_, event| {
            if event.code != Code::Space || event.is_composing {
                return KeyEventResult::Ignored;
            }
            if event.state.is_down() {
                down.set(true);
            } else if down.replace(false) {
                keyboard_toggle(marker);
            }
            KeyEventResult::Handled
        });
    incular::widgets::Semantics::new(keyboard)
        .container(true)
        .role(SemanticRole::Checkbox)
        .label("Toggle task")
        .enabled(enabled)
        .focusable(true)
        .checked(marker.checked)
        .on_focus(move || focus.node.request_focus())
        .on_tap(move || toggle(marker))
        .into()
}

fn inline_text(runs: &[InlineRun], base: TextStyle, links: &LinkContext) -> Widget {
    if runs.iter().any(|run| run.link.is_some()) {
        use incular::text::{InlineSpan, WidgetSpan, WidgetSpanAlignment};
        let mut spans = Vec::new();
        let mut children = Vec::new();
        for (index, run) in runs.iter().enumerate() {
            if let Some(link) = &run.link {
                let prefix = run
                    .text
                    .strip_suffix(FILE_CHIP_PLACEHOLDER)
                    .unwrap_or_default();
                if !prefix.is_empty() {
                    spans.push(InlineSpan::from(
                        TextSpan::new(prefix).style(run_style(run, base.size)),
                    ));
                }
                let id = index as u64 + 1;
                spans.push(InlineSpan::from(
                    WidgetSpan::new(id).alignment(WidgetSpanAlignment::Middle),
                ));
                children.push((id, file_link_chip(link, &base, links)));
            } else {
                spans.push(InlineSpan::from(
                    TextSpan::new(&run.text).style(run_style(run, base.size)),
                ));
            }
        }
        // Text.rich inherits the paragraph style via the actual Text
        // widget, not from an otherwise empty child span.
        let mut text = Text::rich(TextSpan::empty().children(spans)).style(base);
        for (id, child) in children {
            text = text.inline_child(id, child);
        }
        return text.into();
    }
    if runs.iter().all(|run| run.style == Default::default()) {
        return Text::new(runs.iter().map(|run| run.text.as_str()).collect::<String>())
            .style(base)
            .into();
    }
    RichText::new(inline_span(runs, base)).into()
}

fn file_link_chip(link: &InlineFileLink, base: &TextStyle, context: &LinkContext) -> Widget {
    let target = if link.from_workspace_root {
        link.target.resolve_in(std::path::Path::new(""))
    } else {
        link.target.resolve(&context.markdown_file)
    };
    let activate = target.map(|target| {
        let open = context.open.clone();
        Rc::new(move || open(target.clone())) as Rc<dyn Fn()>
    });
    let row = |visual| {
        SelectionContainer::disabled(incular::widgets::ExcludeSemantics::new(visual)).into()
    };
    file_chip(
        link.target.chip_label(),
        link.target.basename(),
        base.size,
        activate,
        row,
    )
}

/// The icon and name of a file, colored alike. Pinned T3 MarkdownFileLink.tsx.
pub(crate) fn file_chip(
    label: String,
    name: &str,
    size: f32,
    activate: Option<Rc<dyn Fn()>>,
    wrap: impl FnOnce(Widget) -> Widget,
) -> Widget {
    // The source chip is unfilled, uses a 1em file icon and 0.2em spacing.
    let (icon, ink) =
        crate::settings_icons::markdown_file_chip_artwork(std::path::Path::new(name), size);
    let hovered = Signal::new(false);
    let paint_hover = hovered.clone();
    let caption_label = label.clone();
    let caption_style = css_text(size, size * 1.18)
        .font_weight(FontWeight::W500)
        .color(ink);
    let caption = Builder::new(move |_| {
        let caption = Text::new(&caption_label)
            .soft_wrap(false)
            .max_lines(Some(1))
            .overflow(TextOverflow::Ellipsis)
            .style(caption_style.clone());
        if paint_hover.get() {
            // ContextChipLabel uses a 1px stripe at a 0.2em offset from
            // the label baseline; the adjacent file icon isn't underlined.
            let mut metrics = incular::text::TextPainter::with_span(
                TextSpan::new(&caption_label).style(caption_style.clone()),
                TextDirection::Ltr,
            );
            if metrics.layout(0.0, f32::INFINITY).is_ok()
                && let Ok(baseline) = metrics.alphabetic_baseline()
            {
                return Stack::new([
                    Widget::from(caption),
                    Positioned::new(Container::new().height(1.0).color(ink))
                        .left(0.0)
                        .right(0.0)
                        .top(baseline + size * 0.2)
                        .into(),
                ])
                .clip_behavior(incular::config::Clip::None)
                .into();
            }
        }
        caption.into()
    });
    let row = Row::new([
        icon,
        SizedBox::new().width(size * 0.2).into(),
        Flexible::new(caption).into(),
    ])
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Center);
    let visual = wrap(row.into());
    let Some(activate) = activate else {
        return incular::widgets::Semantics::new(visual)
            .container(true)
            .role(SemanticRole::Link)
            .label(label)
            .enabled(false)
            .into();
    };
    let focus = FocusNode::new();
    let tapped = activate.clone();
    let keyed = activate.clone();
    let content = Focus::new(
        GestureDetector::new(visual)
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_tap(move || tapped()),
    )
    .node(focus.clone())
    .include_semantics(false)
    .on_key_event(move |_, event| {
        if event.state.is_down()
            && !event.is_composing
            && matches!(event.code, Code::Enter | Code::NumpadEnter)
        {
            keyed();
            KeyEventResult::Handled
        } else {
            KeyEventResult::Ignored
        }
    });
    let entered = hovered.clone();
    let content = MouseRegion::new(content)
        .cursor(MouseCursor::Click)
        .opaque(false)
        .on_enter(move |_| {
            entered.set(true);
        })
        .on_exit(move |_| {
            hovered.set(false);
        });
    incular::widgets::Semantics::new(content)
        .container(true)
        .role(SemanticRole::Link)
        .label(label)
        .focusable(true)
        .on_focus(move || focus.request_focus())
        .on_tap(move || activate())
        .into()
}

fn run_style(run: &InlineRun, base_size: f32) -> TextStyle {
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
    if run.style.code {
        let family = crate::typography::code_family();
        style = style
            .font_family(family)
            .font_size(base_size * 0.85)
            .color(crate::theme::rgba(24, 24, 27, 255))
            .background_color(crate::theme::rgba(229, 229, 230, 255));
    }
    style
}

fn inline_span(runs: &[InlineRun], base: TextStyle) -> TextSpan {
    let base_size = base.size;
    let spans = runs
        .iter()
        .map(|run| TextSpan::new(&run.text).style(run_style(run, base_size)));
    TextSpan::empty().style(base).children(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler::file_markdown_source::preview_blocks;

    #[test]
    fn list_marker_families_follow_ordered_and_unordered_ancestor_counts() {
        assert_eq!(marker_label(Some(26), 1, (3, 1)), "aa.");
        assert_eq!(marker_label(Some(3), 1, (0, 2)), "iv.");
        assert_eq!(marker_label(Some(4000), 0, (0, 3)), "4000.");
        assert_eq!(marker_label(None, 0, (1, 4)), "◦");
        assert_eq!(marker_label(None, 0, (2, 1)), "▪");
    }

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
        let ink = base.clone().color(ink_color());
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
            assert_eq!(run.style.color, ink_color());
        }
    }
}
