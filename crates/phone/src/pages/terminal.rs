//! A terminal of the server: its screen, and the keys that Android's keyboard
//! lacks.

use super::{bar, framed, headline, project, strip, trouble};
use crate::{
    look::{Look, code_font, named, option},
    phone::{Page, Phone},
    shelf::Desk,
    shell::{Held, Shell, is_open},
};
use butler_protocol::{TerminalId, TerminalSize, client::Status};
use butler_terminal::view::{Geometry, Theme, choose_font, viewport};
use butler_workspace::terminal_worker::SessionStatus;
use incular::{
    material::{
        Icons, InkWell, MaterialIcon, PopupMenuButton, PopupMenuItem, Scaffold, SelectionArea,
        TextButton,
    },
    prelude::*,
    widgets::{EditableText, HitTestBehavior, StackFit, TextInputTypeHint},
};
use std::{cell::Cell, rc::Rc, time::Duration};

/// How a key that is held down repeats, as Android's own do.
const REPEAT: Duration = Duration::from_millis(60);

fn theme(look: &Look) -> Theme {
    Theme {
        dark: look.colors.brightness == Brightness::Dark,
        background: look.colors.surface,
        foreground: look.colors.on_surface,
        cursor: look.colors.primary,
    }
}

pub fn view(look: &Look, phone: &Phone, desk: Desk, id: TerminalId) -> Widget {
    choose_font("Droid Sans Mono");
    let name = project::terminal_name(phone, desk, id);
    let (place, status, trouble) = phone
        .with(desk.server, |known| {
            let project = known.project(desk.project);
            let project = project.map_or("Removed project", |it| &it.name);
            let place = format!("{project} · {}", known.saved.name);
            (place, known.status.clone(), trouble(known))
        })
        .unwrap_or_else(|| ("Removed server".into(), Status::Connecting, None));
    let mut column: Vec<Widget> = Vec::new();
    if let Some(words) = trouble {
        column.push(strip(look, &words, matches!(status, Status::Refused(_))));
    }
    column.push(Expanded::new(screen(look, phone, desk, id)).into());
    column.push(below(look, phone, id));
    let body = Column::new(column).cross_axis_alignment(CrossAxisAlignment::Stretch);
    Scaffold::new(body)
        .app_bar(bar(
            look,
            phone,
            headline(look, &name, &place),
            vec![menu(look, phone, desk, id)],
        ))
        .background_color(look.colors.surface)
        .into()
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Text,
    Larger,
    Smaller,
    Close,
}

fn menu(look: &Look, phone: &Phone, desk: Desk, id: TerminalId) -> Widget {
    let items = [
        ("Select text", Choice::Text),
        ("Larger text", Choice::Larger),
        ("Smaller text", Choice::Smaller),
        ("Close the terminal", Choice::Close),
    ]
    .map(|(name, choice)| PopupMenuItem::label(name).value(choice));
    let phone = phone.clone();
    PopupMenuButton::from_items(items)
        .icon(look.icon(Icons::MORE_VERT, 24.0, look.colors.on_surface_variant))
        .tooltip("More")
        .on_selected(move |choice| match choice {
            Choice::Text => phone.show(Page::TerminalText(desk, id)),
            Choice::Larger => phone.set_terminal_font(phone.terminal_font() + 1.0),
            Choice::Smaller => phone.set_terminal_font(phone.terminal_font() - 1.0),
            Choice::Close => phone.open_sheet(project::ask_to_close(&phone, desk, id)),
        })
        .into()
}

fn screen(look: &Look, phone: &Phone, desk: Desk, id: TerminalId) -> Widget {
    let (look, phone) = (look.clone(), phone.clone());
    LayoutBuilder::new(move |_, constraints| {
        let room = constraints.biggest();
        let geometry = Geometry::measure(phone.terminal_font());
        let (rows, cols) = geometry.grid_size(room);
        phone.changed();
        phone.fit_shell(desk, id, TerminalSize { rows, cols });
        let Some(shell) = phone.shell_if_open(id) else {
            return SizedBox::shrink().into();
        };
        let focused = shell.focus.has_focus();
        let (grid, above, full) = shell.look(|grid| {
            let screen = grid.screen();
            let theme = theme(&look);
            let drawn = viewport(screen, geometry, theme, true, focused, room.height);
            (drawn, screen.scrollback_len(), screen.alternate_screen())
        });
        let typing = shell.clone();
        let show_keyboard = move || typing.focus.request_focus();
        // Nothing of it is drawn: it only takes what the keyboard writes.
        let field = EditableText::new(shell.field.clone())
            .focus_node(shell.focus.clone())
            .multiline(true)
            .input_type(TextInputTypeHint::Multiline)
            .autocorrect(false)
            .enable_suggestions(false)
            .show_cursor(false)
            .style(TextStyle::new().font_size(1.0).color(Color::TRANSPARENT));
        let field = Positioned::new(ClipRect::new(field))
            .left(0.0)
            .bottom(0.0)
            .width(1.0)
            .height(1.0);
        let touch = if full {
            arrows(&phone, &shell, geometry.cell.height)
        } else {
            history(&shell, above, geometry.cell.height, room)
        };
        let touch = GestureDetector::new(touch)
            .behavior(HitTestBehavior::Opaque)
            .on_tap(show_keyboard);
        ClipRect::new(
            Stack::new([grid, field.into(), Widget::from(Positioned::fill(touch))])
                .fit(StackFit::Expand),
        )
        .into()
    })
    .into()
}

