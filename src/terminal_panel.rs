use crate::{
    right_panel_layout::{Control, Scope},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    terminal_grid::TerminalGrid,
    terminal_surface::{
        CloseMember, MAX_TERMINALS_PER_GROUP, SplitDirection, TerminalSurface, next_terminal_id,
        terminal_label,
    },
    terminal_view::{self, Geometry, Theme},
    terminal_worker::{SessionStatus, TerminalWorker},
};
use incular::{
    animation::scheduler::{
        FrameDeadlineHandle, current_system_frame_time, schedule_frame_deadline,
    },
    prelude::*,
};
use portable_pty::{CommandBuilder, PtySize};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::{Duration, Instant},
};

const INITIAL: PtySize = PtySize {
    rows: 24,
    cols: 80,
    pixel_width: 0,
    pixel_height: 0,
};
const POLL: Duration = Duration::from_millis(32);

#[derive(Clone)]
pub(crate) struct Panel {
    sessions: Rc<RefCell<BTreeMap<Scope, Rc<Group>>>>,
    changed: Signal<u64>,
    active: Signal<BTreeSet<Scope>>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            sessions: Rc::new(RefCell::new(BTreeMap::new())),
            changed: Signal::new(0),
            active: Signal::new(BTreeSet::new()),
        }
    }
}

struct Group {
    slot: Cell<usize>,
    tabs: RefCell<TerminalSurface>,
    sessions: RefCell<BTreeMap<String, Rc<Session>>>,
}

struct Session {
    worker: TerminalWorker,
    grid: RefCell<TerminalGrid>,
    focus: FocusNode,
    changed: Signal<u64>,
    target: Cell<PtySize>,
    requested: Cell<PtySize>,
    resized: Cell<PtySize>,
    last_status: RefCell<SessionStatus>,
    input_backpressure: Signal<bool>,
    deadline: RefCell<Option<FrameDeadlineHandle>>,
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
        let status = s.worker.status();
        if *s.last_status.borrow() != status || bytes != 0 {
            *s.last_status.borrow_mut() = status.clone();
            s.changed.set(s.changed.get().wrapping_add(1));
        }
        if matches!(status, SessionStatus::Starting | SessionStatus::Running)
            || !s.worker.output_closed()
        {
            tick(&s);
        }
    }));
}

impl Panel {
    pub fn open(&self, scope: Scope) -> std::io::Result<()> {
        self.open_after(scope, 0)
    }

    pub fn open_after(&self, scope: Scope, slot: usize) -> std::io::Result<()> {
        if self.activate(&scope) {
            return Ok(());
        }
        let id = next_terminal_id(&[], None);
        let session = Self::spawn(&scope)?;
        let group = Rc::new(Group {
            slot: Cell::new(slot),
            tabs: RefCell::new(TerminalSurface::new(id.clone())),
            sessions: RefCell::new(BTreeMap::from([(id, session)])),
        });
        self.sessions.borrow_mut().insert(scope.clone(), group);
        self.activate(&scope);
        self.refresh();
        Ok(())
    }

    fn group(&self, scope: &Scope) -> Option<Rc<Group>> {
        let _ = self.changed.get();
        self.sessions.borrow().get(scope).cloned()
    }

    fn refresh(&self) {
        self.changed.set(self.changed.get().wrapping_add(1));
    }

