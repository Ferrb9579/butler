use crate::{
    right_panel_layout::{Control, Scope},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    terminal_grid::TerminalGrid,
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
    collections::BTreeMap,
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
    sessions: Rc<RefCell<BTreeMap<Scope, Rc<Session>>>>,
    changed: Signal<u64>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            sessions: Rc::new(RefCell::new(BTreeMap::new())),
            changed: Signal::new(0),
        }
    }
}

struct Session {
    worker: TerminalWorker,
    grid: RefCell<TerminalGrid>,
    focus: FocusNode,
    changed: Signal<u64>,
    target: Cell<PtySize>,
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
        let size = s.target.get();
        if size != s.resized.get() && s.worker.resize(size).is_ok() {
            if s.grid.borrow_mut().resize(size.rows, size.cols).is_ok() {
                s.resized.set(size);
                s.changed.set(s.changed.get().wrapping_add(1));
            }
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
            command.args(["-c", r#"printf 'FixtureReady\n'; IFS= read -r line; printf 'FixtureReply:%s\n' "$line"; IFS= read -r unused"#]);
            command
        };
        command.cwd(root);
        command.env("TERM", "xterm-256color");
        self.start(scope, command)
    }

    fn start(&self, scope: Scope, command: CommandBuilder) -> std::io::Result<()> {
        if let Some(existing) = self.sessions.borrow().get(&scope) {
            existing.focus.request_focus();
            return Ok(());
        }
        let worker = TerminalWorker::start(command, INITIAL)?;
        let session = Rc::new(Session {
            worker,
            grid: RefCell::new(TerminalGrid::new(INITIAL.rows, INITIAL.cols)?),
            focus: FocusNode::new(),
            changed: Signal::new(0),
            target: Cell::new(INITIAL),
            resized: Cell::new(INITIAL),
            last_status: RefCell::new(SessionStatus::Starting),
            input_backpressure: Signal::new(false),
            deadline: RefCell::new(None),
        });
        session.focus.request_focus();
        tick(&session);
        self.sessions.borrow_mut().insert(scope, session);
        self.changed.set(self.changed.get().wrapping_add(1));
        Ok(())
    }

    fn close(&self, scope: &Scope) {
        if let Some(session) = self.sessions.borrow_mut().remove(scope) {
            session.worker.close();
            session.deadline.borrow_mut().take();
            self.changed.set(self.changed.get().wrapping_add(1));
        }
    }

    pub fn widget(&self, control: &Control) -> Option<Widget> {
        let _ = self.changed.get();
        let session = self.sessions.borrow().get(&control.scope)?.clone();
        let owner = self.clone();
        let scope = control.scope.clone();
        let hovered = Signal::new(false);
        let icon_hover = hovered.clone();
        let close_icon: Widget = Builder::new(move |_| {
            let name = if icon_hover.get() {
                "x"
            } else {
                "square-terminal"
            };
            crate::settings_icons::icon(name, 12.0, Color::rgba(24, 24, 27, 255))
        })
        .into();
        let tab: Widget = Row::new([
            Button::with_child("Close Terminal 1", close_icon)
                .on_click(move || owner.close(&scope))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .padding(EdgeInsets::ZERO)
                        .fixed_size(Size::new(16.0, 16.0)),
                )
                .into(),
            Widget::from(
                Text::new("Terminal 1").style(crate::typography::interface().font_size(12.0)),
            ),
        ])
        .spacing(2.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into();
        let mouse = hovered.clone();
        let tab = incular::widgets::MouseRegion::new(
            Container::new()
                .height(24.0)
                .padding(EdgeInsets::only(6.0, 0.0, 8.0, 0.0))
                .decoration(
                    BoxDecoration::new()
                        .color(Color::rgba(244, 244, 245, 255))
                        .border_radius(BorderRadius::circular(6.0)),
                )
                .child(tab),
        )
        .on_enter(move |_| {
            mouse.set(true);
        })
        .on_exit(move |_| {
            hovered.set(false);
        });
        let head = Row::new([
            tab.into(),
            Widget::from(Expanded::new(SizedBox::new())),
            control.widget(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center);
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
        let text_focus = focus.clone();
        let pointer_focus = focus.clone();
        let body = incular::widgets::GestureDetector::new(body)
            .behavior(incular::widgets::HitTestBehavior::Opaque)
            .on_tap(move || pointer_focus.request_focus());
        let body = Focus::new(
            incular::widgets::Semantics::new(body)
                .label("Terminal input")
                .focusable(true)
                .on_focus(move || text_focus.request_focus()),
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
