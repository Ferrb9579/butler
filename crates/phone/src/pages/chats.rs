//! The first page: every chat of every server, the ones that wait first.

use super::{framed, pair, strip, title, trouble};
use crate::{
    alerts,
    look::{Look, line, named, stack},
    phone::{Chat, Known, Page, Phone, ago},
};
use butler_protocol::{ThreadSummary, client::Status};
use incular::{
    material::{
        CircularProgressIndicator, FloatingActionButton, IconButton, Icons, InkWell, Scaffold,
    },
    prelude::*,
};
use std::rc::Rc;

#[derive(Clone)]
enum Line {
    Trouble(String, bool),
    Label(&'static str),
    Chat {
        chat: Chat,
        summary: ThreadSummary,
        place: String,
    },
}

pub fn view(look: &Look, phone: &Phone) -> Widget {
    if phone.servers().is_empty() {
        return welcome(look, phone);
    }
    let rows = rows(phone);
    let none = !rows.iter().any(|row| matches!(row, Line::Chat { .. }));
    let body: Widget = if none {
        empty(look, phone, &rows)
    } else {
        let (look, phone) = (look.clone(), phone.clone());
        let rows = Rc::new(rows);
        ListView::builder(rows.len() + 1, move |index| match rows.get(index) {
            Some(row) => view_row(&look, &phone, row),
            // So the button never covers the last chat.
            None => SizedBox::new().height(96.0).into(),
        })
        .into()
    };
    let servers = phone.clone();
    let action = IconButton::new(look.icon(Icons::DNS, 24.0, look.colors.on_surface_variant))
        .on_click(move || servers.show(Page::Servers));
    let wishes = alerts::wishes();
    let works = wishes.on == Some(true) && alerts::allowed().alerts;
    let bell = match wishes.on {
        Some(true) if works => Icons::NOTIFICATIONS,
        Some(true) => Icons::NOTIFICATIONS_OFF,
        _ => Icons::NOTIFICATIONS_NONE,
    };
    let telling = phone.clone();
    let bell = IconButton::new(look.icon(bell, 24.0, look.colors.on_surface_variant))
        .on_click(move || telling.show(Page::Alerts));
    let browsing = phone.clone();
    let folder = look.icon(Icons::FOLDER_OPEN, 24.0, look.colors.on_surface_variant);
    let folder = IconButton::new(folder).on_click(move || browsing.show(Page::Projects));
    let actions = vec![
        named(folder, "Projects"),
        named(bell, "Alerts"),
        named(action, "Servers"),
    ];
    framed_with_button(look, phone, actions, body)
}

fn framed_with_button(look: &Look, phone: &Phone, actions: Vec<Widget>, body: Widget) -> Widget {
    let mut page = Scaffold::new(body)
        .app_bar(super::bar(look, phone, title(look, "Chats"), actions))
        .background_color(look.colors.surface);
    if let Some((server, project)) = phone.usual_place() {
        let phone = phone.clone();
        page = page.floating_action_button(
            FloatingActionButton::extended_with_icon(
                look.icon(Icons::EDIT, 20.0, look.colors.on_primary_container),
                "New chat",
            )
            .on_click(move || phone.new_chat(server, project)),
        );
    }
    page.into()
}

fn rows(phone: &Phone) -> Vec<Line> {
    let servers = phone.servers();
    let several = servers.len() > 1;
    let mut rows: Vec<Line> = servers
        .iter()
        .filter_map(|known| {
            let words = trouble(known)?;
            Some(Line::Trouble(
                words,
                matches!(known.status, Status::Refused(_)),
            ))
        })
        .collect();
    let mut chats: Vec<(&Known, &ThreadSummary)> = servers
        .iter()
        .flat_map(|known| {
            let threads = known.overview().threads.iter();
            threads.map(move |thread| (known, thread))
        })
        .collect();
    // Each server already sends its newest first.
    chats.sort_by_key(|(_, thread)| std::cmp::Reverse(thread.changed_at_millis));
    type Wanted = fn(&ThreadSummary) -> bool;
    let groups: [(&'static str, Wanted); 3] = [
        ("Needs you", |it| it.asking),
        ("Working", |it| it.running && !it.asking),
        ("Earlier", |it| !it.running && !it.asking),
    ];
    for (label, wanted) in groups {
        let mut of_group = chats.iter().filter(|(_, thread)| wanted(thread)).peekable();
        if of_group.peek().is_some() {
            rows.push(Line::Label(label));
        }
        for (known, thread) in of_group {
            let project = known.project(thread.project);
            let mut place = project.map_or("Removed project", |it| &it.name).to_owned();
            if several {
                place = format!("{place} · {}", known.saved.name);
            }
            rows.push(Line::Chat {
                chat: Chat {
                    server: known.saved.id,
                    thread: thread.id,
                    project: thread.project,
                },
                summary: (*thread).clone(),
                place,
            });
        }
    }
    rows
}

fn view_row(look: &Look, phone: &Phone, row: &Line) -> Widget {
    match row {
        Line::Trouble(words, bad) => strip(look, words, *bad),
        Line::Label(words) => look.label(*words),
        Line::Chat {
            chat,
            summary,
            place,
        } => {
            let under = match ago(summary.changed_at_millis) {
                Some(ago) => format!("{place} · {ago}"),
                None => place.clone(),
            };
            let state = match summary {
                it if it.asking => ", needs you",
                it if it.running => ", working",
                _ => "",
            };
            let spoken = format!("{}{state}, {under}", summary.title);
            let mark: Widget = if summary.asking {
                look.icon(Icons::BACK_HAND, 20.0, look.amber())
            } else if summary.running {
                SizedBox::square(18.0)
                    .child(CircularProgressIndicator::new().stroke_width(2.5))
                    .into()
            } else {
                look.icon(
                    Icons::CHAT_BUBBLE_OUTLINE,
                    20.0,
                    look.colors.on_surface_variant,
                )
            };
            let words = stack(
                [
                    line(look.strong(&summary.title)).into(),
                    line(look.muted(under)).into(),
                ],
                1.0,
            );
            let content = Padding::new(
                EdgeInsets::symmetric(16.0, 11.0),
                Row::new([
                    SizedBox::new()
                        .width(24.0)
                        .child(Center::new(mark).height_factor(1.0))
                        .into(),
                    Widget::from(Expanded::new(words)),
                ])
                .spacing(16.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
            let (phone, chat) = (phone.clone(), *chat);
            named(
                InkWell::new(content).on_tap(move || phone.show(Page::Chat(chat))),
                spoken,
            )
        }
    }
}

fn empty(look: &Look, phone: &Phone, rows: &[Line]) -> Widget {
    let mut parts: Vec<Widget> = rows.iter().map(|row| view_row(look, phone, row)).collect();
    let connected = phone
        .servers()
        .iter()
        .any(|known| known.status == Status::Connected);
    if connected {
        let (head, words) = if phone.usual_place().is_some() {
            (
                "No chats yet",
                "Start one, and the agent works on your server. You can close the app meanwhile.",
            )
        } else {
            (
                "No projects yet",
                "On the server, add a folder that agents may work in:\n\
                 butler-server project add ~/code/web-shop",
            )
        };
        parts.push(
            Padding::new(
                EdgeInsets::only(32.0, 96.0, 32.0, 32.0),
                Column::new([
                    look.icon(Icons::FORUM, 44.0, look.colors.outline),
                    look.strong(head).into(),
                    look.muted(words).align(TextAlign::Center).into(),
                ])
                .spacing(10.0),
            )
            .into(),
        );
    } else if phone.servers().iter().any(Known::is_new) {
        let wait = Center::new(CircularProgressIndicator::new()).height_factor(1.0);
        parts.push(Padding::new(EdgeInsets::only(0.0, 110.0, 0.0, 0.0), wait).into());
    }
    stack(parts, 0.0)
}

fn welcome(look: &Look, phone: &Phone) -> Widget {
    let words = stack(
        [
            Text::new("Connect to your server")
                .style(look.style(28.0, FontWeight::W700, look.colors.on_surface))
                .into(),
            look.muted("Butler shows the chats that run on your own server.")
                .into(),
        ],
        8.0,
    );
    let head = Padding::new(EdgeInsets::only(20.0, 28.0, 20.0, 12.0), words);
    framed(
        look,
        phone,
        title(look, "Butler"),
        Vec::new(),
        SingleChildScrollView::new(stack([head.into(), pair::form(look, phone)], 0.0)).into(),
    )
}
