//! In-app file picker and bounded read-only text pane for a local project.
//! T3 v0.1.11: ProjectFilePicker.tsx and FilePreviewPanel.tsx.
use crate::{
    empty_workspace::{INK, MUTED, PAGE, RULE, label, space},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::project_file_views::{self, ContentOptions, ContentResults, Index};
use incular::{
    prelude::*,
    widgets::{BackdropFilter, internal::ActionSurface},
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, PartialEq)]
enum Loading<T> {
    Pending,
    Ready(Rc<T>),
    Failed(String),
}

#[derive(Clone, PartialEq)]
struct TextView {
    lines: Rc<Vec<String>>,
    truncated: bool,
}

#[derive(Clone, PartialEq)]
struct OpenedFile {
    root: PathBuf,
    thread: Option<uuid::Uuid>,
    path: PathBuf,
    line: Option<usize>,
    body: Loading<TextView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Names,
    Contents,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ContentRequest {
    root: PathBuf,
    query: String,
    options: ContentOptions,
    generation: u64,
}

#[derive(Default)]
struct ContentScan {
    request: Option<ContentRequest>,
    sequence: u64,
    timer: Option<incular::runtime::TaskHandle>,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ready: bool,
}

#[derive(Clone)]
pub struct Files {
    edit: TextEditingController,
    focus: FocusNode,
    query: Signal<String>,
    index: Signal<Option<Loading<Index>>>,
    active: Signal<Option<usize>>,
    scroll: ScrollController,
    pending_index: Rc<RefCell<Option<(u64, PathBuf)>>>,
    generation: Rc<Cell<u64>>,
    pending_file: Rc<RefCell<Option<(u64, PathBuf, Option<uuid::Uuid>, PathBuf, Option<usize>)>>>,
    file_generation: Rc<Cell<u64>>,
    opened: Signal<Option<Rc<OpenedFile>>>,
    preview_scroll: Rc<RefCell<ScrollController>>,
    from_root: Rc<Cell<bool>>,
    mode: Rc<Cell<Mode>>,
    root: Rc<RefCell<Option<PathBuf>>>,
    options: Signal<ContentOptions>,
    content: Rc<RefCell<Option<Loading<ContentResults>>>>,
    scan: Rc<RefCell<ContentScan>>,
    scan_revision: Signal<u64>,
}

impl Files {
    pub fn new() -> Self {
        Self {
            edit: TextEditingController::new(),
            focus: FocusNode::new(),
            query: Signal::new(String::new()),
            index: Signal::new(None),
            active: Signal::new(Some(0)),
            scroll: ScrollController::new(),
            pending_index: Default::default(),
            generation: Default::default(),
            pending_file: Default::default(),
            file_generation: Default::default(),
            opened: Signal::new(None),
            preview_scroll: Default::default(),
            from_root: Default::default(),
            mode: Rc::new(Cell::new(Mode::Names)),
            root: Default::default(),
            options: Signal::new(ContentOptions::default()),
            content: Default::default(),
            scan: Default::default(),
            scan_revision: Signal::new(0),
        }
    }

    pub fn begin(&self, root: Option<PathBuf>, from_root: bool, mode: Mode) {
        let id = self.generation.get().wrapping_add(1);
        self.generation.set(id);
        self.from_root.set(from_root);
        self.mode.set(mode);
        *self.root.borrow_mut() = root.clone();
        self.options.set(ContentOptions::default());
        *self.content.borrow_mut() = None;
        self.edit.clear();
        self.query.set(String::new());
        self.active.set(Some(0));
        self.scroll.jump_to(0.0);
        self.focus.request_focus();
        self.index.set(root.as_ref().map(|_| Loading::Pending));
        *self.pending_index.borrow_mut() = root.map(|root| (id, root));
    }

    pub fn can_dismiss(&self) -> bool {
        self.edit.preedit().is_none() && self.edit.composing().is_none()
    }

    pub fn mode(&self) -> Mode {
        self.mode.get()
    }

    pub fn returns_to_root(&self) -> bool {
        self.from_root.get()
    }