/// Scrolls through what the terminal wrote, with Android's own feel. The
/// lines themselves are painted under it, whole rows at a time.
fn history(shell: &Rc<Shell>, above: usize, height: f32, room: Size) -> Widget {
    let moved = shell.clone();
    let all = room.height + above as f32 * height;
    let list = SingleChildScrollView::new(SizedBox::new().width(room.width).height(all))
        .reverse(true)
        .controller(shell.scroll.clone());
    NotificationListener::new(list)
        .on_notification(move |scroll| {
            moved.scroll_to((scroll.metrics.pixels / height).round().max(0.0) as usize);
            false
        })
        .into()
}

/// A program that fills the screen, like an editor, has its own history and
/// scrolls by the arrow keys.
fn arrows(phone: &Phone, shell: &Rc<Shell>, height: f32) -> Widget {
    let (phone, shell) = (phone.clone(), shell.clone());
    let rest = Rc::new(Cell::new(0.0_f32));
    GestureDetector::new(SizedBox::expand())
        .behavior(HitTestBehavior::Opaque)
        .on_vertical_drag_update(move |drag| {
            let mut moved = rest.get() + drag.delta.y;
            while moved.abs() >= height {
                let down = moved < 0.0;
                moved += if down { height } else { -height };
                shell.press(
                    &phone,
                    if down {
                        NamedKey::ArrowDown
                    } else {
                        NamedKey::ArrowUp
                    },
                );
            }
            rest.set(moved);
        })
        .into()
}

/// The keys, or what there is to say about the terminal.
fn below(look: &Look, phone: &Phone, id: TerminalId) -> Widget {
    let (look, phone) = (look.clone(), phone.clone());
    Builder::new(move |_| {
        // The shell is there once the screen above was laid out.
        phone.changed();
        let Some(shell) = phone.shell_if_open(id) else {
            return SizedBox::shrink().into();
        };
        let status = shell.status();
        let content = if !is_open(&status) {
            ended(&look, &status)
        } else if shell.is_foreign() {
            foreign(&look, &shell)
        } else {
            keys(&look, &phone, id, &shell)
        };
        Container::new()
            .color(look.colors.surface_container)
            .child(SafeArea::new(content).top(false))
            .into()
    })
    .into()
}

fn ended(look: &Look, status: &SessionStatus) -> Widget {
    let words = match status {
        SessionStatus::Exited(0) => "This terminal has ended.".to_owned(),
        SessionStatus::Exited(code) => format!("This terminal has ended with code {code}."),
        SessionStatus::Failed(problem) => problem.clone(),
        _ => "This terminal is no longer open on the server.".to_owned(),
    };
    Padding::new(EdgeInsets::symmetric(16.0, 14.0), look.muted(words)).into()
}

