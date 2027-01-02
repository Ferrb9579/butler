//! The pages, one on top of the other, as Android's Back expects them.

mod alerts;
mod asks;
mod chat;
mod chats;
mod code;
mod file;
mod options;
mod pair;
mod project;
mod search;
mod servers;
mod sheets;
mod terminal;

use crate::{
    look::{Look, line, named, stack},
    phone::{Known, Page, Phone},
    shelf::{Desk, Slot},
};
use butler_protocol::{FaultKind, ThreadId, client::Status};
use chat::View;
use incular::{
    material::{
        AppBar, CircularProgressIndicator, IconButton, Icons, MaterialApp, MaterialIcon, Scaffold,
        ScaffoldMessenger, TextButton, ThemeMode,
    },
    prelude::*,
    widgets::{ExcludeFocus, ExcludeSemantics, StackFit},
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// What builds the window. It is there before the state is.
#[derive(Clone)]
pub struct Root {
    phone: Rc<RefCell<Option<Phone>>>,
    filled: Signal<bool>,
    views: Views,
}

/// Where each chat is scrolled to.
pub type Views = Rc<RefCell<HashMap<ThreadId, View>>>;

impl Root {
    pub fn new() -> Self {
        Self {
            phone: Rc::default(),
            filled: Signal::new(false),
            views: Views::default(),
        }
    }

    pub fn fill(&self, phone: Phone) {
        *self.phone.borrow_mut() = Some(phone);
        self.filled.set(true);
    }

    pub fn view(&self, context: &incular::prelude::BuildContext) -> Widget {
        let look = Look::with(context.brightness());
        self.filled.get();
        let Some(phone) = self.phone.borrow().clone() else {
            let empty = Container::new().color(look.colors.surface);
            return Directionality::new(TextDirection::Ltr, empty).into();
        };
        let pages = phone.pages();
        let last = pages.len() - 1;
        let sheet = phone.sheet();
        let open = sheet.is_some();
        let layers = pages.iter().enumerate().map(|(depth, page)| {
            let covered = depth < last || open;
            let name = match page {
                // A chat that moves to another project stays the same page.
                Page::Chat(chat) => format!("chat-{}", chat.thread),
                page => format!("{page:?}"),
            };
            let content = self.page(&phone, page.clone());
            let content = ExcludeFocus::new(ExcludeSemantics::new(content).excluding(covered))
                .excluding(covered);
            Widget::from(content)
                .motion(move |motion| {
                    if depth == 0 {
                        return motion;
                    }
                    motion
                        .enter(|pose| pose.x(56.0).opacity(0.0))
                        .exit(|pose| pose.x(56.0).opacity(0.0))
                        .transition(Transition::ease(ms(220)))
                })
                .with_key(&*name)
        });
        let cover = sheet.map(|sheet| sheets::cover(&look, &phone, sheet));
        let layers: Vec<Widget> = layers.chain(cover.into_iter().flatten()).collect();
        let back = phone.clone();
        let stack = PopScope::new(Stack::new(layers).fit(StackFit::Expand))
            .can_pop(last == 0 && !open)
            .on_pop_invoked(move |popped| {
                if !popped {
                    back.back();
                }
            });
        let dark = look.colors.brightness == Brightness::Dark;
        MaterialApp::new(ScaffoldMessenger::with_controller(
            phone.messenger().clone(),
            stack,
        ))
        .theme_shared(look.theme.clone())
        .dark_theme_shared(look.theme)
        .theme_mode(if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        })
        .title("Butler")
        .into()
    }

    fn page(&self, phone: &Phone, page: Page) -> Widget {
        let (phone, views) = (phone.clone(), self.views.clone());
        Builder::new(move |context| {
            let look = Look::of(context);
            phone.changed();
            phone.note_keyboard(context.view_insets().bottom > 0.0);
            match &page {
                Page::Chats => chats::view(&look, &phone),
                Page::Chat(chat) => chat::view(context, &look, &phone, &views, *chat),
                Page::Projects => project::all(&look, &phone),
                Page::Project(desk) => project::view(&look, &phone, *desk),
                Page::Folder(desk, path) => project::folder(&look, &phone, *desk, path),
                Page::File(desk, path, line) => {
                    file::view(&look, &phone, &page, *desk, path, *line)
                }
                Page::Search(desk) => search::view(&look, &phone, *desk),
                Page::Change(desk, changed) => file::change(&look, &phone, &page, *desk, changed),
                Page::Terminal(desk, id) => terminal::view(&look, &phone, *desk, *id),
                Page::TerminalText(_, id) => terminal::text(&look, &phone, *id),
                Page::Servers => servers::all(&look, &phone),
                Page::Server(server) => servers::one(&look, &phone, *server),
                Page::Alerts => alerts::view(&look, &phone),
                Page::Pair => pair::view(&look, &phone),
            }
        })
        .into()
    }
}

/// A page with a title and, unless it is the first, a way back.
fn framed(look: &Look, phone: &Phone, title: Widget, actions: Vec<Widget>, body: Widget) -> Widget {
    Scaffold::new(body)
        .app_bar(bar(look, phone, title, actions))
        .background_color(look.colors.surface)
        .into()
}