    pub fn poll(&self, cx: &incular::runtime::BuildContext, open: bool) {
        self.poll_content(cx, open);
        if let Some((id, root)) = self.pending_index.borrow_mut().take() {
            let state = self.clone();
            cx.spawn_blocking(
                move || project_file_views::index_local(&root),
                move |result, _| {
                    if state.generation.get() == id {
                        let index = match result {
                            Ok(Ok(index)) => Loading::Ready(Rc::new(index)),
                            Ok(Err(error)) => {
                                Loading::Failed(format!("Could not index workspace files: {error}"))
                            }
                            Err(_) => Loading::Failed("Could not index workspace files.".into()),
                        };
                        state.index.set(Some(index));
                    }
                },
            );
        }
        if let Some((id, root, thread, path, line)) = self.pending_file.borrow_mut().take() {
            let state = self.clone();
            let read_root = root.clone();
            let read_path = path.clone();
            cx.spawn_blocking(
                move || project_file_views::read_text(&read_root, &read_path),
                move |result, _| {
                    if state.file_generation.get() == id {
                        let body = match result {
                            Ok(Ok(preview)) => {
                                let mut lines: Vec<String> =
                                    preview.text.lines().map(str::to_owned).collect();
                                if preview.text.ends_with('\n') {
                                    lines.push(String::new());
                                }
                                Loading::Ready(Rc::new(TextView {
                                    lines: Rc::new(lines),
                                    truncated: preview.truncated,
                                }))
                            }
                            Ok(Err(error)) => {
                                Loading::Failed(format!("Could not preview file: {error}"))
                            }
                            Err(_) => Loading::Failed("Could not preview file.".into()),
                        };
                        state.opened.set(Some(Rc::new(OpenedFile {
                            root,
                            thread,
                            path,
                            line,
                            body,
                        })));
                    }
                },
            );
        }
    }

    fn poll_content(&self, cx: &incular::runtime::BuildContext, open: bool) {
        use std::{
            sync::{
                Arc,
                atomic::{AtomicBool, Ordering},
            },
            time::Duration,
        };
        self.scan_revision.get();
        let root = self.root.borrow().clone();
        let scanning = open && self.mode.get() == Mode::Contents;
        let query = if scanning {
            self.query.get()
        } else {
            String::new()
        };
        let options = self.options.get();
        let requested = root
            .filter(|_| scanning && !query.trim().is_empty())
            .map(|root| ContentRequest {
                root,
                query,
                options,
                generation: self.generation.get(),
            });
        let mut scan = self.scan.borrow_mut();
        if scan.request != requested {
            if let Some(timer) = scan.timer.take() {
                timer.cancel();
            }
            if let Some(cancel) = &scan.cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            scan.sequence = scan.sequence.wrapping_add(1);
            scan.request = requested;
            scan.ready = false;
            *self.content.borrow_mut() = scan.request.as_ref().map(|_| Loading::Pending);
            if scan.request.is_some() {
                let this = self.clone();
                let nonce = scan.sequence;
                scan.timer = Some(cx.spawn_into(
                    incular::runtime::sleep(Duration::from_millis(140)),
                    move |result, _| {
                        let mut scan = this.scan.borrow_mut();
                        if scan.sequence == nonce {
                            scan.timer = None;
                            scan.ready = result.is_ok();
                            this.scan_revision
                                .set(this.scan_revision.get().wrapping_add(1));
                        }
                    },
                ));
            }
        }
        if scan.ready
            && scan.cancel.is_none()
            && let Some(request) = scan.request.clone()
            && let Some(Loading::Ready(index)) = self.index.get()
        {
            scan.ready = false;
            let nonce = scan.sequence;
            let cancellation = Arc::new(AtomicBool::new(false));
            let reader_cancel = cancellation.clone();
            scan.cancel = Some(cancellation);
            let state = self.clone();
            let index = index.as_ref().clone();
            cx.spawn_blocking(
                move || {
                    let pattern = request
                        .options
                        .compile(&request.query)
                        .map_err(|error| {
                            if error.starts_with("Invalid search pattern:") {
                                "Invalid regular expression.".to_owned()
                            } else {
                                error
                            }
                        })?
                        .ok_or_else(|| "Enter a search query.".to_owned())?;
                    Ok::<_, String>(project_file_views::search_contents(
                        &request.root,
                        &index,
                        &pattern,
                        &reader_cancel,
                    ))
                },
                move |result, _| {
                    let mut scan = state.scan.borrow_mut();
                    scan.cancel = None;
                    if scan.sequence == nonce {
                        *state.content.borrow_mut() = Some(match result {
                            Ok(Ok(results)) => Loading::Ready(Rc::new(results)),
                            Ok(Err(error)) => Loading::Failed(error),
                            Err(_) => {
                                Loading::Failed("Could not search this project's files.".into())
                            }
                        });
                    }
                    state
                        .scan_revision
                        .set(state.scan_revision.get().wrapping_add(1));
                },
            );
        }
    }