fn foreign(look: &Look, shell: &Rc<Shell>) -> Widget {
    let shell = shell.clone();
    Padding::new(
        EdgeInsets::only(16.0, 4.0, 8.0, 4.0),
        Row::new([
            Expanded::new(look.muted("Another device gave it its own size.")).into(),
            Widget::from(TextButton::new("Fit to this phone").on_click(move || shell.claim())),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center),
    )
    .into()
}

enum Face {
    Words(&'static str),
    Sign(MaterialIcon),
}

fn keys(look: &Look, phone: &Phone, id: TerminalId, shell: &Rc<Shell>) -> Widget {
    use Face::{Sign, Words};
    let pressed = |face, name, key| {
        let (phone, shell) = (phone.clone(), shell.clone());
        repeating(look, &phone.clone(), face, name, move || {
            shell.press(&phone, key)
        })
    };
    let typed = |sign: &'static str, name| {
        let (phone, shell) = (phone.clone(), shell.clone());
        repeating(look, &phone.clone(), Words(sign), name, move || {
            shell.type_sign(&phone, sign);
        })
    };
    let held = |words, name: &str, held: &Signal<Held>| {
        let (now, held) = (held.get(), held.clone());
        let state = match now {
            Held::No => "",
            Held::Once => ", for the next key",
            Held::Locked => ", stays on",
        };
        let key = InkWell::new(face(look, Words(words), now))
            .border_radius(BorderRadius::circular(8.0))
            .on_tap(move || held.update(|held| *held = held.tapped()));
        option(key, format!("{name}{state}"), now != Held::No)
    };
    let (pasting, stopping) = (phone.clone(), (phone.clone(), shell.clone()));
    let paste = InkWell::new(face(look, Sign(Icons::CONTENT_PASTE), Held::No))
        .border_radius(BorderRadius::circular(8.0))
        .on_tap(move || pasting.paste_into(id));
    let stop = InkWell::new(face(look, Words("^C"), Held::No))
        .border_radius(BorderRadius::circular(8.0))
        .on_tap(move || stopping.1.interrupt(&stopping.0));
    let row = [
        pressed(Words("Esc"), "Escape", NamedKey::Escape),
        pressed(Words("Tab"), "Tab", NamedKey::Tab),
        held("Ctrl", "Control", &shell.ctrl),
        held("Alt", "Alt", &shell.alt),
        named(stop, "Control C"),
        pressed(Sign(Icons::KEYBOARD_ARROW_UP), "Up", NamedKey::ArrowUp),
        pressed(
            Sign(Icons::KEYBOARD_ARROW_DOWN),
            "Down",
            NamedKey::ArrowDown,
        ),
        pressed(
            Sign(Icons::KEYBOARD_ARROW_LEFT),
            "Left",
            NamedKey::ArrowLeft,
        ),
        pressed(
            Sign(Icons::KEYBOARD_ARROW_RIGHT),
            "Right",
            NamedKey::ArrowRight,
        ),
        named(paste, "Paste"),
        typed("/", "Slash"),
        typed("-", "Dash"),
        typed("|", "Pipe"),
        typed("~", "Tilde"),
        pressed(Words("Home"), "Home", NamedKey::Home),
        pressed(Words("End"), "End", NamedKey::End),
        pressed(Words("PgUp"), "Page up", NamedKey::PageUp),
        pressed(Words("PgDn"), "Page down", NamedKey::PageDown),
    ];
    SingleChildScrollView::new(Padding::new(
        EdgeInsets::symmetric(6.0, 5.0),
        Row::new(row).spacing(4.0),
    ))
    .scroll_direction(Axis::Horizontal)
    .into()
}

fn face(look: &Look, face: Face, held: Held) -> Widget {
    let (fill, ink) = match held {
        Held::No => (
            look.colors.surface_container_highest,
            look.colors.on_surface,
        ),
        Held::Once => (
            look.colors.primary_container,
            look.colors.on_primary_container,
        ),
        Held::Locked => (look.colors.primary, look.colors.on_primary),
    };
    let inside = match face {
        Face::Words(words) => Text::new(words)
            .style(look.style(14.0, FontWeight::W500, ink).family(code_font()))
            .into(),
        Face::Sign(icon) => look.icon(icon, 20.0, ink),
    };
    Container::new()
        .decoration(
            BoxDecoration::new()
                .color(fill)
                .border_radius(BorderRadius::circular(8.0)),
        )
        .height(40.0)
        .constraints(Constraints::new(42.0, f32::INFINITY, 40.0, 40.0))
        .padding(EdgeInsets::symmetric(8.0, 0.0))
        .child(Center::new(inside).width_factor(1.0))
        .into()
}

/// A key that goes on while it is held down.
fn repeating(
    look: &Look,
    phone: &Phone,
    sign: Face,
    name: &str,
    act: impl Fn() + 'static,
) -> Widget {
    let act = Rc::new(act);
    let (tapped, starting, phone) = (act.clone(), act, phone.clone());
    let ending = phone.clone();
    let key = InkWell::new(face(look, sign, Held::No))
        .border_radius(BorderRadius::circular(8.0))
        .on_tap(move || tapped());
    let key = GestureDetector::new(key)
        .on_long_press_start(move |_| phone.repeat(starting.clone(), REPEAT))
        .on_long_press_end({
            let ending = ending.clone();
            move |_| ending.stop_repeating()
        })
        .on_long_press_cancel(move || ending.stop_repeating());
    named(key, name)
}

/// What the terminal wrote, to select from.
pub fn text(look: &Look, phone: &Phone, id: TerminalId) -> Widget {
    let shell = phone.shell_if_open(id);
    let text = shell.map(|shell| shell.text()).unwrap_or_default();
    let (copier, copied) = (phone.clone(), text.clone());
    let copy = incular::material::IconButton::new(look.icon(
        Icons::CONTENT_COPY,
        22.0,
        look.colors.on_surface_variant,
    ))
    .on_click(move || copier.copy(copied.clone()));
    // The newest is at the bottom, where the terminal showed it.
    let lines: Rc<Vec<String>> = Rc::new(text.lines().map(str::to_owned).collect());
    let (count, style) = (lines.len(), look.mono(12.5));
    let list = ListView::builder(count, move |at| {
        Text::new(lines[count - 1 - at].clone()).style(style.clone())
    })
    .reverse(true)
    .padding(EdgeInsets::symmetric(12.0, 12.0));
    framed(
        look,
        phone,
        headline(look, "Select text", "Hold a word to start"),
        vec![named(copy, "Copy all")],
        Align::new(Alignment::TOP_LEFT, SelectionArea::new(list)).into(),
    )
}
