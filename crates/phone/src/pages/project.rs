//! A project on a server: its files, what changed in them, and its terminals.

use super::{answered, bar, empty, framed, headline, refresh_button, strip, title, trouble};
use crate::{
    look::{Look, line, named, option, stack},
    phone::{Confirm, Page, Part, Phone, Sheet},
    shelf::{Changed, Desk, is_picture},
};
use butler_protocol::{Project, TerminalId, client::Status};
use butler_workspace::{
    diff_metadata::ChangeType,
    project_file_views::{ExplorerChildren, ExplorerEntry},
    review_index::WorktreeSummary,
    workspace_branch::{WorkingFileRow, WorkingReview, WorkingScope},
};
use incular::{
    material::{
        ChoiceChip, FloatingActionButton, IconButton, Icons, InkWell, MaterialIcon, Scaffold, Tab,
        TabAlignment, TabBar,
    },
    prelude::*,
};
use std::rc::Rc;

/// So the button never covers the last row.
const UNDER_BUTTON: f32 = 96.0;

/// The project's name, and where it is.
fn place(phone: &Phone, desk: Desk) -> (String, String) {
    phone
        .with(desk.server, |known| {
            let project = known.project(desk.project);
            let name = project.map_or("Removed project", |it| &it.name);
            (name.to_owned(), known.saved.name.clone())
        })
        .unwrap_or_else(|| ("Removed project".into(), "Removed server".into()))
}

/// The projects of every server.
pub fn all(look: &Look, phone: &Phone) -> Widget {
    let servers = phone.servers();
    let several = servers.len() > 1;
    let mut rows: Vec<Widget> = Vec::new();
    for known in servers.iter() {
        if let Some(words) = trouble(known) {
            let bad = matches!(known.status, Status::Refused(_));
            rows.push(strip(look, &words, bad));
        }
        if several {
            rows.push(look.label(&known.saved.name));
        }
        for project in &known.overview().projects {
            let desk = Desk {
                server: known.saved.id,
                project: project.id,
                thread: None,
            };
            let open = known.overview().terminals.iter();
            let open = open.filter(|it| it.project == project.id).count();
            rows.push(project_row(look, phone, desk, project, open));
        }
    }
    let none = servers
        .iter()
        .all(|known| known.overview().projects.is_empty());
    let body = if none {
        let words = "On the server, add a folder that agents may work in:\n\
             butler-server project add ~/code/web-shop";
        rows.push(Expanded::new(empty(look, Icons::FOLDER, "No projects yet", words, None)).into());
        Column::new(rows)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    } else {
        SingleChildScrollView::new(stack(rows, 0.0)).into()
    };
    framed(look, phone, title(look, "Projects"), Vec::new(), body)
}

fn project_row(look: &Look, phone: &Phone, desk: Desk, project: &Project, open: usize) -> Widget {
    let mut under = project.folder.clone();
    if open > 0 {
        let plural = if open == 1 { "" } else { "s" };
        under = format!("{open} open terminal{plural} · {under}");
    }
    let phone = phone.clone();
    row(
        look,
        (Icons::FOLDER, look.colors.primary),
        &project.name,
        &under,
        None,
        move || phone.show(Page::Project(desk)),
    )
}

