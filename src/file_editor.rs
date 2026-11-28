//! Owner-scoped local editor state. T3 v0.1.11 debounces file saves by 500ms
//! and keeps one serialized revision queue per workspace path.
use butler::project_file_edit::{EditSnapshot, SavePhase, SaveSession};
use incular::prelude::*;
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
    queue: Rc<RefCell<SaveSession>>,
    pending: Rc<RefCell<Option<incular::runtime::TaskHandle>>>,
    revision: Signal<u64>,
    phase_revision: Signal<u64>,
    scheduled_version: Rc<Cell<u64>>,
    ready: Rc<Cell<bool>>,
    reload: Rc<Cell<Reload>>,
}

impl Editor {
    pub fn new(snapshot: EditSnapshot) -> Self {
        let queue = SaveSession::new(snapshot);
        let field = TextEditingController::new();
        field.set_text(queue.draft());
        Self {
            field,
            queue: Rc::new(RefCell::new(queue)),
            pending: Default::default(),
            revision: Signal::new(0),
            phase_revision: Signal::new(0),
            scheduled_version: Default::default(),
            ready: Default::default(),
            reload: Default::default(),
        }
    }

    pub fn phase(&self) -> SavePhase {
        self.phase_revision.get();
        self.revision.get();
        self.queue.borrow().phase()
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
                            Ok((id, result)) => editor.queue.borrow_mut().complete(id, result),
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

    pub fn view(&self, relative: &str, scroll: ScrollController, reveal: Option<usize>) -> Widget {
        use crate::empty_workspace::{INK, MUTED, label};
        self.revision.get();
        let line_count = self
            .queue
            .borrow()
            .draft()
            .bytes()
            .filter(|&byte| byte == b'\n')
            .count()
            + 1;
        use std::fmt::Write;
        let mut gutter = String::with_capacity(line_count.saturating_mul(4));
        for line in 1..line_count {
            let _ = writeln!(&mut gutter, "{line}");
        }
        let _ = write!(&mut gutter, "{line_count}");
        let monospace = |size| {
            TextStyle::new()
                .font_family("Liberation Mono")
                .font_size(size)
                .line_height_absolute(20.0)
        };
        let gutter = Container::new()
            .width(54.0)
            .alignment(Alignment::TOP_RIGHT)
            .padding(EdgeInsets::only(0.0, 0.0, 12.0, 0.0))
            .child(
                Text::new(gutter)
                    .align(TextAlign::End)
                    .soft_wrap(false)
                    .style(monospace(12.0).color(MUTED)),
            );

        let editor = self.clone();
        let field = Widget::from(
            EditableText::new(self.field.clone())
                .on_changed(move |text| editor.set_contents(text))
                .input_type(TextInputTypeHint::Multiline)
                .input_action(TextInputActionHint::Newline)
                .min_lines(Some(1))
                .max_lines(None)
                .cursor_color(INK)
                .autocorrect(false)
                .enable_suggestions(false)
                .style(monospace(13.0).color(INK)),
        )
        .accessibility_label(format!("Edit file: {relative}"));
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
        let contents = Row::new(vec![
            Widget::from(gutter).exclude_semantics(),
            Expanded::new(SingleChildScrollView::new(field).scroll_direction(Axis::Horizontal))
                .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Start);
        let content: Widget = if let Some(line) = reveal.filter(|&line| line <= line_count) {
            Stack::new(Vec::<Widget>::from([
                Positioned::new(
                    Container::new()
                        .height(20.0)
                        .color(Color::rgba(254, 249, 195, 255)),
                )
                .left(0.0)
                .right(0.0)
                .top((line.saturating_sub(1) as f32) * 20.0)
                .into(),
                contents.into(),
            ]))
            .into()
        } else {
            contents.into()
        };
        let view = SingleChildScrollView::new(content).controller(scroll);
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
                                    Color::rgba(185, 28, 28, 255),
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