    pub fn open_path(
        &self,
        root: PathBuf,
        thread: Option<uuid::Uuid>,
        path: PathBuf,
        line: Option<usize>,
    ) {
        let id = self.file_generation.get().wrapping_add(1);
        self.file_generation.set(id);
        let offset = line.map_or(0.0, |line| line.saturating_sub(3) as f32 * 20.0);
        *self.preview_scroll.borrow_mut() =
            ScrollController::new().with_initial_scroll_offset(offset);
        self.opened.set(Some(Rc::new(OpenedFile {
            root: root.clone(),
            thread,
            path: path.clone(),
            line,
            body: Loading::Pending,
        })));
        *self.pending_file.borrow_mut() = Some((id, root, thread, path, line));
    }

    fn close_file(&self) {
        self.file_generation
            .set(self.file_generation.get().wrapping_add(1));
        self.pending_file.borrow_mut().take();
        self.opened.set(None);
    }

    pub fn panel(&self, root: &Path, thread: Option<uuid::Uuid>) -> Option<Widget> {
        let active = self
            .opened
            .get()
            .filter(|file| file.root == root && file.thread == thread)?;
        let name = active.path.file_name()?.to_string_lossy().into_owned();
        let location = active.path.to_string_lossy().into_owned();
        let state = self.clone();
        let close = Button::with_child("Close file preview", icon("x", 14.0, MUTED))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || state.close_file());
        let tab = Container::new()
            .height(40.0)
            .color(PAGE)
            .padding(EdgeInsets::only(12.0, 0.0, 6.0, 0.0))
            .child(
                Row::new(vec![
                    icon("file-diff", 14.0, MUTED),
                    Expanded::new(
                        Text::new(name)
                            .max_lines(Some(1))
                            .overflow(TextOverflow::Ellipsis)
                            .style(crate::typography::interface().font_size(13.0).color(INK)),
                    )
                    .into(),
                    close.into(),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let breadcrumb = Container::new()
            .height(33.0)
            .padding(EdgeInsets::symmetric(12.0, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(
                Text::new(location)
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis)
                    .style(crate::typography::interface().font_size(12.0).color(MUTED)),
            );
        let body = match &active.body {
            Loading::Pending => center_message("Loading file…"),
            Loading::Failed(reason) => center_message(reason.as_str()),
            Loading::Ready(preview) if preview.lines.is_empty() => {
                center_message("This file is empty.")
            }
            Loading::Ready(preview) => {
                let line_data = preview.lines.clone();
                let lines = line_data.len();
                let target = active.line;
                let content = ListView::builder(lines, move |index| {
                    Container::new()
                        .height(20.0)
                        .color(if target == Some(index + 1) {
                            Color::rgba(254, 249, 195, 255)
                        } else {
                            Color::TRANSPARENT
                        })
                        .child(
                            Row::new(vec![
                                Widget::from(
                                    Container::new()
                                        .width(54.0)
                                        .alignment(Alignment::CENTER_RIGHT)
                                        .padding(EdgeInsets::from_ltrb(0.0, 0.0, 12.0, 0.0))
                                        .child(
                                            Text::new((index + 1).to_string()).style(
                                                TextStyle::new()
                                                    .font_family("Liberation Mono")
                                                    .font_size(12.0)
                                                    .color(MUTED),
                                            ),
                                        ),
                                ),
                                Expanded::new(
                                    Text::new(line_data[index].as_str())
                                        .max_lines(Some(1))
                                        .overflow(TextOverflow::Ellipsis)
                                        .style(
                                            TextStyle::new()
                                                .font_family("Liberation Mono")
                                                .font_size(13.0)
                                                .line_height_absolute(20.0)
                                                .color(INK),
                                        ),
                                )
                                .into(),
                            ])
                            .cross_axis_alignment(CrossAxisAlignment::Center),
                        )
                })
                .item_extent(20.0)
                .controller(self.preview_scroll.borrow().clone());
                if preview.truncated {
                    Column::new(vec![
                        label("Showing the first 1 MiB", 12.0, FontWeight::W500, MUTED),
                        Expanded::new(content).into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into()
                } else {
                    content.into()
                }
            }
        };
        Some(
            Container::new()
                .color(Color::rgba(255, 255, 255, 255))
                .child(
                    Column::new(vec![
                        tab.into(),
                        divider(),
                        breadcrumb.into(),
                        divider(),
                        Expanded::new(body).into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into(),
        )
    }

    fn content_overlay(
        &self,
        workspace: Widget,
        project: Option<&str>,
        viewport: Size,
        close: impl Fn() + Clone + 'static,
        open: impl Fn(PathBuf, Option<usize>) + Clone + 'static,
    ) -> Widget {
        use butler::project_file_views::LineMatch;
        #[derive(Clone)]
        enum RowKind {
            File(PathBuf),
            Hit(usize),
        }
        let available = project.is_some();
        let options = self.options.get();
        let query = self.query.get();
        let content = self.content.borrow().clone();
        let index = self.index.get();
        let matches: Rc<ContentResults> = match &content {
            Some(Loading::Ready(rows)) => rows.clone(),
            _ => Rc::new(ContentResults {
                rows: Vec::new(),
                incomplete: false,
            }),
        };
        let mut grouped = Vec::new();
        let mut positions = Vec::new();
        let mut files_found = 0;
        let mut last: Option<&Path> = None;
        let mut y = 0.0;
        for (number, hit) in matches.rows.iter().enumerate() {
            if last != Some(hit.path.as_path()) {
                files_found += 1;
                grouped.push(RowKind::File(hit.path.clone()));
                y += 28.0;
                last = Some(hit.path.as_path());
            }
            positions.push(y);
            grouped.push(RowKind::Hit(number));
            y += 36.0;
        }
        let height = (viewport.height - 213.0).clamp(100.0, 420.0);
        let selected = self.active.get().filter(|&i| i < matches.rows.len());
        let keys = self.clone();
        let editor = self.clone();
        let key_matches = matches.clone();
        let key_query = query.clone();
        let key_positions = Rc::new(positions);
        let key_open = open.clone();
        let key_close = close.clone();
        let input = KeyboardListener::new(
            EditableText::new(self.edit.clone())
                .focus_node(self.focus.clone())
                .autofocus(true)
                .placeholder("Search project contents…")
                .placeholder_color(MUTED)
                .read_only(!available)
                .style(
                    crate::typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(20.0)
                        .color(INK),
                )
                .on_changed(move |text| {
                    editor.query.set(text.to_owned());
                    editor.active.set(Some(0));
                    editor.scroll.jump_to(0.0);
                }),
        )
        .include_semantics(false)
        .on_key(move |event| {
            if !event.state.is_down()
                || event.is_composing
                || !keys.can_dismiss()
                || event.modifiers.ctrl()
                || event.modifiers.meta()
                || event.modifiers.alt()
                || event.modifiers.shift()
            {
                return false;
            }
            let count = key_matches.rows.len();
            match event.code {
                Code::Escape => {
                    key_close();
                    true
                }
                Code::ArrowUp | Code::ArrowDown if count > 0 => {
                    let row = keys
                        .active
                        .get()
                        .filter(|&index| index < count)
                        .unwrap_or_default();
                    let next = if event.code == Code::ArrowUp {
                        (row + count - 1) % count
                    } else {
                        (row + 1) % count
                    };
                    keys.active.set(Some(next));
                    let position = key_positions[next];
                    let visible = keys.scroll.offset();
                    if position < visible {
                        keys.scroll.jump_to(position);
                    }
                    if position + 36.0 > visible + height {
                        keys.scroll.jump_to(position + 36.0 - height);
                    }
                    true
                }
                Code::Enter | Code::NumpadEnter if !event.repeat => {
                    if keys.query.get() != key_query || keys.options.get() != options {
                        return true;
                    }
                    if let Some(hit) = keys
                        .active
                        .get()
                        .and_then(|index| key_matches.rows.get(index))
                    {
                        key_open(hit.path.clone(), Some(hit.line));
                    }
                    true
                }
                _ => false,
            }
        });
        let option_button =
            |caption: &str, caption_semantic: &str, active: bool, flip: fn(&mut ContentOptions)| {
                let state = self.clone();
                let button = Button::with_child(
                    caption_semantic,
                    label(caption, 13.0, FontWeight::W500, INK),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 24.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if active {
                            Color::rgba(228, 228, 231, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                )
                .enabled(available)
                .on_click(move || {
                    let mut options = state.options.get();
                    flip(&mut options);
                    state.options.set(options);
                    state.active.set(Some(0));
                    state.scroll.jump_to(0.0);
                    state.focus.request_focus();
                });
                Widget::from(button)
            };
        let controls = Container::new()
            .padding(EdgeInsets::symmetric(2.0, 2.0))
            .decoration(
                BoxDecoration::new()
                    .color(Color::rgba(244, 244, 245, 110))
                    .border(Border::new(1.0, RULE))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Row::new(vec![
                    option_button("Aa", "Match case", options.match_case, |o| {
                        o.match_case = !o.match_case
                    }),
                    option_button("ab", "Match whole word", options.whole_word, |o| {
                        o.whole_word = !o.whole_word
                    }),
                    option_button(
                        ".*",
                        "Use regular expression",
                        options.regular_expression,
                        |o| o.regular_expression = !o.regular_expression,
                    ),
                ])
                .main_axis_size(MainAxisSize::Min),
            );
        let header = Container::new()
            .height(48.0)
            .padding(EdgeInsets::from_ltrb(16.0, 0.0, 10.0, 0.0))
            .child(
                Row::new(vec![
                    icon("search", 16.0, MUTED),
                    Expanded::new(input).into(),
                    controls.into(),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let body = if grouped.is_empty() {
            let message = if !available {
                "Open a project to search its files.".into()
            } else if let Some(Loading::Failed(reason)) = index {
                reason
            } else {
                match &content {
                    Some(Loading::Pending) => "Searching workspace files…".into(),
                    Some(Loading::Failed(reason)) => reason.clone(),
                    _ if query.trim().is_empty() => "Type to search this project's files.".into(),
                    _ => "No matching lines.".into(),
                }
            };
            Widget::from(
                Container::new()
                    .height(height)
                    .child(center_message(&message)),
            )
        } else {
            let groups = Rc::new(grouped);
            let heights = groups.clone();
            let source = matches.clone();
            let click_state = self.clone();
            let click_query = query.clone();
            let list = ListView::builder(groups.len(), move |index| -> Widget {
                match &groups[index] {
                    RowKind::File(path) => Container::new()
                        .height(28.0)
                        .padding(EdgeInsets::symmetric(16.0, 0.0))
                        .alignment(Alignment::CENTER_LEFT)
                        .child(preview_label(&path.to_string_lossy(), 12.0, MUTED))
                        .into(),
                    RowKind::Hit(logical) => {
                        let hit: LineMatch = source.rows[*logical].clone();
                        let opened = open.clone();
                        let state = click_state.clone();
                        let expected_query = click_query.clone();
                        let name =
                            format!("Open matching line {} in {}", hit.line, hit.path.display());
                        let excerpt = highlighted_excerpt(&hit.excerpt, hit.start, hit.end);
                        let row = Row::new(vec![
                            Widget::from(
                                Container::new()
                                    .width(40.0)
                                    .alignment(Alignment::CENTER_RIGHT)
                                    .padding(EdgeInsets::from_ltrb(0.0, 0.0, 9.0, 0.0))
                                    .child(preview_label(&hit.line.to_string(), 12.0, MUTED)),
                            ),
                            Expanded::new(excerpt).into(),
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Center);
                        ActionSurface::with_child(
                            Container::new()
                                .height(36.0)
                                .margin(EdgeInsets::symmetric(8.0, 0.0))
                                .decoration(
                                    BoxDecoration::new()
                                        .color(if selected == Some(*logical) {
                                            Color::rgba(244, 244, 245, 255)
                                        } else {
                                            Color::TRANSPARENT
                                        })
                                        .border_radius(BorderRadius::circular(4.0)),
                                )
                                .child(row),
                        )
                        .label(name)
                        .hover_color(Color::rgba(244, 244, 245, 255))
                        .on_press(move || {
                            if state.query.get() == expected_query && state.options.get() == options
                            {
                                opened(hit.path.clone(), Some(hit.line));
                            }
                        })
                        .into()
                    }
                }
            })
            .item_extent_builder(move |index| {
                if matches!(heights[index], RowKind::File(_)) {
                    28.0
                } else {
                    36.0
                }
            })
            .controller(self.scroll.clone());
            Container::new().height(height).child(list).into()
        };
        let controls = Container::new()
            .height(40.0)
            .padding(EdgeInsets::symmetric(16.0, 0.0))
            .color(Color::rgba(24, 24, 27, 6))
            .child(
                Row::new(vec![
                    label("↑ ↓  Navigate", 14.0, FontWeight::W400, MUTED),
                    label("Enter  Open file", 14.0, FontWeight::W400, MUTED),
                    Button::new("Esc  Back")
                        .style(ButtonStyle::new().variant(ButtonVariant::Ghost))
                        .on_click(close)
                        .into(),
                    Expanded::new(SizedBox::new()).into(),
                    if matches.incomplete {
                        label("Partial results", 12.0, FontWeight::W400, MUTED)
                    } else if !matches.rows.is_empty() {
                        label(
                            &format!("{} matches in {files_found} files", matches.rows.len()),
                            12.0,
                            FontWeight::W400,
                            MUTED,
                        )
                    } else {
                        SizedBox::new().into()
                    },
                ])
                .spacing(12.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let panel = Container::new()
            .width((viewport.width - 20.0).clamp(1.0, 576.0))
            .margin(EdgeInsets::only(0.0, 80.0, 0.0, 0.0))
            .decoration(
                BoxDecoration::new()
                    .color(PAGE)
                    .border(Border::new(1.0, RULE))
                    .border_radius(BorderRadius::circular(16.0))
                    .box_shadow([BoxShadow::new(
                        Color::rgba(18, 18, 24, 79),
                        Offset::new(0.0, 18.0),
                        32.0,
                        0.0,
                    )]),
            )
            .child(
                Column::new(vec![header.into(), body, divider(), controls.into()])
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            );
        Stack::new(vec![
            workspace,
            BackdropFilter::new(
                GaussianBlur::uniform(4.0),
                Container::new().color(Color::rgba(252, 252, 252, 84)),
            )
            .into(),
            panel.into(),
        ])
        .alignment(Alignment::TOP_CENTER)
        .into()
    }

    pub fn overlay(
        &self,
        workspace: Widget,
        project: Option<&str>,
        viewport: Size,
        close: impl Fn() + Clone + 'static,
        open: impl Fn(PathBuf, Option<usize>) + Clone + 'static,
    ) -> Widget {
        if self.mode() == Mode::Contents {
            return self.content_overlay(workspace, project, viewport, close, open);
        }
        let query = self.query.get();
        let index = self.index.get();
        let choices = Rc::new(match &index {
            Some(Loading::Ready(index)) => project_file_views::matching_files(index, &query),
            _ => Vec::new(),
        });
        let selection = self.active.get().filter(|&row| row < choices.len());
        let height = (viewport.height * 0.76)
            .min(544.0)
            .min((viewport.height - 170.0).max(1.0));
        let state = self.clone();
        let keys = self.clone();
        let key_choices = choices.clone();
        let key_query = query.clone();
        let key_close = close.clone();
        let use_path = open.clone();
        let input = KeyboardListener::new(
            EditableText::new(self.edit.clone())
                .focus_node(self.focus.clone())
                .autofocus(true)
                .placeholder("Search files…")
                .placeholder_color(MUTED)
                .read_only(project.is_none())
                .style(
                    crate::typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(20.0)
                        .color(INK),
                )
                .on_changed(move |query| {
                    state.query.set(query.to_owned());
                    state.active.set(Some(0));
                    state.scroll.jump_to(0.0);
                }),
        )
        .include_semantics(false)
        .on_key(move |event| {
            if !event.state.is_down()
                || event.is_composing
                || keys.edit.preedit().is_some()
                || event.modifiers.ctrl()
                || event.modifiers.meta()
                || event.modifiers.alt()
                || event.modifiers.shift()
            {
                return false;
            }
            let len = key_choices.len();
            match event.code {
                Code::Escape => {
                    key_close();
                    true
                }
                Code::ArrowUp | Code::ArrowDown if len > 0 => {
                    let next = match (keys.active.get().filter(|&row| row < len), event.code) {
                        (Some(row), Code::ArrowUp) => (row + len - 1) % len,
                        (Some(row), _) => (row + 1) % len,
                        (None, Code::ArrowUp) => len - 1,
                        (None, _) => 0,
                    };
                    keys.active.set(Some(next));
                    let row = next as f32 * 48.0;
                    let offset = keys.scroll.offset();
                    let space = (height - 28.0).max(1.0);
                    if row < offset {
                        keys.scroll.jump_to(row);
                    }
                    if row + 48.0 > offset + space {
                        keys.scroll.jump_to(row + 48.0 - space);
                    }
                    true
                }
                Code::Enter | Code::NumpadEnter if !event.repeat => {
                    if keys.query.get() != key_query {
                        return true;
                    }
                    if let Some(path) = keys.active.get().and_then(|row| key_choices.get(row)) {
                        use_path(path.clone(), None);
                    }
                    true
                }
                _ => false,
            }
        });
        let header = Container::new()
            .height(48.0)
            .padding(EdgeInsets::symmetric(16.0, 0.0))
            .child(
                Row::new(vec![
                    icon("search", 16.0, MUTED),
                    Expanded::new(input).into(),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let mut rows = vec![Widget::from(header)];
        if choices.is_empty() {
            let message = match index {
                None => "Open a project to search its files.".into(),
                Some(Loading::Pending) if query.is_empty() => "Indexing workspace files…".into(),
                Some(Loading::Pending) => "Searching workspace files…".into(),
                Some(Loading::Failed(error)) => error,
                _ if query.is_empty() => "No files found.".into(),
                _ => "No matching files.".into(),
            };
            rows.push(
                Container::new()
                    .height(100.0)
                    .child(center_message(&message))
                    .into(),
            );
        } else {
            rows.push(
                Container::new()
                    .height(28.0)
                    .padding(EdgeInsets::symmetric(16.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .child(label(
                        project.unwrap_or_default(),
                        12.0,
                        FontWeight::W500,
                        MUTED,
                    ))
                    .into(),
            );
            let viewport = (choices.len() as f32 * 48.0).min((height - 28.0).max(1.0));
            let click_state = self.clone();
            let list = ListView::builder(choices.len(), move |index| {
                let state = click_state.clone();
                let expected_query = query.clone();
                let path = choices[index].clone();
                let action = open.clone();
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let text = path.to_string_lossy();
                let content = Row::new(vec![
                    icon("file-diff", 16.0, MUTED),
                    Expanded::new(
                        Column::new(vec![
                            file_match_label(&name, 14.0, INK, &query),
                            file_match_label(&text, 12.0, MUTED, &query),
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Start)
                        .main_axis_size(MainAxisSize::Min),
                    )
                    .into(),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center);
                Container::new()
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .child(
                        ActionSurface::with_child(
                            Container::new()
                                .height(48.0)
                                .padding(EdgeInsets::symmetric(8.0, 0.0))
                                .decoration(
                                    BoxDecoration::new()
                                        .color(if selection == Some(index) {
                                            Color::rgba(244, 244, 245, 255)
                                        } else {
                                            Color::TRANSPARENT
                                        })
                                        .border_radius(BorderRadius::circular(4.0)),
                                )
                                .child(content),
                        )
                        .label(format!("Open file: {text}"))
                        .hover_color(Color::rgba(244, 244, 245, 255))
                        .on_press(move || {
                            if state.query.get() == expected_query {
                                action(path.clone(), None);
                            }
                        }),
                    )
            })
            .controller(self.scroll.clone())
            .item_extent(48.0);
            rows.push(Container::new().height(viewport).child(list).into());
            rows.push(space(8.0));
        }
        rows.push(divider());
        rows.push(
            Container::new()
                .height(40.0)
                .padding(EdgeInsets::symmetric(16.0, 0.0))
                .color(Color::rgba(24, 24, 27, 6))
                .child(
                    Row::new(vec![
                        label("↑ ↓  Navigate", 14.0, FontWeight::W400, MUTED),
                        label("Enter  Open file", 14.0, FontWeight::W400, MUTED),
                        Button::new("Esc  Back")
                            .style(ButtonStyle::new().variant(ButtonVariant::Ghost))
                            .on_click(close)
                            .into(),
                    ])
                    .spacing(14.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into(),
        );
        let panel = Container::new()
            .width((viewport.width - 20.0).clamp(1.0, 576.0))
            .margin(EdgeInsets::only(0.0, 80.0, 0.0, 0.0))
            .decoration(
                BoxDecoration::new()
                    .color(PAGE)
                    .border(Border::new(1.0, RULE))
                    .border_radius(BorderRadius::circular(16.0))
                    .box_shadow([BoxShadow::new(
                        Color::rgba(18, 18, 24, 79),
                        Offset::new(0.0, 18.0),
                        32.0,
                        0.0,
                    )]),
            )
            .child(
                Column::new(rows)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            );
        Stack::new(vec![
            workspace,
            BackdropFilter::new(
                GaussianBlur::uniform(4.0),
                Container::new().color(Color::rgba(252, 252, 252, 84)),
            )
            .into(),
            panel.into(),
        ])
        .alignment(Alignment::TOP_CENTER)
        .into()
    }
}

fn highlighted_excerpt(text: &str, start: usize, end: usize) -> Widget {
    let base = TextStyle::new()
        .font_family("Liberation Mono")
        .font_size(12.0)
        .line_height_absolute(18.0)
        .color(MUTED);
    let Some(match_text) = text.get(start..end) else {
        return Text::new(text).style(base).into();
    };
    let highlight = base.clone().font_weight(FontWeight::W600).color(INK);
    RichText::new(TextSpan::empty().style(base).children([
        TextSpan::new(&text[..start]),
        TextSpan::new(match_text).style(highlight),
        TextSpan::new(&text[end..]),
    ]))
    .max_lines(Some(1))
    .overflow(TextOverflow::Ellipsis)
    .into()
}

fn divider() -> Widget {
    Container::new().height(1.0).color(RULE).into()
}
/// Source ProjectFilePicker highlights the characters in its fuzzy match.
fn file_match_label(value: &str, size: f32, color: Color, query: &str) -> Widget {
    let query: Vec<_> = query
        .trim()
        .trim_start_matches(['@', '.', '/'])
        .to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    if query.is_empty() {
        return preview_label(value, size, color);
    }
    let mut ranges = Vec::new();
    let mut read = 0;
    for (start, character) in value.char_indices() {
        for folded in character.to_lowercase() {
            if folded == query[read] {
                let range = start..start + character.len_utf8();
                if ranges.last() != Some(&range) {
                    ranges.push(range);
                }
                read += 1;
                if read == query.len() {
                    break;
                }
            }
        }
        if read == query.len() {
            break;
        }
    }
    if read != query.len() {
        return preview_label(value, size, MUTED);
    }
    let base = crate::typography::interface()
        .font_size(size)
        .line_height_absolute(if size == 14.0 { 20.0 } else { 16.0 })
        .color(MUTED);
    let strong = base.clone().font_weight(FontWeight::W600).color(INK);
    let mut fragments = Vec::new();
    let mut end = 0;
    for range in ranges {
        if end < range.start {
            fragments.push(TextSpan::new(&value[end..range.start]));
        }
        fragments.push(TextSpan::new(&value[range.clone()]).style(strong.clone()));
        end = range.end;
    }
    if end < value.len() {
        fragments.push(TextSpan::new(&value[end..]));
    }
    RichText::new(TextSpan::empty().style(base).children(fragments))
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

fn preview_label(value: &str, size: f32, color: Color) -> Widget {
    Text::new(value)
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .style(
            crate::typography::interface()
                .font_size(size)
                .line_height_absolute(if size == 14.0 { 20.0 } else { 16.0 })
                .color(color),
        )
        .into()
}
fn center_message(message: &str) -> Widget {
    Center::new(label(message, 14.0, FontWeight::W400, MUTED)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_tab_is_not_shown_in_another_project_or_saved_thread() {
        let state = Files::new();
        let root = PathBuf::from("/example/project");
        let id = uuid::Uuid::new_v4();
        state.open_path(root.clone(), Some(id), PathBuf::from("src/view.rs"), None);
        assert!(state.panel(&root, Some(id)).is_some());
        assert!(state.panel(&root, None).is_none());
        assert!(state.panel(&root, Some(uuid::Uuid::new_v4())).is_none());
        assert!(state.panel(Path::new("/other/project"), Some(id)).is_none());
    }
}