/// A row with a sign, a name and something under it.
pub fn row(
    look: &Look,
    (icon, color): (MaterialIcon, Color),
    name: &str,
    under: &str,
    end: Option<Widget>,
    act: impl Fn() + 'static,
) -> Widget {
    let mut words: Vec<Widget> = vec![line(look.text(name)).into()];
    if !under.is_empty() {
        words.push(line(look.muted(under)).into());
    }
    let mut row: Vec<Widget> = vec![
        look.icon(icon, 22.0, color),
        Expanded::new(stack(words, 0.0)).into(),
    ];
    row.extend(end);
    let content = Padding::new(
        EdgeInsets::symmetric(16.0, 10.0),
        Row::new(row)
            .spacing(16.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
    );
    let spoken = if under.is_empty() {
        name.to_owned()
    } else {
        format!("{name}, {under}")
    };
    named(InkWell::new(content).on_tap(act), spoken)
}

pub fn view(look: &Look, phone: &Phone, desk: Desk) -> Widget {
    let (name, server) = place(phone, desk);
    let part = phone.part();
    let shelf = phone.shelf();
    let scope = phone.scope();
    let loading = match part {
        Part::Files => shelf.folders.get((desk, String::new())).is_loading(),
        Part::Changes => shelf.changes.get((desk, scope)).is_loading(),
        Part::Terminals => false,
    };
    let mut actions = vec![search_button(look, phone, desk)];
    if part != Part::Terminals {
        actions.push(refresh_button(look, phone, loading));
    }
    const PARTS: [(Part, &str); 3] = [
        (Part::Files, "Files"),
        (Part::Changes, "Changes"),
        (Part::Terminals, "Terminals"),
    ];
    let showing = phone.clone();
    let tabs = TabBar::new(PARTS.map(|(_, name)| Tab::text(name)))
        .tab_alignment(TabAlignment::Fill)
        .selected_index(PARTS.iter().position(|(one, _)| *one == part).unwrap_or(0))
        .on_tap(move |at| showing.show_part(PARTS[at].0));
    let content = match part {
        Part::Files => listing(look, phone, desk, ""),
        Part::Changes => changes(look, phone, desk, scope),
        Part::Terminals => terminals(look, phone, desk),
    };
    let body = Column::new([tabs.into(), Widget::from(Expanded::new(content))])
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
    let head = headline(look, &name, &format!("on {server}"));
    let mut page = Scaffold::new(body)
        .app_bar(bar(look, phone, head, actions))
        .background_color(look.colors.surface);
    if part == Part::Terminals {
        let phone = phone.clone();
        page = page.floating_action_button(
            FloatingActionButton::extended_with_icon(
                look.icon(Icons::ADD, 20.0, look.colors.on_primary_container),
                "New terminal",
            )
            .on_click(move || phone.new_terminal(desk)),
        );
    }
    page.into()
}

fn search_button(look: &Look, phone: &Phone, desk: Desk) -> Widget {
    let phone = phone.clone();
    named(
        IconButton::new(look.icon(Icons::SEARCH, 24.0, look.colors.on_surface_variant))
            .on_click(move || phone.show(Page::Search(desk))),
        "Search the files",
    )
}

// Files.

/// What a path is called, and the folder that it is in.
pub fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/')
        .map_or((path, ""), |(folder, name)| (name, folder))
}

pub fn folder(look: &Look, phone: &Phone, desk: Desk, path: &str) -> Widget {
    let (name, above) = split(path);
    let (project, _) = place(phone, desk);
    let under = if above.is_empty() {
        project
    } else {
        format!("{project}/{above}")
    };
    let loading = phone.shelf().folders.get((desk, path.to_owned()));
    let actions = vec![
        search_button(look, phone, desk),
        refresh_button(look, phone, loading.is_loading()),
    ];
    let head = headline(look, name, &under);
    framed(look, phone, head, actions, listing(look, phone, desk, path))
}

fn listing(look: &Look, phone: &Phone, desk: Desk, path: &str) -> Widget {
    let slot = phone.shelf().folders.get((desk, path.to_owned()));
    answered(look, phone, desk, &slot, |children| {
        if children.entries.is_empty() {
            return empty(look, Icons::FOLDER_OPEN, "This folder is empty", "", None);
        }
        let (look, phone, children) = (look.clone(), phone.clone(), children.clone());
        let ExplorerChildren { entries, truncated } = &*children;
        let count = entries.len() + usize::from(*truncated);
        ListView::builder(count, move |at| match children.entries.get(at) {
            Some(entry) => entry_row(&look, &phone, desk, entry),
            None => more(&look, "This folder has more than can be shown."),
        })
        .padding(EdgeInsets::only(0.0, 4.0, 0.0, 24.0))
        .into()
    })
}

pub fn more(look: &Look, words: &str) -> Widget {
    Padding::new(EdgeInsets::all(16.0), look.muted(words)).into()
}

pub fn file_icon(look: &Look, path: &str) -> (MaterialIcon, Color) {
    let muted = look.colors.on_surface_variant;
    if is_picture(path) {
        (Icons::IMAGE, muted)
    } else if butler_code::Language::of_file(path.as_ref()).is_some() {
        (Icons::DESCRIPTION, muted)
    } else {
        (Icons::INSERT_DRIVE_FILE, muted)
    }
}

fn entry_row(look: &Look, phone: &Phone, desk: Desk, entry: &ExplorerEntry) -> Widget {
    let path = entry.path.to_string_lossy().into_owned();
    let name = split(&path).0.to_owned();
    let (icon, end) = if entry.directory {
        let arrow = look.icon(Icons::CHEVRON_RIGHT, 20.0, look.colors.outline);
        ((Icons::FOLDER, look.colors.primary), Some(arrow))
    } else {
        (file_icon(look, &path), None)
    };
    let (phone, folder) = (phone.clone(), entry.directory);
    row(look, icon, &name, "", end, move || {
        phone.show(if folder {
            Page::Folder(desk, path.clone())
        } else {
            Page::File(desk, path.clone(), None)
        });
    })
}

