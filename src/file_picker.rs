//! In-app file picker and bounded local file pane for a local project.
//! T3 v0.1.11: ProjectFilePicker.tsx and FilePreviewPanel.tsx.
use crate::{
    empty_workspace::{ink_color, label, muted_color, page_color, rule_color, space},
    file_resize::{Bounds, Separator},
    settings_icons::{file_preview_tab_icon, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    project_file_views::{self, ContentOptions, ContentResults, Index},
    remote,
};
use incular::{
    prelude::*,
    widgets::{BackdropFilter, MenuController, RawMenuAnchor, internal::ActionSurface},
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Copy)]
enum FileTabMenuAction {
    CopyPath,
    Close,
    CloseOthers,
    CloseRight,
    CloseAll,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TabMenuTarget {
    File { key: FileKey, copy_path: bool },
    Diff { root: PathBuf, thread: uuid::Uuid },
}

#[derive(Clone, PartialEq)]
enum Loading<T> {
    Pending,
    Ready(Rc<T>),
    Failed(String),
}

#[derive(Clone, PartialEq)]
struct TextView {
    lines: Vec<String>,
    markdown: Option<String>,
    truncated: bool,
}

struct MarkdownProjection {
    file_id: u64,
    source: String,
    shown: Preview,
}

/// A longer file is read as text: every line of a preview is laid out.
const MARKDOWN_LIMIT: usize = 512 * 1024;

/// How a Markdown file is shown.
#[derive(Clone)]
enum Preview {
    /// Selected and copied like T3 Code's own preview.
    Blocks(Rc<Vec<butler::file_markdown_source::PreviewBlock>>),
    /// Holds something that the preview above can't show, such as a colored
    /// code block or a web link, so it is laid out like a reply.
    Page(Rc<str>),
}

type PictureView = crate::file_media::FileImage;

#[derive(Clone, PartialEq)]
enum PaneContent {
    Text(TextView),
    Large(crate::large_file_pane::Source),
    LargePrefix(Vec<String>),
    Picture(PictureView),
    Folder(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FileKey {
    root: PathBuf,
    thread: Option<uuid::Uuid>,
    path: PathBuf,
}

impl FileKey {
    fn in_scope(&self, root: &Path, thread: Option<uuid::Uuid>) -> bool {
        self.root == root && self.thread == thread
    }
}

#[derive(Clone)]
struct PendingFile {
    key: FileKey,
    id: u64,
    line: Option<usize>,
}

#[derive(Clone, PartialEq)]
struct OpenedFile {
    key: FileKey,
    id: u64,
    line: Option<usize>,
    from_markdown_link: bool,
    body: Loading<PaneContent>,
}

impl OpenedFile {
    fn folder_trail(&self) -> Option<&Path> {
        match &self.body {
            Loading::Ready(content) => match content.as_ref() {
                PaneContent::Folder(trail) => Some(trail),
                _ => None,
            },
            _ => None,
        }
    }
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

#[derive(Clone, Default)]
struct FileViewport {
    scroll: ScrollController,
    content_focus: FocusNode,
    markdown_selection: crate::file_markdown_view::Selection,
    breadcrumb_menus: crate::file_breadcrumb_menu::TrailMenus,
    reveal_positioned: Rc<Cell<bool>>,
}

type PaneScope = (PathBuf, Option<uuid::Uuid>);

#[derive(Clone)]
struct AddPanelLauncher {
    scope: crate::right_panel_layout::Scope,
    menu: MenuController,
    trigger: FocusNode,
    popup: FocusNode,
    ring: Signal<bool>,
}

impl AddPanelLauncher {
    fn new(scope: crate::right_panel_layout::Scope) -> Self {
        Self {
            scope,
            menu: MenuController::new(),
            trigger: FocusNode::new(),
            popup: FocusNode::new(),
            ring: Signal::new(false),
        }
    }
}
// Only the dragged tab's paint moves above the strip. Input, focus and
// semantics stay on the original, uniquely keyed tab.
#[derive(Clone)]
struct TabDragChrome {
    key: incular::widgets::GlobalKey,
    caption: String,
    active: bool,
    icon: Widget,
}

impl TabDragChrome {
    fn paint(&self, hovered: bool) -> Widget {
        let foreground = if self.active {
            ink_color()
        } else {
            muted_color()
        };
        let graphic = if hovered {
            icon("x", 12.0, foreground)
        } else {
            self.icon.clone()
        };
        let title = Container::new()
            .constraints(Constraints::new(0.0, 112.0, 0.0, 24.0))
            .child(preview_label(
                &self.caption,
                12.0,
                if hovered { ink_color() } else { foreground },
            ));
        let row: Widget = Row::new([
            Widget::from(
                SizedBox::new()
                    .width(16.0)
                    .height(16.0)
                    .child(Center::new(graphic)),
            ),
            title.into(),
        ])
        .spacing(2.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into();
        let fill = panel_tab_fill(self.active, hovered);
        panel_tab_capsule(fill, row)
    }
}

fn panel_tab_fill(active: bool, hovered: bool) -> Color {
    if active {
        crate::theme::rgba(244, 244, 245, 255)
    } else if hovered {
        crate::theme::rgba(244, 244, 245, 153)
    } else {
        Color::TRANSPARENT
    }
}

fn panel_tab_capsule(fill: Color, child: Widget) -> Widget {
    Container::new()
        .height(24.0)
        .padding(EdgeInsets::only(6.0, 0.0, 8.0, 0.0))
        .decoration(
            BoxDecoration::new()
                .color(fill)
                .border_radius(BorderRadius::circular(6.0)),
        )
        .child(child)
        .into()
}

#[derive(Clone, PartialEq)]
struct ActiveTabDrag {
    owner: incular::widgets::GlobalKey,
    origin: Offset,
    last_point: Offset,
    scroll_intent: crate::tab_drag::ScrollIntent,
    from: usize,
    keys: Vec<incular::widgets::GlobalKey>,
    geometry: crate::tab_drag::MeasuredStrip,
    preview: crate::tab_drag::SortPreview,
}
struct DragMeasurement {
    keys: std::collections::HashMap<TabMenuTarget, incular::widgets::GlobalKey>,
    ordered: Vec<incular::widgets::GlobalKey>,
    scope: Option<PaneScope>,
    scroll: ScrollController,
    clip: incular::widgets::GlobalKey,
    revision: u64,
    active: Signal<Option<ActiveTabDrag>>,
    edge_tick: Option<incular::animation::scheduler::FrameDeadlineHandle>,
    published: std::sync::Arc<std::sync::Mutex<Option<crate::tab_drag::MeasuredStrip>>>,
}
impl Default for DragMeasurement {
    fn default() -> Self {
        Self {
            keys: Default::default(),
            ordered: Vec::new(),
            scope: None,
            scroll: ScrollController::new(),
            clip: incular::widgets::GlobalKey::new(),
            revision: 0,
            active: Signal::new(None),
            edge_tick: None,
            published: Default::default(),
        }
    }
}
impl DragMeasurement {
    fn build(&mut self, scope: PaneScope) {
        if self.scope.as_ref() != Some(&scope) {
            self.keys.clear();
            self.clip = incular::widgets::GlobalKey::new();
            self.scroll = ScrollController::new();
            self.scope = Some(scope);
        }
        self.ordered.clear();
    }

    fn tab(
        &mut self,
        target: TabMenuTarget,
        child: Widget,
        files: &Files,
        draggable: bool,
    ) -> Widget {
        let key = *self.keys.entry(target.clone()).or_default();
        self.ordered.push(key);
        if !draggable {
            return Widget::from(SizedBox::new().child(child)).with_key(key);
        }
        let sizing = files.clone();
        let notice = files.clone();
        let child = crate::tab_drag::surface(
            child,
            Rc::new(move || sizing.drag_tab_rect(key)),
            Rc::new(move |phase| notice.drag_tab_event(&target, key, phase)),
        );
        let active = self.active.clone();
        let shifted = Builder::new(move |_| {
            let projection = active.get().and_then(|drag| {
                let index = drag.keys.iter().position(|slot| *slot == key)?;
                let lifted = index == drag.from;
                let x = if lifted {
                    drag.preview.active_shift
                } else {
                    drag.preview.sibling_shifts[index]
                };
                Some((lifted, x))
            });
            let (lifted, x) = projection.unwrap_or_default();
            let in_row =
                incular::widgets::Opacity::new(if lifted { 0.0 } else { 1.0 }, child.clone())
                    .always_include_semantics(true);
            incular::widgets::Transform::translation(Offset::new(x, 0.0), in_row).into()
        });
        Widget::from(SizedBox::new().child(shifted)).with_key(key)
    }

    fn edge_step(&self, drag: &ActiveTabDrag) -> f32 {
        if self.ordered != drag.keys || !self.scroll.has_clients() {
            return 0.0;
        }
        crate::tab_drag::edge_scroll_step(
            drag.geometry.clip,
            drag.last_point,
            self.scroll.offset(),
            self.scroll.min_offset(),
            self.scroll.max_offset(),
            drag.scroll_intent,
        )
    }

    fn arm_edge_scroll(owner: &Rc<RefCell<Self>>, now: std::time::Instant) {
        use incular::animation::scheduler::{current_system_frame_time, schedule_frame_deadline};
        let mut strip = owner.borrow_mut();
        let should_tick = strip
            .active
            .get()
            .is_some_and(|drag| strip.edge_step(&drag) != 0.0);
        if !should_tick {
            strip.edge_tick.take();
            return;
        }
        if strip.edge_tick.is_some() {
            return;
        }
        let weak = Rc::downgrade(owner);
        strip.edge_tick = Some(schedule_frame_deadline(
            now + crate::tab_drag::SCROLL_INTERVAL,
            move |_| {
                let Some(owner) = weak.upgrade() else {
                    return;
                };
                {
                    let mut strip = owner.borrow_mut();
                    strip.edge_tick.take();
                    let Some(mut drag) = strip.active.get() else {
                        return;
                    };
                    let step = strip.edge_step(&drag);
                    if step == 0.0 || !strip.scroll.jump_to(strip.scroll.offset() + step) {
                        return;
                    }
                    let Some(preview) = drag.geometry.preview(
                        drag.from,
                        drag.last_point - drag.origin,
                        strip.scroll.offset(),
                    ) else {
                        return;
                    };
                    drag.preview = preview;
                    strip.active.set(Some(drag));
                }
                Self::arm_edge_scroll(
                    &owner,
                    current_system_frame_time().unwrap_or_else(std::time::Instant::now),
                );
            },
        ));
    }

    fn request(&mut self, cx: &incular::runtime::BuildContext) {
        self.keys.retain(|_, key| self.ordered.contains(key));
        if self.ordered.len() < 2 {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        let scroll_at_layout = {
            // Hit tests compensate from the last strip frame; scroller
            // notifications should not rebuild unrelated workspace menus.
            let _untracked = incular::core::reactivity::TrackingGuard::enter(|_| {});
            self.scroll.offset()
        };
        crate::tab_drag::queue_measured_strip(
            cx,
            self.clip,
            self.ordered.clone(),
            self.published.clone(),
            self.revision,
            scroll_at_layout,
        );
    }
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
    pending_file: Rc<RefCell<Vec<PendingFile>>>,
    pending_large_files: Rc<RefCell<Vec<PendingFile>>>,
    large_files: Rc<RefCell<std::collections::HashMap<FileKey, crate::large_file_pane::Pane>>>,
    file_generation: Rc<Cell<u64>>,
    drag_measurement: Rc<RefCell<DragMeasurement>>,
    opened: Signal<Vec<Rc<OpenedFile>>>,
    panel_layout: Option<crate::right_panel_layout::Layout>,
    mixed_review: Option<crate::diff_panel::Pane>,
    terminals: Option<crate::terminal_panel::Panel>,
    add_launcher: Rc<RefCell<Option<AddPanelLauncher>>>,
    /// Closed tabs, the last one at the end.
    closed: Rc<RefCell<Vec<FileKey>>>,
    selected_files: Signal<Vec<FileKey>>,
    preview_scrolls: Rc<RefCell<std::collections::HashMap<FileKey, FileViewport>>>,
    image_zoom: Signal<Vec<(FileKey, f32)>>,
    explorers: Rc<RefCell<std::collections::HashMap<PathBuf, crate::file_explorer::Explorer>>>,
    explorer_profile: Option<butler::profile::Profile>,
    clipboard: crate::thread_details::ClipboardWriter,
    widths: Signal<butler::profile::FilePaneWidths>,
    panel_resize: Separator<PaneScope>,
    explorer_resize: Separator<()>,
    show_explorer: Signal<bool>,
    wrap_overrides: Signal<Vec<(PathBuf, bool)>>,
    render_markdown: Signal<bool>,
    handled_markdown_reveal: Signal<Option<u64>>,
    markdown_projection: Rc<RefCell<Option<MarkdownProjection>>>,
    editors: Rc<RefCell<std::collections::HashMap<(PathBuf, PathBuf), crate::file_editor::Editor>>>,
    from_root: Rc<Cell<bool>>,
    mode: Rc<Cell<Mode>>,
    root: Rc<RefCell<Option<PathBuf>>>,
    options: Signal<ContentOptions>,
    content: Rc<RefCell<Option<Loading<ContentResults>>>>,
    scan: Rc<RefCell<ContentScan>>,
    scan_revision: Signal<u64>,
    workspace_revisions: Rc<RefCell<std::collections::BTreeMap<PathBuf, Signal<u64>>>>,
}

impl Files {
    pub fn new(
        explorer_profile: Option<butler::profile::Profile>,
        clipboard: crate::thread_details::ClipboardWriter,
    ) -> Self {
        let show_explorer = explorer_profile
            .as_ref()
            .and_then(|profile| profile.file_explorer_open().ok())
            .unwrap_or(true);
        let widths = explorer_profile
            .as_ref()
            .and_then(|profile| profile.file_pane_widths().ok())
            .unwrap_or_default();
        let show_markdown = explorer_profile
            .as_ref()
            .and_then(|profile| profile.rendered_file_markdown().ok())
            .unwrap_or(false);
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
            pending_large_files: Default::default(),
            large_files: Default::default(),
            file_generation: Default::default(),
            drag_measurement: Default::default(),
            opened: Signal::new(Vec::new()),
            panel_layout: None,
            mixed_review: None,
            terminals: None,
            add_launcher: Default::default(),
            closed: Default::default(),
            selected_files: Signal::new(Vec::new()),
            preview_scrolls: Default::default(),
            image_zoom: Signal::new(Vec::new()),
            explorers: Default::default(),
            explorer_profile,
            clipboard,
            widths: Signal::new(widths),
            panel_resize: Separator::new(),
            explorer_resize: Separator::new(),
            show_explorer: Signal::new(show_explorer),
            wrap_overrides: Signal::new(Vec::new()),
            render_markdown: Signal::new(show_markdown),
            handled_markdown_reveal: Signal::new(None),
            markdown_projection: Default::default(),
            editors: Default::default(),
            from_root: Default::default(),
            mode: Rc::new(Cell::new(Mode::Names)),
            root: Default::default(),
            options: Signal::new(ContentOptions::default()),
            content: Default::default(),
            scan: Default::default(),
            scan_revision: Signal::new(0),
            workspace_revisions: Default::default(),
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

    fn workspace_revision_signal(&self, root: &Path) -> Signal<u64> {
        self.workspace_revisions
            .borrow_mut()
            .entry(root.to_owned())
            .or_insert_with(|| Signal::new(0))
            .clone()
    }

    /// Reads what a server's project has now. Files that were being changed
    /// stay as they are.
    pub fn look_again(&self, root: &Path) {
        let explorer = self.explorers.borrow().get(root).cloned();
        if let Some(explorer) = explorer {
            explorer.refresh();
        }
        let mut tabs = self.opened.get();
        for tab in &mut tabs {
            if &tab.key.root == root && matches!(tab.body, Loading::Failed(_)) {
                self.pending_file.borrow_mut().push(PendingFile {
                    id: tab.id,
                    key: tab.key.clone(),
                    line: tab.line,
                });
                *tab = Rc::new(OpenedFile {
                    key: tab.key.clone(),
                    id: tab.id,
                    line: tab.line,
                    from_markdown_link: tab.from_markdown_link,
                    body: Loading::Pending,
                });
            }
        }
        self.opened.set(tabs);
        let revision = self.workspace_revision_signal(root);
        revision.set(revision.get().wrapping_add(1));
    }

    pub fn workspace_revision(&self, root: &Path) -> u64 {
        self.workspace_revision_signal(root).get()
    }

    #[cfg(test)]
    pub fn editable_file(&self, root: &Path, path: &Path) -> Option<crate::file_editor::Editor> {
        self.editors
            .borrow()
            .get(&(root.to_owned(), path.to_owned()))
            .cloned()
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
        for view in self.preview_scrolls.borrow().values() {
            view.markdown_selection.poll_table_copy(cx);
        }
        self.poll_content(cx, open);
        self.poll_large_indexes(cx);
        let tabs = self.opened.get();
        for pane in self.large_files.borrow().values() {
            pane.poll(cx);
        }
        for explorer in self.explorers.borrow().values() {
            explorer.poll(cx);
        }
        self.editors.borrow_mut().retain(|(root, path), editor| {
            editor.poll(cx);
            tabs.iter()
                .any(|file| &file.key.root == root && &file.key.path == path)
                || editor.phase() != butler::project_file_edit::SavePhase::Clean
        });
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
        let waiting = std::mem::take(&mut *self.pending_file.borrow_mut());
        for pending in waiting {
            let PendingFile { key, id, line } = pending;
            let store = self.clone();
            let read = key.clone();
            cx.spawn_blocking(
                move || {
                    if read
                        .path
                        .extension()
                        .and_then(|kind| kind.to_str())
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("png"))
                    {
                        let (image, width, height) =
                            crate::project_favicon::workspace_png(&read.root, &read.path)?;
                        Ok::<_, std::io::Error>((
                            PaneContent::Picture(PictureView {
                                source: crate::file_media::Source::Still(image),
                                width,
                                height,
                            }),
                            None,
                        ))
                    } else if let Some(format) = crate::file_media::Format::from_path(&read.path) {
                        let image = crate::file_media::load(&read.root, &read.path, format)?;
                        Ok((PaneContent::Picture(image), None))
                    } else {
                        let preview = project_file_views::read_text(&read.root, &read.path)?;
                        if preview.truncated
                            && crate::large_file_pane::supports_plain_source(&read.path)
                        {
                            if line.is_none()
                                && let Ok(prefix) =
                                    butler::large_text::prefix_text(&read.root, &read.path)
                            {
                                let first = crate::large_file_pane::first_screen(&prefix);
                                if !first.is_empty() {
                                    return Ok((PaneContent::LargePrefix(first), None));
                                }
                            }
                            return Ok((
                                PaneContent::Large(crate::large_file_pane::Source::open(
                                    &read.root, &read.path, line,
                                )?),
                                None,
                            ));
                        }
                        let mut lines = preview.text.lines().map(str::to_owned).collect::<Vec<_>>();
                        if preview.text.ends_with('\n') {
                            lines.push(String::new());
                        }
                        let snapshot = (!preview.truncated)
                            .then(|| {
                                butler::project_file_edit::open_edit(&read.root, &read.path).ok()
                            })
                            .flatten();
                        Ok((
                            PaneContent::Text(TextView {
                                lines,
                                markdown: crate::file_markdown_view::supported_extension(
                                    &read.path,
                                )
                                .then_some(preview.text),
                                truncated: preview.truncated,
                            }),
                            snapshot,
                        ))
                    }
                },
                move |result, _| {
                    let mut tabs = store.opened.get();
                    let Some(at) = tabs
                        .iter()
                        .position(|file| file.key == key && file.id == id)
                    else {
                        // Closing or reopening invalidates this read.
                        return;
                    };
                    let body = match result {
                        Ok(Ok((content, snapshot))) => {
                            match &content {
                                PaneContent::Large(source) => {
                                    store.attach_large(&key, source.clone(), line);
                                }
                                PaneContent::LargePrefix(_) => {
                                    store.pending_large_files.borrow_mut().push(PendingFile {
                                        key: key.clone(),
                                        id,
                                        line,
                                    });
                                }
                                _ => {}
                            }
                            if let Some(snapshot) = snapshot {
                                let mut editors = store.editors.borrow_mut();
                                let editor = editors
                                    .entry((key.root.clone(), key.path.clone()))
                                    .or_insert_with(|| {
                                        let revision = store.workspace_revision_signal(&key.root);
                                        crate::file_editor::Editor::new(snapshot).on_saved(
                                            move || {
                                                revision.set(revision.get().wrapping_add(1));
                                            },
                                        )
                                    });
                                if store
                                    .preview_scrolls
                                    .borrow()
                                    .get(&key)
                                    .is_some_and(|view| view.content_focus.has_primary_focus())
                                {
                                    editor.focus_open_content(line);
                                }
                            }
                            Loading::Ready(Rc::new(content))
                        }
                        Ok(Err(error)) => {
                            Loading::Failed(format!("Could not preview file: {error}"))
                        }
                        Err(_) => Loading::Failed("Could not preview file.".into()),
                    };
                    tabs[at] = Rc::new(OpenedFile {
                        key,
                        id,
                        line,
                        from_markdown_link: tabs[at].from_markdown_link,
                        body,
                    });
                    store.opened.set(tabs);
                },
            );
        }
    }

    fn attach_large(
        &self,
        key: &FileKey,
        source: crate::large_file_pane::Source,
        line: Option<usize>,
    ) {
        let scroll = self
            .preview_scrolls
            .borrow()
            .get(key)
            .cloned()
            .unwrap_or_default()
            .scroll;
        let scroll = match line {
            Some(line) => {
                scroll.with_initial_scroll_offset(crate::large_file_pane::reveal_offset(Some(line)))
            }
            None => scroll,
        };
        self.large_files.borrow_mut().insert(
            key.clone(),
            crate::large_file_pane::Pane::new(source, scroll, self.clipboard.clone()),
        );
    }

    fn poll_large_indexes(&self, cx: &incular::runtime::BuildContext) {
        let waiting = std::mem::take(&mut *self.pending_large_files.borrow_mut());
        for PendingFile { key, id, line } in waiting {
            let read = key.clone();
            let state = self.clone();
            cx.spawn_blocking(
                move || crate::large_file_pane::Source::open(&read.root, &read.path, line),
                move |value, _| {
                    let mut tabs = state.opened.get();
                    let Some(at) = tabs.iter().position(|tab| tab.key == key && tab.id == id)
                    else {
                        return;
                    };
                    let body = match value {
                        Ok(Ok(source)) => {
                            state.attach_large(&key, source.clone(), line);
                            Loading::Ready(Rc::new(PaneContent::Large(source)))
                        }
                        Ok(Err(error)) => {
                            Loading::Failed(format!("Could not preview file: {error}"))
                        }
                        Err(_) => Loading::Failed("Could not preview file.".into()),
                    };
                    tabs[at] = Rc::new(OpenedFile {
                        key,
                        id,
                        line,
                        from_markdown_link: tabs[at].from_markdown_link,
                        body,
                    });
                    state.opened.set(tabs);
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
                    project_file_views::search_text(
                        &request.root,
                        &index,
                        &request.query,
                        request.options,
                        &reader_cancel,
                    )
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

    pub fn with_terminal_panel(mut self, panel: crate::terminal_panel::Panel) -> Self {
        self.terminals = Some(panel);
        self
    }

    pub fn with_panel_layout(mut self, layout: crate::right_panel_layout::Layout) -> Self {
        self.panel_layout = Some(layout);
        self
    }

    pub(crate) fn saved_panel(
        &self,
        scope: &crate::right_panel_layout::Scope,
        layout: &crate::right_panel_layout::Layout,
    ) -> butler::profile::SavedRightPanel {
        use butler::profile::{SavedRightPanel, SavedRightSurface};
        let selected = self
            .selected_files
            .get()
            .into_iter()
            .find(|key| key.in_scope(&scope.root, Some(scope.thread)));
        let mut active = None;
        let mut surfaces = self
            .opened
            .get()
            .iter()
            .filter(|tab| tab.key.in_scope(&scope.root, Some(scope.thread)))
            .enumerate()
            .map(|(index, tab)| {
                if selected.as_ref() == Some(&tab.key) {
                    active = Some(index);
                }
                match tab.folder_trail() {
                    Some(trail) => SavedRightSurface::Folder {
                        path: tab.key.path.clone(),
                        trail: trail.to_owned(),
                    },
                    None => SavedRightSurface::File {
                        path: tab.key.path.clone(),
                    },
                }
            })
            .collect::<Vec<_>>();
        if let Some((diff_active, index)) = self
            .mixed_review
            .as_ref()
            .and_then(|review| review.saved_tab(scope.thread, &scope.root, surfaces.len()))
        {
            let index = index.min(surfaces.len());
            surfaces.insert(index, SavedRightSurface::Diff);
            active = if diff_active {
                Some(index)
            } else {
                active.map(|active| active + usize::from(index <= active))
            };
        }
        let control = layout.control(scope.clone(), 1.0, false);
        let launcher_open = surfaces.is_empty() && !control.hidden() && control.empty_open();
        SavedRightPanel {
            root: scope.root.clone(),
            thread: scope.thread,
            surfaces,
            active,
            hidden: control.hidden(),
            maximized: (active.is_some() || launcher_open) && control.maximized(),
            launcher_open,
        }
    }

    /// Call once for a verified registered local root and saved active
    /// thread. This queues ordinary anchored reads, never an editor reveal
    /// or an Add command (which changes Diff scope).
    pub(crate) fn restore_panel(
        &self,
        panel: &butler::profile::SavedRightPanel,
        layout: &crate::right_panel_layout::Layout,
    ) {
        use butler::profile::SavedRightSurface::{Diff, File, Folder};
        let scope = crate::right_panel_layout::Scope {
            root: panel.root.clone(),
            thread: panel.thread,
        };
        let mut opened = self.opened.get();
        let mut choices = Vec::new();
        let mut file_index = 0;
        let mut diff = None;
        // A server is not asked here. What is gone says so when it is read.
        let exists = |path: &Path, folder| {
            remote::is_remote(&scope.root)
                || project_file_views::saved_view_exists(&scope.root, path, folder)
        };
        for (index, surface) in panel.surfaces.iter().enumerate() {
            let (path, folder) = match surface {
                File { path } if exists(path, false) => (path, None),
                Folder { path, trail } if exists(path, true) => (
                    path,
                    Some(if exists(trail, false) || exists(trail, true) {
                        trail
                    } else {
                        path
                    }),
                ),
                Diff if self.mixed_review.is_some() && remote::is_repository(&scope.root) => {
                    diff = Some((index, file_index));
                    choices.push((index, None));
                    continue;
                }
                _ => continue,
            };
            let key = FileKey {
                root: scope.root.clone(),
                thread: Some(scope.thread),
                path: path.clone(),
            };
            let body = if let Some(trail) = folder {
                Loading::Ready(Rc::new(PaneContent::Folder(trail.clone())))
            } else {
                Loading::Pending
            };
            let id = self.file_generation.get().wrapping_add(1);
            self.file_generation.set(id);
            opened.push(Rc::new(OpenedFile {
                key: key.clone(),
                id,
                line: None,
                from_markdown_link: false,
                body,
            }));
            self.preview_scrolls
                .borrow_mut()
                .insert(key.clone(), FileViewport::default());
            if folder.is_none() {
                self.pending_file.borrow_mut().push(PendingFile {
                    id,
                    key: key.clone(),
                    line: None,
                });
            }
            choices.push((index, Some(key)));
            file_index += 1;
        }
        if file_index != 0 {
            // The cold route has no prior selection to create this model.
            // Hydrate the same explorer without selecting a tab, replaying
            // a reveal, or requesting keyboard focus.
            self.workspace_explorer(&scope.root);
        }
        // An unavailable active path falls right, then left, like Close.
        let active = panel.active.and_then(|requested| {
            choices
                .iter()
                .find(|(index, _)| *index >= requested)
                .or_else(|| choices.last())
        });
        if let Some((_, Some(key))) = active {
            let mut selected = self.selected_files.get();
            selected.push(key.clone());
            self.selected_files.set(selected);
        } else if let Some((_, Some(key))) = choices.iter().find(|(_, key)| key.is_some()) {
            // Keep a mounted file fallback behind an active Diff.
            let mut selected = self.selected_files.get();
            selected.push(key.clone());
            self.selected_files.set(selected);
        }
        if let Some((original, position)) = diff
            && let Some(review) = &self.mixed_review
        {
            review.restore_tab(
                scope.thread,
                &scope.root,
                active.is_some_and(|(index, _)| *index == original),
                position,
            );
        }
        self.opened.set(opened);
        layout.restore(
            &scope,
            panel.hidden,
            panel.maximized && (active.is_some() || panel.launcher_open),
            panel.launcher_open,
        );
    }

    /// Open the registered workspace root as a folder surface, not as a file
    /// preview. An empty relative path has no file bytes to load.
    pub fn open_root_folder(&self, root: PathBuf, thread: uuid::Uuid) {
        if let Some(layout) = &self.panel_layout {
            layout.show(&crate::right_panel_layout::Scope {
                root: root.clone(),
                thread,
            });
        }
        let key = FileKey {
            root,
            thread: Some(thread),
            path: PathBuf::new(),
        };
        let mut tabs = self.opened.get();
        let existing = tabs.iter().position(|tab| tab.key == key);
        if !existing.is_some_and(|index| tabs[index].folder_trail().is_some()) {
            let id = self.file_generation.get().wrapping_add(1);
            self.file_generation.set(id);
            let tab = Rc::new(OpenedFile {
                key: key.clone(),
                id,
                line: None,
                from_markdown_link: false,
                body: Loading::Ready(Rc::new(PaneContent::Folder(PathBuf::new()))),
            });
            if let Some(index) = existing {
                tabs[index] = tab;
            } else {
                tabs.push(tab);
            }
            self.preview_scrolls
                .borrow_mut()
                .insert(key.clone(), FileViewport::default());
            self.opened.set(tabs);
        }
        self.select_file(key);
    }

    pub fn open_path(
        &self,
        root: PathBuf,
        thread: Option<uuid::Uuid>,
        path: PathBuf,
        line: Option<usize>,
    ) {
        self.open_path_with_origin(root, thread, path, line, false);
    }

    fn open_path_with_origin(
        &self,
        root: PathBuf,
        thread: Option<uuid::Uuid>,
        path: PathBuf,
        line: Option<usize>,
        from_markdown_link: bool,
    ) {
        if let (Some(layout), Some(thread)) = (&self.panel_layout, thread) {
            layout.show(&crate::right_panel_layout::Scope {
                root: root.clone(),
                thread,
            });
        }
        let key = FileKey { root, thread, path };
        let standalone = self
            .opened
            .get()
            .iter()
            .find(|tab| {
                tab.key.in_scope(&key.root, thread)
                    && tab.key.path.as_os_str().is_empty()
                    && tab.folder_trail().is_some()
            })
            .map(|tab| tab.key.clone());
        if let Some(standalone) = standalone {
            self.close_file(&standalone);
        }
        self.select_file(key.clone());
        let mut tabs = self.opened.get();
        let existing = tabs.iter().position(|file| file.key == key);
        if line.is_none() && existing.is_some_and(|at| !matches!(tabs[at].body, Loading::Failed(_)))
        {
            if let Some(view) = self.preview_scrolls.borrow().get(&key) {
                view.content_focus.request_focus();
            }
            return;
        }
        self.large_files.borrow_mut().remove(&key);
        let id = self.file_generation.get().wrapping_add(1);
        self.file_generation.set(id);
        let offset = line.map_or(0.0, |line| line.saturating_sub(3) as f32 * 20.0);
        if from_markdown_link
            && let Some(line) = line
            && let Some(editor) = self
                .editors
                .borrow()
                .get(&(key.root.clone(), key.path.clone()))
        {
            editor.place_cursor_at_line(line);
        }
        let content_focus = FocusNode::new();
        content_focus.request_focus();
        self.preview_scrolls.borrow_mut().insert(
            key.clone(),
            FileViewport {
                scroll: ScrollController::new().with_initial_scroll_offset(offset),
                content_focus,
                markdown_selection: Default::default(),
                breadcrumb_menus: Default::default(),
                reveal_positioned: Default::default(),
            },
        );
        let tab = Rc::new(OpenedFile {
            key: key.clone(),
            id,
            line,
            from_markdown_link,
            body: Loading::Pending,
        });
        if let Some(at) = existing {
            tabs[at] = tab;
        } else {
            tabs.push(tab);
        }
        self.opened.set(tabs);
        self.pending_file
            .borrow_mut()
            .push(PendingFile { id, key, line });
    }

    fn count_scope_before(tabs: &[Rc<OpenedFile>], global_index: usize, key: &FileKey) -> usize {
        tabs[..global_index]
            .iter()
            .filter(|tab| tab.key.in_scope(&key.root, key.thread))
            .count()
    }

    fn remove_diff_position_file(&self, tabs: &[Rc<OpenedFile>], index: usize, key: &FileKey) {
        if let (Some(review), Some(thread)) = (&self.mixed_review, key.thread) {
            review.removed_file_tab(
                thread,
                &key.root,
                Self::count_scope_before(tabs, index, key),
            );
        }
    }

    fn navigate_folder(&self, source: &FileKey, destination: PathBuf, old_trail: &Path) {
        // Only route known ancestors inside the same descriptor-backed workspace.
        if destination
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
            || !old_trail.starts_with(&destination)
        {
            return;
        }
        if destination == old_trail {
            self.open_path(source.root.clone(), source.thread, destination, None);
            return;
        }
        let destination = FileKey {
            root: source.root.clone(),
            thread: source.thread,
            path: destination,
        };
        if &destination == source {
            return;
        }
        let mut tabs = self.opened.get();
        let Some(mut index) = tabs.iter().position(|tab| tab.key == *source) else {
            return;
        };
        let existing = tabs.iter().any(|tab| tab.key == destination);
        let keep_source = tabs[index].folder_trail().is_none();
        let inherited_left_slot = !keep_source
            && !existing
            && self
                .mixed_review
                .as_ref()
                .zip(source.thread)
                .is_some_and(|(review, thread)| {
                    review
                        .mixed_tab_position(thread, &source.root)
                        .is_some_and(|(_, pos)| {
                            Self::count_scope_before(&tabs, index, source) < pos
                        })
                });
        if !keep_source {
            self.remove_diff_position_file(&tabs, index, source);
            tabs.remove(index);
            self.preview_scrolls.borrow_mut().remove(source);
        } else {
            index += 1;
        }
        if !existing {
            if !destination.path.as_os_str().is_empty()
                && let Some(root_index) = tabs.iter().position(|tab| {
                    tab.key.in_scope(&source.root, source.thread)
                        && tab.key.path.as_os_str().is_empty()
                        && tab.folder_trail().is_some()
                })
            {
                self.remove_diff_position_file(&tabs, root_index, source);
                let root = tabs.remove(root_index);
                self.preview_scrolls.borrow_mut().remove(&root.key);
                if root_index < index {
                    index -= 1;
                }
            }
            let id = self.file_generation.get().wrapping_add(1);
            self.file_generation.set(id);
            let trail = retained_local_breadcrumb_trail(old_trail, &destination.path);
            if let (Some(review), Some(thread)) = (&self.mixed_review, source.thread) {
                review.inserted_file_tab(
                    thread,
                    &source.root,
                    Self::count_scope_before(&tabs, index, source),
                    inherited_left_slot,
                );
            }
            tabs.insert(
                index,
                Rc::new(OpenedFile {
                    key: destination.clone(),
                    id,
                    line: None,
                    from_markdown_link: false,
                    body: Loading::Ready(Rc::new(PaneContent::Folder(trail.to_owned()))),
                }),
            );
            self.preview_scrolls
                .borrow_mut()
                .insert(destination.clone(), FileViewport::default());
        }
        self.opened.set(tabs);
        self.select_file(destination);
    }

    fn workspace_explorer(&self, root: &Path) -> crate::file_explorer::Explorer {
        self.explorers
            .borrow_mut()
            .entry(root.to_owned())
            .or_insert_with(|| {
                crate::file_explorer::Explorer::new(root.to_owned(), self.explorer_profile.clone())
            })
            .clone()
    }

    fn select_file(&self, key: FileKey) {
        if let Some(thread) = key.thread {
            self.deactivate_terminal(&key.root, thread);
        }
        let mut selected = self.selected_files.get();
        if let Some(previous) = selected
            .iter()
            .find(|previous| previous.in_scope(&key.root, key.thread) && previous.path != key.path)
            && let Some(editor) = self
                .editors
                .borrow()
                .get(&(previous.root.clone(), previous.path.clone()))
        {
            editor.flush();
        }
        let explorer = self.workspace_explorer(&key.root);
        let folder = self
            .opened
            .get()
            .iter()
            .any(|tab| tab.key == key && tab.folder_trail().is_some());
        if folder {
            explorer.reveal_folder(&key.path);
        } else {
            explorer.reveal(&key.path);
        }
        selected.retain(|previous| !previous.in_scope(&key.root, key.thread));
        let key_thread = key.thread;
        let key_root = key.root.clone();
        selected.push(key);
        self.selected_files.set(selected);
        if let Some(review) = &self.mixed_review
            && let Some(thread) = key_thread
        {
            review.switch_mixed_tab(thread, &key_root, false);
        }
    }

    /// Match the active right-surface close button, rather than closing
    /// hidden tabs or a file selected in another thread/project.
    pub fn close_selected(&self, root: &Path, thread: Option<uuid::Uuid>) -> bool {
        let Some(file) = self
            .selected_files
            .get()
            .into_iter()
            .find(|file| file.in_scope(root, thread))
        else {
            return false;
        };
        if !self.opened.get().iter().any(|tab| tab.key == file) {
            return false;
        }
        self.close_file(&file);
        true
    }

    /// Opens the menu that adds a surface to the panel.
    pub fn open_add_menu(&self, root: &Path, thread: uuid::Uuid) {
        let launcher = self.launcher_for(root, thread);
        if !launcher.menu.is_open() {
            launcher.menu.open(None);
            launcher.popup.request_focus();
        }
    }

    /// Brings back the file of this thread that was closed last.
    pub fn reopen_closed(&self, root: &Path, thread: Option<uuid::Uuid>) -> bool {
        let file = {
            let mut closed = self.closed.borrow_mut();
            let Some(at) = closed.iter().rposition(|file| file.in_scope(root, thread)) else {
                return false;
            };
            closed.remove(at)
        };
        self.open_path(file.root, file.thread, file.path, None);
        true
    }

    fn close_file(&self, key: &FileKey) {
        {
            let mut closed = self.closed.borrow_mut();
            closed.retain(|file| file != key);
            closed.push(key.clone());
            // T3's closedViewStore keeps this many too.
            if closed.len() > 20 {
                closed.remove(0);
            }
        }
        self.large_files.borrow_mut().remove(key);
        let mut tabs = self.opened.get();
        let Some(index) = tabs.iter().position(|file| &file.key == key) else {
            return;
        };
        let scoped_index = Self::count_scope_before(&tabs, index, key);
        let diff = self
            .mixed_review
            .as_ref()
            .zip(key.thread)
            .and_then(|(review, thread)| {
                review
                    .mixed_tab_position(thread, &key.root)
                    .map(|(active, pos)| (review, thread, active, pos))
            });
        if let (Some(panel), Some(thread)) = (&self.terminals, key.thread) {
            let position =
                scoped_index + usize::from(diff.is_some_and(|(_, _, _, pos)| pos <= scoped_index));
            panel.remove_neighbor(
                &crate::right_panel_layout::Scope {
                    root: key.root.clone(),
                    thread,
                },
                position,
            );
        }
        let scoped_len = tabs
            .iter()
            .filter(|tab| tab.key.in_scope(&key.root, key.thread))
            .count();
        let diff_neighbour = diff.is_some_and(|(_, _, active, pos)| {
            !active
                && (pos == scoped_index + 1
                    || (pos == scoped_index && scoped_index + 1 == scoped_len))
        });
        self.remove_diff_position_file(&tabs, index, key);
        tabs.remove(index);
        // T3 closeSurface keeps the old scoped slot if possible; if the
        // closed tab was last it falls back to the nearest preceding tab.
        let next = tabs[index..]
            .iter()
            .chain(tabs[..index].iter().rev())
            .find(|file| file.key.in_scope(&key.root, key.thread))
            .map(|file| file.key.clone());
        let mut selected = self.selected_files.get();
        let was_active = selected.iter().any(|file| file == key);
        selected.retain(|file| file != key);
        if was_active {
            if diff_neighbour && let Some((review, thread, _, _)) = diff {
                review.switch_mixed_tab(thread, &key.root, true);
            }
            // Preserve a file fallback even while Diff is foreground.
            if let Some(next) = next {
                selected.push(next);
            }
        }
        self.pending_file
            .borrow_mut()
            .retain(|waiting| &waiting.key != key);
        self.preview_scrolls.borrow_mut().remove(key);
        let mut zoom = self.image_zoom.get();
        zoom.retain(|(old, _)| old != key);
        self.image_zoom.set(zoom);
        if !tabs
            .iter()
            .any(|tab| tab.key.root == key.root && tab.key.path == key.path)
            && let Some(editor) = self
                .editors
                .borrow()
                .get(&(key.root.clone(), key.path.clone()))
        {
            editor.flush();
        }
        if !tabs
            .iter()
            .any(|tab| tab.key.in_scope(&key.root, key.thread))
        {
            self.panel_resize.cancel();
            self.explorer_resize.cancel();
            if let Some(review) = &self.mixed_review
                && let Some(thread) = key.thread
            {
                review.switch_mixed_tab(thread, &key.root, true);
            }
        }
        self.opened.set(tabs);
        self.selected_files.set(selected);
    }

    fn save_widths(&self, widths: butler::profile::FilePaneWidths) {
        if let Some(profile) = self.explorer_profile.as_ref()
            && let Err(error) = profile.save_file_pane_widths(&widths)
        {
            eprintln!("Could not save file pane width: {error}");
        }
        self.widths.set(widths);
    }

    pub(crate) fn with_mixed_review(mut self, review: crate::diff_panel::Pane) -> Self {
        self.mixed_review = Some(review);
        self
    }

    pub(crate) fn close_mixed_diff(&self, root: &Path, thread: uuid::Uuid) -> bool {
        let Some(review) = &self.mixed_review else {
            return false;
        };
        let Some((active, position)) = review.mixed_tab_position(thread, root) else {
            return false;
        };
        let tabs: Vec<_> = self
            .opened
            .get()
            .into_iter()
            .filter(|tab| tab.key.in_scope(root, Some(thread)))
            .collect();
        if !review.close_for(thread, root) {
            return false;
        }
        let active = if let Some(panel) = &self.terminals {
            let scope = crate::right_panel_layout::Scope {
                root: root.to_owned(),
                thread,
            };
            panel.remove_neighbor(&scope, position);
            active && !panel.is_active(&scope)
        } else {
            active
        };
        if active && let Some(next) = tabs.get(position).or_else(|| tabs.last()) {
            self.select_file(next.key.clone());
        }
        true
    }

    fn open_mixed_diff(&self, root: PathBuf, thread: uuid::Uuid) {
        self.deactivate_terminal(&root, thread);
        if let Some(review) = &self.mixed_review {
            let count = self
                .opened
                .get()
                .iter()
                .filter(|tab| tab.key.in_scope(&root, Some(thread)))
                .count();
            review.open_from_file_tabs(thread, root, count);
        }
    }

    fn deactivate_terminal(&self, root: &Path, thread: uuid::Uuid) {
        if let Some(terminals) = &self.terminals {
            terminals.deactivate(&crate::right_panel_layout::Scope {
                root: root.to_owned(),
                thread,
            });
        }
    }

    pub fn open_terminal_surface(&self, scope: crate::right_panel_layout::Scope) -> bool {
        let Some(panel) = &self.terminals else {
            return false;
        };
        let count = self
            .opened
            .get()
            .iter()
            .filter(|tab| tab.key.in_scope(&scope.root, Some(scope.thread)))
            .count()
            + usize::from(self.mixed_review.as_ref().is_some_and(|review| {
                review
                    .mixed_tab_position(scope.thread, &scope.root)
                    .is_some()
            }));
        if panel.open_after(scope.clone(), count).is_err() {
            return false;
        }
        if let Some(layout) = &self.panel_layout {
            layout.show(&scope);
        }
        true
    }

    pub fn close_terminal_surface(&self, scope: &crate::right_panel_layout::Scope, key: u64) {
        enum Neighbor {
            File(FileKey),
            Diff,
            Terminal(u64),
        }
        let Some(panel) = &self.terminals else { return };
        let mut entries = panel.tabs(scope);
        if !entries
            .iter()
            .any(|(id, _, _, active)| *id == key && *active)
        {
            panel.close_tab(scope, key, None);
            return;
        }
        let mut order: Vec<_> = self
            .opened
            .get()
            .iter()
            .filter(|tab| tab.key.in_scope(&scope.root, Some(scope.thread)))
            .map(|tab| Neighbor::File(tab.key.clone()))
            .collect();
        if let Some((_, slot)) = self
            .mixed_review
            .as_ref()
            .and_then(|review| review.mixed_tab_position(scope.thread, &scope.root))
        {
            order.insert(slot.min(order.len()), Neighbor::Diff);
        }
        entries.sort_by_key(|(_, slot, _, _)| *slot);
        for (offset, (id, slot, _, _)) in entries.into_iter().enumerate() {
            order.insert((slot + offset).min(order.len()), Neighbor::Terminal(id));
        }
        let Some(index) = order
            .iter()
            .position(|tab| matches!(tab, Neighbor::Terminal(id) if *id == key))
        else {
            return;
        };
        order.remove(index);
        let next_index = index.min(order.len().saturating_sub(1));
        let next = order.into_iter().nth(next_index);
        let next_terminal = match next.as_ref() {
            Some(Neighbor::Terminal(id)) => Some(*id),
            _ => None,
        };
        panel.close_tab(scope, key, next_terminal);
        match next {
            Some(Neighbor::File(key)) => self.select_file(key),
            Some(Neighbor::Diff) => {
                if let Some(review) = &self.mixed_review {
                    review.switch_mixed_tab(scope.thread, &scope.root, true);
                }
            }
            _ => {}
        }
    }

    pub fn terminal_title(&self, root: &Path, thread: uuid::Uuid) -> Widget {
        let tabs = self
            .opened
            .get()
            .into_iter()
            .filter(|file| file.key.in_scope(root, Some(thread)))
            .collect::<Vec<_>>();
        self.file_tabs_strip(root, Some(thread), &tabs, None).0
    }

    pub(crate) fn mixed_review_title(&self, root: &Path, thread: uuid::Uuid) -> Option<Widget> {
        if self.mixed_review.as_ref()?.mixed_tab_in(thread, root) != Some(true) {
            return None;
        }
        let tabs = self
            .opened
            .get()
            .into_iter()
            .filter(|file| file.key.in_scope(root, Some(thread)))
            .collect::<Vec<_>>();
        Some(self.file_tabs_strip(root, Some(thread), &tabs, None).0)
    }

    pub fn panel_shell(
        &self,
        root: &Path,
        project: &str,
        thread: Option<uuid::Uuid>,
        viewport: f32,
        sidebar: bool,
        draft: Option<crate::composer_drafts::Editor>,
        presentation: Option<crate::right_panel_layout::Control>,
    ) -> Option<Widget> {
        let scope = (root.to_owned(), thread);
        let bounds = Bounds::panel(viewport, sidebar);
        let ordinary = {
            let widths = self.widths.get();
            // The width last chosen in this project is where the next thread starts.
            bounds.choose(
                widths
                    .get_panel(root, thread)
                    .or_else(|| widths.get_panel(root, None)),
            )
        };
        let ordinary = self.panel_resize.width(&scope, ordinary, bounds);
        let maximized = presentation
            .as_ref()
            .is_some_and(|control| control.maximized());
        let width = presentation
            .as_ref()
            .map_or(ordinary, |control| control.width(ordinary));
        // Pinned T3 PreviewPanelShell inline mode has a real 1px left
        // border. Its width includes the border; the child is width - 1.
        let panel = self.panel(
            root,
            project,
            thread,
            width - 1.0,
            draft,
            presentation.as_ref(),
        )?;
        let panel: Widget = Row::new([
            Widget::from(Container::new().width(1.0).color(rule_color())),
            Expanded::new(panel).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into();
        // Keep the same retained panel subtree in both modes. Only its
        // outer width and the workspace splitter change. The nested
        // explorer and file editor own their independent state.
        let mut layers = vec![panel];
        if !maximized {
            let saved = self.clone();
            let handle = self.panel_resize.widget(
                scope,
                "Resize file panel",
                width,
                bounds,
                move |(root, thread), width| {
                    let mut sizes = saved.widths.get();
                    sizes.set_panel(root.clone(), None, width);
                    sizes.set_panel(root, thread, width);
                    saved.save_widths(sizes);
                },
            );
            layers.push(
                Positioned::new(handle)
                    .left(0.0)
                    .top(0.0)
                    .bottom(0.0)
                    .into(),
            );
        }
        Some(
            Container::new()
                .width(width)
                .child(Stack::new(layers).fit(incular::widgets::StackFit::Expand))
                .into(),
        )
    }

    fn project_markdown(&self, file_id: u64, source: &str) -> Preview {
        let mut cache = self.markdown_projection.borrow_mut();
        if let Some(projection) = cache.as_ref()
            && projection.file_id == file_id
            && projection.source == source
        {
            return projection.shown.clone();
        }
        let shown = match butler::file_markdown_source::preview_blocks(source) {
            Some(blocks) => Preview::Blocks(Rc::new(blocks)),
            None => Preview::Page(butler::file_markdown_source::mask_frontmatter(source).into()),
        };
        *cache = Some(MarkdownProjection {
            file_id,
            source: source.to_owned(),
            shown: shown.clone(),
        });
        shown
    }

    fn file_tabs_strip(
        &self,
        root: &Path,
        thread: Option<uuid::Uuid>,
        tabs: &[Rc<OpenedFile>],
        selected: Option<&FileKey>,
    ) -> (Widget, bool) {
        self.drag_measurement
            .borrow_mut()
            .build((root.to_owned(), thread));
        let draggable = tabs.len()
            + usize::from(thread.is_some_and(|id| {
                self.mixed_review
                    .as_ref()
                    .is_some_and(|review| review.mixed_tab_position(id, root).is_some())
            }))
            > 1;
        let mut chrome = Vec::new();
        let mut tab_buttons = tabs
            .iter()
            .map(|file| {
                let key = file.key.clone();
                let name = key
                    .path
                    .file_name()
                    .map_or_else(|| "Files".into(), |name| name.to_string_lossy());
                let folder = file.folder_trail().is_some();
                let semantic = if folder {
                    if key.path.as_os_str().is_empty() {
                        "Show files".to_owned()
                    } else {
                        format!("Show folder: {}", key.path.display())
                    }
                } else {
                    format!("Show file: {}", key.path.display())
                };
                let active = selected == Some(&key);
                let close_key = key.clone();
                let root_files_tab = key.path.as_os_str().is_empty()
                    && file
                        .folder_trail()
                        .is_some_and(|trail| trail.as_os_str().is_empty());
                let foreground = if active { ink_color() } else { muted_color() };
                let graphic = if root_files_tab {
                    icon("files", 12.0, foreground)
                } else if folder {
                    icon("folder-tree", 12.0, foreground)
                } else {
                    file_preview_tab_icon(&key.path, 12.0, foreground)
                };
                let close = if root_files_tab {
                    "Close Files".to_owned()
                } else if folder {
                    format!("Close folder tab: {}", key.path.display())
                } else {
                    format!("Close file tab: {}", key.path.display())
                };
                let container = if root_files_tab {
                    "Files tab".to_owned()
                } else {
                    format!("{} tab", name)
                };
                let caption = name.into_owned();
                let labels = (caption.clone(), semantic, close, container);
                let tab = self.file_surface_tab(key, active, labels, graphic.clone());
                let target = TabMenuTarget::File {
                    key: close_key,
                    copy_path: !folder,
                };
                let child = self.tab_menu(target.clone(), tab);
                let mut measured = self.drag_measurement.borrow_mut();
                let child = measured.tab(target, child, self, draggable);
                chrome.push(TabDragChrome {
                    key: *measured.ordered.last().expect("tab registered"),
                    caption,
                    active,
                    icon: graphic,
                });
                child
            })
            .collect::<Vec<Widget>>();
        if let Some(thread) = thread {
            if let Some(review) = self.mixed_review.as_ref()
                && let Some((active, index)) = review.mixed_tab_position(thread, root)
            {
                let review = review.clone();
                let path = root.to_owned();
                let close = self.clone();
                let close_path = path.clone();
                let tab_focus = self.clone();
                let active = active
                    && !self.terminals.as_ref().is_some_and(|panel| {
                        panel.is_active(&crate::right_panel_layout::Scope {
                            root: root.to_owned(),
                            thread,
                        })
                    });
                let tab = Self::panel_surface_tab(
                    active,
                    (
                        "Diff".into(),
                        "Show Diff tab".into(),
                        "Close Diff tab".into(),
                        "Diff tab".into(),
                    ),
                    icon(
                        "file-diff",
                        12.0,
                        if active { ink_color() } else { muted_color() },
                    ),
                    move || {
                        tab_focus.leave_add_trigger(&path, Some(thread));
                        tab_focus.deactivate_terminal(&path, thread);
                        review.switch_mixed_tab(thread, &path, true);
                    },
                    move || {
                        close.close_mixed_diff(&close_path, thread);
                    },
                );
                let target = TabMenuTarget::Diff {
                    root: root.to_owned(),
                    thread,
                };
                let child = self.tab_menu(target.clone(), tab);
                let index = index.min(tab_buttons.len());
                let child = {
                    let mut measured = self.drag_measurement.borrow_mut();
                    let child = measured.tab(target, child, self, draggable);
                    let key = measured.ordered.pop().unwrap();
                    measured.ordered.insert(index, key);
                    chrome.push(TabDragChrome {
                        key,
                        caption: "Diff".to_owned(),
                        active,
                        icon: icon(
                            "file-diff",
                            12.0,
                            if active { ink_color() } else { muted_color() },
                        ),
                    });
                    child
                };
                tab_buttons.insert(index, child);
            }
            if let Some(panel) = &self.terminals {
                let scope = crate::right_panel_layout::Scope {
                    root: root.to_owned(),
                    thread,
                };
                let mut terminal_tabs = panel.tabs(&scope);
                terminal_tabs.sort_by_key(|(_, slot, _, _)| *slot);
                for (offset, (key, slot, caption, focused)) in terminal_tabs.into_iter().enumerate()
                {
                    let activate = panel.clone();
                    let close = panel.clone();
                    let select_scope = scope.clone();
                    let close_scope = scope.clone();
                    let tab = Self::panel_surface_tab(
                        focused,
                        (
                            caption.clone(),
                            format!("Show {caption}"),
                            format!("Close {caption}"),
                            format!("{caption} tab"),
                        ),
                        icon(
                            "square-terminal",
                            12.0,
                            if focused { ink_color() } else { muted_color() },
                        ),
                        move || {
                            activate.show_tab(&select_scope, key);
                        },
                        move || {
                            close.request_close_tab(&close_scope, key);
                        },
                    );
                    tab_buttons.insert((slot + offset).min(tab_buttons.len()), tab);
                }
            }
            tab_buttons.push(self.add_panel_surface(root.to_owned(), thread));
        }
        let has_root_files_tab = tabs.iter().any(|tab| {
            tab.key.path.as_os_str().is_empty()
                && tab
                    .folder_trail()
                    .is_some_and(|trail| trail.as_os_str().is_empty())
        });
        let tab_row = Row::new(tab_buttons)
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center);
        // The 24px tabs sit in the middle of the 40px toolbar, without changing
        // the toolbar's controls or the horizontal scroll.
        let tab_row = Padding::new(EdgeInsets::only(0.0, 8.0, 0.0, 0.0), tab_row);
        let tabs = incular::widgets::ScrollConfiguration::new(
            SingleChildScrollView::new(tab_row)
                .scroll_direction(Axis::Horizontal)
                .controller(self.drag_measurement.borrow().scroll.clone()),
        )
        .behavior(incular::widgets::ScrollBehavior::new().scrollbars(false));
        let tabs: Widget = tabs.into();
        let drag = self.drag_measurement.borrow();
        let tabs = tabs.with_key(drag.clip);
        if !draggable {
            return (tabs, has_root_files_tab);
        }
        let active = drag.active.clone();
        let scroll = drag.scroll.clone();
        let scope = drag.clip;
        drop(drag);
        let lift: Widget = Builder::new(move |_| {
            let Some(drag) = active.get().filter(|drag| drag.owner == scope) else {
                return SizedBox::new().into();
            };
            let Some(chrome) = chrome.iter().find(|tab| tab.key == drag.keys[drag.from]) else {
                return SizedBox::new().into();
            };
            let geometry = drag.geometry.at_scroll(scroll.offset());
            let mut bounds = geometry.tabs[drag.from];
            bounds.origin.x += drag.preview.active_shift;
            let hover = bounds.contains(drag.last_point);
            let visual: Widget =
                incular::widgets::ExcludeSemantics::new(IgnorePointer::new(chrome.paint(hover)))
                    .into();
            Stack::new([Positioned::new(visual)
                .left(bounds.origin.x - geometry.clip.origin.x)
                .top(bounds.origin.y - geometry.clip.origin.y)
                .width(bounds.size.width)
                .height(bounds.size.height)])
            .fit(incular::widgets::StackFit::Expand)
            .into()
        })
        .into();
        (
            Stack::new([tabs, Positioned::fill(lift).into()])
                .fit(incular::widgets::StackFit::Passthrough)
                .into(),
            has_root_files_tab,
        )
    }

    pub fn panel(
        &self,
        root: &Path,
        project: &str,
        thread: Option<uuid::Uuid>,
        width: f32,
        draft: Option<crate::composer_drafts::Editor>,
        presentation: Option<&crate::right_panel_layout::Control>,
    ) -> Option<Widget> {
        let selected = self
            .selected_files
            .get()
            .into_iter()
            .find(|file| file.in_scope(root, thread))?;
        let tabs = self
            .opened
            .get()
            .into_iter()
            .filter(|file| file.key.in_scope(root, thread))
            .collect::<Vec<_>>();
        let active = tabs.iter().find(|file| file.key == selected)?.clone();
        let location = active.key.path.to_string_lossy().into_owned();
        let folder = active.folder_trail().is_some();
        let trail = active.folder_trail().unwrap_or(&active.key.path).to_owned();
        // T3's root Files surface has no preview path: the explorer
        // fills the split immediately below its tab bar. A root reached
        // through a file breadcrumb still retains the descendant trail.
        let launcher_root =
            folder && active.key.path.as_os_str().is_empty() && trail.as_os_str().is_empty();
        let state = self.clone();
        let close_key = active.key.clone();
        let close = Button::with_child("Close file preview", icon("x", 14.0, muted_color()))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || state.close_file(&close_key));
        let (tabs, has_root_files_tab) = self.file_tabs_strip(root, thread, &tabs, Some(&selected));
        let mut title_controls = vec![Widget::from(Expanded::new(tabs))];
        if let Some(presentation) = presentation {
            title_controls.push(presentation.widget());
        }
        if !launcher_root {
            title_controls.push(close.into());
        }
        let tab = Container::new()
            .height(40.0)
            .color(page_color())
            .padding(EdgeInsets::only(
                if has_root_files_tab { 8.0 } else { 10.0 },
                0.0,
                6.0,
                0.0,
            ))
            .child(
                Row::new(title_controls)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let visible = self.show_explorer.get();
        let toggle_explorer = self.show_explorer.clone();
        let explorer_profile = self.explorer_profile.clone();
        let explorer_resize = self.explorer_resize.clone();
        let trail_menus = self
            .preview_scrolls
            .borrow()
            .get(&active.key)
            .map(|view| view.breadcrumb_menus.clone())
            .unwrap_or_default();
        let trail_explorer = self.explorers.borrow().get(root).cloned();
        let trail_files = self.clone();
        let trail_root = root.to_path_buf();
        let folder_state = self.clone();
        let folder_source = active.key.clone();
        let folder_trail = trail.clone();
        let breadcrumb_path = file_breadcrumbs(
            project,
            &location,
            &trail.to_string_lossy(),
            trail_menus,
            trail_explorer,
            Rc::new(move |path| trail_files.open_path(trail_root.clone(), thread, path, None)),
            Rc::new(move |path| folder_state.navigate_folder(&folder_source, path, &folder_trail)),
        );
        let wrap = self
            .wrap_overrides
            .get()
            .iter()
            .find_map(|(path, value)| (path == root).then_some(*value))
            .unwrap_or(true);
        let wrap_updates = self.wrap_overrides.clone();
        let wrap_root = root.to_owned();
        let opened_text_is_editable = matches!(
            &active.body,
            Loading::Ready(content) if matches!(content.as_ref(), PaneContent::Text(preview)
                if !preview.truncated)
        );
        let has_text = opened_text_is_editable
            && self
                .editors
                .borrow()
                .contains_key(&(active.key.root.clone(), active.key.path.clone()));
        let is_large = matches!(&active.body, Loading::Ready(content)
            if matches!(content.as_ref(), PaneContent::Large(_) | PaneContent::LargePrefix(_)));
        let markdown = match &active.body {
            Loading::Ready(content) => match content.as_ref() {
                PaneContent::Text(preview) if !preview.truncated => preview
                    .markdown
                    .as_ref()
                    .filter(|source| source.len() <= MARKDOWN_LIMIT)
                    .map(|source| {
                        let draft = self
                            .editors
                            .borrow()
                            .get(&(active.key.root.clone(), active.key.path.clone()))
                            .map(crate::file_editor::Editor::markdown_source);
                        self.project_markdown(active.id, draft.as_deref().unwrap_or(source))
                    }),
                _ => None,
            },
            _ => None,
        };
        let rendered = markdown.is_some()
            && self.render_markdown.get()
            && (active.line.is_none() || self.handled_markdown_reveal.get() == Some(active.id));
        let render_button = if markdown.is_some() {
            let preference = self.render_markdown.clone();
            let handled = self.handled_markdown_reveal.clone();
            let profile = self.explorer_profile.clone();
            let id = active.id;
            Some(Widget::from(
                Button::with_child(
                    if rendered {
                        "Show markdown source"
                    } else {
                        "Show rendered markdown"
                    },
                    icon(
                        if rendered { "code-xml" } else { "eye" },
                        14.0,
                        muted_color(),
                    ),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 28.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if rendered {
                            crate::theme::rgba(244, 244, 245, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                )
                .on_click(move || {
                    preference.set(!rendered);
                    handled.set((!rendered).then_some(id));
                    if let Some(profile) = &profile
                        && let Err(error) = profile.save_rendered_file_markdown(!rendered)
                    {
                        eprintln!("Could not save rendered Markdown preference: {error}");
                    }
                }),
            ))
        } else {
            None
        };
        let wrap_button: Widget = if (has_text && !rendered) || is_large {
            Button::with_child(
                if wrap {
                    "Disable word wrap"
                } else {
                    "Enable word wrap"
                },
                icon("text-wrap", 14.0, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if wrap {
                        crate::theme::rgba(244, 244, 245, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                let mut settings = wrap_updates.get();
                settings.retain(|(root, _)| root != &wrap_root);
                settings.push((wrap_root.clone(), !wrap));
                wrap_updates.set(settings);
            })
            .into()
        } else {
            SizedBox::new().width(0.0).height(0.0).into()
        };
        let breadcrumb = Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(12.0, 0.0))
            .child(
                Row::new(
                    Vec::<Option<Widget>>::from([
                        Some(Expanded::new(breadcrumb_path).into()),
                        render_button,
                        Some(wrap_button),
                        if folder {
                            None
                        } else {
                            Some(
                                Button::with_child(
                                    if visible {
                                        "Hide file explorer"
                                    } else {
                                        "Show file explorer"
                                    },
                                    icon("folder-tree", 14.0, muted_color()),
                                )
                                .style(
                                    ButtonStyle::new()
                                        .variant(ButtonVariant::Ghost)
                                        .fixed_size(Size::new(28.0, 28.0))
                                        .padding(EdgeInsets::ZERO)
                                        .background(if visible {
                                            crate::theme::rgba(244, 244, 245, 255)
                                        } else {
                                            Color::TRANSPARENT
                                        }),
                                )
                                .on_click(move || {
                                    let shown = !toggle_explorer.get();
                                    if !shown {
                                        explorer_resize.cancel();
                                    }
                                    if let Some(profile) = explorer_profile.as_ref()
                                        && let Err(error) = profile.save_file_explorer_open(shown)
                                    {
                                        eprintln!("Could not save file explorer state: {error}");
                                    }
                                    toggle_explorer.set(shown);
                                })
                                .into(),
                            )
                        },
                    ])
                    .into_iter()
                    .flatten(),
                )
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let body = match &active.body {
            Loading::Pending => center_message("Loading file…"),
            Loading::Failed(reason) => center_message(reason.as_str()),
            Loading::Ready(content) => match content.as_ref() {
                PaneContent::Folder(_) => space(0.0),
                PaneContent::Picture(image) => self.picture(&active.key, image.clone()),
                PaneContent::LargePrefix(lines) => crate::large_file_pane::first_screen_view(
                    lines.clone(),
                    self.preview_scrolls
                        .borrow()
                        .get(&active.key)
                        .cloned()
                        .unwrap_or_default()
                        .scroll,
                ),
                PaneContent::Large(_) => {
                    let pane = self.large_files.borrow().get(&active.key).cloned();
                    pane.map_or_else(
                        || center_message("Loading file…"),
                        |pane| pane.view(active.line, wrap),
                    )
                }
                PaneContent::Text(_) if rendered => {
                    let editor = self
                        .editors
                        .borrow()
                        .get(&(active.key.root.clone(), active.key.path.clone()))
                        .cloned();
                    let toggle_task = editor.map(|editor| {
                        let expected = editor.markdown_source();
                        Rc::new(move |marker| editor.toggle_rendered_task(&expected, marker))
                            as crate::file_markdown_view::TaskToggle
                    });
                    let selection = self
                        .preview_scrolls
                        .borrow()
                        .get(&active.key)
                        .map(|view| view.markdown_selection.clone())
                        .unwrap_or_default();
                    let opened = self.clone();
                    let owner = active.key.root.clone();
                    let thread = active.key.thread;
                    let open = move |path, line| {
                        opened.open_path_with_origin(owner.clone(), thread, path, line, true);
                    };
                    match markdown.expect("a preview of this file") {
                        Preview::Blocks(blocks) => crate::file_markdown_view::view(
                            blocks,
                            toggle_task,
                            selection,
                            self.clipboard.clone(),
                            crate::file_markdown_view::LinkContext {
                                markdown_file: active.key.path.clone(),
                                open: Rc::new(move |target| open(target.path, target.line)),
                            },
                        ),
                        Preview::Page(source) => {
                            let files = crate::chat_markdown_view::FileLinks {
                                root: remote::real_folder(&active.key.root),
                                folder: active
                                    .key
                                    .path
                                    .parent()
                                    .map(Path::to_owned)
                                    .unwrap_or_default(),
                                open: Rc::new(open),
                                folders: Rc::default(),
                            };
                            crate::chat_markdown_view::document(
                                &source,
                                &crate::chat_markdown_view::Page {
                                    clipboard: &self.clipboard,
                                    files: Some(&files),
                                    tasks: toggle_task.as_ref(),
                                },
                            )
                        }
                    }
                }
                PaneContent::Text(_) if has_text => {
                    let editor = self
                        .editors
                        .borrow()
                        .get(&(active.key.root.clone(), active.key.path.clone()))
                        .cloned()
                        .expect("an eligible local editor");
                    let scroll = self
                        .preview_scrolls
                        .borrow()
                        .get(&active.key)
                        .cloned()
                        .unwrap_or_default();
                    editor.view(
                        &active.key.path.to_string_lossy(),
                        scroll.scroll,
                        active.line,
                        active.from_markdown_link,
                        wrap,
                        scroll.reveal_positioned,
                    )
                }
                PaneContent::Text(preview) if preview.lines.is_empty() => {
                    center_message("This file is empty.")
                }
                PaneContent::Text(preview) => {
                    let file = content.clone();
                    let lines = preview.lines.len();
                    let target = active.line;
                    let content = ListView::builder(lines, move |index| {
                        let PaneContent::Text(preview) = file.as_ref() else {
                            unreachable!()
                        };
                        crate::large_file_pane::numbered_row(
                            index + 1,
                            &preview.lines[index],
                            target == Some(index + 1),
                        )
                    })
                    .item_extent(20.0)
                    .controller(
                        self.preview_scrolls
                            .borrow()
                            .get(&active.key)
                            .cloned()
                            .unwrap_or_default()
                            .scroll,
                    );
                    if preview.truncated {
                        Column::new([
                            label(
                                "Showing the first 1 MiB",
                                12.0,
                                FontWeight::W500,
                                muted_color(),
                            ),
                            Expanded::new(content).into(),
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .into()
                    } else {
                        content.into()
                    }
                }
            },
        };
        let body = if let Some(viewport) = self.preview_scrolls.borrow().get(&active.key) {
            let content_focus = viewport.content_focus.clone();
            let check = content_focus.clone();
            let selected_line = active.line;
            let editor = (has_text && !rendered)
                .then(|| {
                    self.editors
                        .borrow()
                        .get(&(active.key.root.clone(), active.key.path.clone()))
                        .cloned()
                })
                .flatten();
            let semantic_focus = content_focus.clone();
            let keyboard_pane = self.large_files.borrow().get(&active.key).cloned();
            let body: Widget = if is_large {
                let pointer_focus = content_focus.clone();
                let pointer_scroll = keyboard_pane.clone();
                incular::widgets::Listener::new(body)
                    .behavior(incular::widgets::HitTestBehavior::Translucent)
                    .on_pointer_down(move |press| {
                        if press.button == Some(incular::core::PRIMARY_POINTER_BUTTON) {
                            pointer_focus.request_focus();
                        }
                    })
                    .on_pointer_signal(move |event| {
                        if event.scroll_delta != Offset::ZERO
                            && let Some(pane) = &pointer_scroll
                        {
                            pane.cancel_deferred_end();
                        }
                    })
                    .into()
            } else {
                body
            };
            let focused = Widget::from(
                Focus::new(body)
                    .node(content_focus)
                    .include_semantics(is_large)
                    .skip_traversal(!is_large)
                    .on_key_event(move |_, event| {
                        if keyboard_pane
                            .as_ref()
                            .is_some_and(|pane| pane.keyboard_scroll(event))
                        {
                            KeyEventResult::Handled
                        } else {
                            KeyEventResult::Ignored
                        }
                    })
                    .on_focus_change(move |focused| {
                        if focused
                            && check.has_primary_focus()
                            && let Some(editor) = &editor
                        {
                            editor.focus_open_content(selected_line);
                        }
                    }),
            );
            if is_large {
                incular::widgets::Semantics::new(focused)
                    .container(true)
                    .explicit_child_nodes(true)
                    .focusable(true)
                    .label(active.key.path.display().to_string())
                    .on_focus(move || semantic_focus.request_focus())
                    .into()
            } else {
                focused
            }
        } else {
            body
        };
        let contents = if folder && let Some(explorer) = self.explorers.borrow().get(root).cloned()
        {
            let state = self.clone();
            let root = root.to_owned();
            let actions = crate::file_mentions::Actions::new(self.clipboard.clone(), draft.clone());
            explorer.view(project, &active.key.path, actions, move |path| {
                state.open_path(root.clone(), thread, path, None);
            })
        } else if visible && let Some(explorer) = self.explorers.borrow().get(root).cloned() {
            let state = self.clone();
            let root = root.to_owned();
            let bounds = Bounds::explorer(width);
            let ordinary = bounds.choose(self.widths.get().explorer);
            let explorer_width = self.explorer_resize.width(&(), ordinary, bounds);
            let saved = self.clone();
            let handle = self.explorer_resize.widget(
                (),
                "Resize file explorer",
                explorer_width,
                bounds,
                move |(), width| {
                    let mut sizes = saved.widths.get();
                    sizes.explorer = Some(width);
                    saved.save_widths(sizes);
                },
            );
            let actions = crate::file_mentions::Actions::new(self.clipboard.clone(), draft);
            let explorer_view = explorer.view(project, &active.key.path, actions, move |path| {
                state.open_path(root.clone(), thread, path, None);
            });
            let columns = Widget::from(
                Row::new(vec![
                    Widget::from(Expanded::new(body)),
                    Container::new()
                        .width(1.0)
                        .color(crate::theme::rgba(238, 238, 240, 255))
                        .into(),
                    Container::new()
                        .width(explorer_width - 1.0)
                        .child(explorer_view)
                        .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            );
            Stack::new(vec![
                columns,
                Positioned::new(handle)
                    .right(explorer_width - 4.0)
                    .top(0.0)
                    .bottom(0.0)
                    .into(),
            ])
            .fit(incular::widgets::StackFit::Expand)
            .into()
        } else {
            body
        };
        let mut rows = vec![tab.into()];
        if !launcher_root {
            rows.extend([breadcrumb.into(), space(12.0)]);
        }
        rows.push(Expanded::new(contents).into());
        Some(
            Container::new()
                .color(page_color())
                .child(Column::new(rows).cross_axis_alignment(CrossAxisAlignment::Stretch))
                .into(),
        )
    }

    fn launcher_for(&self, root: &Path, thread: uuid::Uuid) -> AddPanelLauncher {
        let scope = crate::right_panel_layout::Scope {
            root: root.to_owned(),
            thread,
        };
        let mut stored = self.add_launcher.borrow_mut();
        if let Some(launcher) = &*stored
            && launcher.scope == scope
        {
            return launcher.clone();
        }
        let launcher = AddPanelLauncher::new(scope);
        *stored = Some(launcher.clone());
        launcher
    }

    /// In the reference, activating an existing tab moves focus away
    /// from the Add button (a separate native button). Pointer release
    /// is routed by the tab sensor, so it must hand off that focus too.
    fn leave_add_trigger(&self, root: &Path, thread: Option<uuid::Uuid>) {
        let launcher = self.add_launcher.borrow().as_ref().cloned();
        if let Some(launcher) = launcher
            && Some(launcher.scope.thread) == thread
            && launcher.scope.root == root
            && launcher.trigger.has_primary_focus()
        {
            launcher.ring.set(false);
            launcher.trigger.unfocus();
        }
    }

    // Keep one launcher identity through the file and mixed Diff header
    // rebuilds. Async file/diff loads do not change the same tab scope.
    fn add_panel_surface(&self, root: PathBuf, thread: uuid::Uuid) -> Widget {
        let launcher = self.launcher_for(&root, thread);
        let controller = launcher.menu;
        let close = controller.clone();
        let for_trigger = controller.clone();
        let trigger_focus = launcher.trigger;
        let return_to_trigger = trigger_focus.clone();
        let ring = launcher.ring;
        let mark_restored_focus = ring.clone();
        let mark_trigger_focus = ring.clone();
        let show_trigger_focus = ring.clone();
        let popup_focus = launcher.popup;
        let focus_on_open = popup_focus.clone();
        let menu_by_key = controller.clone();
        let focus_by_key = popup_focus.clone();
        let state = self.clone();
        let show_disabled_diff = !remote::is_repository(&root);
        let open_diff = if show_disabled_diff {
            None
        } else {
            self.mixed_review.clone()
        };
        let glyph = Builder::new(move |_| {
            let ink = if show_trigger_focus.get() {
                crate::theme::rgba(27, 78, 216, 255)
            } else {
                Color::TRANSPARENT
            };
            Container::new()
                // The reference ring's painted outer bounds are 20 px,
                // inset inside the 24 px desktop Add control.
                .width(20.0)
                .height(20.0)
                .alignment(Alignment::CENTER)
                .decoration(
                    BoxDecoration::new()
                        .border(Border::new(2.0, ink))
                        .border_radius(BorderRadius::circular(6.0)),
                )
                .child(icon("plus", 14.0, muted_color()))
                .into()
        });
        let trigger = Button::with_child("Add panel surface", glyph.into())
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(24.0, 24.0))
                    // Pinned T3 ghost-muted is transparent when idle.
                    // The outer CSS --control-radius is 0.5rem (8px).
                    .background(Color::TRANSPARENT)
                    .border_radius(8.0)
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || {
                if for_trigger.is_open() {
                    for_trigger.close();
                } else {
                    for_trigger.open(None);
                    focus_on_open.request_focus();
                }
            });
        let trigger_focus_observer = trigger_focus.clone();
        let trigger = Focus::new(trigger)
            .node(trigger_focus.clone())
            .include_semantics(false)
            .skip_traversal(true)
            .on_focus_change(move |focused| {
                if !focused || !trigger_focus_observer.has_primary_focus() {
                    mark_trigger_focus.set(false);
                }
            })
            .on_key_event(move |focus, event| {
                if !focus.has_primary_focus()
                    || !event.state.is_down()
                    || event.is_composing
                    || event.modifiers.alt()
                    || event.modifiers.ctrl()
                    || event.modifiers.meta()
                    || !matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
                {
                    return KeyEventResult::Ignored;
                }
                menu_by_key.open(None);
                focus_by_key.request_focus();
                KeyEventResult::Handled
            });
        RawMenuAnchor::new(controller, move |_, bounds| {
            const WIDTH: f32 = 160.0;
            let height = (if show_disabled_diff || open_diff.is_some() {
                66.0
            } else {
                38.0
            }) + if state.terminals.is_some() { 28.0 } else { 0.0 };
            let x = bounds
                .anchor_rect
                .origin
                .x
                .clamp(4.0, (bounds.overlay_size.width - WIDTH - 4.0).max(4.0));
            let y = (bounds.anchor_rect.origin.y + bounds.anchor_rect.size.height + 6.0)
                .min((bounds.overlay_size.height - height - 4.0).max(4.0));
            let open = state.clone();
            let root = root.clone();
            let action_close = close.clone();
            let files_root = root.clone();
            let choose = Rc::new(move || {
                action_close.close();
                open.open_root_folder(files_root.clone(), thread);
            });
            let choose_by_button = choose.clone();
            let choose_diff: Option<Rc<dyn Fn()>> = open_diff.as_ref().map(|_| {
                let files = state.clone();
                let path = root.clone();
                let close = close.clone();
                Rc::new(move || {
                    close.close();
                    files.open_mixed_diff(path.clone(), thread);
                }) as Rc<dyn Fn()>
            });
            let row = |title: &'static str, shortcut: &'static str, glyph: &'static str| {
                Button::with_child(
                    title,
                    Row::new([
                        icon(glyph, 16.0, crate::theme::rgba(113, 113, 122, 204)),
                        Expanded::new(preview_label(
                            title,
                            14.0,
                            crate::theme::rgba(24, 24, 27, 255),
                        ))
                        .into(),
                        Text::new(shortcut)
                            .style(
                                crate::typography::interface()
                                    .font_size(12.0)
                                    .line_height_absolute(16.0)
                                    .font_weight(FontWeight::W500)
                                    .letter_spacing(1.2)
                                    .color(muted_color()),
                            )
                            .into(),
                    ])
                    .spacing(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(150.0, 28.0))
                        .padding(EdgeInsets::only(6.0, 0.0, 8.0, 0.0))
                        .border_radius(4.0)
                        .alignment(Alignment::CENTER_LEFT),
                )
            };
            let choose_terminal = state.terminals.as_ref().map(|_| {
                let close = close.clone();
                let state = state.clone();
                let scope = crate::right_panel_layout::Scope {
                    root: root.clone(),
                    thread,
                };
                Rc::new(move || {
                    if state.open_terminal_surface(scope.clone()) {
                        close.close();
                    }
                }) as Rc<dyn Fn()>
            });
            let mut rows: Vec<Widget> = Vec::new();
            if let Some(run) = &choose_terminal {
                let run = run.clone();
                rows.push(
                    row("Terminal", "T", "square-terminal")
                        .on_click(move || run())
                        .into(),
                );
            }
            let action = row("Files", "F", "files").on_click(move || choose_by_button());
            rows.push(action.into());
            if show_disabled_diff {
                let disabled = row("Diff", "D", "file-diff").enabled(false);
                rows.push(crate::right_panel_layout::unavailable_tooltip(
                    "Diff is only available for server threads in Git repositories.",
                    disabled.into(),
                ));
            } else if let Some(run) = &choose_diff {
                let run = run.clone();
                rows.push(row("Diff", "D", "file-diff").on_click(move || run()).into());
            }
            let action = Column::new(rows);
            let dismiss = close.clone();
            let trigger = return_to_trigger.clone();
            let restore_ring = mark_restored_focus.clone();
            let action = Focus::new(action)
                .node(popup_focus.clone())
                .include_semantics(false)
                .on_key_event(move |focus, event| {
                    if !event.state.is_down()
                        || event.is_composing
                        || event.modifiers.ctrl()
                        || event.modifiers.meta()
                        || event.modifiers.alt()
                    {
                        return KeyEventResult::Ignored;
                    }
                    match &event.key {
                        KeyboardKey::Character(key)
                            if crate::right_panel_layout::launcher_letter(
                                key,
                                event.code,
                                event.modifiers,
                            ) == Some('f') =>
                        {
                            choose();
                            restore_ring.set(true);
                            trigger.request_focus();
                            KeyEventResult::Handled
                        }
                        KeyboardKey::Character(key)
                            if choose_terminal.is_some()
                                && crate::right_panel_layout::launcher_letter(
                                    key,
                                    event.code,
                                    event.modifiers,
                                ) == Some('t') =>
                        {
                            choose_terminal.as_ref().unwrap()();
                            KeyEventResult::Handled
                        }
                        KeyboardKey::Character(key)
                            if choose_diff.is_some()
                                && crate::right_panel_layout::launcher_letter(
                                    key,
                                    event.code,
                                    event.modifiers,
                                ) == Some('d') =>
                        {
                            choose_diff.as_ref().unwrap()();
                            KeyEventResult::Handled
                        }
                        _ if matches!(
                            event.code,
                            Code::Enter | Code::NumpadEnter | Code::Space
                        ) && focus.has_primary_focus() =>
                        {
                            choose();
                            restore_ring.set(true);
                            trigger.request_focus();
                            KeyEventResult::Handled
                        }
                        KeyboardKey::Named(NamedKey::Escape) => {
                            dismiss.close();
                            restore_ring.set(true);
                            trigger.request_focus();
                            KeyEventResult::Handled
                        }
                        _ => KeyEventResult::Ignored,
                    }
                });
            let panel = Container::new()
                .width(WIDTH)
                .height(height)
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(255, 255, 255, 213))
                        .border(Border::new(1.0, crate::theme::rgba(24, 24, 27, 26)))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .padding(EdgeInsets::all(4.0))
                .child(action);
            // Shared T3 dropdown-glass tokens, applied to the panel only.
            use incular::rendering::{ColorFilter, ImageFilter};
            let glass = BackdropFilter::image_filter(
                ImageFilter::compose(
                    ImageFilter::color(ColorFilter::saturation(1.14)),
                    ImageFilter::blur(12.0, 12.0),
                ),
                panel,
            )
            .expect("supported dropdown backdrop effects");
            let panel = Container::new()
                .width(WIDTH)
                .height(height)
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
                .child(ClipRRect::new(8.0, glass));
            let outside = close.clone();
            let panel = TapRegion::new(panel)
                .group_id(bounds.tap_region_group_id.clone())
                .on_tap_outside(move |_| outside.close());
            Stack::new([Positioned::new(panel).left(x).top(y).width(WIDTH)]).into()
        })
        .child(trigger)
        .into()
    }

    fn run_file_tab_menu(&self, key: &FileKey, action: FileTabMenuAction) {
        let scoped: Vec<_> = self
            .opened
            .get()
            .into_iter()
            .filter(|tab| tab.key.in_scope(&key.root, key.thread))
            .map(|tab| tab.key.clone())
            .collect();
        let Some(index) = scoped.iter().position(|tab| tab == key) else {
            return;
        };
        let review = self
            .mixed_review
            .as_ref()
            .zip(key.thread)
            .and_then(|(review, thread)| {
                review
                    .mixed_tab_position(thread, &key.root)
                    .map(|(active, pos)| (review, thread, active, pos))
            });
        let close_review = || {
            if let Some((review, thread, _, _)) = review {
                review.close_for(thread, &key.root);
            }
        };
        use FileTabMenuAction::*;
        match action {
            CopyPath => self
                .clipboard
                .write(key.path.to_string_lossy().into_owned()),
            Close => self.close_file(key),
            CloseOthers if scoped.len() > 1 || review.is_some() => {
                self.select_file(key.clone());
                close_review();
                for tab in scoped.iter().filter(|tab| *tab != key) {
                    self.close_file(tab);
                }
            }
            CloseRight
                if index + 1 < scoped.len() || review.is_some_and(|(_, _, _, pos)| pos > index) =>
            {
                let removed = &scoped[index + 1..];
                let remove_diff = review.is_some_and(|(_, _, _, pos)| pos > index);
                let active_diff = review.is_some_and(|(_, _, active, _)| active);
                if (remove_diff && active_diff)
                    || (!active_diff
                        && self
                            .selected_files
                            .get()
                            .iter()
                            .any(|tab| removed.contains(tab)))
                {
                    self.select_file(key.clone());
                }
                if remove_diff {
                    close_review();
                }
                for tab in removed {
                    self.close_file(tab);
                }
            }
            CloseAll => {
                close_review();
                for tab in scoped.iter().rev() {
                    self.close_file(tab);
                }
            }
            _ => {}
        }
    }

    fn tab_menu_position(&self, target: &TabMenuTarget) -> Option<(usize, usize)> {
        let (root, thread) = match target {
            TabMenuTarget::File { key, .. } => (key.root.as_path(), key.thread),
            TabMenuTarget::Diff { root, thread } => (root.as_path(), Some(*thread)),
        };
        let files = self.opened.get();
        let scope: Vec<_> = files
            .iter()
            .filter(|tab| tab.key.in_scope(root, thread))
            .collect();
        let diff = self
            .mixed_review
            .as_ref()
            .zip(thread)
            .and_then(|(review, thread)| review.mixed_tab_position(thread, root));
        let total = scope.len() + usize::from(diff.is_some());
        let index = match target {
            TabMenuTarget::File { key, .. } => {
                let index = scope.iter().position(|tab| tab.key == *key)?;
                index + usize::from(diff.is_some_and(|(_, pos)| pos <= index))
            }
            TabMenuTarget::Diff { .. } => diff?.1,
        };
        Some((index, total))
    }
    fn drag_tab_rect(&self, key: incular::widgets::GlobalKey) -> Option<Rect> {
        let drag = self.drag_measurement.borrow();
        if drag.ordered.len() < 2 {
            return None;
        }
        let index = drag.ordered.iter().position(|item| *item == key)?;
        let measured = drag.published.lock().ok()?;
        let frame = measured
            .as_ref()
            .filter(|sample| sample.keys == drag.ordered)?;
        let mut bounds = *frame.tabs.get(index)?;
        bounds.origin.x += frame.scroll - drag.scroll.offset();
        Some(bounds)
    }
    pub(crate) fn measure_drag_strip(&self, cx: &incular::runtime::BuildContext) {
        self.drag_measurement.borrow_mut().request(cx);
    }
    pub(crate) fn cancel_tab_drag(&self) -> bool {
        let mut strip = self.drag_measurement.borrow_mut();
        strip.edge_tick.take();
        let active = strip.active.clone();
        let Some(drag) = active.get() else {
            return false;
        };
        let visible_owner = strip.ordered == drag.keys;
        active.set(None);
        visible_owner
    }
    fn drag_tab_event(
        &self,
        target: &TabMenuTarget,
        key: incular::widgets::GlobalKey,
        phase: crate::tab_drag::Phase,
    ) {
        use crate::tab_drag::Phase;
        let active = self.drag_measurement.borrow().active.clone();
        match phase {
            Phase::StartFrom(origin, point) => {
                if active.get().is_some() {
                    return;
                }
                let drag = self.drag_measurement.borrow();
                let Some(from) = drag.ordered.iter().position(|slot| *slot == key) else {
                    return;
                };
                let Some(geometry) = drag.published.lock().ok().and_then(|read| {
                    read.as_ref()
                        .filter(|g| g.keys == drag.ordered)
                        .map(|sample| sample.at_scroll(drag.scroll.offset()))
                }) else {
                    return;
                };
                if !geometry.tabs[from].contains(origin) {
                    return;
                }
                let Some(preview) = geometry.preview(from, point - origin, geometry.scroll) else {
                    return;
                };
                let mut scroll_intent = crate::tab_drag::ScrollIntent::default();
                scroll_intent.observe(point.x - origin.x);
                active.set(Some(ActiveTabDrag {
                    owner: drag.clip,
                    origin,
                    last_point: point,
                    scroll_intent,
                    from,
                    keys: drag.ordered.clone(),
                    geometry,
                    preview,
                }));
                drop(drag);
                DragMeasurement::arm_edge_scroll(&self.drag_measurement, std::time::Instant::now());
            }
            Phase::Move(point) | Phase::Drop(point) => {
                let Some(mut drag) = active.get() else {
                    return;
                };
                if drag.keys.get(drag.from) != Some(&key) {
                    return;
                }
                let state = self.drag_measurement.borrow();
                let current = state.ordered.clone();
                let scroll = state.scroll.offset();
                drop(state);
                if current != drag.keys {
                    self.cancel_tab_drag();
                    return;
                }
                let Some(preview) = drag
                    .geometry
                    .preview(drag.from, point - drag.origin, scroll)
                else {
                    return;
                };
                if matches!(phase, Phase::Drop(_)) {
                    self.cancel_tab_drag();
                    self.move_tab(target, drag.from, preview.target);
                } else {
                    drag.scroll_intent.observe(point.x - drag.last_point.x);
                    drag.last_point = point;
                    drag.preview = preview;
                    active.set(Some(drag));
                    DragMeasurement::arm_edge_scroll(
                        &self.drag_measurement,
                        std::time::Instant::now(),
                    );
                }
            }
            Phase::Cancel => {
                if active
                    .get()
                    .is_some_and(|drag| drag.keys.get(drag.from) == Some(&key))
                {
                    self.cancel_tab_drag();
                }
            }
            Phase::ClickAt(point, bounds) => {
                let local = point - bounds.origin;

                if (6.0..22.0).contains(&local.x) && (4.0..20.0).contains(&local.y) {
                    self.run_tab_menu(target, FileTabMenuAction::Close);
                } else if local.x >= 24.0 && bounds.contains(point) {
                    match target {
                        TabMenuTarget::File { key, .. } => {
                            self.leave_add_trigger(&key.root, key.thread);
                            self.select_file(key.clone());
                        }
                        TabMenuTarget::Diff { root, thread } => {
                            self.leave_add_trigger(root, Some(*thread));
                            self.deactivate_terminal(root, *thread);
                            if let Some(review) = &self.mixed_review {
                                review.switch_mixed_tab(*thread, root, true);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn move_tab(&self, target: &TabMenuTarget, from: usize, to: usize) {
        let Some((index, count)) = self.tab_menu_position(target) else {
            return;
        };
        if index != from || from == to || to >= count {
            return;
        }
        let (root, thread) = match target {
            TabMenuTarget::File { key, .. } => (key.root.as_path(), key.thread),
            TabMenuTarget::Diff { root, thread } => (root.as_path(), Some(*thread)),
        };
        let mut opened = self.opened.get();
        let slots: Vec<_> = opened
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.key.in_scope(root, thread))
            .map(|(index, _)| index)
            .collect();
        let mut order: Vec<_> = slots
            .iter()
            .map(|&index| Some(opened[index].clone()))
            .collect();
        let review = self
            .mixed_review
            .as_ref()
            .zip(thread)
            .and_then(|(review, id)| {
                review
                    .mixed_tab_position(id, root)
                    .map(|(_, index)| (review, id, index))
            });
        if let Some((_, _, position)) = review {
            order.insert(position.min(order.len()), None);
        }
        let moving = order.remove(from);
        order.insert(to, moving);
        if let Some((review, id, _)) = review
            && let Some(position) = order.iter().position(Option::is_none)
        {
            review.reposition_mixed_tab(id, root, position);
        }
        for (index, tab) in slots.into_iter().zip(order.into_iter().flatten()) {
            opened[index] = tab;
        }
        self.opened.set(opened);
    }

    fn run_tab_menu(&self, target: &TabMenuTarget, action: FileTabMenuAction) {
        let (root, thread) = match target {
            TabMenuTarget::File { key, .. } => {
                self.run_file_tab_menu(key, action);
                return;
            }
            TabMenuTarget::Diff { root, thread } => (root, *thread),
        };
        let Some(review) = &self.mixed_review else {
            return;
        };
        let Some((active, position)) = review.mixed_tab_position(thread, root) else {
            return;
        };
        let tabs: Vec<_> = self
            .opened
            .get()
            .into_iter()
            .filter(|tab| tab.key.in_scope(root, Some(thread)))
            .map(|tab| tab.key.clone())
            .collect();
        use FileTabMenuAction::*;
        match action {
            CopyPath => {}
            Close => {
                self.close_mixed_diff(root, thread);
            }
            CloseOthers if !tabs.is_empty() => {
                review.switch_mixed_tab(thread, root, true);
                for key in &tabs {
                    self.close_file(key);
                }
            }
            CloseRight if position < tabs.len() => {
                let removed = &tabs[position..];
                if !active
                    && self
                        .selected_files
                        .get()
                        .iter()
                        .any(|key| removed.contains(key))
                {
                    review.switch_mixed_tab(thread, root, true);
                }
                for key in removed {
                    self.close_file(key);
                }
            }
            CloseAll => {
                review.close_for(thread, root);
                for key in tabs.iter().rev() {
                    self.close_file(key);
                }
            }
            _ => {}
        }
    }

    fn tab_menu(&self, target: TabMenuTarget, tab: Widget) -> Widget {
        // T3 uses a secondary-click menu at the pointer and a separate
        // middle-button action. All closures target the clicked tab's scope.
        use FileTabMenuAction::*;
        let menu = MenuController::new();
        let open = menu.clone();
        let dismiss = menu.clone();
        let state = self.clone();
        let close = self.clone();
        let close_target = target.clone();
        // The hit region belongs to this surface, not its position.
        // A neighbor sliding under the pointer receives its own Enter.
        let identity = format!("right-panel:{target:?}");
        let copy_path = matches!(
            &target,
            TabMenuTarget::File {
                copy_path: true,
                ..
            }
        );
        let focus = FocusNode::new();
        let popup_focus = focus.clone();
        let highlight = Signal::new(None::<usize>);
        let reset_highlight = highlight.clone();
        let child = GestureDetector::new(tab)
            .exclude_from_semantics(true)
            .on_tertiary_tap_up(move |_| close.run_tab_menu(&close_target, Close))
            .on_secondary_tap_up(move |event| {
                reset_highlight.set(None);
                open.open(Some(event.local_position));
                focus.request_focus();
            });
        let menu: Widget = RawMenuAnchor::new(menu, move |_, bounds| {
            let position = state.tab_menu_position(&target);
            const WIDTH: f32 = 168.0;
            let height = if copy_path { 150.0 } else { 122.0 };
            let point = bounds.position.unwrap_or(Offset::ZERO);
            let x = (bounds.anchor_rect.origin.x + point.x)
                .clamp(4.0, (bounds.overlay_size.width - WIDTH - 4.0).max(4.0));
            let y = (bounds.anchor_rect.origin.y + point.y)
                .clamp(4.0, (bounds.overlay_size.height - height - 4.0).max(4.0));
            let mut items = Vec::new();
            if copy_path {
                items.push(("Copy path", CopyPath, position.is_some()));
            }
            items.extend([
                ("Close", Close, position.is_some()),
                (
                    "Close others",
                    CloseOthers,
                    position.is_some_and(|(_, total)| total > 1),
                ),
                (
                    "Close to the right",
                    CloseRight,
                    position.is_some_and(|(index, total)| index + 1 < total),
                ),
                ("Close all", CloseAll, position.is_some()),
            ]);
            let items = Rc::new(items);
            let view_items = items.clone();
            let view_close = dismiss.clone();
            let view_state = state.clone();
            let view_target = target.clone();
            let view_highlight = highlight.clone();
            let content = Builder::new(move |_| {
                let highlighted = view_highlight.get();
                let rows = view_items.iter().copied().enumerate().map(
                    |(index, (label, action, enabled))| -> Widget {
                        let dispatch = view_state.clone();
                        let target = view_target.clone();
                        let close = view_close.clone();
                        Button::new(label)
                            .enabled(enabled)
                            .style(
                                ButtonStyle::new()
                                    .variant(ButtonVariant::Ghost)
                                    .fixed_size(Size::new(WIDTH - 10.0, 28.0))
                                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                                    .border_radius(4.0)
                                    .alignment(Alignment::CENTER_LEFT)
                                    .background(if enabled && highlighted == Some(index) {
                                        crate::theme::rgba(244, 244, 245, 255)
                                    } else {
                                        Color::TRANSPARENT
                                    }),
                            )
                            .on_click(move || {
                                close.close();
                                dispatch.run_tab_menu(&target, action);
                            })
                            .into()
                    },
                );
                Column::new(rows).into()
            });
            let escape = dismiss.clone();
            let keyboard = highlight.clone();
            let activate = state.clone();
            let target = target.clone();
            let content = Focus::new(content)
                .node(popup_focus.clone())
                .include_semantics(false)
                .on_key_event(move |focus, event| {
                    if !event.state.is_down()
                        || event.is_composing
                        || event.modifiers.ctrl()
                        || event.modifiers.alt()
                        || event.modifiers.meta()
                    {
                        return KeyEventResult::Ignored;
                    }
                    let enabled: Vec<_> = items
                        .iter()
                        .enumerate()
                        .filter_map(|(index, (_, _, enabled))| enabled.then_some(index))
                        .collect();
                    let current = keyboard
                        .get()
                        .and_then(|index| enabled.iter().position(|i| *i == index));
                    match event.code {
                        Code::Escape => escape.close(),
                        Code::ArrowDown | Code::ArrowUp | Code::Home | Code::End
                            if !enabled.is_empty() =>
                        {
                            let n = enabled.len();
                            let next = match event.code {
                                Code::ArrowDown => current.map_or(0, |i| (i + 1) % n),
                                Code::ArrowUp => current.map_or(n - 1, |i| (i + n - 1) % n),
                                Code::Home => 0,
                                _ => n - 1,
                            };
                            keyboard.set(Some(enabled[next]));
                        }
                        Code::Enter | Code::NumpadEnter | Code::Space
                            if focus.has_primary_focus() =>
                        {
                            if let Some(index) = keyboard.get()
                                && let Some((_, action, true)) = items.get(index)
                            {
                                escape.close();
                                activate.run_tab_menu(&target, *action);
                            }
                        }
                        _ => return KeyEventResult::Ignored,
                    }
                    KeyEventResult::Handled
                });
            let panel = Container::new()
                .width(WIDTH)
                .height(height)
                .padding(EdgeInsets::all(4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::white())
                        .border_radius(BorderRadius::circular(8.0))
                        .border(Border::new(1.0, rule_color())),
                )
                .child(content);
            let outside = dismiss.clone();
            let panel = TapRegion::new(panel)
                .group_id(bounds.tap_region_group_id.clone())
                .on_tap_outside(move |_| outside.close());
            Stack::new([Positioned::new(panel).left(x).top(y).width(WIDTH)]).into()
        })
        .child(child)
        .into();
        menu.with_key(identity.as_str())
    }

    fn file_surface_tab(
        &self,
        key: FileKey,
        active: bool,
        labels: (String, String, String, String),
        file_graphic: Widget,
    ) -> Widget {
        let select = self.clone();
        let close = self.clone();
        let close_key = key.clone();
        Self::panel_surface_tab(
            active,
            labels,
            file_graphic,
            move || {
                select.leave_add_trigger(&key.root, key.thread);
                select.select_file(key.clone());
            },
            move || close.close_file(&close_key),
        )
    }

    fn panel_surface_tab(
        active: bool,
        labels: (String, String, String, String),
        file_graphic: Widget,
        select: impl Fn() + 'static,
        close_action: impl Fn() + 'static,
    ) -> Widget {
        let (caption, select_label, close_label, container_label) = labels;
        let foreground = if active { ink_color() } else { muted_color() };
        let tab_hover = Signal::new(false);
        let close_focus = Signal::new(false);
        let hover_icon = tab_hover.clone();
        let focus_icon = close_focus.clone();
        let graphic = Builder::new(move |_| {
            if hover_icon.get() || focus_icon.get() {
                icon("x", 12.0, foreground)
            } else {
                file_graphic.clone()
            }
        });
        let close = Button::with_child(close_label, Center::new(graphic).into())
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .border_radius(4.0)
                    .fixed_size(Size::new(16.0, 16.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(close_action);
        // Observe the existing close button's focus; this wrapper is not
        // another stop and does not intercept its keyboard activation.
        let close = Focus::new(close)
            .include_semantics(false)
            .can_request_focus(false)
            .on_focus_change(move |focused| {
                close_focus.set(focused);
            });
        let title = Builder::new({
            let hover_title = tab_hover.clone();
            move |_| {
                preview_label(
                    &caption,
                    12.0,
                    if hover_title.get() {
                        ink_color()
                    } else {
                        foreground
                    },
                )
            }
        });
        let title = ActionSurface::with_child(title)
            .label(select_label)
            .mouse_cursor(MouseCursor::Click)
            .on_press(select);
        let title: Widget = Container::new()
            .constraints(Constraints::new(0.0, 112.0, 0.0, 24.0))
            .child(title)
            .into();
        let children: Widget = Row::new([Widget::from(close), title])
            .spacing(2.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into();
        let hover_fill = tab_hover.clone();
        let capsule = Builder::new(move |_| {
            panel_tab_capsule(panel_tab_fill(active, hover_fill.get()), children.clone())
        });
        let entered = tab_hover.clone();
        Semantics::new(
            MouseRegion::new(capsule)
                .on_enter(move |_| {
                    entered.set(true);
                })
                .on_exit(move |_| {
                    tab_hover.set(false);
                }),
        )
        .label(container_label)
        .container(true)
        .explicit_child_nodes(true)
        .into()
    }

    fn picture(&self, file: &FileKey, picture: PictureView) -> Widget {
        use incular::widgets::internal::ExplicitSemantics;
        let scale_override = self
            .image_zoom
            .get()
            .into_iter()
            .find_map(|(key, ratio)| (&key == file).then_some(ratio));
        let target = file.clone();
        let controls = self.clone();
        LayoutBuilder::new(move |_, constraints| {
            let width = constraints.max_width().max(1.0);
            let height = (constraints.max_height() - 40.0).max(1.0);
            let natural_width = picture.width as f32;
            let natural_height = picture.height as f32;
            let fit = 1.0_f32
                .min((width - 32.0).max(1.0) / natural_width)
                .min((height - 32.0).max(1.0) / natural_height);
            let scale = scale_override.unwrap_or(fit);
            let change = |label_name: &'static str,
                          name: &'static str,
                          next: Option<f32>,
                          enabled: bool|
             -> Widget {
                let state = controls.clone();
                let target = target.clone();
                Button::with_child(label_name, icon(name, 14.0, muted_color()))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(28.0, 28.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .enabled(enabled)
                    .on_click(move || {
                        let mut all = state.image_zoom.get();
                        all.retain(|(key, _)| key != &target);
                        if let Some(next) = next {
                            all.push((target.clone(), next.clamp(0.05, 8.0)));
                        }
                        state.image_zoom.set(all);
                    })
                    .into()
            };
            let size_label = format!("{} × {}", picture.width, picture.height);
            let toolbar = Container::new()
                .height(40.0)
                .padding(EdgeInsets::symmetric(12.0, 0.0))
                .child(
                    Row::new(vec![
                        Expanded::new(label(&size_label, 12.0, FontWeight::W400, muted_color()))
                            .into(),
                        change("Zoom out", "minus", Some(scale / 1.25), scale > 0.05),
                        Container::new()
                            .width(40.0)
                            .alignment(Alignment::CENTER)
                            .child(label(
                                &format!("{:.0}%", scale * 100.0),
                                12.0,
                                FontWeight::W400,
                                muted_color(),
                            ))
                            .into(),
                        change("Zoom in", "plus", Some(scale * 1.25), scale < 8.0),
                        change("Fit image", "scan", None, true),
                        change("Actual image size", "maximize", Some(1.0), true),
                    ])
                    .spacing(4.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                );
            let image_width = natural_width * scale;
            let image_height = natural_height * scale;
            let image: Widget = match &picture.source {
                crate::file_media::Source::Still(image) => Image::new(image.clone())
                    .width(image_width)
                    .height(image_height)
                    .fit(BoxFit::Contain)
                    .into(),
                crate::file_media::Source::AnimatedMemory(data) => Image::memory(data.clone())
                    .width(image_width)
                    .height(image_height)
                    .fit(BoxFit::Contain)
                    .into(),
            };
            let image = image.semantics(
                ExplicitSemantics::new(SemanticRole::Image)
                    .label(format!("Image preview: {}", target.path.display())),
            );
            let surface = Container::new()
                .width(width.max(image_width + 32.0))
                .height(height.max(image_height + 32.0))
                .alignment(Alignment::CENTER)
                .child(image);
            let view = SingleChildScrollView::new(
                SingleChildScrollView::new(surface).scroll_direction(Axis::Horizontal),
            );
            Column::new(vec![toolbar.into(), divider(), Expanded::new(view).into()])
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
        })
        .into()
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
                .center_single_line_vertically(true)
                .focus_node(self.focus.clone())
                .autofocus(true)
                .placeholder("Search project contents…")
                .placeholder_color(muted_color())
                .read_only(!available)
                .style(
                    crate::typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(20.0)
                        .color(ink_color()),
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
                    label(caption, 13.0, FontWeight::W500, ink_color()),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 24.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if active {
                            crate::theme::rgba(228, 228, 231, 255)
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
                    .color(crate::theme::rgba(244, 244, 245, 110))
                    .border(Border::new(1.0, rule_color()))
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
                    icon("search", 16.0, muted_color()),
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
                        .child(preview_label(&path.to_string_lossy(), 12.0, muted_color()))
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
                                    .child(preview_label(
                                        &hit.line.to_string(),
                                        12.0,
                                        muted_color(),
                                    )),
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
                                            crate::theme::rgba(244, 244, 245, 255)
                                        } else {
                                            Color::TRANSPARENT
                                        })
                                        .border_radius(BorderRadius::circular(4.0)),
                                )
                                .child(row),
                        )
                        .label(name)
                        .hover_color(crate::theme::rgba(244, 244, 245, 255))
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
            .color(crate::theme::rgba(24, 24, 27, 6))
            .child(
                Row::new(vec![
                    label("↑ ↓  Navigate", 14.0, FontWeight::W400, muted_color()),
                    label("Enter  Open file", 14.0, FontWeight::W400, muted_color()),
                    Button::new("Esc  Back")
                        .style(ButtonStyle::new().variant(ButtonVariant::Ghost))
                        .on_click(close)
                        .into(),
                    Expanded::new(SizedBox::new()).into(),
                    if matches.incomplete {
                        label("Partial results", 12.0, FontWeight::W400, muted_color())
                    } else if !matches.rows.is_empty() {
                        label(
                            &format!("{} matches in {files_found} files", matches.rows.len()),
                            12.0,
                            FontWeight::W400,
                            muted_color(),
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
                    .color(page_color())
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(16.0))
                    .box_shadow([BoxShadow::new(
                        crate::theme::rgba(18, 18, 24, 79),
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
                Container::new().color(crate::theme::rgba(252, 252, 252, 84)),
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
                .center_single_line_vertically(true)
                .focus_node(self.focus.clone())
                .autofocus(true)
                .placeholder("Search files…")
                .placeholder_color(muted_color())
                .read_only(project.is_none())
                .style(
                    crate::typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(20.0)
                        .color(ink_color()),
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
                    icon("search", 16.0, muted_color()),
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
                        muted_color(),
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
                    icon("file-diff", 16.0, muted_color()),
                    Expanded::new(
                        Column::new(vec![
                            file_match_label(&name, 14.0, ink_color(), &query),
                            file_match_label(&text, 12.0, muted_color(), &query),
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
                                            crate::theme::rgba(244, 244, 245, 255)
                                        } else {
                                            Color::TRANSPARENT
                                        })
                                        .border_radius(BorderRadius::circular(4.0)),
                                )
                                .child(content),
                        )
                        .label(format!("Open file: {text}"))
                        .hover_color(crate::theme::rgba(244, 244, 245, 255))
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
                .color(crate::theme::rgba(24, 24, 27, 6))
                .child(
                    Row::new(vec![
                        label("↑ ↓  Navigate", 14.0, FontWeight::W400, muted_color()),
                        label("Enter  Open file", 14.0, FontWeight::W400, muted_color()),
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
                    .color(page_color())
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(16.0))
                    .box_shadow([BoxShadow::new(
                        crate::theme::rgba(18, 18, 24, 79),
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
                Container::new().color(crate::theme::rgba(252, 252, 252, 84)),
            )
            .into(),
            panel.into(),
        ])
        .alignment(Alignment::TOP_CENTER)
        .into()
    }
}

fn local_breadcrumb_parts(path: &str) -> impl Iterator<Item = &str> {
    // Butler's native workspace route is Unix. A backslash is a normal
    // filename character here, exactly as in T3's local slash-path branch.
    path.split('/').filter(|part| !part.is_empty())
}

fn retained_local_breadcrumb_trail<'a>(previous: &'a Path, current: &'a Path) -> &'a Path {
    if previous.starts_with(current) {
        previous
    } else {
        current
    }
}

fn file_breadcrumbs(
    project: &str,
    location: &str,
    trail: &str,
    menus: crate::file_breadcrumb_menu::TrailMenus,
    explorer: Option<crate::file_explorer::Explorer>,
    open: Rc<dyn Fn(PathBuf)>,
    navigate: Rc<dyn Fn(PathBuf)>,
) -> Widget {
    let paths = std::iter::once(project)
        .chain(local_breadcrumb_parts(trail))
        .collect::<Vec<_>>();
    let mut labels: Vec<Widget> = Vec::with_capacity(paths.len() * 2);
    let current = PathBuf::from(location);
    let mut folder = PathBuf::new();
    let current_depth = local_breadcrumb_parts(location).count();
    for (index, name) in paths.iter().enumerate() {
        let active = index == current_depth;
        if index != 0 {
            labels.push(if let Some(explorer) = &explorer {
                menus.arrow(
                    explorer.clone(),
                    project,
                    paths[index - 1],
                    folder.clone(),
                    current.clone(),
                    open.clone(),
                )
            } else {
                crate::file_breadcrumb_menu::passive_arrow()
            });
            folder = butler::folder::below(&folder, name.as_ref());
        }
        let style = crate::typography::interface()
            .font_size(12.0)
            .line_height_absolute(16.0)
            .font_weight(if active {
                FontWeight::W500
            } else {
                FontWeight::W400
            })
            .color(if active {
                crate::theme::rgba(24, 24, 27, 255)
            } else if index > current_depth {
                crate::theme::rgba(
                    muted_color().red,
                    muted_color().green,
                    muted_color().blue,
                    179,
                )
            } else {
                muted_color()
            });
        // CSS sizes each crumb to its label plus 2px on either side,
        // clamped at 160px. A centered button otherwise fills the loose
        // maximum constraint and makes every ancestor 160px wide.
        let width = (incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(*name).style(style.clone()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or_default()
        .ceil()
            + 4.0)
            .min(160.0);
        let text = Text::new(*name)
            .soft_wrap(false)
            .max_lines(Some(1))
            .overflow(TextOverflow::Ellipsis)
            .style(style);
        let label: Widget = if active {
            Container::new()
                .padding(EdgeInsets::symmetric(2.0, 0.0))
                .child(text)
                .into()
        } else {
            let path = folder.clone();
            let navigate = navigate.clone();
            let inner = Container::new()
                .padding(EdgeInsets::symmetric(2.0, 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(text);
            ActionSurface::with_child(inner)
                .label(format!("Navigate to {name}"))
                .mouse_cursor(MouseCursor::Click)
                .hover_color(crate::theme::rgba(244, 244, 245, 255))
                .on_press(move || navigate(path.clone()))
                .into()
        };
        let path_label = if folder.as_os_str().is_empty() {
            project.to_owned()
        } else {
            folder.to_string_lossy().into_owned()
        };
        let label = SizedBox::new()
            .width(width)
            .height(16.0)
            .child(label)
            .into();
        labels.push(crate::file_breadcrumb_menu::path_tooltip(
            label, path_label, false,
        ));
    }
    let contents = Widget::from(
        Row::new(labels)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center),
    );
    let view = LayoutBuilder::new(move |_, constraints| {
        let width = if constraints.max_width().is_finite() {
            constraints.max_width()
        } else {
            0.0
        };
        // w-max min-w-full: short paths stay leading-aligned, and long
        // paths start scrolled to the current file rather than hiding it.
        // T3's measured scroll viewport is 27px high, with its 20px
        // breadcrumb triggers vertically centered. Its scrollbars are hidden.
        let scene = ConstrainedBox::new(
            Constraints::new(width, f32::INFINITY, 27.0, 27.0),
            contents.clone(),
        );
        incular::widgets::ScrollConfiguration::new(
            SingleChildScrollView::new(scene)
                .scroll_direction(Axis::Horizontal)
                .reverse(true),
        )
        .behavior(incular::widgets::ScrollBehavior::new().scrollbars(false))
        .into()
    });
    incular::widgets::Semantics::new(view)
        .container(true)
        .explicit_child_nodes(true)
        .role(SemanticRole::Navigation)
        .label("File path")
        .value(if location.is_empty() {
            project
        } else {
            location
        })
        .into()
}

#[cfg(test)]
mod breadcrumb_paths_tests {
    use super::*;

    #[test]
    fn unix_crumbs_preserve_literal_backslashes_and_skip_empty_slash_components() {
        assert_eq!(
            local_breadcrumb_parts(r"src//folder\label/file.rs/").collect::<Vec<_>>(),
            [r"src", r"folder\label", r"file.rs"]
        );
    }

    #[test]
    fn navigating_up_retains_future_crumbs_but_a_sibling_starts_a_new_trail() {
        let previous = Path::new("src/sub/file.rs");
        assert_eq!(
            retained_local_breadcrumb_trail(previous, Path::new("src")),
            previous
        );
        assert_eq!(
            retained_local_breadcrumb_trail(previous, Path::new("")),
            previous
        );
        let sibling = Path::new("src/sibling");
        assert_eq!(retained_local_breadcrumb_trail(previous, sibling), sibling);
    }
}

fn highlighted_excerpt(text: &str, start: usize, end: usize) -> Widget {
    let base = TextStyle::new()
        .font_family(crate::typography::code_family())
        .font_size(12.0)
        .line_height_absolute(18.0)
        .color(muted_color());
    let Some(match_text) = text.get(start..end) else {
        return Text::new(text).style(base).into();
    };
    let highlight = base
        .clone()
        .font_weight(FontWeight::W600)
        .color(ink_color());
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
    Container::new().height(1.0).color(rule_color()).into()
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
        return preview_label(value, size, muted_color());
    }
    let base = crate::typography::interface()
        .font_size(size)
        .line_height_absolute(if size == 14.0 { 20.0 } else { 16.0 })
        .color(muted_color());
    let strong = base
        .clone()
        .font_weight(FontWeight::W600)
        .color(ink_color());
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
    Center::new(label(message, 14.0, FontWeight::W400, muted_color())).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_active_file_prefers_the_right_neighbor_in_its_thread() {
        let files = Files::new(None, Default::default());
        let root = PathBuf::from("/example/project");
        let thread = Some(uuid::Uuid::new_v4());
        let other = Some(uuid::Uuid::new_v4());
        for (owner, path) in [
            (thread, "before"),
            (thread, "middle"),
            (other, "unrelated"),
            (thread, "after"),
        ] {
            files.open_path(root.clone(), owner, path.into(), None);
        }
        let selected = |owner| {
            files
                .selected_files
                .get()
                .into_iter()
                .find(|key| key.in_scope(&root, owner))
                .map(|key| key.path)
        };
        files.select_file(FileKey {
            root: root.clone(),
            thread,
            path: "middle".into(),
        });
        assert!(files.close_selected(&root, thread));
        assert_eq!(selected(thread), Some(PathBuf::from("after")));
        assert_eq!(selected(other), Some(PathBuf::from("unrelated")));
        assert!(files.close_selected(&root, thread));
        assert_eq!(selected(thread), Some(PathBuf::from("before")));
        assert!(files.close_selected(&root, thread));
        assert_eq!(selected(thread), None);
        assert!(!files.close_selected(&root, thread));
        assert_eq!(selected(other), Some(PathBuf::from("unrelated")));
    }

    #[test]
    fn file_tab_menu_closes_only_the_requested_scope_and_keeps_reference_selection() {
        use FileTabMenuAction::*;
        let files = Files::new(None, Default::default());
        let root = PathBuf::from("/example/project");
        let thread = Some(uuid::Uuid::new_v4());
        let other = Some(uuid::Uuid::new_v4());
        let open = |owner, path: &str| {
            files.open_path(root.clone(), owner, path.into(), None);
        };
        let key = |path: &str| FileKey {
            root: root.clone(),
            thread,
            path: path.into(),
        };
        let selected = |owner| {
            files
                .selected_files
                .get()
                .into_iter()
                .find(|key| key.in_scope(&root, owner))
                .map(|key| key.path)
        };
        let names = |owner| {
            files
                .opened
                .get()
                .iter()
                .filter(|tab| tab.key.in_scope(&root, owner))
                .map(|tab| tab.key.path.clone())
                .collect::<Vec<_>>()
        };
        open(thread, "one");
        open(thread, "two");
        open(other, "unrelated");
        open(thread, "three");
        files.select_file(key("one"));
        files.run_file_tab_menu(&key("two"), CloseRight);
        assert_eq!(names(thread), [PathBuf::from("one"), PathBuf::from("two")]);
        assert_eq!(selected(thread), Some("one".into()));
        open(thread, "three");
        files.run_file_tab_menu(&key("two"), CloseRight);
        assert_eq!(selected(thread), Some("two".into()));
        files.run_file_tab_menu(&key("one"), CloseOthers);
        assert_eq!(names(thread), [PathBuf::from("one")]);
        assert_eq!(selected(thread), Some("one".into()));
        open(thread, "four");
        files.run_file_tab_menu(&key("one"), Close);
        assert_eq!(names(thread), [PathBuf::from("four")]);
        files.run_file_tab_menu(&key("four"), CloseAll);
        assert!(names(thread).is_empty());
        assert_eq!(selected(thread), None);
        assert_eq!(names(other), [PathBuf::from("unrelated")]);
        assert_eq!(selected(other), Some("unrelated".into()));
    }

    #[test]
    fn mixed_file_close_commands_scope_the_retained_diff_and_preserve_other_threads() {
        let clipboard = crate::thread_details::ClipboardWriter::default();
        let review = crate::diff_panel::Pane::new(
            None,
            crate::preferences::Preferences::new(None),
            clipboard.clone(),
        );
        let files = Files::new(None, clipboard).with_mixed_review(review.clone());
        let root = PathBuf::from("/example/project");
        let thread = uuid::Uuid::new_v4();
        let other = uuid::Uuid::new_v4();
        let key = FileKey {
            root: root.clone(),
            thread: Some(thread),
            path: "note.txt".into(),
        };
        files.open_path(root.clone(), Some(thread), key.path.clone(), None);
        files.open_path(root.clone(), Some(other), "other.txt".into(), None);
        files.open_mixed_diff(root.clone(), thread);
        assert_eq!(review.mixed_tab_in(thread, &root), Some(true));
        files.run_file_tab_menu(&key, FileTabMenuAction::CloseRight);
        assert_eq!(review.mixed_tab_in(thread, &root), None);
        assert!(files.selected_files.get().contains(&key));

        files.open_mixed_diff(root.clone(), thread);
        files.select_file(key.clone());
        assert_eq!(review.mixed_tab_in(thread, &root), Some(false));
        files.close_file(&key);
        assert_eq!(review.mixed_tab_in(thread, &root), Some(true));
        assert!(!files.opened.get().iter().any(|tab| tab.key == key));
        assert!(
            files
                .opened
                .get()
                .iter()
                .any(|tab| tab.key.in_scope(&root, Some(other)))
        );
        assert_eq!(review.mixed_tab_in(other, &root), None);
    }

    #[test]
    fn mixed_diff_position_follows_neighbours_and_scoped_close_to_right() {
        let clip = crate::thread_details::ClipboardWriter::default();
        let review = crate::diff_panel::Pane::new(
            None,
            crate::preferences::Preferences::new(None),
            clip.clone(),
        );
        let files = Files::new(None, clip).with_mixed_review(review.clone());
        let root = PathBuf::from("/example/project");
        let thread = uuid::Uuid::new_v4();
        let key = |name: &str| FileKey {
            root: root.clone(),
            thread: Some(thread),
            path: name.into(),
        };
        let open = |name: &str| files.open_path(root.clone(), Some(thread), name.into(), None);
        open("a");
        files.open_mixed_diff(root.clone(), thread);
        open("b");
        open("c");
        assert_eq!(review.mixed_tab_position(thread, &root), Some((false, 1)));
        review.switch_mixed_tab(thread, &root, true);
        files.run_file_tab_menu(&key("b"), FileTabMenuAction::CloseRight);
        assert_eq!(review.mixed_tab_position(thread, &root), Some((true, 1)));
        assert!(!files.opened.get().iter().any(|tab| tab.key == key("c")));
        assert!(files.close_mixed_diff(&root, thread));
        assert!(files.selected_files.get().contains(&key("b")));
        files.close_file(&key("b"));
        files.open_mixed_diff(root.clone(), thread);
        open("b");
        files.select_file(key("a"));
        files.close_file(&key("a"));
        assert_eq!(review.mixed_tab_position(thread, &root), Some((true, 0)));
        assert!(files.close_mixed_diff(&root, thread));
        assert!(files.selected_files.get().contains(&key("b")));
    }

    #[test]
    fn diff_context_uses_the_clicked_slot_and_never_affects_another_thread() {
        use FileTabMenuAction::*;
        let clip = crate::thread_details::ClipboardWriter::default();
        let review = crate::diff_panel::Pane::new(
            None,
            crate::preferences::Preferences::new(None),
            clip.clone(),
        );
        let files = Files::new(None, clip).with_mixed_review(review.clone());
        let root = PathBuf::from("/example/project");
        let thread = uuid::Uuid::new_v4();
        let other = uuid::Uuid::new_v4();
        let target = TabMenuTarget::Diff {
            root: root.clone(),
            thread,
        };
        let key = |name: &str| FileKey {
            root: root.clone(),
            thread: Some(thread),
            path: name.into(),
        };
        let open = |name: &str| files.open_path(root.clone(), Some(thread), name.into(), None);
        let tabs = || {
            files
                .opened
                .get()
                .iter()
                .filter(|tab| tab.key.thread == Some(thread))
                .map(|tab| tab.key.path.clone())
                .collect::<Vec<_>>()
        };
        files.open_path(root.clone(), Some(other), "unrelated".into(), None);

        open("a");
        files.open_mixed_diff(root.clone(), thread);
        open("b");
        assert_eq!(files.tab_menu_position(&target), Some((1, 3)));
        assert_eq!(
            files.tab_menu_position(&TabMenuTarget::File {
                key: key("b"),
                copy_path: true
            }),
            Some((2, 3))
        );
        files.select_file(key("a"));
        files.run_tab_menu(&target, CloseRight);
        assert_eq!(tabs(), [PathBuf::from("a")]);
        assert_eq!(files.tab_menu_position(&target), Some((1, 2)));
        assert_eq!(review.mixed_tab_in(thread, &root), Some(false));
        assert!(files.selected_files.get().contains(&key("a")));

        open("b");
        files.run_tab_menu(&target, CloseRight);
        assert_eq!(review.mixed_tab_in(thread, &root), Some(true));
        assert_eq!(tabs(), [PathBuf::from("a")]);

        open("c");
        files.run_tab_menu(&target, CloseOthers);
        assert_eq!(review.mixed_tab_in(thread, &root), Some(true));
        assert!(tabs().is_empty());
        assert_eq!(files.tab_menu_position(&target), Some((0, 1)));
        open("d");
        files.run_tab_menu(&target, CloseAll);
        assert!(tabs().is_empty());
        assert_eq!(files.tab_menu_position(&target), None);
        assert!(
            files
                .opened
                .get()
                .iter()
                .any(|tab| tab.key.thread == Some(other))
        );
    }

    #[test]
    fn panel_launcher_retains_focus_identity_only_for_the_same_scope() {
        let files = Files::new(None, Default::default());
        let root = Path::new("/example/project");
        let first = uuid::Uuid::new_v4();
        let second = uuid::Uuid::new_v4();
        let initial = files.launcher_for(root, first);
        let during_reload = files.clone().launcher_for(root, first);
        assert!(initial.menu == during_reload.menu);
        assert_eq!(initial.popup, during_reload.popup);
        assert_eq!(initial.trigger, during_reload.trigger);
        let different = files.launcher_for(root, second);
        assert!(initial.menu != different.menu);
        assert_ne!(initial.popup, different.popup);
        let returned = files.launcher_for(root, first);
        assert!(initial.menu != returned.menu);
    }

    #[test]
    fn drag_registration_measures_the_real_file_and_files_tab_in_order() {
        use incular::runtime::Application;
        let files = Files::new(None, Default::default());
        let root = PathBuf::from("/fixture/repo");
        let thread = uuid::Uuid::new_v4();
        files.open_path(
            root.clone(),
            Some(thread),
            "src/project-note.txt".into(),
            None,
        );
        files.open_root_folder(root.clone(), thread);
        let measurement = files.drag_measurement.borrow().published.clone();
        let mut app = Application::new(move |cx| {
            let opened = files.opened.get();
            let (strip, has_files) = files.file_tabs_strip(&root, Some(thread), &opened, None);
            assert!(has_files);
            files.drag_measurement.borrow_mut().request(cx);
            incular::widgets::Directionality::new(incular::widgets::TextDirection::Ltr, strip)
                .into()
        })
        .unwrap();
        let window = app.primary_window();
        let viewport = Constraints::tight(Size::new(240.0, 40.0));
        for _ in 0..10 {
            app.process_runtime_work();
            app.run_window_frame_at(window, viewport, std::time::Instant::now())
                .unwrap();
            app.process_runtime_work();
            if measurement.lock().unwrap().is_some() {
                break;
            }
        }
        let sample = measurement
            .lock()
            .unwrap()
            .take()
            .expect("mounted strip was measured");
        assert_eq!(sample.tabs.len(), 2);
        assert_eq!(sample.clip.size.width, 240.0);
        assert!(sample.tabs[0].size.width > sample.tabs[1].size.width);
        assert!(sample.tabs[0].origin.x < sample.tabs[1].origin.x);
        assert_eq!(sample.tabs[0].size.height, 24.0);
        assert_eq!(sample.tabs[1].size.height, 24.0);
    }

    #[test]
    fn drag_edge_scrolls_a_real_overflowing_strip_while_the_pointer_is_stationary() {
        use incular::{
            core::{
                InputEvent, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
                PointerSampleMetadata,
            },
            platform::{PlatformEvent, WindowEvent},
            runtime::Application,
        };
        let files = Files::new(None, Default::default());
        let mounted = files.clone();
        let root = PathBuf::from("/fixture/repo");
        let thread = uuid::Uuid::new_v4();
        for i in 0..7 {
            files.open_path(
                root.clone(),
                Some(thread),
                format!("named-file-{i}.txt").into(),
                None,
            );
        }
        let before = files
            .opened
            .get()
            .iter()
            .map(|row| row.key.path.clone())
            .collect::<Vec<_>>();
        let mut app = Application::new(move |cx| {
            let opened = mounted.opened.get();
            let (strip, _) = mounted.file_tabs_strip(&root, Some(thread), &opened, None);
            mounted.measure_drag_strip(cx);
            incular::widgets::Directionality::new(incular::widgets::TextDirection::Ltr, strip)
                .into()
        })
        .unwrap();
        let window = app.primary_window();
        let viewport = Constraints::tight(Size::new(240.0, 40.0));
        let paint = |app: &mut Application, now| {
            app.process_runtime_work();
            app.run_window_frame_at(window, viewport, now).unwrap();
            app.process_runtime_work();
        };
        let now = std::time::Instant::now();
        for i in 0..4 {
            paint(&mut app, now + std::time::Duration::from_millis(i));
        }
        let (first, clip, scroll) = {
            let strip = files.drag_measurement.borrow();
            let published = strip.published.lock().unwrap();
            let measured = published
                .as_ref()
                .expect("mounted tab geometry was captured");
            assert!(
                strip.scroll.max_offset() > 300.0,
                "fixture needs an overflowing strip"
            );
            (measured.tabs[0], measured.clip, strip.scroll.clone())
        };
        let start = first.origin + Offset::new(40.0, 12.0);
        let edge = Offset::new(clip.origin.x + clip.size.width - 3.0, start.y);
        let send = |app: &mut Application, phase, position| {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 0,
                    device: 0,
                    kind: PointerDeviceKind::Mouse,
                    buttons: if phase == PointerPhase::Up {
                        0
                    } else {
                        PRIMARY_POINTER_BUTTON
                    },
                    button: (phase != PointerPhase::Move).then_some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position,
                }),
            ));
        };
        send(&mut app, PointerPhase::Down, start);
        send(&mut app, PointerPhase::Move, edge);
        assert!(files.drag_measurement.borrow().active.get().is_some());
        // Anchor synthetic frames after native event handling. A parallel
        // test run can delay input setup past an earlier fixture timestamp.
        let held_since = std::time::Instant::now();
        for i in 1..7 {
            paint(
                &mut app,
                held_since + std::time::Duration::from_millis(50 + i * 16),
            );
        }
        let advanced = scroll.offset();
        assert!(
            advanced > 12.0,
            "edge ticks should scroll without mouse motion, got {advanced}"
        );
        assert!(
            files.cancel_tab_drag(),
            "the drag is still held after scrolling"
        );
        for i in 7..13 {
            paint(
                &mut app,
                held_since + std::time::Duration::from_millis(50 + i * 16),
            );
        }
        assert_eq!(
            scroll.offset(),
            advanced,
            "Escape shuts off further edge ticks"
        );
        send(&mut app, PointerPhase::Up, edge);
        assert_eq!(
            before,
            files
                .opened
                .get()
                .iter()
                .map(|row| row.key.path.clone())
                .collect::<Vec<_>>()
        );
        let active = files.selected_files.get();
        assert!(scroll.jump_to(0.0));
        let next = std::time::Instant::now();
        paint(&mut app, next);
        send(&mut app, PointerPhase::Down, start);
        send(&mut app, PointerPhase::Move, edge);
        assert!(files.drag_measurement.borrow().active.get().is_some());
        // Anchor synthetic frames after native event handling. A parallel
        // test run can delay input setup past an earlier fixture timestamp.
        let held_since = std::time::Instant::now();
        for i in 1..7 {
            paint(
                &mut app,
                held_since + std::time::Duration::from_millis(50 + i * 16),
            );
        }
        let before_drop = scroll.offset();
        assert!(before_drop > 12.0);
        send(&mut app, PointerPhase::Up, edge);
        for i in 7..13 {
            paint(
                &mut app,
                held_since + std::time::Duration::from_millis(50 + i * 16),
            );
        }
        let after = files
            .opened
            .get()
            .iter()
            .map(|row| row.key.path.clone())
            .collect::<Vec<_>>();
        assert_ne!(
            after, before,
            "a released edge drag commits its visible drop"
        );
        assert_eq!(
            files.selected_files.get(),
            active,
            "edge drag must not select its dragged tab"
        );
        assert_eq!(
            scroll.offset(),
            before_drop,
            "release must stop the edge timer"
        );
    }

    #[test]
    fn drag_drop_moves_only_the_scoped_file_diff_strip_and_preserves_selection() {
        use butler::profile::SavedRightSurface::{Diff, File};
        let root = PathBuf::from("/fixture/repo");
        let first = uuid::Uuid::new_v4();
        let second = uuid::Uuid::new_v4();
        let layout = crate::right_panel_layout::Layout::default();
        let review = crate::diff_panel::Pane::new(
            None,
            crate::preferences::Preferences::new(None),
            Default::default(),
        )
        .with_panel_layout(layout.clone());
        let files = Files::new(None, Default::default())
            .with_panel_layout(layout.clone())
            .with_mixed_review(review.clone());
        let first_scope = crate::right_panel_layout::Scope {
            root: root.clone(),
            thread: first,
        };
        let second_scope = crate::right_panel_layout::Scope {
            root: root.clone(),
            thread: second,
        };
        for (thread, path) in [(first, "a.txt"), (second, "isolated.txt"), (first, "b.txt")] {
            files.open_path(root.clone(), Some(thread), path.into(), None);
        }
        review.open_from_file_tabs(first, root.clone(), 1);
        let key = FileKey {
            root: root.clone(),
            thread: Some(first),
            path: "a.txt".into(),
        };
        files.select_file(key.clone());
        let initial = files.saved_panel(&first_scope, &layout);
        assert_eq!(
            initial.surfaces,
            vec![
                File {
                    path: "a.txt".into()
                },
                Diff,
                File {
                    path: "b.txt".into()
                }
            ]
        );
        assert_eq!(initial.active, Some(0));
        let other = files.saved_panel(&second_scope, &layout);
        let diff = TabMenuTarget::Diff {
            root: root.clone(),
            thread: first,
        };
        files.move_tab(&diff, 0, 2);
        assert_eq!(
            files.saved_panel(&first_scope, &layout),
            initial,
            "ignore a stale origin"
        );
        files.move_tab(&diff, 1, 2);
        files.move_tab(
            &TabMenuTarget::File {
                key,
                copy_path: true,
            },
            0,
            2,
        );
        let after = files.saved_panel(&first_scope, &layout);
        assert_eq!(
            after.surfaces,
            vec![
                File {
                    path: "b.txt".into()
                },
                Diff,
                File {
                    path: "a.txt".into()
                }
            ]
        );
        assert_eq!(
            after.active,
            Some(2),
            "still selected A, not the destination slot"
        );
        assert_eq!(review.mixed_tab_position(first, &root), Some((false, 1)));
        assert_eq!(
            files.saved_panel(&second_scope, &layout),
            other,
            "do not move or activate another thread"
        );
    }

    #[test]
    fn a_file_tab_is_not_shown_in_another_project_or_saved_thread() {
        let state = Files::new(None, Default::default());
        let root = PathBuf::from("/example/project");
        let id = uuid::Uuid::new_v4();
        state.open_path(root.clone(), Some(id), PathBuf::from("src/view.rs"), None);
        assert!(
            state
                .panel(&root, "Project", Some(id), 540.0, None, None)
                .is_some()
        );
        assert!(
            state
                .panel(&root, "Project", None, 540.0, None, None)
                .is_none()
        );
        assert!(
            state
                .panel(
                    &root,
                    "Project",
                    Some(uuid::Uuid::new_v4()),
                    540.0,
                    None,
                    None
                )
                .is_none()
        );
        assert!(
            state
                .panel(
                    Path::new("/other/project"),
                    "Other Project",
                    Some(id),
                    540.0,
                    None,
                    None
                )
                .is_none()
        );
    }
}