    fn spawn(scope: &Scope) -> std::io::Result<Rc<Session>> {
        let root = scope.root.canonicalize()?;
        if root != scope.root || !root.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Invalid terminal project directory",
            ));
        }
        #[cfg(not(test))]
        let mut command = CommandBuilder::new_default_prog();
        #[cfg(test)]
        let mut command = {
            let mut command = CommandBuilder::new("/bin/sh");
            command.env_clear();
            command.env("PATH", "/usr/bin:/bin");
            command.args(["-c", r#"
                printf 'FixtureReady\n'
                while IFS= read -r line; do
                    case "$line" in
                        p) n=1; while [ "$n" -le 33 ]; do printf 'FixtureLine:%02d\n' "$n"; n=$((n + 1)); done ;;
                        q|h|j|r|u|v) set -- $(stty size); printf 'FixtureSize%s:%sx%s\n' "$line" "$1" "$2" ;;
                        *) printf 'FixtureReply:%s\n' "$line" ;;
                    esac
                done"#]);
            command
        };
        command.cwd(root);
        command.env("TERM", "xterm-256color");
        let worker = TerminalWorker::start(command, INITIAL)?;
        let session = Rc::new(Session {
            worker,
            grid: RefCell::new(TerminalGrid::new(INITIAL.rows, INITIAL.cols)?),
            focus: FocusNode::new(),
            changed: Signal::new(0),
            target: Cell::new(INITIAL),
            requested: Cell::new(INITIAL),
            resized: Cell::new(INITIAL),
            last_status: RefCell::new(SessionStatus::Starting),
            input_backpressure: Signal::new(false),
            deadline: RefCell::new(None),
        });
        tick(&session);
        Ok(session)
    }

    pub fn split(&self, scope: &Scope, direction: SplitDirection) {
        let Some(group) = self.group(scope) else {
            return;
        };
        let id = {
            let tabs = group.tabs.borrow();
            if tabs.members().len() >= MAX_TERMINALS_PER_GROUP {
                return;
            }
            let members = tabs
                .members()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>();
            next_terminal_id(&members, None)
        };
        let Ok(new) = Self::spawn(scope) else { return };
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

    pub fn caption(&self, scope: &Scope) -> Option<String> {
        let group = self.group(scope)?;
        let title = group.tabs.borrow().title(None);
        Some(title)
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
        let group = self.sessions.borrow().get(scope).cloned();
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

    pub fn slot(&self, scope: &Scope) -> Option<usize> {
        let _ = self.changed.get();
        self.sessions
            .borrow()
            .get(scope)
            .map(|session| session.slot.get())
    }

    pub fn remove_neighbor(&self, scope: &Scope, position: usize) {
        if let Some(session) = self.sessions.borrow().get(scope) {
            let slot = session.slot.get();
            if position < slot {
                session.slot.set(slot - 1);
                self.changed.set(self.changed.get().wrapping_add(1));
            }
        }
    }

    fn stop_session(session: &Session) {
        session.worker.close();
        session.deadline.borrow_mut().take();
    }

    fn close_selected(&self, scope: &Scope) {
        let Some(group) = self.group(scope) else {
            return;
        };
        let id = group.tabs.borrow().active().to_owned();
        let closed = group.tabs.borrow_mut().close(&id);
        match closed {
            CloseMember::Unknown => {}
            CloseMember::RemoveSurface => self.close(scope),
            CloseMember::Remaining => {
                if let Some(session) = group.sessions.borrow_mut().remove(&id) {
                    Self::stop_session(&session);
                }
                self.activate(scope);
                self.refresh();
            }
        }
    }

    pub fn close(&self, scope: &Scope) {
        self.deactivate(scope);
        if let Some(group) = self.sessions.borrow_mut().remove(scope) {
            for session in group.sessions.borrow().values() {
                Self::stop_session(session);
            }
            self.refresh();
        }
    }

    pub fn widget(&self, control: &Control, tabs: Widget) -> Option<Widget> {
        let group = self.group(&control.scope)?;
        let model = group.tabs.borrow().clone();
        let scope = control.scope.clone();
        let head = Row::new([Widget::from(Expanded::new(tabs)), control.widget()])
            .cross_axis_alignment(CrossAxisAlignment::Center);
        let mut panes = Vec::<Widget>::new();
        for (index, id) in model.members().iter().enumerate() {
            let session = group.sessions.borrow().get(id)?.clone();
            let pane = self.viewport(&scope, id, session);
            if index != 0 {
                let line = Container::new().color(Color::rgba(228, 228, 231, 255));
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
        let split_button = |name, icon, direction| {
            let panel = self.clone();
            let scope = scope.clone();
            Button::with_child(
                name,
                crate::settings_icons::icon(icon, 13.0, Color::rgba(24, 24, 27, 230)),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .padding(EdgeInsets::ZERO)
                    .fixed_size(Size::new(22.0, 22.0)),
            )
            .enabled(!full)
            .on_click(move || panel.split(&scope, direction))
        };
        let close_panel = self.clone();
        let close_scope = scope.clone();
        let tools = Row::new([
            Widget::from(split_button(
                "Split Terminal Horizontally",
                "square-split-horizontal",
                SplitDirection::Horizontal,
            )),
            split_button(
                "Split Terminal Vertically",
                "square-split-vertical",
                SplitDirection::Vertical,
            )
            .into(),
            Button::with_child(
                "Close active terminal",
                crate::settings_icons::icon("trash-2", 13.0, Color::rgba(24, 24, 27, 230)),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .padding(EdgeInsets::ZERO)
                    .fixed_size(Size::new(22.0, 22.0)),
            )
            .on_click(move || close_panel.close_selected(&close_scope))
            .into(),
        ])
        .main_axis_size(MainAxisSize::Min);
        let toolbar = Container::new()
            .padding(EdgeInsets::all(1.0))
            .decoration(
                BoxDecoration::new()
                    .color(Color::rgba(252, 252, 252, 255))
                    .border(Border::new(1.0, Color::rgba(228, 228, 231, 204)))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(tools);
        let body: Widget = Stack::new([panes, Positioned::new(toolbar).right(8.0).top(8.0).into()])
            .fit(incular::widgets::StackFit::Expand)
            .into();
        Some(
            SizedBox::new()
                .width(control.width(540.0))
                .child(
                    Row::new([
                        Container::new()
                            .width(1.0)
                            .color(Color::rgba(228, 228, 231, 255))
                            .into(),
                        Widget::from(Expanded::new(
                            Column::new([
                                Widget::from(
                                    Container::new()
                                        .height(40.0)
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

    fn viewport(&self, scope: &Scope, id: &str, session: Rc<Session>) -> Widget {
        let keyboard = session.clone();
        let focus = session.focus.clone();
        let body = LayoutBuilder::new(move |_, constraints| {
            let _ = session.changed.get();
            let geometry = Geometry::measure(13.0);
            let (rows, cols) = geometry.grid_size(constraints.biggest());
            session.target.set(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
            let view = terminal_view::viewport(
                session.grid.borrow().screen(),
                geometry,
                Theme::default_for(false),
                true,
            );
            let status = session.last_status.borrow();
            let notice = match &*status {
                SessionStatus::Failed(_) => Some("Could not start terminal."),
                SessionStatus::Exited(_) => Some("Terminal exited."),
                _ if session.input_backpressure.get() => {
                    Some("Terminal is busy. Type again when ready.")
                }
                _ => None,
            };
            if let Some(notice) = notice {
                Stack::new([
                    view,
                    Positioned::new(Text::new(notice))
                        .left(4.0)
                        .bottom(4.0)
                        .into(),
                ])
                .into()
            } else {
                view
            }
        });
        let owner = self.clone();
        let scope = scope.clone();
        let term = id.to_owned();
        let focus_action = Rc::new(move || owner.activate_member(&scope, &term));
        let text_focus = focus_action.clone();
        let body = incular::widgets::GestureDetector::new(body)
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_tap(move || focus_action());
        let body = Focus::new(
            incular::widgets::Semantics::new(body)
                .label(if id == "term-1" {
                    "Terminal input".to_owned()
                } else {
                    format!("{} input", terminal_label(id))
                })
                .focusable(true)
                .on_focus(move || text_focus()),
        )
        .node(focus)
        .include_semantics(false)
        .on_key_event(move |focus, event| {
            if !event.state.is_down() || event.is_composing || !focus.has_primary_focus() {
                return KeyEventResult::Ignored;
            }
            let Some(bytes) = encode(&event.key, event.modifiers) else {
                return KeyEventResult::Ignored;
            };
            let sent = keyboard.worker.send(&bytes);
            keyboard.input_backpressure.set(matches!(
                sent,
                Err(butler::terminal_worker::RejectedInput::Full)
            ));
            KeyEventResult::Handled
        });
        body.into()
    }
}

fn encode(key: &KeyboardKey, modifiers: Modifiers) -> Option<Vec<u8>> {
    if modifiers.meta() || modifiers.alt() {
        return None;
    }
    if modifiers.ctrl() {
        let KeyboardKey::Character(s) = key else {
            return None;
        };
        let b = s.as_bytes();
        if b.len() == 1 && b[0].is_ascii_alphabetic() {
            return Some(vec![b[0].to_ascii_uppercase() & 0x1f]);
        }
        return None;
    }
    match key {
        KeyboardKey::Character(s) if !s.is_empty() && !s.chars().any(char::is_control) => {
            Some(s.as_bytes().to_vec())
        }
        KeyboardKey::Named(key) => Some(
            match key {
                NamedKey::Enter => b"\r".as_slice(),
                NamedKey::Tab => b"\t",
                NamedKey::Backspace => b"\x7f",
                NamedKey::Escape => b"\x1b",
                NamedKey::ArrowUp => b"\x1b[A",
                NamedKey::ArrowDown => b"\x1b[B",
                NamedKey::ArrowRight => b"\x1b[C",
                NamedKey::ArrowLeft => b"\x1b[D",
                _ => return None,
            }
            .to_vec(),
        ),
        _ => None,
    }
}
