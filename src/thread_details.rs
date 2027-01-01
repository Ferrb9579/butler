//! Desktop thread workspace row and presentation from T3 Code v0.1.11.
use crate::{
    empty_workspace::muted_color,
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use incular::{
    core::SECONDARY_POINTER_BUTTON,
    prelude::*,
    widgets::{
        BackdropFilter, HitTestBehavior, Listener, MenuController, RawMenuAnchor,
        RawMenuAnchorGroup, RawTooltip, RawTooltipController, RawTooltipTriggerMode,
        TapRegionGroupId, TooltipPositionContext, TransientDismissPolicy,
        internal::ExplicitSemantics,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, OnceLock},
};
use uuid::Uuid;

const WIDTH: f32 = 280.0;
const EDGE: f32 = 12.0;
const CLEARANCE: f32 = 32.0;
/// With this much left for the chat the card is there from the start.
const MINIMUM_CHAT: f32 = 640.0;
/// With less, T3 Code's card covers the words once it is asked for. Here the
/// chat makes room for it as long as this much is left.
const LEAST_CHAT: f32 = 480.0;
const MINIMUM_HEIGHT: f32 = 160.0;
const FIND_INSET: f32 = 48.0;
const POPOVER_VERT_PADDING: f32 = 8.0;
const POPOVER_WINDOW_RESERVE: f32 = 104.0;
fn glass_color() -> Color {
    crate::theme::rgba(255, 255, 255, 213)
}
fn border_color() -> Color {
    crate::theme::rgba(24, 24, 27, 26)
}
/// Stands for every thread that has not started: they share one card state.
pub const DRAFT: Uuid = Uuid::nil();
pub const TOGGLE: &str = "Toggle thread details panel";

#[derive(Clone, Copy)]
enum CopyAction {
    WorkspacePath,
    BranchName,
}

impl CopyAction {
    fn label(self) -> &'static str {
        match self {
            Self::WorkspacePath => "Copy full path",
            Self::BranchName => "Copy branch name",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::WorkspacePath => "workspace-path",
            Self::BranchName => "branch-name",
        }
    }
}

/// Connects row actions to their owning App window's real clipboard. No system
/// clipboard is opened or written while building the layout.
#[derive(Clone, Default)]
pub struct ClipboardWriter(Arc<OnceLock<UiDispatcher>>);

impl ClipboardWriter {
    pub fn bind(&self, dispatcher: UiDispatcher) {
        let _ = self.0.set(dispatcher);
    }

    pub(crate) fn write(&self, text: String) {
        let _ = self.write_with_receipt(text);
    }

    pub(crate) fn write_markdown_selection(
        &self,
        payload: butler::file_markdown_clipboard::Payload,
    ) {
        use incular::platform::{TransferItem, TransferRepresentation};
        let item = TransferItem::new([
            TransferRepresentation::plain_text(payload.text),
            TransferRepresentation::html(payload.html),
        ])
        .expect("distinct supported transfer formats");
        if let Some(dispatcher) = self.0.get() {
            dispatcher.dispatch(move |runtime| {
                if !runtime
                    .write_clipboard(DataTransfer::single(item))
                    .is_ok_and(|report| report.written.contains(&TransferFormat::PlainText))
                {
                    eprintln!("Butler could not copy the rendered Markdown selection.");
                }
            });
        }
    }

