use crate::{
    right_panel_layout::{Control, Scope},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::RealPath;
use butler::{
    remote::{self, Reach, TerminalPlace},
    terminal_grid::TerminalGrid,
    terminal_surface::{
        CloseMember, MAX_TERMINALS_PER_GROUP, SplitDirection, TerminalSurface, next_terminal_id,
        terminal_label,
    },
    terminal_view::{self, Geometry, Theme},
    terminal_worker::{MAX_PASTE_BYTES, RejectedInput, SessionStatus, TerminalWorker},
};
use incular::{
    animation::scheduler::{
        FrameDeadlineHandle, current_system_frame_time, schedule_frame_deadline,
    },
    platform::{TransferFormat, TransferReadRequest},
    prelude::*,
};
#[cfg(test)]
use portable_pty::CommandBuilder;
use portable_pty::PtySize;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub const INITIAL: PtySize = PtySize {
    rows: 24,
    cols: 80,
    pixel_width: 0,
    pixel_height: 0,
};
const POLL: Duration = Duration::from_millis(32);
const CURSOR_BLINK: Duration = Duration::from_millis(500);
const DRAWER_HEIGHT: f32 = 280.0;
const DRAWER_MIN: f32 = 180.0;

#[derive(Clone, PartialEq)]
struct DrawerDrag {
    scope: Scope,
    pointer: u64,
    start_y: f32,
    start_height: f32,
    height: f32,
}

fn drawer_height(height: f32, viewport: f32, composer_height: f32) -> f32 {
    let window_cap = (viewport * 0.75).floor().max(DRAWER_MIN);
    let chat_cap = (viewport - crate::workspace::HEADER_HEIGHT - composer_height).max(0.0);
    height.round().max(DRAWER_MIN).min(window_cap).min(chat_cap)
}

#[derive(Clone, Default)]
pub(crate) struct ClipboardBridge(Arc<OnceLock<UiDispatcher>>);

impl ClipboardBridge {
    pub fn bind(&self, dispatcher: UiDispatcher) {
        let _ = self.0.set(dispatcher);
    }

    fn read(&self, delivery: Arc<Mutex<PasteRead>>) {
        let Some(dispatcher) = self.0.get() else {
            return;
        };
        let sequence = delivery.lock().unwrap().invalidate();
        dispatcher.dispatch(move |runtime| {
            if delivery.lock().unwrap().sequence != sequence {
                return;
            }
            let Ok(transfer) =
                runtime.read_clipboard(TransferReadRequest::format(TransferFormat::PlainText))
            else {
                return;
            };
            let Ok(Some(text)) = transfer.plain_text_value() else {
                return;
            };
            let mut delivery = delivery.lock().unwrap();
            if delivery.sequence == sequence && !text.is_empty() {
                delivery.result = Some(if text.len() > MAX_PASTE_BYTES {
                    Err(RejectedInput::TooLarge)
                } else {
                    Ok(text.to_string())
                });
            }
        });
    }
}

#[derive(Default)]
struct PasteRead {
    sequence: u64,
    result: Option<Result<String, RejectedInput>>,
}

impl PasteRead {
    fn invalidate(&mut self) -> u64 {
        self.sequence = self.sequence.wrapping_add(1);
        self.result = None;
        self.sequence
    }
}

#[derive(Clone)]
pub(crate) struct Panel {
    sessions: Rc<RefCell<BTreeMap<Scope, Workspace>>>,
    changed: Signal<u64>,
    active: Signal<BTreeSet<Scope>>,
    sequence: Rc<Cell<u64>>,
    pending_close: Signal<Option<CloseRequest>>,
    close_preference: crate::terminal_close_setting::Preference,
    clipboard: ClipboardBridge,
    bindings: Option<crate::local_keybindings::LocalKeybindings>,
    drawer_heights: Signal<BTreeMap<uuid::Uuid, f32>>,
    drawer_profile: Option<butler::profile::Profile>,
    drawer_drag: Signal<Option<DrawerDrag>>,
    place: TerminalPlace,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            sessions: Rc::new(RefCell::new(BTreeMap::new())),
            changed: Signal::new(0),
            active: Signal::new(BTreeSet::new()),
            sequence: Rc::default(),
            pending_close: Signal::new(None),
            close_preference: crate::terminal_close_setting::Preference::new(None),
            clipboard: ClipboardBridge::default(),
            bindings: None,
            drawer_heights: Signal::new(BTreeMap::new()),
            drawer_profile: None,
            drawer_drag: Signal::new(None),
            place: TerminalPlace::Panel,
        }
    }
}

#[derive(Default)]
struct Workspace {
    groups: Vec<Rc<Group>>,
    selected: u64,
}

struct Group {
    key: u64,
    slot: Cell<usize>,
    tabs: RefCell<TerminalSurface>,
    sessions: RefCell<BTreeMap<String, Rc<Session>>>,
}

#[derive(Clone)]
enum CloseTarget {
    Tab,
    Member { id: String, session: Rc<Session> },
}

#[derive(Clone)]
struct CloseRequest {
    scope: Scope,
    key: u64,
    target: CloseTarget,
    labels: Vec<String>,
    cancel: FocusNode,
    confirm: FocusNode,
}

/// A mounted terminal schedules only the next 500ms cursor edge. A
/// reset withdraws the prior edge; an unmounted pane cannot re-arm it.
struct CursorBlink {
    on: Signal<bool>,
    timer: RefCell<Option<FrameDeadlineHandle>>,
}

impl CursorBlink {
    fn new() -> Self {
        Self {
            on: Signal::new(true),
            timer: RefCell::new(None),
        }
    }

    fn reset(&self) {
        self.timer.borrow_mut().take();
        if !self.on.get_untracked() {
            self.on.set(true);
        }
    }

    fn visible(self: &Rc<Self>, enabled: bool, raw_now: Instant) -> bool {
        if !enabled {
            self.reset();
            return true;
        }
        if self.timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            *self.timer.borrow_mut() =
                Some(schedule_frame_deadline(raw_now + CURSOR_BLINK, move |_| {
                    if let Some(state) = weak.upgrade() {
                        state.timer.borrow_mut().take();
                        state.on.set(!state.on.get_untracked());
                    }
                }));
        }
        self.on.get()
    }
}

fn cursor_blinks(screen: &vt100::Screen, focused: bool, reduced_motion: bool, sized: bool) -> bool {
    focused
        && !reduced_motion
        && sized
        && !screen.hide_cursor()
        && screen.scrollback() == 0
        && matches!(
            screen.cursor_style(),
            vt100::CursorStyle::BlinkBlock
                | vt100::CursorStyle::BlinkUnderline
                | vt100::CursorStyle::BlinkVerticalBar
        )
}

struct Session {
    worker: TerminalWorker,
    grid: RefCell<TerminalGrid>,
    focus: FocusNode,
    changed: Signal<u64>,
    target: Cell<PtySize>,
    cell_height: Cell<f32>,
    wheel_remainder: Cell<f32>,
    thumb_grab: Cell<Option<(u64, f32)>>,
    scrollbar_focus: FocusNode,
    scrollbar_highlight: Signal<bool>,
    scrollbar_hover: Signal<bool>,
    drawer_row_hover: Signal<bool>,
    cursor_focused: Signal<bool>,
    cursor_blink: Rc<CursorBlink>,
    requested: Cell<PtySize>,
    resized: Cell<PtySize>,
    last_status: RefCell<SessionStatus>,
    input_backpressure: Signal<bool>,
    paste_too_large: Signal<bool>,
    paste_read: Arc<Mutex<PasteRead>>,
    deadline: RefCell<Option<FrameDeadlineHandle>>,
    id: u64,
    wake: Cell<Wake>,
    /// How many more looks at the clipboard's answer are worth it.
    paste_looks: Cell<u8>,
}

/// Whether the shell tells this window when it has written something. Until
/// then the window has to ask, which costs a frame each time.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Wake {
    Unasked,
    Asked,
    Ready,
}

thread_local! {
    // A shell's thread names its session by number: the session itself stays
    // on the window's thread.
    static SESSIONS: RefCell<BTreeMap<u64, std::rc::Weak<Session>>> = const { RefCell::new(BTreeMap::new()) };
}

fn with_session(id: u64, act: impl FnOnce(&Rc<Session>)) {
    let session =
        SESSIONS.with_borrow(|sessions| sessions.get(&id).and_then(std::rc::Weak::upgrade));
    if let Some(session) = session {
        act(&session);
    }
}

