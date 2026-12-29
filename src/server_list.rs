//! The Servers part of a thread's details. Pinned T3 ThreadServersPanel.tsx.
//! Butler has no browser of its own, so a server opens in the user's.

use crate::{
    empty_workspace::muted_color,
    settings_icons::icon,
    thread_details::{detail_label, open_link, strong_color},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::dev_servers::{self, Scanner, Server};
use incular::{prelude::*, runtime::BuildContext};
use std::{
    cell::Cell,
    rc::Rc,
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};
use uuid::Uuid;

const EVERY: Duration = Duration::from_secs(3);
const SHOWN: usize = 4;
const ROW: f32 = 44.0;

enum Ask {
    /// Watch this thread, or nothing.
    Watch(Option<Uuid>),
    Stop(Uuid, Server),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Report {
    thread: Option<Uuid>,
    servers: Vec<Server>,
    /// Why the last stop did not work.
    problem: Option<String>,
}

#[derive(Clone)]
pub struct Servers(Rc<Inner>);

struct Inner {
    seen: Signal<Rc<Report>>,
    all: Signal<bool>,
    watched: Cell<Option<Uuid>>,
    listening: Cell<bool>,
    ask: mpsc::Sender<Ask>,
    reports: async_channel::Receiver<Report>,
}

impl Default for Servers {
    fn default() -> Self {
        let (ask, asked) = mpsc::channel();
        let (send, reports) = async_channel::unbounded();
        std::thread::spawn(move || watch(&asked, &send));
        Self(Rc::new(Inner {
            seen: Signal::new(Rc::default()),
            all: Signal::new(false),
            watched: Cell::new(None),
            listening: Cell::new(false),
            ask,
            reports,
        }))
    }
}

/// Reports each change, until the window is gone.
fn watch(asked: &mpsc::Receiver<Ask>, send: &async_channel::Sender<Report>) {
    let mut scanner = Scanner::default();
    let mut last = Report::default();
    loop {
        let ask = if last.thread.is_some() {
            asked.recv_timeout(EVERY)
        } else {
            asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let mut next = last.clone();
        match ask {
            Ok(Ask::Watch(thread)) => {
                next = Report {
                    thread,
                    ..Report::default()
                };
            }
            Ok(Ask::Stop(thread, server)) => {
                next.problem = dev_servers::stop(thread, &server)
                    .err()
                    .map(|error| error.to_string());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if let Some(thread) = next.thread {
            next.servers = scanner.scan(thread);
        }
        if next != last && send.send_blocking(next.clone()).is_err() {
            return;
        }
        last = next;
    }
}

/// What one thread's details show.
#[derive(Clone)]
pub struct Shown {
    owner: Servers,
    thread: Uuid,
}

impl Servers {
    /// Looks every few seconds while the details of a thread are open.
    pub fn poll(&self, cx: &BuildContext, thread: Option<Uuid>) -> Option<Shown> {
        let inner = &self.0;
        if inner.watched.replace(thread) != thread {
            let _ = inner.ask.send(Ask::Watch(thread));
        }
        if !inner.listening.replace(true) {
            let (owner, reports) = (self.clone(), inner.reports.clone());
            cx.spawn_into(
                async move { reports.recv().await.ok() },
                move |report, _| {
                    owner.0.listening.set(false);
                    if let Ok(Some(report)) = report {
                        owner.0.seen.set(Rc::new(report));
                    }
                },
            );
        }
        // Each report also asks for the next one.
        inner.seen.get();
        Some(Shown {
            owner: self.clone(),
            thread: thread?,
        })
    }
}

impl Shown {
    /// The rows and their height, if the thread runs any server.
    pub fn section(&self) -> Option<(Widget, f32)> {
        let inner = &self.owner.0;
        let report = inner.seen.get();
        let servers = &report.servers;
        if report.thread != Some(self.thread) || servers.is_empty() {
            return None;
        }
        let all = inner.all.get();
        let shown = if all { servers.len() } else { SHOWN };
        let mut rows = vec![
            Container::new()
                .height(24.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(detail_label("Servers", muted_color(), 12.0))
                .into(),
        ];
        let mut height = 24.0;
        for server in servers.iter().take(shown) {
            rows.push(self.row(server));
            height += ROW;
        }
        if servers.len() > SHOWN {
            let (toggle, label) = (
                inner.all.clone(),
                if all { "Show less" } else { "Show all" },
            );
            rows.push(crate::thread_details::detail_button(
                label,
                if all { "chevron-up" } else { "chevron-down" },
                label,
                move || {
                    toggle.set(!all);
                },
            ));
            height += 32.0;
        }
        if let Some(problem) = &report.problem {
            rows.push(
                Container::new()
                    .height(20.0)
                    .padding(EdgeInsets::symmetric(10.0, 0.0))
                    .child(detail_label(problem, crate::ui::destructive_color(), 12.0))
                    .into(),
            );
            height += 20.0;
        }
        let column = Column::new(rows)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch);
        Some((column.into(), height))
    }

    fn row(&self, server: &Server) -> Widget {
        let place = format!("localhost:{}", server.port);
        let source = if server.in_terminal {
            "Terminal"
        } else {
            "Agent"
        };
        let words = Column::new([
            detail_label(&place, strong_color(), 13.0),
            detail_label(
                &format!("{source} · {}", server.program),
                muted_color(),
                11.0,
            ),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Start);
        let address = server.address();
        let open = Button::with_child(
            format!("Open {place}"),
            Row::new([
                icon("globe", 16.0, muted_color()),
                Expanded::new(words).into(),
            ])
            .spacing(10.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(ROW)
                .padding(EdgeInsets::symmetric(10.0, 0.0))
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || open_link(&address));
        let (owner, thread, target) = (self.owner.clone(), self.thread, server.clone());
        let stop = Button::with_child(
            format!("Stop {place}"),
            icon("square", 12.0, crate::ui::destructive_color()),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(28.0, 28.0))
                .padding(EdgeInsets::all(0.0)),
        )
        .on_click(move || {
            let _ = owner.0.ask.send(Ask::Stop(thread, target.clone()));
        });
        SizedBox::new()
            .height(ROW)
            .child(
                Row::new([Widget::from(Expanded::new(open)), stop.into()])
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into()
    }
}