    pub(crate) fn write_with_receipt(&self, text: String) -> std::sync::mpsc::Receiver<bool> {
        let (sender, receipt) = std::sync::mpsc::channel();
        if let Some(dispatcher) = self.0.get() {
            dispatcher.dispatch(move |runtime| {
                let copied = runtime
                    .write_clipboard(DataTransfer::plain_text(text))
                    .is_ok_and(|report| report.written.contains(&TransferFormat::PlainText));
                if !copied {
                    eprintln!("Butler could not copy the requested text to the clipboard.");
                }
                let _ = sender.send(copied);
            });
        }
        receipt
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub right: f32,
    pub top: f32,
    pub lane_right: f32,
}

pub fn inline_layout(width: f32, height: f32, padding: f32, find_open: bool) -> Option<Layout> {
    let top = EDGE + if find_open { FIND_INSET } else { 0.0 };
    let lane_right = width - WIDTH - EDGE - CLEARANCE;
    (lane_right - padding >= LEAST_CHAT && height - top - EDGE >= MINIMUM_HEIGHT).then_some(
        Layout {
            width: WIDTH,
            right: EDGE,
            top,
            lane_right,
        },
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Inline,
    /// Beside the chat too, but closed until it is asked for.
    Beside,
    Popover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presentation {
    thread: Uuid,
    pub mode: Mode,
    revision: u64,
}

pub fn mode_for_canvas(width: f32, height: f32, find_open: bool) -> Mode {
    let padding = if width >= 720.0 { 48.0 } else { 16.0 };
    match inline_layout(width, height, padding, find_open) {
        Some(layout) if layout.lane_right - padding >= MINIMUM_CHAT => Mode::Inline,
        Some(_) => Mode::Beside,
        None => Mode::Popover,
    }
}

fn popover_box(anchor: Rect, overlay: Size, find_open: bool) -> Option<Rect> {
    // ThreadDetailsCard.tsx anchors below the entire header. The transparent
    // panel shell contributes 8px padding inside each edge; the painted
    // card is capped at 280px and the Find bar reserves another 48px.
    let width = WIDTH.min(anchor.size.width - EDGE * 2.0);
    let anchor_bottom = anchor.origin.y + anchor.size.height;
    let y = anchor_bottom + POPOVER_VERT_PADDING + if find_open { FIND_INSET } else { 0.0 };
    let height =
        (overlay.height - POPOVER_WINDOW_RESERVE).min(overlay.height - y - POPOVER_VERT_PADDING);
    if width <= 0.0 || width > overlay.width || height <= 0.0 {
        return None;
    }
    let x = (anchor.origin.x + anchor.size.width - EDGE - width).clamp(0.0, overlay.width - width);
    Some(Rect::from_origin_size(
        Offset::new(x, y),
        Size::new(width, height),
    ))
}

#[derive(Clone)]
pub struct Visibility {
    // A profile stores only exceptions to the default-open inline state.
    // Read an individual marker once when its thread is first shown so no
    // directory scan, project access or persistence mutation happens in layout.
    profile: Option<PathBuf>,
    hydrated: Rc<RefCell<BTreeMap<Uuid, bool>>>,
    overrides: Signal<BTreeMap<Uuid, bool>>,
    // A popup belongs to one contiguous presentation, not the thread's
    // durable inline setting. Rebuilding after resize or navigation expires
    // the previous token without a reactive write from inside layout.
    current: Rc<Cell<Option<Presentation>>>,
    revision: Rc<Cell<u64>>,
    popover: Signal<Option<Presentation>>,
    details_focus: FocusNode,
    content_focus: FocusNode,
    path_menu_focus: FocusNode,
    branch_menu_focus: FocusNode,
    commit_menu: MenuController,
    breakdown_tooltip: RawTooltipController,
}

impl Default for Visibility {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Visibility {
    pub fn new(profile: Option<PathBuf>) -> Self {
        let content_focus = FocusNode::new();
        content_focus.set_skip_traversal(true);
        let path_menu_focus = FocusNode::new();
        path_menu_focus.set_skip_traversal(true);
        let branch_menu_focus = FocusNode::new();
        branch_menu_focus.set_skip_traversal(true);
        Self {
            profile,
            hydrated: Rc::new(RefCell::new(BTreeMap::new())),
            overrides: Signal::new(BTreeMap::new()),
            current: Rc::new(Cell::new(None)),
            revision: Rc::new(Cell::new(0)),
            popover: Signal::new(None),
            details_focus: FocusNode::new(),
            content_focus,
            path_menu_focus,
            branch_menu_focus,
            commit_menu: MenuController::new(),
            breakdown_tooltip: RawTooltipController::new(),
        }
    }

    pub fn is_open(&self, thread: Uuid) -> bool {
        if let Some(open) = self.overrides.get().get(&thread) {
            return *open;
        }
        *self.hydrated.borrow_mut().entry(thread).or_insert_with(|| {
            !self.profile.as_deref().is_some_and(|profile| {
                inline_closed(profile, &closed_marker(thread)).unwrap_or(false)
            })
        })
    }

    fn toggle(&self, thread: Uuid) {
        let open = !self.is_open(thread);
        if let Some(profile) = &self.profile
            && let Err(error) = save_closed(profile, &closed_marker(thread), !open)
        {
            // A state directory that cannot be written should not break the
            // working in-session toggle. Never write any project as a fallback.
            eprintln!("Butler could not save inline thread details: {error}");
        }
        if open {
            self.details_focus.request_focus();
        } else if self.details_focus.has_focus() {
            self.content_focus.request_focus();
        }
        let mut overrides = self.overrides.get();
        overrides.insert(thread, open);
        self.overrides.set(overrides);
    }

    pub fn present(&self, selection: Option<(Uuid, Mode)>) -> Option<Presentation> {
        let current = self.current.get();
        if current.map(|value| (value.thread, value.mode)) == selection {
            return current;
        }
        let revision = self.revision.get().wrapping_add(1);
        self.revision.set(revision);
        let next = selection.map(|(thread, mode)| Presentation {
            thread,
            mode,
            revision,
        });
        self.current.set(next);
        next
    }

    pub fn popover_open(&self, presentation: Presentation) -> bool {
        presentation.mode == Mode::Popover && self.open(presentation)
    }

    pub fn open(&self, presentation: Presentation) -> bool {
        match presentation.mode {
            Mode::Inline => self.is_open(presentation.thread),
            Mode::Beside | Mode::Popover => {
                self.current.get() == Some(presentation) && self.popover.get() == Some(presentation)
            }
        }
    }

    fn toggle_presentation(&self, presentation: Presentation) {
        if self.current.get() != Some(presentation) {
            return;
        }
        if presentation.mode == Mode::Inline {
            self.toggle(presentation.thread);
        } else if self.open(presentation) {
            self.close_popover(presentation);
        } else {
            self.details_focus.request_focus();
            self.popover.set(Some(presentation));
        }
    }

    pub(crate) fn close_popover(&self, presentation: Presentation) {
        if presentation.mode == Mode::Inline || !self.open(presentation) {
            return;
        }
        if self.details_focus.has_focus() {
            self.content_focus.request_focus();
        }
        self.popover.set(None);
    }

    pub fn content(&self, child: impl Into<Widget>) -> Widget {
        Focus::new(child).node(self.content_focus.clone()).into()
    }
}

fn closed_marker(thread: Uuid) -> String {
    format!("thread-details-inline-closed-{thread}")
}

fn invalid_marker() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid inline details marker")
}

#[cfg(unix)]
mod persistence {
    use super::*;
    use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
    use rustix::io::Errno;
    use std::fs::File;

    fn profile_directory(profile: &Path) -> io::Result<File> {
        // Bind relative marker operations to the same directory handle for
        // both metadata checks and mutations. The configured profile itself
        // must be a real directory, not a symlink substituted at its leaf.
        Ok(fs::open(
            profile,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into())
    }

    fn has_marker(profile: &File, name: &str) -> io::Result<bool> {
        match fs::statat(profile, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat)
                if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                    && stat.st_size == 0 =>
            {
                Ok(true)
            }
            Ok(_) => Err(invalid_marker()),
            Err(Errno::NOENT) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn inline_closed(profile: &Path, name: &str) -> io::Result<bool> {
        has_marker(&profile_directory(profile)?, name)
    }

    pub(super) fn save_closed(profile: &Path, name: &str, closed: bool) -> io::Result<()> {
        let profile = profile_directory(profile)?;
        if closed {
            // An exclusive, empty file commits the entire marker in one
            // operation; unrelated threads never share an overwritten record.
            match fs::openat(
                &profile,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(marker) => fs::fsync(marker)?,
                Err(Errno::EXIST) if has_marker(&profile, name)? => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        } else {
            if !has_marker(&profile, name)? {
                return Ok(());
            }
            match fs::unlinkat(&profile, name, AtFlags::empty()) {
                Ok(()) => {}
                Err(Errno::NOENT) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
        fs::fsync(profile)?;
        Ok(())
    }
}

#[cfg(not(unix))]
mod persistence {
    use super::*;
    use std::fs::{self, OpenOptions};

    fn path(profile: &Path, name: &str) -> io::Result<PathBuf> {
        if !fs::symlink_metadata(profile)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "invalid profile directory",
            ));
        }
        Ok(profile.join(name))
    }

    fn has_marker(marker: &Path) -> io::Result<bool> {
        match fs::symlink_metadata(marker) {
            Ok(metadata) if metadata.is_file() && metadata.len() == 0 => Ok(true),
            Ok(_) => Err(invalid_marker()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(super) fn inline_closed(profile: &Path, name: &str) -> io::Result<bool> {
        has_marker(&path(profile, name)?)
    }

    pub(super) fn save_closed(profile: &Path, name: &str, closed: bool) -> io::Result<()> {
        let marker = path(profile, name)?;
        if closed {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
            {
                Ok(file) => file.sync_all(),
                Err(error)
                    if error.kind() == io::ErrorKind::AlreadyExists && has_marker(&marker)? =>
                {
                    Ok(())
                }
                Err(error) => Err(error),
            }
        } else if has_marker(&marker)? {
            match fs::remove_file(marker) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            }
        } else {
            Ok(())
        }
    }
}

use persistence::{inline_closed, save_closed};

#[derive(Clone)]
pub struct LocalDetails {
    pub thread: Uuid,
    pub machine: String,
    /// As that computer has it.
    pub path: PathBuf,
    pub on_server: bool,
    pub visibility: Visibility,
    pub presentation: Presentation,
    pub popover_open: bool,
    pub inline_open: bool,
    pub clipboard: ClipboardWriter,
    pub branch: Option<String>,
    pub open_review: Option<std::rc::Rc<dyn Fn()>>,
    pub changes: Option<std::rc::Rc<butler::git_action_state::ChangesTotals>>,
    pub git: Option<crate::git_controls::Row>,
    /// The checkout's branches, once they are read.
    pub branches: Option<crate::branch_menu::Branches>,
    pub editors: Option<crate::open_in::Editors>,
    pub actions: Option<crate::action_controls::Actions>,
    pub servers: Option<crate::server_list::Shown>,
    /// Offered when the project folder is not a repository yet.
    pub initialize_git: Option<std::rc::Rc<dyn Fn()>>,
}

impl LocalDetails {
    pub fn toggle(&self) {
        self.visibility.toggle_presentation(self.presentation);
    }

    pub fn toggle_button(&self) -> Widget {
        let open = match self.presentation.mode {
            Mode::Inline | Mode::Beside => self.inline_open,
            Mode::Popover => self.popover_open,
        };
        let next = self.clone();
        let control = Button::with_child(
            TOGGLE,
            icon("square-menu", 16.0, crate::theme::rgba(24, 24, 27, 204)),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(28.0, 28.0))
                .padding(EdgeInsets::ZERO)
                .background(if open {
                    crate::theme::rgba(244, 244, 245, 255)
                } else {
                    Color::TRANSPARENT
                }),
        )
        .on_click(move || next.toggle());
        let button = Widget::from(crate::tooltip::tip(
            "Toggle thread details",
            Widget::from(control).semantics(
                ExplicitSemantics::new(SemanticRole::Button)
                    .label(TOGGLE)
                    .state(SemanticState {
                        toggled: Some(open),
                        ..SemanticState::default()
                    }),
            ),
        ));
        self.popover_region(button)
    }

    fn group(&self) -> TapRegionGroupId {
        TapRegionGroupId::named(format!("butler-thread-details-{}", self.thread))
    }

    pub fn popover_region(&self, child: Widget) -> Widget {
        if self.presentation.mode == Mode::Popover {
            TapRegion::new(child).group_id(self.group()).into()
        } else {
            child
        }
    }

    pub fn header(&self, header: Widget, find_open: bool) -> Widget {
        let detail = self.clone();
        let dismiss = self.visibility.clone();
        let presentation = self.presentation;
        OverlayPortal::new(header)
            .role(TransientRole::Popover)
            .show(self.popover_open)
            .dismiss_policy(TransientDismissPolicy {
                outside_pointer: false, // handled by the shared Find/trigger/card group
                escape: true,
                back: true,
                focus_loss: false, // generic FocusLost cannot exempt the sibling Find bar
                parent_deactivation: true,
            })
            .on_dismiss(move |_| dismiss.close_popover(presentation))
            .overlay_child_layout_builder(move |_, layout| {
                let Some(bounds) = popover_box(layout.anchor_rect, layout.overlay_size, find_open)
                else {
                    return SizedBox::shrink().into();
                };
                let close = detail.visibility.clone();
                let row = TapRegion::new(detail.card_with_height(bounds.size.height, true))
                    .group_id(detail.group())
                    .on_tap_outside(move |_| close.close_popover(presentation));
                Stack::new([Positioned::new(row)
                    .left(bounds.origin.x)
                    .top(bounds.origin.y)
                    .width(bounds.size.width)])
                .into()
            })
            .into()
    }

    pub fn card(&self) -> Widget {
        self.card_with_height(f32::INFINITY, false)
    }

    fn copy_menu(&self, row: Widget, action: CopyAction, value: String) -> Widget {
        let menu = MenuController::new();
        // Opening a raw context menu places focus in its own scope so Escape
        // dismisses that menu rather than an unrelated surface in the window.
        let focus = match action {
            CopyAction::WorkspacePath => self.visibility.path_menu_focus.clone(),
            CopyAction::BranchName => self.visibility.branch_menu_focus.clone(),
        };
        let close = menu.clone();
        let clipboard = self.clipboard.clone();
        let popup = RawMenuAnchor::new(menu, move |_, layout| {
            let margin = 4.0;
            let width = 144.0;
            let height = 36.0;
            let position = layout.position.unwrap_or(Offset::ZERO);
            let x = (layout.anchor_rect.origin.x + position.x).clamp(
                margin,
                (layout.overlay_size.width - width - margin).max(margin),
            );
            let y = (layout.anchor_rect.origin.y + position.y).clamp(
                margin,
                (layout.overlay_size.height - height - margin).max(margin),
            );
            let click = close.clone();
            let clipboard = clipboard.clone();
            let value = value.clone();
            let row = Button::new(action.label())
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(width - margin * 2.0, 28.0))
                        .alignment(Alignment::CENTER_LEFT)
                        .padding(EdgeInsets::symmetric(8.0, 0.0))
                        .border_radius(4.0)
                        .text_style(
                            typography::interface()
                                .font_size(14.0)
                                .line_height_absolute(20.0),
                        ),
                )
                .on_click(move || {
                    click.close();
                    clipboard.write(value.clone());
                });
            let panel = Container::new()
                .height(height)
                .width(width)
                .padding(EdgeInsets::all(margin))
                .decoration(
                    BoxDecoration::new()
                        .color(glass_color())
                        .border(Border::new(1.0, border_color()))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(row);
            let panel = ClipRRect::new(8.0, BackdropFilter::blur(12.0, panel));
            let dismiss = close.clone();
            let panel = TapRegion::new(panel)
                .group_id(layout.tap_region_group_id.clone())
                .on_tap_outside(move |_| dismiss.close());
            Stack::new([Positioned::new(panel).left(x).top(y).width(width)]).into()
        })
        .child(Focus::new(row).node(focus.clone()))
        .child_focus_node(focus)
        .builder(|_, menu, row| {
            let open = menu.clone();
            Listener::new(row.expect("workspace row"))
                .behavior(HitTestBehavior::Opaque)
                .on_pointer_down(move |press| {
                    if press.button == Some(SECONDARY_POINTER_BUTTON) {
                        open.open(Some(press.local_position));
                    }
                })
                .into()
        });
        Widget::from(popup)
            .with_key(format!("{}-{}", action.key(), self.presentation.revision).as_str())
    }

    fn card_with_height(&self, max_height: f32, dialog: bool) -> Widget {
        let path = self.path.to_string_lossy().into_owned();
        let row_text = Widget::from(
            Text::new(&self.machine)
                .style(
                    typography::interface()
                        .font_size(13.0)
                        .font_weight(FontWeight::W500)
                        .line_height_absolute(18.0)
                        .color(crate::theme::rgba(24, 24, 27, 204)),
                )
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis),
        );
        let (glyph, kind) = if self.on_server {
            ("server", "Server")
        } else {
            ("monitor", "Local")
        };
        let row = Container::new()
            .height(32.0)
            .padding(EdgeInsets::symmetric(10.0, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(
                Row::new([
                    icon(glyph, 16.0, muted_color()),
                    Expanded::new(row_text).into(),
                    icon("folder", 16.0, muted_color()),
                ])
                .spacing(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let row = Widget::from(crate::tooltip::tip(
            &path,
            incular::widgets::ExcludeSemantics::new(row),
        ))
        .semantics(
            ExplicitSemantics::new(SemanticRole::Text)
                .label(format!("Run context: {}, {kind} workspace", self.machine))
                .state(SemanticState {
                    tooltip: Some(path),
                    ..SemanticState::default()
                }),
        );
        // The pinned runtime dismisses every Escape-enabled portal together;
        // don't mount a nested menu that would close compact details too.
        // A non-UTF-8 path also has no exact plain-text encoding.
        let row = if !dialog && let Some(path) = self.path.to_str() {
            self.copy_menu(row, CopyAction::WorkspacePath, path.to_owned())
        } else {
            row
        };
        let (sections, content_height) = self.card_sections(row, !dialog);
        let body = Container::new()
            .width(WIDTH)
            .constraints(Constraints::new(0.0, WIDTH, 0.0, max_height))
            .decoration(
                BoxDecoration::new()
                    .color(glass_color())
                    .border(Border::new(1.0, border_color()))
                    .border_radius(BorderRadius::circular(16.0)),
            )
            .child(if dialog && max_height < content_height {
                Widget::from(SingleChildScrollView::new(sections))
            } else {
                sections
            });
        Focus::new(
            Widget::from(ClipRRect::new(16.0, BackdropFilter::blur(12.0, body))).semantics(
                ExplicitSemantics::new(if dialog {
                    SemanticRole::Dialog
                } else {
                    SemanticRole::GenericContainer
                })
                .label("Thread details"),
            ),
        )
        .node(self.visibility.details_focus.clone())
        .into()
    }

    /// The suggested Git step with its menu, or how the running one is doing.
    fn git_row(&self, row: &crate::git_controls::Row) -> (Widget, f32) {
        use crate::git_controls::{Note, action_icon, elapsed};
        use butler::git_action_state::Quick;

        let note = |icon_name: &str, tint, title: &str, detail: Option<&str>, end| {
            let mut lines = vec![detail_label(title, strong_color(), 13.0)];
            if let Some(detail) = detail {
                lines.push(
                    crate::tooltip::tip(detail, detail_label(detail, muted_color(), 11.0))
                        .prefer_below(true)
                        .into(),
                );
            }
            let mut cells = vec![
                icon(icon_name, 16.0, tint),
                Expanded::new(
                    Column::new(lines)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Start),
                )
                .into(),
            ];
            cells.extend(end);
            let tall = if detail.is_some() { 48.0 } else { 32.0 };
            let line: Widget = Container::new()
                .height(tall)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(
                    Row::new(cells)
                        .spacing(10.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into();
            (
                incular::widgets::Semantics::new(line)
                    .role(SemanticRole::Status)
                    .label(title)
                    .explicit_child_nodes(true)
                    .into(),
                tall,
            )
        };
        match &row.note {
            Some(Note::Running { status, since }) => {
                let time = detail_label(&elapsed(*since), muted_color(), 11.0);
                return note("loader-circle", muted_color(), status, None, Some(time));
            }
            Some(Note::Succeeded { outcome, .. }) => {
                let view = outcome.url.clone().map(|url| {
                    let label = if url.contains("/pull/") {
                        "View PR"
                    } else {
                        "View"
                    };
                    note_button(label, move || open_link(&url))
                });
                return note(
                    "check",
                    crate::theme::rgba(0, 153, 102, 255),
                    &outcome.title,
                    outcome.detail.as_deref(),
                    view,
                );
            }
            Some(Note::Failed { title, reason }) => {
                let dismiss = row.dismiss.clone();
                return note(
                    "circle-alert",
                    crate::ui::destructive_color(),
                    title,
                    Some(reason),
                    Some(note_button("Dismiss", move || dismiss())),
                );
            }
            None => {}
        }

        let (label, action, reason) = match &row.quick {
            Quick::Available { label, action } => (label.clone(), Some(*action), None),
            Quick::Hint { label, reason } => ((*label).to_owned(), None, Some(reason.clone())),
        };
        let run = row.run.clone();
        let primary = Button::with_child(
            &label,
            Row::new([
                icon(action_icon(action, &label), 16.0, muted_color()),
                Expanded::new(detail_label(
                    &label,
                    if action.is_some() {
                        strong_color()
                    } else {
                        muted_color()
                    },
                    13.0,
                ))
                .into(),
            ])
            .spacing(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(32.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .alignment(Alignment::CENTER_LEFT),
        )
        .enabled(action.is_some())
        .on_click(move || {
            if let Some(action) = action {
                run(action);
            }
        });
        let primary: Widget = match reason {
            Some(reason) => crate::tooltip::tip(reason, primary)
                .prefer_below(true)
                .into(),
            None => primary.into(),
        };
        let menu = self.visibility.commit_menu.clone();
        let toggle = menu.clone();
        let arrow = Button::with_child(
            "Git action options",
            icon("chevron-down", 16.0, muted_color()),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .padding(EdgeInsets::ZERO)
                .fixed_size(Size::new(32.0, 32.0)),
        )
        .enabled(!row.items.is_empty())
        .on_click(move || {
            if toggle.is_open() {
                toggle.close();
            } else {
                toggle.open(None);
            }
        });
        let group = Row::new([
            Widget::from(Expanded::new(primary)),
            crate::tooltip::tip("Git action options", arrow)
                .prefer_below(false)
                .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let row_close = menu.clone();
        let (items, pick) = (row.items.clone(), row.pick.clone());
        let anchor = RawMenuAnchor::new(menu, move |_, layout| {
            let rows: Vec<Widget> = items
                .iter()
                .map(|(item, reason)| {
                    let (menu, pick, action) = (row_close.clone(), pick.clone(), item.action);
                    let button = Button::with_child(
                        format!("Git action: {}", item.label),
                        Row::new([
                            icon(
                                action_icon(Some(item.action), &item.label),
                                16.0,
                                muted_color(),
                            ),
                            detail_label(
                                &item.label,
                                if item.enabled {
                                    strong_color()
                                } else {
                                    muted_color()
                                },
                                13.0,
                            ),
                        ])
                        .spacing(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center)
                        .into(),
                    )
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .height(28.0)
                            .padding(EdgeInsets::symmetric(8.0, 0.0))
                            .alignment(Alignment::CENTER_LEFT),
                    )
                    .enabled(item.enabled)
                    .on_click(move || {
                        menu.close();
                        pick(action);
                    });
                    match reason {
                        Some(reason) => crate::tooltip::tip(reason, button)
                            .prefer_below(false)
                            .into(),
                        None => button.into(),
                    }
                })
                .collect();
            let height = 10.0 + 28.0 * rows.len() as f32;
            let width = layout
                .anchor_rect
                .size
                .width
                .min(layout.overlay_size.width - 8.0)
                .max(0.0);
            let max_x = (layout.overlay_size.width - width - 4.0).max(4.0);
            let x = layout.anchor_rect.origin.x.clamp(4.0, max_x);
            let max_y = (layout.overlay_size.height - height - 4.0).max(4.0);
            let y = (layout.anchor_rect.origin.y + layout.anchor_rect.size.height + 4.0)
                .clamp(4.0, max_y);
            let panel = Container::new()
                .width(width)
                .height(height)
                .padding(EdgeInsets::all(4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(glass_color())
                        .border(Border::new(1.0, border_color()))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(Column::new(rows).cross_axis_alignment(CrossAxisAlignment::Stretch));
            let panel = ClipRRect::new(8.0, BackdropFilter::blur(12.0, panel));
            let dismiss = row_close.clone();
            let body = TapRegion::new(panel)
                .group_id(layout.tap_region_group_id.clone())
                .on_tap_outside(move |_| dismiss.close());
            Stack::new([Positioned::new(body).left(x).top(y).width(width)]).into()
        })
        .child(group)
        .into();
        (anchor, 32.0)
    }

    fn card_sections(&self, workspace: Widget, contextual_copy: bool) -> (Widget, f32) {
        let section = |row: Widget| -> Widget {
            Container::new()
                .padding(EdgeInsets::from_ltrb(8.0, 8.0, 8.0, 10.0))
                .child(row)
                .into()
        };
        let mut first = vec![workspace];
        let mut first_height = 52.0;
        if let Some(editors) = &self.editors {
            let (row, height) = editors.row();
            first.push(row);
            first_height += height;
        }
        if let Some(actions) = &self.actions {
            let (row, height) = actions.row();
            first.push(row);
            first_height += height;
        }
        let mut sections = vec![section(
            Column::new(first)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into(),
        )];
        if let Some(branch) = &self.branch {
            let row = Self::branch_row(branch);
            // The chevron and the click only come with something to choose.
            let row = match &self.branches {
                Some(branches) => branches.menu(|open| {
                    detail_select(
                        &format!("Branch: {branch}"),
                        "git-branch",
                        branch,
                        move || open(),
                    )
                }),
                None => row,
            };
            let row = if contextual_copy {
                self.copy_menu(row, CopyAction::BranchName, branch.clone())
            } else {
                row
            };
            sections.push(
                Container::new()
                    .height(1.0)
                    .color(crate::theme::rgba(24, 24, 27, 17))
                    .into(),
            );
            sections.push(section(row));
        }
        let mut content_height = first_height + if sections.len() == 1 { 0.0 } else { 51.0 };
        let mut git_rows = Vec::new();
        let mut git_height = 0.0;
        if let Some(start) = &self.initialize_git {
            let start = start.clone();
            git_rows.push(detail_button(
                "Initialize Git",
                "git-branch-plus",
                "Initialize Git",
                move || start(),
            ));
            git_height += 32.0;
        }
        if let Some(row) = &self.git {
            let (widget, height) = self.git_row(row);
            git_rows.push(widget);
            git_height += height;
            if let Some(request) = &row.pull_request {
                let url = request.url.clone();
                git_rows.push(detail_button(
                    &format!("View PR #{}", request.number),
                    "git-pull-request-arrow",
                    &format!("#{} {}", request.number, request.title),
                    move || open_link(&url),
                ));
                git_height += 32.0;
            }
        }
        if let Some(open) = &self.open_review {
            let open = open.clone();
            let label = crate::empty_workspace::label(
                "Changes",
                13.0,
                FontWeight::W500,
                crate::theme::rgba(24, 24, 27, 204),
            );
            let mut items = vec![label];
            if let Some(total) = &self.changes {
                let caption = total.base_caption();
                let label = Text::new(&caption)
                    .style(
                        typography::interface()
                            .font_size(13.0)
                            .line_height_absolute(18.0)
                            .color(muted_color()),
                    )
                    .max_lines(Some(1))
                    .soft_wrap(false)
                    .overflow(TextOverflow::Ellipsis);
                items.extend([
                    Expanded::new(crate::tooltip::tip(&caption, label).prefer_below(false)).into(),
                    Padding::new(
                        EdgeInsets::only(8.0, 0.0, 0.0, 0.0),
                        Row::new([
                            changes_count('+', total.additions),
                            changes_count('-', total.deletions),
                        ])
                        .spacing(8.0),
                    )
                    .into(),
                ]);
            }
            let button = Button::with_child(
                "Changes",
                Row::new([
                    icon("file-diff", 16.0, muted_color()),
                    Expanded::new(
                        Row::new(items)
                            .spacing(6.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center),
                    )
                    .into(),
                ])
                .spacing(10.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(32.0)
                    .padding(EdgeInsets::symmetric(10.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT),
            )
            .on_click(move || open());
            let button = Widget::from(button);
            let button = if let Some(total) = &self.changes {
                let mut semantics = ExplicitSemantics::new(SemanticRole::Button)
                    .label("Changes")
                    .value(total.accessibility_summary());
                let categories = total
                    .breakdown
                    .rows()
                    .map(|(kind, counts)| {
                        format!(
                            "{}: {} added, {} removed",
                            kind.label(),
                            counts.additions,
                            counts.deletions
                        )
                    })
                    .collect::<Vec<_>>();
                if !categories.is_empty() {
                    semantics = semantics.description(categories.join("; "));
                }
                let described = button.semantics(semantics);
                if total.additions != 0 || total.deletions != 0 {
                    let snapshot = total.clone();
                    RawTooltip::with_builder(described, move || change_breakdown(&snapshot))
                        .controller(self.visibility.breakdown_tooltip.clone())
                        .trigger_mode(RawTooltipTriggerMode::Manual)
                        .prefer_below(true)
                        .vertical_offset(4.0)
                        .position_delegate(change_breakdown_position)
                        .enable_tap_to_dismiss(false)
                        .into()
                } else {
                    described
                }
            } else {
                button
            };
            git_rows.push(button);
            git_height += 32.0;
        }
        if !git_rows.is_empty() {
            content_height += 18.0 + git_height;
            sections.push(section(
                Column::new(git_rows)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into(),
            ));
        }
        if let Some((rows, height)) = self.servers.as_ref().and_then(|servers| servers.section()) {
            content_height += 19.0 + height;
            sections.push(
                Container::new()
                    .height(1.0)
                    .color(crate::theme::rgba(24, 24, 27, 17))
                    .into(),
            );
            sections.push(section(rows));
        }
        let content = Column::new(sections)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch);
        let content = if contextual_copy {
            // Secondary-clicking the other row replaces, rather than stacks,
            // the first row's context menu.
            Widget::from(RawMenuAnchorGroup::new(MenuController::new(), content))
        } else {
            content.into()
        };
        (content, content_height)
    }

    fn branch_row(branch: &str) -> Widget {
        let caption = Text::new(branch)
            .style(
                typography::interface()
                    .font_size(13.0)
                    .font_weight(FontWeight::W500)
                    .line_height_absolute(18.0)
                    .color(crate::theme::rgba(24, 24, 27, 204)),
            )
            .max_lines(Some(1))
            .overflow(TextOverflow::Ellipsis);
        incular::widgets::Semantics::new(incular::widgets::ExcludeSemantics::new(
            Container::new()
                .height(32.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(
                    Row::new([
                        icon("git-branch", 16.0, muted_color()),
                        Expanded::new(caption).into(),
                    ])
                    .spacing(10.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
        ))
        .container(true)
        .role(SemanticRole::Text)
        .label(format!("Branch: {branch}"))
        .into()
    }
}

pub(crate) fn strong_color() -> Color {
    crate::theme::rgba(24, 24, 27, 204)
}

pub(crate) fn detail_label(text: &str, color: Color, size: f32) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(size)
                .font_weight(if size > 12.0 {
                    FontWeight::W500
                } else {
                    FontWeight::W400
                })
                .line_height_absolute(size + 5.0)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

pub(crate) fn detail_button(
    name: &str,
    icon_name: &str,
    text: &str,
    action: impl Fn() + 'static,
) -> Widget {
    Button::with_child(
        name,
        Row::new([
            icon(icon_name, 16.0, muted_color()),
            Expanded::new(detail_label(text, strong_color(), 13.0)).into(),
        ])
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .height(32.0)
            .padding(EdgeInsets::symmetric(10.0, 0.0))
            .alignment(Alignment::CENTER_LEFT),
    )
    .on_click(action)
    .into()
}

pub(crate) fn open_link(url: &str) {
    if let Err(error) = open::that_detached(url) {
        eprintln!("Butler: could not open the browser: {error}");
    }
}

/// A row that opens a menu, with its chevron at the end.
fn detail_select(name: &str, icon_name: &str, text: &str, action: impl Fn() + 'static) -> Widget {
    Button::with_child(
        name,
        Row::new([
            icon(icon_name, 16.0, muted_color()),
            Expanded::new(detail_label(text, strong_color(), 13.0)).into(),
            icon("chevron-down", 14.0, muted_color()),
        ])
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .height(32.0)
            .padding(EdgeInsets::symmetric(10.0, 0.0))
            .alignment(Alignment::CENTER_LEFT),
    )
    .on_click(action)
    .into()
}

fn note_button(label: &str, action: impl Fn() + 'static) -> Widget {
    Button::new(label)
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(24.0)
                .padding(EdgeInsets::symmetric(6.0, 0.0))
                .text_style(
                    typography::interface()
                        .font_size(12.0)
                        .line_height_absolute(16.0),
                ),
        )
        .on_click(action)
        .into()
}

// T3 Base UI uses the trigger rectangle's edge (not its center point)
// for sideOffset, with a five-pixel collision inset. The raw tooltip's
// position delegate exposes both sizes, so no framework override is needed.
fn change_breakdown_position(context: TooltipPositionContext) -> Offset {
    let TooltipPositionContext {
        target,
        target_size,
        tooltip_size,
        overlay_size,
        prefer_below,
        vertical_offset,
    } = context;
    let margin = 5.0;
    let bottom = (overlay_size.height - margin - tooltip_size.height).max(margin);
    let right = (overlay_size.width - margin - tooltip_size.width).max(margin);
    let below = target.y + target_size.height / 2.0 + vertical_offset;
    let above = target.y - target_size.height / 2.0 - vertical_offset - tooltip_size.height;
    let y = match (below <= bottom, above >= margin) {
        (true, true) => {
            if prefer_below {
                below
            } else {
                above
            }
        }
        (true, false) => below,
        (false, true) => above,
        (false, false) => {
            if below - bottom < margin - above {
                below
            } else {
                above
            }
        }
    };
    Offset::new(
        (target.x - tooltip_size.width / 2.0).clamp(margin, right),
        y.clamp(margin, bottom),
    )
}

fn change_breakdown(total: &butler::git_action_state::ChangesTotals) -> Widget {
    use butler::{changed_file_kind::Totals, git_action_state::format_count};
    let mut data: Vec<_> = total
        .breakdown
        .rows()
        .map(|(kind, counts)| (kind.label(), counts))
        .collect();
    data.push((
        "Total",
        Totals {
            additions: total.additions,
            deletions: total.deletions,
        },
    ));
    let label = typography::interface()
        .font_size(12.0)
        .line_height_absolute(16.0)
        .color(crate::theme::rgba(24, 24, 27, 255));
    let numbers = TextStyle::new()
        .font_family(crate::typography::code_family())
        .fallback_family(FontFamily::Monospace)
        .font_size(12.0)
        .line_height_absolute(16.0)
        .font_features(r#""tnum" 1"#);
    let raw = |value, sign| format!("{sign}{}", format_count(value));
    let width = |val: &str, style: &TextStyle| {
        incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(val).style(style.clone()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or_default()
        .ceil()
    };
    let columns = data.iter().fold([0.0_f32; 3], |old, (name, line)| {
        [
            old[0].max(width(name, &label)),
            old[1].max(width(&raw(line.additions, '+'), &numbers)),
            old[2].max(width(&raw(line.deletions, '-'), &numbers)),
        ]
    });
    let row = |name: &str, line: Totals| -> Widget {
        let cell = |value: String, paint: TextStyle, dim: f32, align| {
            SizedBox::new().width(dim).child(
                Text::new(value)
                    .style(paint)
                    .align(align)
                    .soft_wrap(false)
                    .max_lines(Some(1)),
            )
        };
        let visual = Row::new([
            Widget::from(cell(
                name.into(),
                label.clone(),
                columns[0],
                TextAlign::Start,
            )),
            cell(
                raw(line.additions, '+'),
                numbers
                    .clone()
                    .color(crate::theme::added(Color::rgba(4, 120, 87, 255))),
                columns[1],
                TextAlign::Right,
            )
            .into(),
            cell(
                raw(line.deletions, '-'),
                numbers
                    .clone()
                    .color(crate::theme::removed(Color::rgba(251, 44, 54, 255))),
                columns[2],
                TextAlign::Right,
            )
            .into(),
        ])
        .spacing(16.0)
        .main_axis_size(MainAxisSize::Min);
        Widget::from(visual).with_key(format!("details-breakdown-{name}").as_str())
    };
    let mut rendered = Vec::new();
    for (i, (name, line)) in data.iter().enumerate() {
        if i + 1 == data.len() {
            rendered.push(
                Container::new()
                    .width(columns.iter().sum::<f32>() + 32.0)
                    .height(1.0)
                    .color(border_color())
                    .into(),
            );
        }
        rendered.push(row(name, *line));
    }
    let grid_width = columns.iter().sum::<f32>() + 32.0;
    let grid_height = data.len() as f32 * 20.0 + 1.0;
    Container::new()
        .width(grid_width + 18.0)
        .height(grid_height + 14.0)
        .padding(EdgeInsets::symmetric(8.0, 6.0))
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::white())
                .border(Border::new(1.0, border_color()))
                .border_radius(BorderRadius::circular(8.0))
                .box_shadow([
                    BoxShadow::new(Color::rgba(0, 0, 0, 13), Offset::new(0.0, 4.0), 6.0, -1.0),
                    BoxShadow::new(Color::rgba(0, 0, 0, 13), Offset::new(0.0, 2.0), 4.0, -2.0),
                ]),
        )
        .child(
            Column::new(rendered)
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Start),
        )
        .into()
}

fn changes_count(sign: char, value: u64) -> Widget {
    let color = match (sign, value) {
        (_, 0) => muted_color(),
        ('+', _) => crate::theme::added(Color::rgba(4, 120, 87, 255)),
        _ => crate::theme::removed(Color::rgba(185, 28, 28, 255)),
    };
    Text::new(format!(
        "{sign}{}",
        butler::git_action_state::format_count(value)
    ))
    .style(
        TextStyle::new()
            .font_family(crate::typography::code_family())
            .fallback_family(FontFamily::Monospace)
            .font_size(13.0)
            .line_height_absolute(18.0)
            .font_features(r#""tnum" 1"#)
            .color(color),
    )
    .max_lines(Some(1))
    .soft_wrap(false)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler::RealPath;

    #[test]
    fn changes_breakdown_uses_the_trigger_edge_and_flips_inside_the_viewport() {
        let wide = TooltipPositionContext {
            target: Offset::new(1128.0, 210.0),
            target_size: Size::new(260.0, 32.0),
            tooltip_size: Size::new(106.0, 55.0),
            overlay_size: Size::new(1280.0, 800.0),
            prefer_below: true,
            vertical_offset: 4.0,
        };
        assert_eq!(change_breakdown_position(wide), Offset::new(1075.0, 230.0));
        assert_eq!(
            change_breakdown_position(TooltipPositionContext {
                target: Offset::new(1268.0, 775.0),
                ..wide
            }),
            Offset::new(1169.0, 700.0)
        );
    }

    #[test]
    fn desktop_layout_reserves_the_lane_and_moves_below_find() {
        let closed_find = inline_layout(1024.0, 760.0, 48.0, false).unwrap();
        assert_eq!(
            (closed_find.width, closed_find.right, closed_find.top),
            (280.0, 12.0, 12.0)
        );
        assert_eq!(closed_find.lane_right - 48.0, 652.0);
        let open_find = inline_layout(1024.0, 760.0, 48.0, true).unwrap();
        assert_eq!(open_find.top - closed_find.top, 48.0);
        assert!(inline_layout(852.0, 184.0, 48.0, false).is_some());
        assert!(inline_layout(851.0, 184.0, 48.0, false).is_none());
        assert!(inline_layout(852.0, 183.0, 48.0, false).is_none());
        assert!(inline_layout(852.0, 231.0, 48.0, true).is_none());
        let mode = |width| mode_for_canvas(width, 760.0, false);
        assert_eq!(mode(1012.0), Mode::Inline);
        assert_eq!(mode(1011.0), Mode::Beside);
        assert_eq!(mode(852.0), Mode::Beside);
        assert_eq!(mode(851.0), Mode::Popover);
    }

    #[test]
    fn visibility_is_independent_per_thread() {
        let visibility = Visibility::default();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        assert!(visibility.is_open(first));
        visibility.toggle(first);
        assert!(!visibility.is_open(first));
        assert!(visibility.is_open(second));
        visibility.toggle(first);
        assert!(visibility.is_open(first));
    }
    #[test]
    fn popup_geometry_uses_full_header_and_does_not_inherit_inline_gap() {
        let overlay = Size::new(1000.0, 800.0);
        let header = Rect::from_origin_size(Offset::new(256.0, 0.0), Size::new(744.0, 40.0));
        let gap = popover_box(header, overlay, false).unwrap();
        assert_eq!(gap.origin, Offset::new(708.0, 48.0));
        assert_eq!(gap.size.width, 280.0);
        let with_find = popover_box(header, overlay, true).unwrap();
        assert_eq!(with_find.origin, Offset::new(708.0, 96.0));
        assert_eq!(with_find.size.width, 280.0);
        assert!(popover_box(header, Size::new(1000.0, 100.0), false).is_none());
    }

    #[test]
    fn popover_never_changes_persisted_inline_and_expires_when_its_view_changes() {
        let profile = ProfileFixture::new();
        let visibility = profile.visibility();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        visibility.toggle(first);
        let popup = visibility.present(Some((first, Mode::Popover))).unwrap();
        assert!(!visibility.popover_open(popup));
        visibility.toggle_presentation(popup);
        assert!(visibility.popover_open(popup));
        assert!(!profile.visibility().is_open(first));

        let inline = visibility.present(Some((first, Mode::Inline))).unwrap();
        assert!(!visibility.popover_open(inline));
        let narrow_again = visibility.present(Some((first, Mode::Popover))).unwrap();
        assert!(!visibility.popover_open(narrow_again));
        visibility.toggle_presentation(popup); // stale widget callback
        assert!(!visibility.popover_open(narrow_again));
        visibility.toggle_presentation(narrow_again);
        assert!(visibility.popover_open(narrow_again));

        let beside = visibility.present(Some((first, Mode::Beside))).unwrap();
        assert!(!visibility.open(beside));
        visibility.toggle_presentation(beside);
        assert!(visibility.open(beside) && !visibility.popover_open(beside));
        visibility.toggle_presentation(beside);
        assert!(!visibility.open(beside));

        let another = visibility.present(Some((second, Mode::Popover))).unwrap();
        assert!(!visibility.popover_open(another));
        assert!(profile.visibility().is_open(second));
        assert_eq!(std::fs::read_dir(&profile.0).unwrap().count(), 1);
    }

    struct ProfileFixture(PathBuf);

    impl ProfileFixture {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-inline-details-{}", Uuid::new_v4()));
            std::fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn visibility(&self) -> Visibility {
            Visibility::new(Some(self.0.clone()))
        }
    }

    impl Drop for ProfileFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_inline_closed_is_persisted_per_thread_and_profile() {
        let profile = ProfileFixture::new();
        let other = ProfileFixture::new();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let visibility = profile.visibility();
        let concurrent = profile.visibility();

        assert!(visibility.is_open(first));
        assert!(visibility.is_open(second));
        assert_eq!(std::fs::read_dir(&profile.0).unwrap().count(), 0);
        visibility.toggle(first);
        concurrent.toggle(second);
        assert!(!visibility.is_open(first));
        assert!(!concurrent.is_open(second));
        assert!(other.visibility().is_open(first));

        let reopened = profile.visibility();
        assert!(!reopened.is_open(first));
        assert!(!reopened.is_open(second));
        reopened.toggle(first);
        assert!(reopened.is_open(first));

        let reopened_again = profile.visibility();
        assert!(reopened_again.is_open(first));
        assert!(!reopened_again.is_open(second));
        let entries = std::fs::read_dir(&profile.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(entries, [std::ffi::OsString::from(closed_marker(second))]);
    }

    #[test]
    fn malformed_marker_and_missing_profile_cannot_erase_data_or_break_the_session_toggle() {
        let profile = ProfileFixture::new();
        let thread = Uuid::new_v4();
        let marker = profile.0.join(closed_marker(thread));
        std::fs::write(&marker, b"unrelated data").unwrap();
        let visibility = profile.visibility();
        assert!(visibility.is_open(thread));
        visibility.toggle(thread);
        assert!(!visibility.is_open(thread));
        visibility.toggle(thread);
        assert_eq!(std::fs::read(&marker).unwrap(), b"unrelated data");
        assert!(profile.visibility().is_open(thread));

        let absent = profile.0.join("missing");
        let memory_only = Visibility::new(Some(absent.clone()));
        memory_only.toggle(thread);
        assert!(!memory_only.is_open(thread));
        assert!(!absent.exists());
    }

    #[cfg(unix)]
    #[test]
    fn marker_or_profile_symlinks_are_not_followed() {
        let profile = ProfileFixture::new();
        let other = ProfileFixture::new();
        let thread = Uuid::new_v4();
        let marker = profile.0.join(closed_marker(thread));
        let outside = other.0.join("outside");
        std::fs::write(&outside, b"").unwrap();
        std::os::unix::fs::symlink(&outside, &marker).unwrap();
        let visibility = profile.visibility();
        assert!(
            visibility.is_open(thread),
            "a marker link is not a regular marker"
        );
        visibility.toggle(thread);
        visibility.toggle(thread);
        assert_eq!(std::fs::read(&outside).unwrap(), b"");
        assert!(std::fs::symlink_metadata(marker).unwrap().is_symlink());

        let linked_profile = profile.0.join("linked-profile");
        std::os::unix::fs::symlink(&other.0, &linked_profile).unwrap();
        let visibility = Visibility::new(Some(linked_profile));
        visibility.toggle(thread);
        assert!(!visibility.is_open(thread));
        assert!(!other.0.join(closed_marker(thread)).exists());
    }
}