/// Runs with each build of the window, for the shells that started since.
pub fn listen(context: &BuildContext) {
    let sessions = SESSIONS.with_borrow(|sessions| {
        sessions
            .values()
            .filter_map(std::rc::Weak::upgrade)
            .collect::<Vec<_>>()
    });
    for session in sessions {
        session.listen(context);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = SESSIONS.try_with(|sessions| sessions.borrow_mut().remove(&self.id));
    }
}

#[derive(Clone, Copy)]
struct Scrollbar {
    height: f32,
    top: f32,
    travel: f32,
    history: usize,
    offset: usize,
    visible: u16,
}

impl Scrollbar {
    fn new(track: f32, history: usize, offset: usize, visible: u16) -> Option<Self> {
        if !track.is_finite() || track <= 0.0 || history == 0 {
            return None;
        }
        let height = (track * f32::from(visible) / (history + usize::from(visible)) as f32)
            .max(18.0)
            .min(track);
        let travel = track - height;
        let offset = offset.min(history);
        let top = travel * (history - offset) as f32 / history as f32;
        Some(Self {
            height,
            top,
            travel,
            history,
            offset,
            visible,
        })
    }

    fn offset_at(self, y: f32, grab: f32) -> usize {
        if self.travel <= 0.0 {
            return self.offset;
        }
        let fraction = ((y - grab) / self.travel).clamp(0.0, 1.0);
        self.history - (fraction * self.history as f32).round() as usize
    }
}

impl Session {
    fn listen(&self, context: &BuildContext) {
        if self.wake.get() != Wake::Unasked {
            return;
        }
        self.wake.set(Wake::Asked);
        let id = self.id;
        context.dispatch(move |runtime| {
            let window = runtime.dispatcher();
            with_session(id, |session| {
                session.wake.set(Wake::Ready);
                let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
                session.worker.on_change(move || {
                    if asked.swap(true, std::sync::atomic::Ordering::AcqRel) {
                        return;
                    }
                    let asked = asked.clone();
                    let _ = window.dispatch(move |runtime| {
                        asked.store(false, std::sync::atomic::Ordering::Release);
                        with_session(id, tick);
                        runtime.request_frame();
                    });
                });
            });
        });
    }

    /// Whether to look again without being told to.
    fn unfinished(&self, bytes: usize) -> bool {
        let looks = self.paste_looks.get();
        self.paste_looks.set(looks.saturating_sub(1));
        bytes != 0
            || looks != 0
            || self.wake.get() != Wake::Ready
            || self.target.get() != self.requested.get()
    }

    fn write(&self, bytes: &[u8]) {
        self.paste_too_large.set(false);
        let sent = self.worker.send(bytes);
        self.input_backpressure.set(matches!(
            sent,
            Err(butler::terminal_worker::RejectedInput::Full)
        ));
    }

    fn poll_paste(&self) {
        let result = self.paste_read.lock().unwrap().result.take();
        if let Some(result) = result.filter(|_| self.focus.has_primary_focus()) {
            let sent = result.and_then(|text| {
                let bracketed = self.grid.borrow().screen().bracketed_paste();
                self.worker
                    .send_paste(butler_terminal::paste::encode(&text, bracketed))
            });
            self.input_backpressure
                .set(sent == Err(RejectedInput::Full));
            self.paste_too_large
                .set(sent == Err(RejectedInput::TooLarge));
        }
    }

    fn scroll_to(&self, offset: usize) {
        let mut grid = self.grid.borrow_mut();
        let previous = grid.screen().scrollback();
        grid.scrollback(offset);
        if grid.screen().scrollback() != previous {
            self.changed.set(self.changed.get().wrapping_add(1));
        }
    }

    fn scroll_rows(&self, rows: i32) {
        let previous = self.grid.borrow().screen().scrollback();
        self.scroll_to(previous.saturating_add_signed(-(rows as isize)));
    }

    fn scrollbar(self: &Rc<Self>, track: f32) -> Option<Widget> {
        let state = {
            let grid = self.grid.borrow();
            let screen = grid.screen();
            if screen.alternate_screen() {
                return None;
            }
            Scrollbar::new(
                track,
                screen.scrollback_len(),
                screen.scrollback(),
                screen.size().0.get(),
            )?
        };
        let color = if self.scrollbar_hover.get() || self.scrollbar_highlight.get() {
            191
        } else {
            217
        };
        let thumb = Container::new().decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(color, color, color, 255))
                .border_radius(BorderRadius::circular(3.0)),
        );
        let track_widget = Stack::new([Positioned::new(thumb)
            .top(state.top)
            .left(1.0)
            .right(1.0)
            .height(state.height)])
        .fit(incular::widgets::StackFit::Expand);
        let down = self.clone();
        let drag = self.clone();
        let up = self.clone();
        let cancel = self.clone();
        let listen = incular::widgets::Listener::new(track_widget)
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_pointer_down(move |event| {
                if event.button != Some(incular::core::PRIMARY_POINTER_BUTTON)
                    || down.thumb_grab.get().is_some()
                {
                    return;
                }
                let y = event.local_position.y;
                let grab = if (state.top..=state.top + state.height).contains(&y) {
                    y - state.top
                } else {
                    state.height / 2.0
                };
                down.thumb_grab.set(Some((event.pointer, grab)));
                down.scrollbar_focus.request_focus();
                down.scroll_to(state.offset_at(y, grab));
            })
            .on_pointer_move(move |event| {
                if let Some((id, grab)) = drag.thumb_grab.get()
                    && id == event.pointer
                {
                    drag.scroll_to(state.offset_at(event.local_position.y, grab));
                }
            })
            .on_pointer_up(move |event| {
                if up
                    .thumb_grab
                    .get()
                    .is_some_and(|(id, _)| id == event.pointer)
                {
                    up.thumb_grab.set(None);
                }
            })
            .on_pointer_cancel(move |event| {
                if cancel
                    .thumb_grab
                    .get()
                    .is_some_and(|(id, _)| id == event.pointer)
                {
                    cancel.thumb_grab.set(None);
                }
            });
        let entered = self.scrollbar_hover.clone();
        let exited = entered.clone();
        let region = incular::widgets::MouseRegion::new(listen)
            .on_enter(move |_| {
                entered.set(true);
            })
            .on_exit(move |_| {
                exited.set(false);
            });
        let highlight = self.scrollbar_highlight.clone();
        let keyboard = self.clone();
        let focus = self.scrollbar_focus.clone();
        let semantic_focus = focus.clone();
        let focused = Focus::new(region)
            .node(focus)
            .include_semantics(false)
            .on_focus_change(move |focused| {
                highlight.set(focused);
            })
            .on_key_event(move |node, event| {
                if !node.has_primary_focus() || !event.state.is_down() || event.is_composing {
                    return KeyEventResult::Ignored;
                }
                match event.code {
                    Code::ArrowUp => keyboard.scroll_rows(-1),
                    Code::ArrowDown => keyboard.scroll_rows(1),
                    Code::PageUp => keyboard.scroll_rows(-i32::from(state.visible)),
                    Code::PageDown => keyboard.scroll_rows(i32::from(state.visible)),
                    Code::Home => keyboard.scroll_to(usize::MAX),
                    Code::End => keyboard.scroll_to(0),
                    _ => return KeyEventResult::Ignored,
                }
                KeyEventResult::Handled
            });
        Some(
            incular::widgets::Semantics::new(focused)
                .label("Terminal scrollback")
                .focusable(true)
                .on_focus(move || semantic_focus.request_focus())
                .into(),
        )
    }

    fn wheel(&self, dy: f32) {
        if dy == 0.0 || !dy.is_finite() {
            return;
        }
        let whole = self.wheel_remainder.get() + dy / self.cell_height.get();
        let rows = whole.trunc();
        self.wheel_remainder.set(whole - rows);
        let rows = (rows as i32).clamp(-10_000, 10_000);
        if rows == 0 {
            return;
        }
        let (tracking, alternate, application) = {
            let grid = self.grid.borrow();
            let term = grid.screen();
            (
                term.mouse_protocol_mode() != vt100::MouseProtocolMode::None,
                term.alternate_screen(),
                term.application_cursor(),
            )
        };
        if tracking {
            // Mouse reporting is a separate protocol path, never scroll
            // local history while a full-screen client owns the mouse.
            return;
        }
        if alternate {
            let sequence = match (rows < 0, application) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.write(&sequence.repeat(rows.unsigned_abs().min(256) as usize));
        } else {
            self.scroll_rows(rows);
        }
    }

    fn history_key(&self, event: &KeyboardEvent) -> bool {
        let modifiers = event.modifiers;
        if !modifiers.shift() || modifiers.alt() || self.grid.borrow().screen().alternate_screen() {
            return false;
        }
        let primary = if cfg!(target_os = "macos") {
            modifiers.meta() && !modifiers.ctrl()
        } else {
            modifiers.ctrl() && !modifiers.meta()
        };
        let height = i32::from(self.grid.borrow().screen().size().0.get());
        match event.key {
            KeyboardKey::Named(NamedKey::PageUp) if !modifiers.ctrl() && !modifiers.meta() => {
                self.scroll_rows(-height)
            }
            KeyboardKey::Named(NamedKey::PageDown) if !modifiers.ctrl() && !modifiers.meta() => {
                self.scroll_rows(height)
            }
            KeyboardKey::Named(NamedKey::Home) if primary => self.scroll_to(usize::MAX),
            KeyboardKey::Named(NamedKey::End) if primary => self.scroll_to(0),
            _ => return false,
        }
        true
    }
}

