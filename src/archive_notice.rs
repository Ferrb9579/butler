//! Scoped native view and scheduler for T3's sidebar Archive Undo notice.
use crate::{
    empty_workspace::{muted_color, sidebar_color},
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{archive_undo, threads::Workspace};
use incular::{prelude::*, runtime::BuildContext};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};
use uuid::Uuid;

#[derive(Clone)]
pub struct Undo {
    notice: Rc<RefCell<archive_undo::Notice>>,
    revision: Signal<u64>,
    timer_busy: Rc<Cell<bool>>,
}

impl Default for Undo {
    fn default() -> Self {
        Self {
            notice: Rc::default(),
            revision: Signal::new(0),
            timer_busy: Rc::default(),
        }
    }
}

impl Undo {
    fn changed(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    pub fn offer(&self, entry: archive_undo::Entry) {
        self.notice.borrow_mut().offer(entry, Instant::now());
        self.changed();
    }

    pub fn invalidate(&self, id: Uuid, scope: &Workspace) {
        let mut notice = self.notice.borrow_mut();
        let before = notice.count();
        notice.invalidate(id, scope);
        if before != notice.count() {
            drop(notice);
            self.changed();
        }
    }

    pub fn shortcut(&self, is_undo: bool) -> bool {
        let mut notice = self.notice.borrow_mut();
        if is_undo {
            notice.claims_shortcut(Instant::now())
        } else {
            notice.release_shortcut();
            false
        }
    }

    pub fn take(&self) -> Vec<archive_undo::Entry> {
        let result = self.notice.borrow_mut().take(Instant::now());
        self.changed();
        result
    }

    pub fn view(&self, cx: &BuildContext, activate: Rc<dyn Fn()>) -> Option<Widget> {
        self.revision.get();
        let (count, deadline) = {
            let mut state = self.notice.borrow_mut();
            state.expire(Instant::now());
            (state.count(), state.deadline())
        };
        if let Some(deadline) = deadline
            && !self.timer_busy.replace(true)
        {
            // A single owned timer per app. A second archive moves the deadline;
            // the old timer returns and a new timer covers only the remainder.
            let ready = self.clone();
            let _ = cx.spawn_blocking(
                move || std::thread::sleep(deadline.saturating_duration_since(Instant::now())),
                move |_, _| {
                    ready.timer_busy.set(false);
                    ready.changed();
                },
            );
        }
        (count > 0).then(|| {
            let summary = match count {
                1 => "Archived,".to_owned(),
                _ => format!("Archived {count},"),
            };
            let style = typography::interface()
                .font_size(11.0)
                .line_height_absolute(24.0)
                .color(muted_color());
            let label = if cfg!(target_os = "macos") {
                "⌘Z to undo"
            } else {
                "Ctrl+Z to undo"
            };
            let wide = |text: &str| {
                let mut line = incular::text::TextPainter::with_span(
                    TextSpan::new(text).style(style.clone()),
                    TextDirection::Ltr,
                );
                line.layout(0.0, f32::INFINITY)
                    .and_then(|()| line.width())
                    .unwrap_or(f32::INFINITY)
            };
            let both = wide(&summary) + 4.0 + wide(label);
            LayoutBuilder::new(move |_, bounds| {
                let activate = activate.clone();
                let undo = Button::with_child(
                    "Undo archive",
                    Text::new(label).style(style.clone()).into(),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .background(sidebar_color())
                        .height(24.0)
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || activate());
                let mut row = vec![Widget::from(Spacer::new())];
                // Beside the undo button it is shown whole or not at all.
                if bounds.max_width() >= both {
                    row.push(
                        Text::new(&summary)
                            .style(style.clone())
                            .soft_wrap(false)
                            .into(),
                    );
                }
                row.push(undo.into());
                Row::new(row)
                    .spacing(4.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into()
            })
            .into()
        })
    }
}
