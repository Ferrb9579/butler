//! In-app file picker and bounded read-only text pane for a local project.
//! T3 v0.1.11: ProjectFilePicker.tsx and FilePreviewPanel.tsx.
use crate::{
    empty_workspace::{INK, MUTED, PAGE, RULE, label, space},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::project_file_views::{self, Index};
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
    body: Loading<TextView>,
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
    pending_file: Rc<RefCell<Option<(u64, PathBuf, Option<uuid::Uuid>, PathBuf)>>>,
    file_generation: Rc<Cell<u64>>,
    opened: Signal<Option<Rc<OpenedFile>>>,
    from_root: Rc<Cell<bool>>,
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
            from_root: Default::default(),
        }
    }

    pub fn begin(&self, root: Option<PathBuf>, from_root: bool) {
        let id = self.generation.get().wrapping_add(1);
        self.generation.set(id);
        self.from_root.set(from_root);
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

    pub fn returns_to_root(&self) -> bool {
        self.from_root.get()
    }

    pub fn poll(&self, cx: &incular::runtime::BuildContext) {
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
        if let Some((id, root, thread, path)) = self.pending_file.borrow_mut().take() {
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
                            body,
                        })));
                    }
                },
            );
        }
    }

    pub fn open_path(&self, root: PathBuf, thread: Option<uuid::Uuid>, path: PathBuf) {
        let id = self.file_generation.get().wrapping_add(1);
        self.file_generation.set(id);
        self.opened.set(Some(Rc::new(OpenedFile {
            root: root.clone(),
            thread,
            path: path.clone(),
            body: Loading::Pending,
        })));
        *self.pending_file.borrow_mut() = Some((id, root, thread, path));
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
                let content = ListView::builder(lines, move |index| {
                    Container::new().height(20.0).child(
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
                .item_extent(20.0);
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

    pub fn overlay(
        &self,
        workspace: Widget,
        project: Option<&str>,
        viewport: Size,
        close: impl Fn() + Clone + 'static,
        open: impl Fn(PathBuf) + Clone + 'static,
    ) -> Widget {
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
                    if let Some(path) = keys.active.get().and_then(|row| key_choices.get(row)) {
                        use_path(path.clone());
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
            let list = ListView::builder(choices.len(), move |index| {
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
                        .on_press(move || action(path.clone())),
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
        state.open_path(root.clone(), Some(id), PathBuf::from("src/view.rs"));
        assert!(state.panel(&root, Some(id)).is_some());
        assert!(state.panel(&root, None).is_none());
        assert!(state.panel(&root, Some(uuid::Uuid::new_v4())).is_none());
        assert!(state.panel(Path::new("/other/project"), Some(id)).is_none());
    }
}