fn tick(session: &Rc<Session>) {
    if session.deadline.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(session);
    let now = current_system_frame_time().unwrap_or_else(Instant::now);
    *session.deadline.borrow_mut() = Some(schedule_frame_deadline(now + POLL, move |_| {
        let Some(s) = weak.upgrade() else { return };
        s.deadline.borrow_mut().take();
        let target = s.target.get();
        if target != s.requested.get() && s.worker.resize(target).is_ok() {
            s.requested.set(target);
        }
        let applied = s.worker.applied_size();
        if applied != s.resized.get()
            && s.grid
                .borrow_mut()
                .resize(applied.rows, applied.cols)
                .is_ok()
        {
            s.resized.set(applied);
            s.changed.set(s.changed.get().wrapping_add(1));
        }
        let bytes = s.worker.drain(&mut s.grid.borrow_mut(), 16);
        if bytes != 0 {
            s.cursor_blink.reset();
        }
        s.poll_paste();
        let status = s.worker.status();
        if *s.last_status.borrow() != status || bytes != 0 {
            *s.last_status.borrow_mut() = status.clone();
            s.changed.set(s.changed.get().wrapping_add(1));
        }
        let open = matches!(status, SessionStatus::Starting | SessionStatus::Running)
            || !s.worker.output_closed();
        if open && s.unfinished(bytes) {
            tick(&s);
        }
    }));
}

fn terminal_colors() -> Theme {
    let dark = crate::theme::is_dark();
    crate::theme::themed(|colors| Theme {
        dark,
        background: crate::theme::opaque(colors.terminal_background),
        foreground: crate::theme::opaque(colors.terminal_foreground),
        cursor: crate::theme::opaque(colors.terminal_cursor),
    })
    .unwrap_or(Theme::default_for(dark))
}

impl Panel {
    pub fn with_close_preference(
        mut self,
        value: crate::terminal_close_setting::Preference,
    ) -> Self {
        self.close_preference = value;
        self
    }

    pub fn with_clipboard(mut self, clipboard: ClipboardBridge) -> Self {
        self.clipboard = clipboard;
        self
    }

    pub fn open(&self, scope: Scope) -> std::io::Result<()> {
        self.open_after(scope, 0)
    }

    pub fn open_after(&self, scope: Scope, slot: usize) -> std::io::Result<()> {
        self.start(scope, slot, &[]).map(drop)
    }

