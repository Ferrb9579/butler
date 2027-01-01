//! The pages, one on top of the other, as Android's Back expects them.

mod alerts;
mod asks;
mod chat;
mod chats;
mod options;
mod pair;
mod servers;
mod sheets;

use crate::{
    look::{Look, named},
    phone::{Known, Page, Phone},
};
use butler_protocol::{ThreadId, client::Status};
use chat::View;
use incular::{
    material::{AppBar, IconButton, Icons, MaterialApp, Scaffold, ScaffoldMessenger, ThemeMode},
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
            match &page {
                Page::Chats => chats::view(&look, &phone),
                Page::Chat(chat) => chat::view(context, &look, &phone, &views, *chat),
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