// Changes.

fn changes(look: &Look, phone: &Phone, desk: Desk, scope: WorkingScope) -> Widget {
    let repository = phone.with(desk.server, |known| {
        known.project(desk.project).is_some_and(|it| it.repository)
    });
    if repository == Some(false) {
        let words = "Without Git there is nothing to compare the files with.";
        return empty(look, Icons::DIFFERENCE, "Not a Git repository", words, None);
    }
    let chips = [
        (WorkingScope::Uncommitted, "Not committed"),
        (WorkingScope::Changes, "Whole branch"),
    ]
    .map(|(one, name)| {
        let (phone, on) = (phone.clone(), one == scope);
        option(
            ChoiceChip::new(name, on).on_selected(move |_| phone.show_scope(one)),
            name,
            on,
        )
    });
    let slot = phone.shelf().changes.get((desk, scope));
    let list = answered(look, phone, desk, &slot, |review| {
        review_list(look, phone, desk, scope, review)
    });
    Column::new([
        Padding::new(
            EdgeInsets::only(16.0, 10.0, 16.0, 6.0),
            Row::new(chips).spacing(8.0),
        )
        .into(),
        Widget::from(Expanded::new(list)),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn review_list(
    look: &Look,
    phone: &Phone,
    desk: Desk,
    scope: WorkingScope,
    review: &Rc<WorkingReview>,
) -> Widget {
    if review.files.is_empty() && review.omitted == 0 {
        let words = match scope {
            WorkingScope::Uncommitted => "Everything is committed.",
            WorkingScope::Changes => "This branch has the same files as the one it started from.",
        };
        return empty(look, Icons::DONE_ALL, "No changes", words, None);
    }
    let (mut added, mut removed) = (0, 0);
    for file in &review.files {
        if let WorktreeSummary::Text {
            added: more,
            removed: less,
        } = file.summary
        {
            added += more;
            removed += less;
        }
    }
    let files = review.files.len();
    let plural = if files == 1 { "" } else { "s" };
    let head = Padding::new(
        EdgeInsets::only(16.0, 8.0, 16.0, 6.0),
        Row::new([
            Widget::from(look.muted(format!("{files} file{plural}"))),
            counts(look, added, removed),
        ])
        .spacing(10.0),
    );
    let head = Widget::from(head);
    let (look, phone, review) = (look.clone(), phone.clone(), review.clone());
    let rest = match review.omitted {
        0 => None,
        1 => Some("1 more file changed that Butler cannot compare.".to_owned()),
        more => Some(format!(
            "{more} more files changed that Butler cannot compare."
        )),
    };
    ListView::builder(
        1 + files + usize::from(rest.is_some()),
        move |at| match at {
            0 => head.clone(),
            at => match review.files.get(at - 1) {
                Some(file) => changed_row(&look, &phone, desk, scope, file),
                None => more(&look, rest.as_deref().unwrap_or_default()),
            },
        },
    )
    .padding(EdgeInsets::only(0.0, 0.0, 0.0, 24.0))
    .into()
}

pub fn counts(look: &Look, added: usize, removed: usize) -> Widget {
    let part = |words: String, color| {
        Widget::from(Text::new(words).style(look.style(14.0, FontWeight::W600, color)))
    };
    let mut parts = Vec::new();
    if added > 0 {
        parts.push(part(format!("+{added}"), look.green()));
    }
    if removed > 0 {
        parts.push(part(format!("−{removed}"), look.colors.error));
    }
    Row::new(parts)
        .main_axis_size(MainAxisSize::Min)
        .spacing(6.0)
        .into()
}

/// What happened to a file, in a word and a sign.
pub fn happened(look: &Look, file: &WorkingFileRow) -> (MaterialIcon, Color, &'static str) {
    let muted = look.colors.on_surface_variant;
    match file.change {
        ChangeType::New => (Icons::ADD_CIRCLE_OUTLINE, look.green(), "New"),
        ChangeType::Deleted => (Icons::REMOVE_CIRCLE_OUTLINE, look.colors.error, "Deleted"),
        ChangeType::RenamePure => (Icons::DRIVE_FILE_MOVE, muted, "Moved"),
        ChangeType::RenameChanged => (Icons::DRIVE_FILE_MOVE, muted, "Moved and changed"),
        ChangeType::Change => (Icons::EDIT, look.amber(), "Changed"),
    }
}

fn changed_row(
    look: &Look,
    phone: &Phone,
    desk: Desk,
    scope: WorkingScope,
    file: &WorkingFileRow,
) -> Widget {
    let path = String::from_utf8_lossy(&file.path);
    let (name, folder) = split(&path);
    let (icon, color, word) = happened(look, file);
    let under = match (folder, file.change) {
        ("", ChangeType::Change) => String::new(),
        ("", _) => word.to_owned(),
        (folder, ChangeType::Change) => folder.to_owned(),
        (folder, _) => format!("{word} · {folder}"),
    };
    let end = match file.summary {
        WorktreeSummary::Text { added, removed } => Some(counts(look, added, removed)),
        WorktreeSummary::Binary => Some(look.muted("Binary").into()),
        WorktreeSummary::ModeOnly | WorktreeSummary::Unchanged => None,
    };
    let changed = Changed {
        scope,
        path: file.path.clone(),
    };
    let phone = phone.clone();
    row(look, (icon, color), name, &under, end, move || {
        phone.show(Page::Change(desk, changed.clone()));
    })
}

// Terminals.

fn terminals(look: &Look, phone: &Phone, desk: Desk) -> Widget {
    let (rows, trouble) = phone
        .with(desk.server, |known| {
            let overview = known.overview();
            let open = overview
                .terminals
                .iter()
                .filter(|it| it.project == desk.project);
            let rows: Vec<_> = open
                .enumerate()
                .map(|(at, terminal)| {
                    let chat = known.thread(terminal.thread);
                    let chat = chat.map(|chat| format!("In “{}”", chat.title));
                    (terminal.id, at + 1, chat.unwrap_or_default())
                })
                .collect();
            let bad = matches!(known.status, Status::Refused(_));
            (rows, trouble(known).map(|words| (words, bad)))
        })
        .unwrap_or_default();
    let mut column: Vec<Widget> = Vec::new();
    if let Some((words, bad)) = trouble {
        column.push(strip(look, &words, bad));
    }
    if rows.is_empty() {
        let words = "Open one to run commands on your server. It goes on when you close the app.";
        column.push(
            Expanded::new(empty(
                look,
                Icons::TERMINAL,
                "No open terminals",
                words,
                None,
            ))
            .into(),
        );
    } else {
        let mut list: Vec<Widget> = rows
            .into_iter()
            .map(|(id, number, chat)| terminal_row(look, phone, desk, id, number, &chat))
            .collect();
        list.push(SizedBox::new().height(UNDER_BUTTON).into());
        let list = SingleChildScrollView::new(stack(list, 0.0));
        column.push(Expanded::new(list).into());
    }
    Column::new(column)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

/// Its place among the project's terminals, which the server lists oldest
/// first.
pub fn terminal_name(phone: &Phone, desk: Desk, id: TerminalId) -> String {
    phone
        .with(desk.server, |known| {
            let mut open = known.overview().terminals.iter();
            let mut open = open.by_ref().filter(|it| it.project == desk.project);
            open.position(|it| it.id == id)
        })
        .flatten()
        .map_or_else(|| "Terminal".into(), |at| format!("Terminal {}", at + 1))
}

fn terminal_row(
    look: &Look,
    phone: &Phone,
    desk: Desk,
    id: TerminalId,
    number: usize,
    chat: &str,
) -> Widget {
    let name = format!("Terminal {number}");
    let (opening, closing) = (phone.clone(), phone.clone());
    let question = ask_to_close(phone, desk, id);
    let close = IconButton::new(look.icon(Icons::CLOSE, 20.0, look.colors.on_surface_variant))
        .on_click(move || closing.open_sheet(question.clone()));
    let open = row(
        look,
        (Icons::TERMINAL, look.colors.primary),
        &name,
        chat,
        None,
        move || opening.show(Page::Terminal(desk, id)),
    );
    Row::new([
        Expanded::new(open).into(),
        named(close, format!("Close {name}")),
        SizedBox::new().width(8.0).into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}

pub fn ask_to_close(phone: &Phone, desk: Desk, id: TerminalId) -> Sheet {
    let closing = phone.clone();
    Sheet::Confirm(Confirm {
        title: "Close this terminal?".into(),
        words: "What runs in it ends, on every device.",
        button: "Close",
        act: Rc::new(move || closing.close_terminal(desk, id)),
    })
}
