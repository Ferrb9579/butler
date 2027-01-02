//! Finding a file by its name or by what is in it.

use super::{answered, bar, empty, project};
use crate::{
    look::{Look, line, named, option, stack},
    phone::{Page, Phone},
    shelf::{Desk, Found, Hunt},
};
use butler_workspace::project_file_views::LineMatch;
use incular::{
    material::{
        ChoiceChip, Icons, InkWell, InputBorder, InputDecoration, Scaffold, TextField,
        TextInputAction,
    },
    prelude::*,
};

pub fn view(look: &Look, phone: &Phone, desk: Desk) -> Widget {
    let query = phone.query();
    let text = query.read().trim().to_owned();
    let hunt = phone.hunt();
    let field = TextField::new(query.text.clone())
        .focus_node(query.focus.clone())
        .autofocus(true)
        .input_decoration(
            InputDecoration::new()
                .hint_text(match hunt {
                    Hunt::Names => "Name of a file",
                    Hunt::Text => "Text in the files",
                })
                .is_dense(true)
                .content_padding(EdgeInsets::symmetric(0.0, 10.0))
                .border(InputBorder::None)
                .enabled_border(InputBorder::None)
                .focused_border(InputBorder::None),
        )
        .style(look.body())
        .text_input_action(TextInputAction::Search)
        .semantic_label("Search");
    let chips = [(Hunt::Names, "Names"), (Hunt::Text, "Text")].map(|(one, name)| {
        let (phone, on) = (phone.clone(), one == hunt);
        option(
            ChoiceChip::new(name, on).on_selected(move |_| phone.hunt_for(one)),
            name,
            on,
        )
    });
    let results: Widget = if text.is_empty() {
        SizedBox::shrink().into()
    } else {
        let slot = phone.shelf().found.get((desk, hunt, text));
        answered(look, phone, desk, &slot, |found| match &**found {
            Found::Names(names, more) => by_name(look, phone, desk, names, *more),
            Found::Text(found) => by_text(look, phone, desk, &found.rows, found.incomplete),
        })
    };
    let body = Column::new([
        Padding::new(
            EdgeInsets::only(16.0, 6.0, 16.0, 6.0),
            Row::new(chips).spacing(8.0),
        )
        .into(),
        Widget::from(Expanded::new(results)),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch);
    Scaffold::new(body)
        .app_bar(bar(look, phone, field.into(), Vec::new()))
        .background_color(look.colors.surface)
        .into()
}

fn nothing(look: &Look) -> Widget {
    empty(look, Icons::SEARCH, "Nothing found", "", None)
}

fn listed(look: &Look, rows: impl IntoIterator<Item = Widget>, more: bool) -> Widget {
    let mut rows: Vec<Widget> = rows.into_iter().collect();
    if more {
        rows.push(project::more(
            look,
            "There are more. Type more to find them.",
        ));
    }
    ListView::builder(rows.len(), move |at| rows[at].clone())
        .keyboard_dismiss_behavior(ScrollViewKeyboardDismissBehavior::OnDrag)
        .into()
}

fn by_name(look: &Look, phone: &Phone, desk: Desk, names: &[String], more: bool) -> Widget {
    if names.is_empty() {
        return nothing(look);
    }
    let rows = names.iter().map(|path| {
        let (name, folder) = project::split(path);
        let (phone, path) = (phone.clone(), path.clone());
        let icon = project::file_icon(look, &path);
        project::row(look, icon, name, folder, None, move || {
            phone.show(Page::File(desk, path.clone(), None));
        })
    });
    listed(look, rows, more)
}

fn by_text(look: &Look, phone: &Phone, desk: Desk, found: &[LineMatch], more: bool) -> Widget {
    if found.is_empty() {
        return nothing(look);
    }
    let mut rows: Vec<Widget> = Vec::new();
    let mut last = None;
    for hit in found {
        let path = hit.path.to_string_lossy().into_owned();
        if last != Some(&hit.path) {
            rows.push(look.label(&path));
            last = Some(&hit.path);
        }
        rows.push(hit_row(look, phone, desk, path, hit));
    }
    listed(look, rows, more)
}

fn hit_row(look: &Look, phone: &Phone, desk: Desk, path: String, hit: &LineMatch) -> Widget {
    let text = &hit.excerpt;
    let part = |from: usize, to: usize| text.get(from..to).unwrap_or_default();
    let mono = look.mono(13.0);
    let found = TextStyle::new()
        .font_weight(FontWeight::W700)
        .color(look.colors.primary);
    let (start, end) = (hit.start.min(text.len()), hit.end.min(text.len()));
    let before = part(0, start).trim_start();
    // What was found has to be in view, however long the line is.
    let before = match before.char_indices().rev().nth(23) {
        Some((cut, _)) if before.len() > 32 => format!("…{}", &before[cut..]),
        _ => before.to_owned(),
    };
    let words = Text::rich(TextSpan::empty().style(mono).children([
        TextSpan::new(before),
        TextSpan::new(part(start, end)).style(found),
        TextSpan::new(part(end, text.len())),
    ]));
    let number = look.muted(hit.line.to_string()).align(TextAlign::End);
    let content = Padding::new(
        EdgeInsets::symmetric(16.0, 8.0),
        Row::new([
            SizedBox::new().width(36.0).child(number).into(),
            Widget::from(Expanded::new(line(words))),
        ])
        .spacing(12.0)
        .cross_axis_alignment(CrossAxisAlignment::Center),
    );
    let (phone, at) = (phone.clone(), hit.line);
    let spoken = format!("Line {at}: {}", text.trim());
    stack(
        [named(
            InkWell::new(content)
                .on_tap(move || phone.show(Page::File(desk, path.clone(), Some(at)))),
            spoken,
        )],
        0.0,
    )
}
