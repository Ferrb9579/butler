//! One file, and what changed in one.

use super::{answered, code, empty, framed, headline, project, refresh_button, strip};
use crate::{
    look::{Look, named},
    markdown,
    phone::{Page, Phone},
    reading::{Patch, TextFile},
    shelf::{Changed, Desk, Shown, file_of, is_picture},
};
use butler_workspace::diff_metadata::ChangeType;
use incular::{
    material::{IconButton, Icons, MaterialIcon, SelectionArea, TextButton},
    prelude::*,
    widgets::{BoxFit, InteractiveViewer},
};
use std::sync::Arc;

/// A longer one shows as it was written, since a page is laid out at once.
const LONGEST_PAGE: usize = 128 * 1024;

fn button(look: &Look, icon: MaterialIcon, name: &str, act: impl Fn() + 'static) -> Widget {
    let icon = look.icon(icon, 22.0, look.colors.on_surface_variant);
    named(IconButton::new(icon).on_click(act), name)
}

fn is_page(path: &str, file: &TextFile) -> bool {
    let ending = path.rsplit_once('.').map_or("", |(_, ending)| ending);
    let markdown = ["md", "markdown"]
        .iter()
        .any(|known| ending.eq_ignore_ascii_case(known));
    markdown && file.text.len() <= LONGEST_PAGE && !file.cut
}

pub fn view(
    look: &Look,
    phone: &Phone,
    page: &Page,
    desk: Desk,
    path: &str,
    line: Option<usize>,
) -> Widget {
    let (name, folder) = project::split(path);
    let slot = phone.shelf().files.get((desk, path.to_owned()));
    // Shared with what folds in a chat: open means as it was written.
    let source = format!("source of {path}");
    let mut actions = Vec::new();
    let mut as_page = false;
    if let Some(Shown::Text(file)) = slot.here.as_deref() {
        if is_page(path, file) && line.is_none() {
            as_page = !phone.is_unfolded(&source);
            let (icon, name) = if as_page {
                (Icons::CODE, "Show as it was written")
            } else {
                (Icons::ARTICLE, "Show as a page")
            };
            let (phone, source) = (phone.clone(), source.clone());
            actions.push(button(look, icon, name, move || {
                phone.fold_or_unfold(&source);
            }));
        }
        if !as_page && line.is_none() {
            actions.push(code::wrap_button(look, phone));
        }
        let (copier, here) = (phone.clone(), slot.here.clone());
        actions.push(button(
            look,
            Icons::CONTENT_COPY,
            "Copy the file",
            move || {
                if let Some(Shown::Text(file)) = here.as_deref() {
                    copier.copy(file.text.clone());
                }
            },
        ));
    }
    actions.push(refresh_button(look, phone, slot.is_loading()));
    let body = answered(look, phone, desk, &slot, |shown| match &**shown {
        Shown::Picture(bytes) => picture(look, bytes),
        Shown::Text(file) if file.text.is_empty() => empty(
            look,
            Icons::INSERT_DRIVE_FILE,
            "This file is empty",
            "",
            None,
        ),
        Shown::Text(file) if as_page => {
            let content = Padding::new(
                EdgeInsets::only(16.0, 12.0, 16.0, 32.0),
                markdown::view(look, phone, &file.text),
            );
            SelectionArea::new(
                SingleChildScrollView::new(content).controller(phone.reading(page, 0.0)),
            )
            .into()
        }
        Shown::Text(file) => {
            let lines = code::view(look, phone, page, file.code.clone(), line);
            if !file.cut {
                return lines;
            }
            let words = format!("The first part of {}.", size(file.bytes));
            Column::new([
                strip(look, &words, false),
                Widget::from(Expanded::new(lines)),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
        }
    });
    let head = headline(look, name, folder);
    framed(look, phone, head, actions, body)
}

/// For example `1.4 MB`.
fn size(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

fn picture(look: &Look, bytes: &Arc<[u8]>) -> Widget {
    let picture = Image::memory(bytes.clone()).fit(BoxFit::ScaleDown);
    Container::new()
        .color(look.colors.surface_container)
        .child(
            InteractiveViewer::new(Center::new(Padding::new(EdgeInsets::all(16.0), picture)))
                .max_scale(8.0),
        )
        .into()
}

pub fn change(look: &Look, phone: &Phone, page: &Page, desk: Desk, changed: &Changed) -> Widget {
    let path = String::from_utf8_lossy(&changed.path).into_owned();
    let (name, folder) = project::split(&path);
    let shelf = phone.shelf();
    let slot = shelf.patches.get((desk, changed.clone()));
    let review = shelf.changes.get((desk, changed.scope)).here;
    let row = review
        .as_deref()
        .and_then(|review| file_of(review, &changed.path));
    let word = row.map(|row| project::happened(look, row).2);
    let under = match (word, folder) {
        (None | Some("Changed"), folder) => folder.to_owned(),
        (Some(word), "") => word.to_owned(),
        (Some(word), folder) => format!("{word} · {folder}"),
    };
    let gone = row.is_some_and(|row| row.change == ChangeType::Deleted);
    let mut actions = Vec::new();
    if matches!(slot.here.as_deref(), Some(Patch::Lines(_))) {
        actions.push(code::wrap_button(look, phone));
    }
    if !gone {
        let (phone, path) = (phone.clone(), path.clone());
        actions.push(button(
            look,
            Icons::DESCRIPTION,
            "Open the file",
            move || {
                phone.show(Page::File(desk, path.clone(), None));
            },
        ));
    }
    actions.push(refresh_button(look, phone, slot.is_loading()));
    let body = answered(look, phone, desk, &slot, |patch| match &**patch {
        Patch::Lines(lines) => code::view(look, phone, page, lines.clone(), None),
        Patch::Binary => {
            let words = "It holds more than text, so there are no lines to compare.";
            let (phone, path) = (phone.clone(), path.clone());
            let open = (is_picture(&path) && !gone).then(|| {
                TextButton::new("Show the picture")
                    .on_click(move || phone.show(Page::File(desk, path.clone(), None)))
                    .into()
            });
            empty(look, Icons::DIFFERENCE, "This file changed", words, open)
        }
        Patch::NoLines => {
            let words = "Its contents are the same as before.";
            empty(look, Icons::DIFFERENCE, "No line changed", words, None)
        }
    });
    let head = headline(look, name, &under);
    framed(look, phone, head, actions, body)
}