    /// A new terminal with this typed into it. Returns its tab.
    pub fn run(
        &self,
        scope: &Scope,
        environment: &[(&'static str, std::ffi::OsString)],
        input: &[u8],
    ) -> std::io::Result<u64> {
        let session = self.start(scope.clone(), 0, environment)?;
        let key = self.sequence.get();
        session
            .worker
            .send(input)
            .map_err(|_| std::io::Error::other("The terminal took no input."))?;
        Ok(key)
    }

    fn start(
        &self,
        scope: Scope,
        slot: usize,
        environment: &[(&'static str, std::ffi::OsString)],
    ) -> std::io::Result<Rc<Session>> {
        let session = self.spawn(&scope, environment)?;
        self.add(&scope, slot, session.clone())?;
        self.activate(&scope);
        self.refresh();
        Ok(session)
    }

    /// Shows a server's terminal that was open before. What the person looks
    /// at stays as it is.
    pub fn adopt(&self, scope: &Scope, worker: TerminalWorker) -> std::io::Result<()> {
        let selected = self.sessions.borrow().get(scope).map(|it| it.selected);
        self.add(scope, 0, Self::session(worker)?)?;
        if let Some(selected) = selected
            && let Some(workspace) = self.sessions.borrow_mut().get_mut(scope)
        {
            workspace.selected = selected;
        }
        self.refresh();
        Ok(())
    }

    pub fn place(&self) -> TerminalPlace {
        self.place
    }

    fn add(&self, scope: &Scope, slot: usize, session: Rc<Session>) -> std::io::Result<()> {
        let id = self.next_member_id(scope);
        let key = self
            .sequence
            .get()
            .checked_add(1)
            .ok_or_else(|| std::io::Error::other("Terminal surface IDs exhausted"))?;
        self.sequence.set(key);
        let group = Rc::new(Group {
            key,
            slot: Cell::new(slot),
            tabs: RefCell::new(TerminalSurface::new(id.clone())),
            sessions: RefCell::new(BTreeMap::from([(id, session)])),
        });
        {
            let mut workspaces = self.sessions.borrow_mut();
            let workspace = workspaces.entry(scope.clone()).or_default();
            workspace.groups.push(group);
            workspace.selected = key;
        }
        Ok(())
    }

    fn next_member_id(&self, scope: &Scope) -> String {
        let workspaces = self.sessions.borrow();
        let ids: Vec<String> = workspaces
            .get(scope)
            .into_iter()
            .flat_map(|workspace| &workspace.groups)
            .flat_map(|group| group.tabs.borrow().members().to_vec())
            .collect();
        next_terminal_id(&ids.iter().map(String::as_str).collect::<Vec<_>>(), None)
    }

    fn group_untracked(&self, scope: &Scope) -> Option<Rc<Group>> {
        let workspaces = self.sessions.borrow();
        let workspace = workspaces.get(scope)?;
        workspace
            .groups
            .iter()
            .find(|group| group.key == workspace.selected)
            .cloned()
    }

    fn group(&self, scope: &Scope) -> Option<Rc<Group>> {
        let _ = self.changed.get();
        self.group_untracked(scope)
    }

    fn select_group(&self, scope: &Scope, key: u64) -> bool {
        {
            let mut workspaces = self.sessions.borrow_mut();
            let Some(workspace) = workspaces.get_mut(scope) else {
                return false;
            };
            if !workspace.groups.iter().any(|group| group.key == key) {
                return false;
            }
            workspace.selected = key;
        }
        self.activate(scope);
        self.refresh();
        true
    }

    fn refresh(&self) {
        self.changed.set(self.changed.get().wrapping_add(1));
    }

    fn spawn(
        &self,
        scope: &Scope,
        environment: &[(&'static str, std::ffi::OsString)],
    ) -> std::io::Result<Rc<Session>> {
        if let Reach::There(host) = remote::reach(&scope.root) {
            // The server sets its own environment.
            return Self::session(host.open_terminal(scope.thread, self.place, INITIAL)?);
        }
        let root = scope.root.real_path()?;
        if root != scope.root || !root.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Invalid terminal project directory",
            ));
        }
        #[cfg(not(test))]
        let mut command = butler::terminal_worker::interactive_shell_command();
        #[cfg(test)]
        let mut command = {
            #[cfg(unix)]
            let mut command = {
                let mut command = CommandBuilder::new("/bin/sh");
                command.env_clear();
                command.env("PATH", "/usr/bin:/bin");
                command
            };
            // Git for Windows brings the same programs.
            #[cfg(windows)]
            let mut command = {
                let git = which::which("git").unwrap();
                let tools = git
                    .ancestors()
                    .map(|folder| folder.join("usr").join("bin"))
                    .find(|folder| folder.join("sh.exe").is_file())
                    .unwrap();
                let mut command = CommandBuilder::new(tools.join("sh.exe"));
                command.env("PATH", tools);
                command
            };
            command.args(["-c", r#"
                # Where a resize would end `read`, as in Git's shell on Windows.
                trap '' WINCH
                printf 'FixtureReady\n'
                while IFS= read -r line; do
                    case "$line" in
                        p) n=1; while [ "$n" -le 33 ]; do printf 'FixtureLine:%02d\n' "$n"; n=$((n + 1)); done ;;
                        s) n=1; while [ "$n" -le 80 ]; do printf 'FixtureScroll:%02d\n' "$n"; n=$((n + 1)); done ;;
                        z) stty -echo -icanon min 1 time 1
                           printf '\033[?1049h\033[?1hFixtureAlternate\n'
                           set -- $(dd bs=1 count=3 2>/dev/null | od -An -tu1)
                           printf 'FixtureArrow:%s-%s-%s\n' "$1" "$2" "$3"
                           stty echo icanon
                           ;;
                        k) stty -echo -icanon -icrnl -ixon min 0 time 10
                           printf 'NamedNormalReady\n'
                           set -- $(dd bs=1 count=7 2>/dev/null | od -An -tx1 -v)
                           printf 'NamedNormal:'; printf '%s' "$@"; printf '\n'
                           printf '\033[?1h\033=NamedApplicationReady\n'
                           set -- $(dd bs=1 count=15 2>/dev/null | od -An -tx1 -v)
                           printf 'NamedApplication:'; printf '%s' "$@"; printf '\n'
                           printf '\033[?1l\033>'
                           stty echo icanon icrnl ixon
                           ;;
                        m) stty -echo -icanon -icrnl -ixon min 1 time 1
                           printf '\033[?2004hFixturePasteBracketed\n'
                           set -- $(dd bs=1 count=16 2>/dev/null | od -An -tx1 -v)
                           printf 'FixtureBracketed:'; printf '%s' "$@"; printf '\n'
                           printf '\033[?2004lFixturePastePlain\n'
                           set -- $(dd bs=1 count=4 2>/dev/null | od -An -tx1 -v)
                           printf 'FixturePlain:%s\n' "$*"
                           stty echo icanon icrnl ixon
                           ;;
                        q|h|j|r|u|v) set -- $(stty size); printf 'FixtureSize%s:%sx%s\n' "$line" "$1" "$2" ;;
                        *) printf 'FixtureReply:%s\n' "$line" ;;
                    esac
                done"#]);
            command
        };
        command.cwd(root);
        command.env("TERM", "xterm-256color");
        command.env(butler::dev_servers::THREAD, scope.thread.to_string());
        command.env(butler::dev_servers::TERMINAL, "1");
        for (name, value) in environment {
            command.env(name, value);
        }
        Self::session(TerminalWorker::start(command, INITIAL)?)
    }

    fn session(worker: TerminalWorker) -> std::io::Result<Rc<Session>> {
        thread_local! {
            static NEXT: Cell<u64> = const { Cell::new(0) };
        }
        let id = NEXT.replace(NEXT.get() + 1);
        let session = Rc::new(Session {
            worker,
            grid: RefCell::new(TerminalGrid::new(INITIAL.rows, INITIAL.cols)?),
            focus: FocusNode::new(),
            changed: Signal::new(0),
            target: Cell::new(INITIAL),
            cell_height: Cell::new(18.0),
            wheel_remainder: Cell::new(0.0),
            thumb_grab: Cell::new(None),
            scrollbar_focus: FocusNode::new(),
            scrollbar_highlight: Signal::new(false),
            scrollbar_hover: Signal::new(false),
            drawer_row_hover: Signal::new(false),
            cursor_focused: Signal::new(false),
            cursor_blink: Rc::new(CursorBlink::new()),
            requested: Cell::new(INITIAL),
            resized: Cell::new(INITIAL),
            last_status: RefCell::new(SessionStatus::Starting),
            input_backpressure: Signal::new(false),
            paste_too_large: Signal::new(false),
            paste_read: Arc::default(),
            deadline: RefCell::new(None),
            id,
            wake: Cell::new(Wake::Unasked),
            paste_looks: Cell::new(0),
        });
        SESSIONS.with_borrow_mut(|sessions| sessions.insert(id, Rc::downgrade(&session)));
        tick(&session);
        Ok(session)
    }

    pub fn split(&self, scope: &Scope, direction: SplitDirection) {
        let Some(group) = self.group(scope) else {
            return;
        };
        if group.tabs.borrow().members().len() >= MAX_TERMINALS_PER_GROUP {
            return;
        }
        let id = self.next_member_id(scope);
        let Ok(new) = self.spawn(scope, &[]) else {
            return;
        };
        if !group.tabs.borrow_mut().split(id.clone(), direction) {
            return;
        }
        group.sessions.borrow_mut().insert(id, new);
        self.activate(scope);
        self.refresh();
    }

    fn activate_member(&self, scope: &Scope, id: &str) {
        let Some(group) = self.group(scope) else {
            return;
        };
        if group.tabs.borrow().active() != id {
            if !group.tabs.borrow_mut().activate(id) {
                return;
            }
            self.refresh();
        }
        self.activate(scope);
    }

    pub fn tabs(&self, scope: &Scope) -> Vec<(u64, usize, String, bool)> {
        let _ = self.changed.get();
        let active = self.is_active(scope);
        let workspaces = self.sessions.borrow();
        let Some(workspace) = workspaces.get(scope) else {
            return Vec::new();
        };
        workspace
            .groups
            .iter()
            .map(|group| {
                (
                    group.key,
                    group.slot.get(),
                    group.tabs.borrow().title(None),
                    active && workspace.selected == group.key,
                )
            })
            .collect()
    }

    pub fn show_tab(&self, scope: &Scope, key: u64) {
        self.select_group(scope, key);
    }

    pub fn activate(&self, scope: &Scope) -> bool {
        let Some(group) = self.group(scope) else {
            return false;
        };
        let mut active = self.active.get();
        if active.insert(scope.clone()) {
            self.active.set(active);
        }
        if let Some(session) = group.sessions.borrow().get(group.tabs.borrow().active()) {
            session.focus.request_focus();
        }
        true
    }

    pub fn has_focus(&self, scope: &Scope) -> bool {
        if !self.active.get_untracked().contains(scope) {
            return false;
        }
        let group = self.group_untracked(scope);
        group.is_some_and(|group| {
            let id = group.tabs.borrow().active().to_owned();
            let focused = group
                .sessions
                .borrow()
                .get(&id)
                .is_some_and(|pane| pane.focus.has_primary_focus());
            focused
        })
    }

    pub fn is_active(&self, scope: &Scope) -> bool {
        self.active.get().contains(scope)
    }

    pub fn deactivate(&self, scope: &Scope) {
        let mut active = self.active.get();
        if active.remove(scope) {
            self.active.set(active);
        }
    }

    pub fn has_tab(&self, scope: &Scope) -> bool {
        self.group(scope).is_some()
    }

    pub fn remove_neighbor(&self, scope: &Scope, position: usize) {
        let workspaces = self.sessions.borrow();
        let Some(workspace) = workspaces.get(scope) else {
            return;
        };
        let mut changed = false;
        for group in &workspace.groups {
            let slot = group.slot.get();
            if position < slot {
                group.slot.set(slot - 1);
                changed = true;
            }
        }
        if changed {
            self.refresh();
        }
    }

    fn stop_session(session: &Session) {
        session.worker.close();
        session.deadline.borrow_mut().take();
    }

    pub fn close_is_pending(&self) -> bool {
        self.pending_close.get_untracked().is_some()
    }

    fn request_close(&self, scope: &Scope, key: u64, target: CloseTarget) -> bool {
        if self.close_is_pending() {
            return true;
        }
        let workspaces = self.sessions.borrow();
        let Some(group) = workspaces
            .get(scope)
            .and_then(|workspace| workspace.groups.iter().find(|group| group.key == key))
        else {
            return false;
        };
        let labels = match &target {
            CloseTarget::Tab => group
                .tabs
                .borrow()
                .members()
                .iter()
                .map(|id| terminal_label(id))
                .collect(),
            CloseTarget::Member { id, .. } => vec![terminal_label(id)],
        };
        let cancel = FocusNode::new();
        if self.close_preference.requires_confirm() {
            cancel.request_focus();
        }
        self.pending_close.update(|slot| {
            *slot = Some(CloseRequest {
                scope: scope.clone(),
                key,
                target,
                labels,
                cancel,
                confirm: FocusNode::new(),
            })
        });
        true
    }

    pub fn request_close_tab(&self, scope: &Scope, key: u64) -> bool {
        self.request_close(scope, key, CloseTarget::Tab)
    }

    pub fn request_close_active_tab(&self, scope: &Scope) -> bool {
        self.is_active(scope)
            && self
                .group_untracked(scope)
                .is_some_and(|group| self.request_close_tab(scope, group.key))
    }

    pub fn request_close_member(&self, scope: &Scope) -> bool {
        let Some(group) = self.group_untracked(scope) else {
            return false;
        };
        let id = group.tabs.borrow().active().to_owned();
        let Some(session) = group.sessions.borrow().get(&id).cloned() else {
            return false;
        };
        self.request_close(scope, group.key, CloseTarget::Member { id, session })
    }

    fn request_close_drawer_member(&self, scope: &Scope, key: u64, id: String) -> bool {
        let group = self.sessions.borrow().get(scope).and_then(|workspace| {
            workspace
                .groups
                .iter()
                .find(|group| group.key == key)
                .cloned()
        });
        let Some(session) = group.and_then(|group| group.sessions.borrow().get(&id).cloned())
        else {
            return false;
        };
        self.request_close(scope, key, CloseTarget::Member { id, session })
    }

    fn cancel_close(&self, action: &FocusNode) {
        if let Some(request) = self
            .pending_close
            .get_untracked()
            .filter(|req| &req.confirm == action)
        {
            self.pending_close.update(|slot| *slot = None);
            if self.is_active(&request.scope) {
                self.activate(&request.scope);
            }
        }
    }

    fn complete_close(&self, action: &FocusNode, close_surface: &impl Fn(&Scope, u64)) {
        let Some(request) = self
            .pending_close
            .get_untracked()
            .filter(|req| &req.confirm == action)
        else {
            return;
        };
        self.pending_close.update(|slot| *slot = None);
        let CloseRequest {
            scope, key, target, ..
        } = request;
        let CloseTarget::Member { id, session } = target else {
            close_surface(&scope, key);
            return;
        };
        let group = self.sessions.borrow().get(&scope).and_then(|workspace| {
            workspace
                .groups
                .iter()
                .find(|group| group.key == key)
                .cloned()
        });
        let Some(group) = group else { return };
        if !group
            .sessions
            .borrow()
            .get(&id)
            .is_some_and(|actual| Rc::ptr_eq(actual, &session))
        {
            return;
        }
        let closed = group.tabs.borrow_mut().close(&id);
        match closed {
            CloseMember::Unknown => {}
            CloseMember::RemoveSurface => close_surface(&scope, key),
            CloseMember::Remaining => {
                if let Some(session) = group.sessions.borrow_mut().remove(&id) {
                    Self::stop_session(&session);
                }
                self.activate(&scope);
                self.refresh();
            }
        }
    }

    pub fn confirmation_overlay(
        &self,
        cx: &BuildContext,
        underneath: Widget,
        close_surface: impl Fn(&Scope, u64) + 'static,
    ) -> Widget {
        let Some(request) = self.pending_close.get() else {
            return underneath;
        };
        if !self.close_preference.requires_confirm() {
            let owner = self.clone();
            let action = request.confirm;
            cx.spawn_into(async {}, move |result, _| {
                if result.is_ok() {
                    owner.complete_close(&action, &close_surface);
                }
            });
            return underneath;
        }
        let cancel_action = request.confirm.clone();
        let confirm_action = request.confirm.clone();
        let (title, detail) = if let [label] = request.labels.as_slice() {
            (
                format!("Close terminal \"{label}\"?"),
                "This stops the running process and clears its history.".into(),
            )
        } else {
            let labels = request
                .labels
                .iter()
                .map(|label| format!("\"{label}\""))
                .collect::<Vec<_>>()
                .join(", ");
            (
                format!("Close {} terminals?", request.labels.len()),
                format!("This stops their running processes and clears their histories: {labels}."),
            )
        };
        let cancel = self.clone();
        let confirm = self.clone();
        crate::archive_settings::destructive_confirmation_overlay(
            underneath,
            title,
            detail,
            request.cancel,
            request.confirm,
            Rc::new(move || cancel.cancel_close(&cancel_action)),
            Rc::new(move || confirm.complete_close(&confirm_action, &close_surface)),
        )
    }

    pub fn close_tab(&self, scope: &Scope, key: u64, next_active: Option<u64>) {
        let (group, selected) = {
            let mut workspaces = self.sessions.borrow_mut();
            let Some(workspace) = workspaces.get_mut(scope) else {
                return;
            };
            let Some(index) = workspace.groups.iter().position(|group| group.key == key) else {
                return;
            };
            let group = workspace.groups.remove(index);
            let selected = workspace.selected == key;
            if workspace.groups.is_empty() {
                workspaces.remove(scope);
            } else if selected {
                // Keep an internal selection for future activation even
                // when the winning visible neighbor is a file or Diff.
                workspace.selected = workspace.groups[index.min(workspace.groups.len() - 1)].key;
            }
            (group, selected)
        };
        for session in group.sessions.borrow().values() {
            Self::stop_session(session);
        }
        if selected
            && self.is_active(scope)
            && !next_active.is_some_and(|key| self.select_group(scope, key))
        {
            self.deactivate(scope);
        }
        self.refresh();
    }

    pub fn widget(
        &self,
        control: &Control,
        tabs: Widget,
        new_terminal: impl Fn() + 'static,
    ) -> Option<Widget> {
        let body = self.group_body(&control.scope, false, new_terminal)?;

        let head = Row::new([Widget::from(Expanded::new(tabs)), control.widget()])
            .cross_axis_alignment(CrossAxisAlignment::Center);
        Some(
            SizedBox::new()
                .width(control.width(540.0))
                .child(
                    Row::new([
                        Container::new()
                            .width(1.0)
                            .color(crate::theme::rgba(228, 228, 231, 255))
                            .into(),
                        Widget::from(Expanded::new(
                            Column::new([
                                Widget::from(
                                    Container::new()
                                        .height(40.0)
                                        .color(crate::theme::rgba(252, 252, 252, 255))
                                        .padding(EdgeInsets::symmetric(8.0, 0.0))
                                        .child(head),
                                ),
                                Widget::from(Expanded::new(body)),
                            ])
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                        )),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into(),
        )
    }

    pub fn with_keybindings(mut self, keys: crate::local_keybindings::LocalKeybindings) -> Self {
        self.bindings = Some(keys);
        self
    }

    fn group_body(
        &self,
        scope: &Scope,
        drawer: bool,
        new_terminal: impl Fn() + 'static,
    ) -> Option<Widget> {
        let group = self.group(scope)?;
        let model = group.tabs.borrow().clone();
        let scope = scope.clone();
        let mut panes = Vec::<Widget>::new();
        for (index, id) in model.members().iter().enumerate() {
            let session = group.sessions.borrow().get(id)?.clone();
            let pane = self.viewport(&scope, id, session, drawer);
            if index != 0 {
                let line = Container::new().color(crate::theme::rgba(228, 228, 231, 255));
                panes.push(if model.direction() == SplitDirection::Vertical {
                    line.height(1.0).into()
                } else {
                    line.width(1.0).into()
                });
            }
            panes.push(Expanded::new(pane).into());
        }
        let panes: Widget = match model.direction() {
            SplitDirection::Horizontal => Row::new(panes)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into(),
            SplitDirection::Vertical => Column::new(panes)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into(),
        };
        let full = model.members().len() >= MAX_TERMINALS_PER_GROUP;
        let groups = if drawer {
            self.drawer_members(&scope)
        } else {
            Vec::new()
        };
        let in_sidebar = !groups.is_empty();
        let button = |name, glyph| {
            Button::with_child(
                name,
                crate::settings_icons::icon(glyph, 13.0, crate::theme::rgba(24, 24, 27, 230)),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(if in_sidebar {
                        Color::TRANSPARENT
                    } else {
                        crate::theme::white()
                    })
                    .border_radius(if in_sidebar { 0.0 } else { 8.0 })
                    .padding(EdgeInsets::ZERO)
                    .fixed_size(Size::new(21.0, 21.0)),
            )
        };
        let divider = || {
            Container::new()
                .width(1.0)
                .height(if in_sidebar { 22.0 } else { 16.0 })
                .color(crate::theme::rgba(
                    228,
                    228,
                    231,
                    if in_sidebar { 179 } else { 204 },
                ))
        };
        let split_button = |name, glyph, direction| {
            let panel = self.clone();
            let scope = scope.clone();
            button(name, glyph)
                .enabled(!full)
                .on_click(move || panel.split(&scope, direction))
        };
        let close_panel = self.clone();
        let close_scope = scope.clone();
        let label_bindings = self.bindings.as_ref().map(|keys| keys.custom());
        let hints = crate::shell_keys::terminal_shortcut_labels(
            label_bindings
                .as_deref()
                .map_or(&[], |rules| rules.as_slice()),
            cfg!(target_os = "macos"),
        );
        let hint = |label: &str, command| {
            if full && matches!(command, "terminal.split" | "terminal.splitVertical") {
                format!("{label} (max {MAX_TERMINALS_PER_GROUP} per group)")
            } else if let Some(shortcut) = hints.get(command) {
                format!("{label} ({shortcut})")
            } else {
                label.to_owned()
            }
        };
        let tools: Widget = Row::new([
            terminal_action_tooltip(
                hint("Split Terminal Horizontally", "terminal.split"),
                split_button(
                    "Split Terminal Horizontally",
                    "square-split-horizontal",
                    SplitDirection::Horizontal,
                )
                .into(),
            ),
            divider().into(),
            terminal_action_tooltip(
                hint("Split Terminal Vertically", "terminal.splitVertical"),
                split_button(
                    "Split Terminal Vertically",
                    "square-split-vertical",
                    SplitDirection::Vertical,
                )
                .into(),
            ),
            divider().into(),
            terminal_action_tooltip(
                hint("New Terminal", "terminal.new"),
                button("New Terminal", "plus").on_click(new_terminal).into(),
            ),
            divider().into(),
            terminal_action_tooltip(
                hint("Close Terminal", "terminal.close"),
                button("Close active terminal", "trash-2")
                    .on_click(move || {
                        close_panel.request_close_member(&close_scope);
                    })
                    .into(),
            ),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .main_axis_size(MainAxisSize::Min)
        .into();
        if in_sidebar {
            let toolbar: Widget = Column::new([
                Widget::from(
                    Container::new()
                        .height(21.0)
                        .alignment(Alignment::CENTER_RIGHT)
                        .child(tools),
                ),
                Container::new()
                    .height(1.0)
                    .color(crate::theme::rgba(228, 228, 231, 179))
                    .into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into();
            let sidebar = Container::new()
                .width(144.0)
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(251, 251, 251, 255))
                        .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 179))),
                )
                .child(
                    Column::new([
                        toolbar,
                        Expanded::new(SingleChildScrollView::new(Padding::new(
                            EdgeInsets::all(4.0),
                            Column::new(groups).cross_axis_alignment(CrossAxisAlignment::Stretch),
                        )))
                        .into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                );
            return Some(
                Row::new([Widget::from(Expanded::new(panes)), sidebar.into()])
                    .spacing(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .into(),
            );
        }
        let toolbar = Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(252, 252, 252, 255))
                    .border(Border::new(1.0, crate::theme::rgba(228, 228, 231, 204)))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(tools);
        Some(
            Stack::new([panes, Positioned::new(toolbar).right(8.0).top(8.0).into()])
                .fit(incular::widgets::StackFit::Expand)
                .into(),
        )
    }

    pub fn with_drawer_profile(mut self, profile: Option<butler::profile::Profile>) -> Self {
        let heights = profile
            .as_ref()
            .and_then(|p| p.terminal_drawer_heights().ok())
            .unwrap_or_default();
        self.drawer_heights.set(heights);
        self.drawer_profile = profile;
        self.place = TerminalPlace::Drawer;
        self
    }

    fn remember_drawer_height(&self, thread: uuid::Uuid, height: Option<f32>) {
        let mut next = self.drawer_heights.get_untracked();
        let before = next.get(&thread).copied();
        if before == height {
            return;
        }
        match height {
            Some(height) => {
                next.insert(thread, height);
            }
            None => {
                next.remove(&thread);
            }
        }
        if let Some(profile) = &self.drawer_profile
            && let Err(error) = profile.save_terminal_drawer_heights(&next)
        {
            eprintln!("Could not save terminal drawer height: {error}");
        }
        // A read-only or unavailable profile still keeps the live preference.
        self.drawer_heights.set(next);
    }

    pub fn toggle_drawer(&self, scope: &Scope) -> std::io::Result<()> {
        if self.is_active(scope) {
            if self
                .drawer_drag
                .get_untracked()
                .is_some_and(|drag| drag.scope == *scope)
            {
                self.drawer_drag.set(None);
            }
            self.deactivate(scope);
        } else if !self.activate(scope) {
            self.open(scope.clone())?;
        }
        Ok(())
    }

    pub fn close_drawer_group(&self, scope: &Scope, key: u64) {
        let neighbor = self.sessions.borrow().get(scope).and_then(|workspace| {
            let index = workspace.groups.iter().position(|group| group.key == key)?;
            workspace
                .groups
                .get(index + 1)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|prev| workspace.groups.get(prev))
                })
                .map(|group| group.key)
        });
        self.close_tab(scope, key, neighbor);
        if self.is_active(scope) {
            self.activate(scope);
        }
        if !self.has_tab(scope) {
            self.remember_drawer_height(scope.thread, None);
        }
    }

    pub fn drawer_widget(
        &self,
        scope: &Scope,
        viewport_height: f32,
        composer_height: f32,
    ) -> Option<Widget> {
        if !self.is_active(scope) {
            return None;
        }
        let owner = self.clone();
        let new_scope = scope.clone();
        let body = self.group_body(scope, true, move || {
            let _ = owner.open(new_scope.clone());
        })?;
        let requested = self
            .drawer_heights
            .get()
            .get(&scope.thread)
            .copied()
            .unwrap_or(DRAWER_HEIGHT);
        let preview = self.drawer_drag.get().filter(|drag| drag.scope == *scope);
        let height = drawer_height(
            preview.map_or(requested, |drag| drag.height),
            viewport_height,
            composer_height,
        );
        let body: Widget = Column::new([
            Widget::from(
                Container::new()
                    .height(1.0)
                    .color(crate::theme::rgba(228, 228, 231, 204)),
            ),
            Expanded::new(body).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into();
        let grip = self.drawer_grip(scope.clone(), height, viewport_height, composer_height);
        Some(
            Semantics::new(
                SizedBox::new().height(height).child(
                    Stack::new([
                        body,
                        Positioned::new(grip)
                            .top(0.0)
                            .left(0.0)
                            .right(0.0)
                            .height(6.0)
                            .into(),
                    ])
                    .fit(incular::widgets::StackFit::Expand),
                ),
            )
            .label("Terminal drawer")
            .into(),
        )
    }

    fn drawer_grip(
        &self,
        scope: Scope,
        height: f32,
        max_viewport: f32,
        composer_height: f32,
    ) -> Widget {
        let start = self.drawer_drag.clone();
        let move_state = self.drawer_drag.clone();
        let stop = self.drawer_drag.clone();
        let owner = self.clone();
        let end = Rc::new(move |event: incular::gestures::RawPointerEvent| {
            let Some(drag) = stop
                .get_untracked()
                .filter(|drag| drag.pointer == event.pointer)
            else {
                return;
            };
            stop.set(None);
            let current = drawer_height(drag.height, max_viewport, composer_height);
            if current > 0.0 && drag.height != drag.start_height && current != drag.start_height {
                owner.remember_drawer_height(drag.scope.thread, Some(current));
            }
        });
        let canceled = end.clone();
        let grip = incular::widgets::Listener::new(SizedBox::new())
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_pointer_down(move |event| {
                if event.button != Some(incular::core::PRIMARY_POINTER_BUTTON) {
                    return;
                }
                start.set(Some(DrawerDrag {
                    scope: scope.clone(),
                    pointer: event.pointer,
                    start_y: event.position.y,
                    start_height: height,
                    height,
                }));
            })
            .on_pointer_move(move |event| {
                let Some(mut drag) = move_state
                    .get_untracked()
                    .filter(|drag| drag.pointer == event.pointer)
                else {
                    return;
                };
                let next = drawer_height(
                    drag.start_height + (drag.start_y - event.position.y),
                    max_viewport,
                    composer_height,
                );
                if next != drag.height {
                    drag.height = next;
                    move_state.set(Some(drag));
                }
            })
            .on_pointer_up(move |event| end(event))
            .on_pointer_cancel(move |event| canceled(event));
        incular::widgets::MouseRegion::new(grip)
            .cursor(incular::widgets::MouseCursor::ResizeVertical)
            .into()
    }

    fn drawer_members(&self, scope: &Scope) -> Vec<Widget> {
        let workspaces = self.sessions.borrow();
        let Some(ws) = workspaces.get(scope) else {
            return Vec::new();
        };
        let count = ws
            .groups
            .iter()
            .map(|group| group.tabs.borrow().members().len())
            .sum::<usize>();
        if count < 2 {
            return Vec::new();
        }
        let ink = crate::theme::rgba(24, 24, 27, 255);
        let muted = crate::theme::rgba(113, 113, 123, 255);
        ws.groups
            .iter()
            .map(|group| {
                let model = group.tabs.borrow().clone();
                let key = group.key;
                let active_group = ws.selected == key;
                let members = model.members();
                let (text, glyph) = match (members.len(), model.direction()) {
                    (1, _) => ("Single", "square"),
                    (_, SplitDirection::Vertical) => ("Stacked", "square-split-vertical"),
                    _ => ("Side by side", "square-split-horizontal"),
                };
                let foreground = if active_group { ink } else { muted };
                let header = Row::new([
                    crate::settings_icons::icon(glyph, 12.0, foreground),
                    Expanded::new(
                        Text::new(text).style(
                            crate::typography::interface()
                                .font_size(10.0)
                                .color(foreground),
                        ),
                    )
                    .into(),
                    Text::new(members.len().to_string())
                        .style(crate::typography::interface().font_size(9.0).color(muted))
                        .into(),
                ])
                .spacing(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Center);
                let selected_panel = self.clone();
                let selected_scope = scope.clone();
                let first = if active_group {
                    model.active().to_owned()
                } else {
                    members[0].clone()
                };
                let group_button = Button::with_child(text, header.into())
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .height(22.0)
                            .background(if active_group {
                                crate::theme::rgba(247, 247, 248, 255)
                            } else {
                                Color::TRANSPARENT
                            })
                            .padding(EdgeInsets::symmetric(6.0, 0.0))
                            .alignment(Alignment::CENTER_LEFT)
                            .border_radius(4.0),
                    )
                    .on_click(move || {
                        selected_panel.show_tab(&selected_scope, key);
                        selected_panel.activate_member(&selected_scope, &first);
                    });
                let rows = members
                    .iter()
                    .map(|id| {
                        let hover = group
                            .sessions
                            .borrow()
                            .get(id)
                            .expect("drawer member has a session")
                            .drawer_row_hover
                            .clone();
                        let is_hovered = hover.get();
                        let hover_on = hover.clone();
                        let selected = active_group && id == model.active();
                        let foreground = if selected { ink } else { muted };
                        let title = terminal_label(id);
                        let panel = self.clone();
                        let close_panel = self.clone();
                        let select_scope = scope.clone();
                        let close_scope = scope.clone();
                        let select_id = id.clone();
                        let close_id = id.clone();
                        let close = Button::with_child(
                            format!("Close {title} in drawer"),
                            crate::settings_icons::icon(
                                if is_hovered { "x" } else { "square-terminal" },
                                12.0,
                                foreground,
                            ),
                        )
                        .style(
                            ButtonStyle::new()
                                .variant(ButtonVariant::Ghost)
                                .background(Color::TRANSPARENT)
                                .padding(EdgeInsets::ZERO)
                                .fixed_size(Size::new(16.0, 16.0))
                                .border_radius(4.0),
                        )
                        .on_click(move || {
                            close_panel.request_close_drawer_member(
                                &close_scope,
                                key,
                                close_id.clone(),
                            );
                        });
                        let choose = Button::new(title)
                            .style(
                                ButtonStyle::new()
                                    .variant(ButtonVariant::Ghost)
                                    .background(Color::TRANSPARENT)
                                    .border_radius(0.0)
                                    .height(24.0)
                                    .text_style(
                                        crate::typography::interface()
                                            .font_size(12.0)
                                            .line_height_absolute(16.0),
                                    )
                                    .foreground(foreground)
                                    .padding(EdgeInsets::ZERO)
                                    .alignment(Alignment::CENTER_LEFT),
                            )
                            .on_click(move || {
                                panel.show_tab(&select_scope, key);
                                panel.activate_member(&select_scope, &select_id);
                            });
                        let row = Container::new()
                            .height(24.0)
                            .padding(EdgeInsets::from_ltrb(6.0, 0.0, 8.0, 0.0))
                            .decoration(
                                BoxDecoration::new()
                                    .border_radius(BorderRadius::circular(6.0))
                                    .color(if selected {
                                        crate::theme::rgba(244, 244, 245, 255)
                                    } else if is_hovered {
                                        crate::theme::rgba(247, 247, 248, 255)
                                    } else {
                                        Color::TRANSPARENT
                                    }),
                            )
                            .child(
                                Row::new([Widget::from(close), Expanded::new(choose).into()])
                                    .spacing(2.0)
                                    .cross_axis_alignment(CrossAxisAlignment::Center),
                            );
                        incular::widgets::MouseRegion::new(row)
                            .on_enter(move |_| {
                                hover_on.set(true);
                            })
                            .on_exit(move |_| {
                                hover.set(false);
                            })
                            .into()
                    })
                    .collect::<Vec<Widget>>();
                Padding::new(
                    EdgeInsets::only(0.0, 0.0, 0.0, 2.0),
                    Column::new([
                        Widget::from(group_button),
                        Column::new(rows)
                            .spacing(2.0)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into()
            })
            .collect()
    }

    fn viewport(&self, scope: &Scope, id: &str, session: Rc<Session>, drawer: bool) -> Widget {
        let keyboard = session.clone();
        let wheel = session.clone();
        let paste_scope = session.paste_read.clone();
        let cursor_focus = session.cursor_focused.clone();
        let cursor_blink = session.cursor_blink.clone();
        let clipboard = self.clipboard.clone();
        let focus = session.focus.clone();
        let body = crate::typography::own_size(LayoutBuilder::new(move |context, constraints| {
            let _ = session.changed.get();
            let geometry = Geometry::measure(crate::typography::terminal_size());
            session.cell_height.set(geometry.cell.height);
            let (rows, cols) = geometry.grid_size(constraints.biggest());
            // Beside a panel that takes the whole window there is no room at
            // all, and a shell of one column would wrap every line it wrote.
            if constraints.max_width() >= 4.0 * geometry.cell.width {
                session.target.set(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
            if session.target.get() != session.requested.get() {
                tick(&session);
            }
            let grid = session.grid.borrow();
            let focused = session.cursor_focused.get();
            let sized = constraints.biggest().width > 0.0 && constraints.biggest().height > 0.0;
            let blink = cursor_blinks(grid.screen(), focused, context.reduced_motion(), sized);
            let cursor_on = session.cursor_blink.visible(
                blink,
                current_system_frame_time().unwrap_or_else(Instant::now),
            );
            let view = terminal_view::viewport(
                grid.screen(),
                geometry,
                terminal_colors(),
                cursor_on,
                focused,
                constraints.max_height(),
            );
            drop(grid);
            let status = session.last_status.borrow();
            let notice = match &*status {
                SessionStatus::Failed(_) => Some("Could not start terminal."),
                SessionStatus::Exited(_) => Some("Terminal exited."),
                SessionStatus::Lost => Some("This terminal is no longer open on the server."),
                _ if session.paste_too_large.get() => Some("Clipboard text is too large to paste."),
                _ if session.input_backpressure.get() => {
                    Some("Terminal is busy. Type again when ready.")
                }
                _ => None,
            };
            let mut layers = vec![view];
            if let Some(notice) = notice {
                layers.push(
                    Positioned::new(Text::new(notice).color(terminal_colors().foreground))
                        .left(4.0)
                        .bottom(4.0)
                        .into(),
                );
            }
            if let Some(scrollbar) = session.scrollbar(constraints.max_height() - 8.0) {
                layers.push(
                    Positioned::new(scrollbar)
                        .right(1.0)
                        .top(4.0)
                        .bottom(4.0)
                        .width(6.0)
                        .into(),
                );
            }
            Stack::new(layers)
                .fit(incular::widgets::StackFit::Expand)
                .into()
        }));
        let owner = self.clone();
        let scope = scope.clone();
        let term = id.to_owned();
        let focus_action = Rc::new(move || owner.activate_member(&scope, &term));
        let text_focus = focus_action.clone();
        let body = incular::widgets::GestureDetector::new(body)
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_tap(move || focus_action());
        let body = incular::widgets::Listener::new(body)
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_pointer_signal(move |event| wheel.wheel(event.local_scroll_delta.y));
        let body = Focus::new(
            incular::widgets::Semantics::new(body)
                // Each row of the grid stays readable on its own.
                .explicit_child_nodes(true)
                .label(match (drawer, id) {
                    (false, "term-1") => "Terminal input".to_owned(),
                    (true, "term-1") => "Terminal drawer input".to_owned(),
                    (false, _) => format!("{} input", terminal_label(id)),
                    (true, _) => format!("{} drawer input", terminal_label(id)),
                })
                .focusable(true)
                .on_focus(move || text_focus()),
        )
        .node(focus)
        .include_semantics(false)
        .on_focus_change(move |focused| {
            cursor_blink.reset();
            cursor_focus.set(focused);
            if !focused {
                paste_scope.lock().unwrap().invalidate();
            }
        })
        .on_key_event(move |focus, event| {
            if !event.state.is_down() || event.is_composing || !focus.has_primary_focus() {
                return KeyEventResult::Ignored;
            }
            if is_paste_shortcut(&event, cfg!(target_os = "macos")) {
                clipboard.read(keyboard.paste_read.clone());
                keyboard.paste_looks.set(60);
                tick(&keyboard);
                return KeyEventResult::Handled;
            }
            if keyboard.history_key(&event) {
                return KeyEventResult::Handled;
            }
            let encoded = match &event.key {
                // Incular has no name for the desktop's Space key and calls it
                // unidentified (INCULAR-GAPS.md, IG-024).
                KeyboardKey::Named(NamedKey::Unidentified) if event.code == Code::Space => {
                    encode_character(&KeyboardKey::Character(" ".into()), event.modifiers)
                }
                KeyboardKey::Named(key) => {
                    let grid = keyboard.grid.borrow();
                    let screen = grid.screen();
                    butler_terminal::keys::desktop_override(
                        *key,
                        event.modifiers,
                        cfg!(target_os = "macos"),
                    )
                    .or_else(|| {
                        butler_terminal::keys::encode(
                            *key,
                            event.modifiers,
                            screen.application_cursor(),
                            screen.application_keypad(),
                        )
                    })
                }
                _ => encode_character(&event.key, event.modifiers),
            };
            let Some(bytes) = encoded else {
                return KeyEventResult::Ignored;
            };
            keyboard.write(&bytes);
            KeyEventResult::Handled
        });
        body.into()
    }
}

fn terminal_action_tooltip(label: String, button: Widget) -> Widget {
    crate::tooltip::tip(label, button)
        .hover_delay(Duration::from_millis(300))
        .prefer_below(true)
        .into()
}

fn is_paste_shortcut(event: &KeyboardEvent, mac: bool) -> bool {
    let m = event.modifiers;
    let v = event.code == Code::KeyV
        || matches!(&event.key, KeyboardKey::Character(s) if s.eq_ignore_ascii_case("v"));
    if mac {
        v && m.meta()
    } else if event.code == Code::Insert || event.key == KeyboardKey::Named(NamedKey::Insert) {
        m.shift() && !m.ctrl() && !m.meta()
    } else {
        v && m.ctrl() && m.shift()
    }
}

/// What a key that writes a character sends, as Ghostty's legacy encoding
/// does: Ctrl makes a control byte and Alt puts Escape in front.
fn encode_character(key: &KeyboardKey, modifiers: Modifiers) -> Option<Vec<u8>> {
    let KeyboardKey::Character(text) = key else {
        return None;
    };
    // Option writes characters of its own on a Mac.
    if modifiers.meta() || (modifiers.alt() && cfg!(target_os = "macos")) {
        return None;
    }
    let mut bytes = if modifiers.ctrl() {
        vec![match text.as_bytes() {
            [letter] if letter.is_ascii_alphabetic() => letter.to_ascii_uppercase() & 0x1f,
            [b' ' | b'@'] => 0,
            [b'['] => 27,
            [b'\\'] => 28,
            [b']'] => 29,
            [b'^' | b'~'] => 30,
            [b'_' | b'/'] => 31,
            [b'?'] => 127,
            // Ctrl with a digit belongs to Butler's own shortcuts.
            _ => return None,
        }]
    } else if !text.is_empty() && !text.chars().any(char::is_control) {
        text.as_bytes().to_vec()
    } else {
        return None;
    };
    if modifiers.alt() {
        bytes.insert(0, 27);
    }
    Some(bytes)
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn keys_that_write_reach_the_shell_with_their_modifiers() {
        let sent = |text: &str, modifiers| {
            encode_character(&KeyboardKey::Character(text.into()), modifiers)
        };
        assert_eq!(sent(" ", Modifiers::empty()), Some(b" ".to_vec()));
        assert_eq!(sent("é", Modifiers::SHIFT), Some("é".into()));
        assert_eq!(sent("c", Modifiers::CONTROL), Some(vec![3]));
        assert_eq!(sent(" ", Modifiers::CONTROL), Some(vec![0]));
        assert_eq!(sent("]", Modifiers::CONTROL), Some(vec![29]));
        assert_eq!(sent("1", Modifiers::CONTROL), None);
        assert_eq!(sent("k", Modifiers::META), None);
        let alt = (!cfg!(target_os = "macos")).then(|| b"\x1bb".to_vec());
        assert_eq!(sent("b", Modifiers::ALT), alt);
    }
}

#[cfg(test)]
mod cursor_blink_tests {
    use super::*;
    use incular::animation::scheduler::{begin_frame, end_frame, next_scheduled_frame_deadline};

    #[test]
    fn terminal_blink_deadline_toggles_at_500ms_and_cancels_on_reset_or_disable() {
        let blink = Rc::new(CursorBlink::new());
        let now = Instant::now();
        let advance = |time| {
            begin_frame(time);
            end_frame(time);
        };
        assert!(blink.visible(true, now));
        assert_eq!(next_scheduled_frame_deadline(), Some(now + CURSOR_BLINK));
        advance(now + CURSOR_BLINK - Duration::from_millis(1));
        assert!(blink.visible(true, now + CURSOR_BLINK - Duration::from_millis(1)));
        advance(now + CURSOR_BLINK);
        assert!(!blink.visible(true, now + CURSOR_BLINK));
        assert_eq!(
            next_scheduled_frame_deadline(),
            Some(now + CURSOR_BLINK * 2)
        );

        advance(now + CURSOR_BLINK * 2);
        assert!(blink.visible(true, now + CURSOR_BLINK * 2));
        assert_eq!(
            next_scheduled_frame_deadline(),
            Some(now + CURSOR_BLINK * 3)
        );
        advance(now + CURSOR_BLINK * 3);
        assert!(!blink.visible(true, now + CURSOR_BLINK * 3));

        blink.reset(); // focus, output, or preference change restarts from on.
        assert!(blink.on.get());
        assert!(next_scheduled_frame_deadline().is_none());
        assert!(blink.visible(true, now + CURSOR_BLINK * 3));
        assert!(blink.visible(false, now + CURSOR_BLINK * 3));
        assert!(next_scheduled_frame_deadline().is_none());
        advance(now + CURSOR_BLINK * 4);
        assert!(blink.on.get());
    }

    #[test]
    fn terminal_only_blinks_explicit_vt_styles_while_focused_and_visible() {
        let mut grid = TerminalGrid::new(4, 20).unwrap();
        assert!(!cursor_blinks(grid.screen(), true, false, true)); // Ghostty default is steady.
        for sequence in [b"\x1b[1 q", b"\x1b[3 q", b"\x1b[5 q"] {
            grid.push(sequence);
            assert!(cursor_blinks(grid.screen(), true, false, true));
            assert!(!cursor_blinks(grid.screen(), false, false, true));
            assert!(!cursor_blinks(grid.screen(), true, true, true));
            assert!(!cursor_blinks(grid.screen(), true, false, false));
        }
        grid.push(b"\x1b[?25l");
        assert!(!cursor_blinks(grid.screen(), true, false, true));
        grid.push(b"\x1b[?25h\x1b[4 q");
        assert!(!cursor_blinks(grid.screen(), true, false, true));
        grid.push(b"\x1b[5 qone\r\ntwo\r\nthree\r\nfour\r\nfive");
        assert!(cursor_blinks(grid.screen(), true, false, true));
        grid.scrollback(1);
        assert_eq!(grid.screen().scrollback(), 1);
        assert!(!cursor_blinks(grid.screen(), true, false, true));
    }
}