fn bar(look: &Look, phone: &Phone, title: Widget, actions: Vec<Widget>) -> AppBar {
    let mut bar = AppBar::new(title)
        .center_title(false)
        .elevation(0.0)
        .background_color(look.colors.surface)
        .foreground_color(look.colors.on_surface)
        .actions(actions);
    if phone.pages().len() > 1 {
        let phone = phone.clone();
        bar = bar.title_spacing(0.0).leading(named(
            IconButton::new(look.icon(Icons::ARROW_BACK, 24.0, look.colors.on_surface))
                .on_click(move || phone.back()),
            "Back",
        ));
    }
    bar
}

fn title(look: &Look, words: impl Into<String>) -> Widget {
    Text::new(words)
        .style(look.style(20.0, FontWeight::W600, look.colors.on_surface))
        .into()
}

/// A title with where it is under it.
fn headline(look: &Look, name: &str, under: &str) -> Widget {
    let name = Text::new(name).style(look.style(17.0, FontWeight::W600, look.colors.on_surface));
    if under.is_empty() {
        return line(name).into();
    }
    stack([line(name).into(), line(look.muted(under)).into()], 0.0)
}

/// What a page of a project shows while it has nothing else, or nothing.
fn empty(look: &Look, icon: MaterialIcon, head: &str, words: &str, more: Option<Widget>) -> Widget {
    let mut parts = vec![look.icon(icon, 44.0, look.colors.outline)];
    if !head.is_empty() {
        parts.push(look.strong(head).align(TextAlign::Center).into());
    }
    if !words.is_empty() {
        parts.push(look.muted(words).align(TextAlign::Center).into());
    }
    parts.extend(more);
    Align::new(
        Alignment::new(0.0, -0.35),
        Padding::new(
            EdgeInsets::all(32.0),
            Column::new(parts)
                .main_axis_size(MainAxisSize::Min)
                .spacing(10.0),
        ),
    )
    .into()
}

/// What the server answered, or why it did not. What came before stays while
/// it is asked again.
fn answered<T>(
    look: &Look,
    phone: &Phone,
    desk: Desk,
    slot: &Slot<T>,
    show: impl FnOnce(&Rc<T>) -> Widget,
) -> Widget {
    let trouble = phone.with(desk.server, |known| {
        trouble(known).map(|words| (words, matches!(known.status, Status::Refused(_))))
    });
    let trouble = trouble.unwrap_or_else(|| Some(("Removed server".into(), true)));
    let lost = trouble.is_some();
    let mut column: Vec<Widget> = Vec::new();
    if let Some((words, bad)) = trouble {
        column.push(strip(look, &words, bad));
    }
    // It asks again by itself once the server is back.
    let problem = slot
        .problem
        .as_ref()
        .filter(|problem| problem.kind != FaultKind::Unreachable || !lost);
    let content = match (&slot.here, problem) {
        (Some(here), problem) => {
            if let Some(problem) = problem {
                column.push(strip(look, &problem.message, true));
            }
            show(here)
        }
        (None, Some(problem)) => {
            let again = phone.clone();
            let button = TextButton::new("Try again").on_click(move || again.ask_again());
            let button = Some(button.into());
            empty(look, Icons::ERROR_OUTLINE, "", &problem.message, button)
        }
        (None, None) if lost => {
            let words = "This shows as soon as the server can be reached.";
            empty(look, Icons::CLOUD_OFF, "", words, None)
        }
        (None, None) => Center::new(CircularProgressIndicator::new()).into(),
    };
    column.push(Expanded::new(content).into());
    Column::new(column)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn refresh_button(look: &Look, phone: &Phone, loading: bool) -> Widget {
    let color = if loading {
        look.colors.outline
    } else {
        look.colors.on_surface_variant
    };
    let phone = phone.clone();
    named(
        IconButton::new(look.icon(Icons::REFRESH, 22.0, color)).on_click(move || phone.ask_again()),
        "Refresh",
    )
}

/// What to know about a connection, unless it is fine.
fn trouble(known: &Known) -> Option<String> {
    let name = &known.saved.name;
    match &known.status {
        Status::Connected => None,
        Status::Connecting if known.is_new() => None,
        Status::Connecting => Some(format!("Connecting to {name}…")),
        Status::Lost { .. } => Some(format!("Can't reach {name}. Trying again…")),
        Status::Refused(refusal) => Some(refusal.to_string()),
    }
}

/// A quiet line under the bar.
fn strip(look: &Look, words: &str, bad: bool) -> Widget {
    let (fill, ink) = if bad {
        (look.colors.error_container, look.colors.on_error_container)
    } else {
        (
            look.colors.surface_container_high,
            look.colors.on_surface_variant,
        )
    };
    Container::new()
        .color(fill)
        .padding(EdgeInsets::symmetric(16.0, 8.0))
        .child(Text::new(words).style(look.style(14.0, FontWeight::W500, ink)))
        .into()
}
