//! Title action and inline editor for an already-saved local thread.
use crate::{
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use incular::{gestures::GestureCallbacks, prelude::*, widgets::MenuController};
use std::{cell::Cell, rc::Rc};
use uuid::Uuid;

// Pinned T3 light theme: text-sm (14px/20px), rounded-sm (4px),
// zinc-900 foreground, zinc-300 input ring, and --ring (primary in sRGB).
fn title_ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn input_ring_color() -> Color {
    crate::theme::rgba(212, 212, 216, 255)
}
fn header_ring_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}
fn header_ring_rest_color() -> Color {
    crate::theme::rgba(27, 78, 216, 128)
}
const TITLE_RADIUS: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Header,
    Sidebar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    id: Uuid,
    place: Place,
}

#[derive(Clone)]
pub struct Editor {
    target: Signal<Option<Target>>,
    focused: Rc<Cell<Option<Target>>>,
    input: TextEditingController,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            target: Signal::new(None),
            focused: Rc::new(Cell::new(None)),
            input: TextEditingController::new(),
        }
    }
}

impl Editor {
    pub fn clear(&self) {
        self.focused.set(None);
        self.target.set(None);
    }

    pub fn clear_sidebar(&self) {
        if self
            .target
            .get()
            .is_some_and(|target| target.place == Place::Sidebar)
        {
            self.clear();
        }
    }

    fn start(&self, id: Uuid, title: &str, place: Place) {
        self.focused.set(None);
        self.input.set_text(title);
        self.target.set(Some(Target { id, place }));
    }

    /// Begin naming a thread in its sidebar row.
    pub fn rename_in_sidebar(&self, id: Uuid, title: &str) {
        self.start(id, title, Place::Sidebar);
    }

    pub fn sidebar_editor(
        &self,
        id: Uuid,
        commit: impl Fn(Uuid, &str) + 'static,
    ) -> Option<Widget> {
        let target = Target {
            id,
            place: Place::Sidebar,
        };
        (self.target.get() == Some(target)).then(|| {
            Widget::from(
                Container::new()
                    .height(32.0)
                    .padding(EdgeInsets::symmetric(12.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .child(self.input_view(target, commit)),
            )
        })
    }

    pub fn sidebar_action(&self, id: Uuid, title: &str, row: impl Into<Widget>) -> Widget {
        let editor = self.clone();
        let title = title.to_owned();
        KeyboardListener::new(row)
            .include_semantics(false)
            .on_key(move |event| {
                if event.state.is_down()
                    && !event.repeat
                    && event.key == KeyboardKey::Named(NamedKey::F2)
                {
                    editor.start(id, &title, Place::Sidebar);
                    true
                } else {
                    false
                }
            })
            .into()
    }

    pub fn view(
        &self,
        id: Uuid,
        title: &str,
        commit: impl Fn(Uuid, &str) + 'static,
        find: impl Fn() + 'static,
    ) -> Widget {
        let target = Target {
            id,
            place: Place::Header,
        };
        if self.target.get() == Some(target) {
            return self.input_view(target, commit);
        }
        let menu = MenuController::new();
        let menu_to_open = menu.clone();
        let menu_to_close = menu.clone();
        let editor = self.clone();
        let original = title.to_owned();
        let find = Rc::new(find);
        let action = incular::widgets::internal::ActionSurface::with_child(
            Text::new(title)
                .style(
                    typography::interface()
                        .font_size(14.0)
                        .font_weight(FontWeight::W500)
                        .color(ink_color()),
                )
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis),
        )
        .label(format!("Thread actions for {title}"))
        .size(Size::new(0.0, 28.0))
        .mouse_cursor(incular::widgets::MouseCursor::Click)
        .on_press(move || menu_to_open.open(None));
        let anchor = RawMenuAnchor::new(menu, move |_, info| {
            let editor = editor.clone();
            let original = original.clone();
            let close = menu_to_close.clone();
            let close_find = menu_to_close.clone();
            let find = find.clone();
            let menu_search = menu_to_close.clone();
            let find = menu_row("Find in thread", "text-search", move || {
                close_find.close();
                find();
            });
            let rename = menu_row("Rename thread", "pencil", move || {
                close.close();
                editor.start(id, &original, Place::Header);
            });
            let width = 168.0;
            let panel = Container::new()
                .width(width)
                .height(64.0)
                .padding(EdgeInsets::all(4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(white_color())
                        .border(Border::new(1.0, rule_color()))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(Column::new(vec![find, rename]).main_axis_size(MainAxisSize::Min));
            let x = info
                .anchor_rect
                .origin
                .x
                .clamp(0.0, (info.overlay_size.width - width).max(0.0));
            let y = info.anchor_rect.origin.y + info.anchor_rect.size.height + 4.0;
            Stack::new(vec![
                Positioned::new(
                    TapRegion::new(panel)
                        .group_id(info.tap_region_group_id.clone())
                        .on_tap_outside(move |_| menu_search.close()),
                )
                .left(x)
                .top(y),
            ])
            .into()
        })
        .child(action);
        Align::new(
            Alignment::CENTER_LEFT,
            Widget::from(anchor).with_key(format!("thread-title-{id}").as_str()),
        )
        .into()
    }

    fn input_view(&self, target: Target, commit: impl Fn(Uuid, &str) + 'static) -> Widget {
        let editor = self.clone();
        let guard = Rc::new(commit);
        let (background, idle_ring, focus_ring, padding) = match target.place {
            // ChatHeader.tsx: transparent, ring-ring/50, focus:ring-ring, no px.
            Place::Header => (
                Color::TRANSPARENT,
                header_ring_rest_color(),
                header_ring_color(),
                0.0,
            ),
            // SidebarThreadRow.tsx: bg-card, ring-input, focus:ring-foreground, px-1.
            Place::Sidebar => (white_color(), input_ring_color(), title_ink_color(), 4.0),
        };
        let input = EditableText::new(self.input.clone())
            .center_single_line_vertically(true)
            .size(Size::new(0.0, 20.0))
            .content_padding(EdgeInsets::symmetric(padding, 0.0))
            .style(
                typography::interface()
                    .font_size(14.0)
                    .font_weight(FontWeight::W500)
                    .color(title_ink_color()),
            )
            .cursor_color(title_ink_color())
            .focused_border(Border::new(1.0, focus_ring), TITLE_RADIUS)
            .on_editing_complete(|| {});
        let field = Widget::from(input).semantics(
            incular::widgets::internal::ExplicitSemantics::new(SemanticRole::TextField)
                .label("Thread title"),
        );
        let field = Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(background)
                    .border(Border::new(1.0, idle_ring))
                    .border_radius(BorderRadius::circular(TITLE_RADIUS)),
            )
            .child(field);
        let blur_editor = self.clone();
        let blur_commit = guard.clone();
        let field = GestureDetector::new(field).callbacks(GestureCallbacks {
            on_focus_within: Some(Rc::new(move |focused| {
                if blur_editor.target.get() != Some(target) {
                    return;
                }
                if focused {
                    if blur_editor.focused.replace(Some(target)) != Some(target) {
                        // Select the title on actual focus, not by faking autofocus.
                        blur_editor.input.select_all();
                    }
                } else if blur_editor.focused.replace(None) == Some(target)
                    && target.place == Place::Sidebar
                    && blur_editor.input.preedit().is_none()
                    && blur_editor.input.composing().is_none()
                {
                    let title = blur_editor.input.text();
                    blur_editor.clear();
                    blur_commit(target.id, &title);
                }
            })),
            ..GestureCallbacks::default()
        });
        KeyboardListener::new(field)
            .include_semantics(false)
            .on_key(move |event| {
                if !event.state.is_down()
                    || editor.target.get() != Some(target)
                    || editor.input.preedit().is_some()
                    || editor.input.composing().is_some()
                {
                    return false;
                }
                match event.key {
                    KeyboardKey::Named(NamedKey::Escape) => editor.clear(),
                    KeyboardKey::Named(NamedKey::Enter) => {
                        editor.clear();
                        guard(target.id, &editor.input.text());
                    }
                    _ => return false,
                }
                true
            })
            .into()
    }
}

fn menu_row(label: &str, slug: &str, activate: impl Fn() + 'static) -> Widget {
    let row = Row::new(vec![
        icon(slug, 16.0, muted_color()),
        Text::new(label)
            .style(typography::interface().font_size(14.0).color(ink_color()))
            .into(),
    ])
    .spacing(8.0)
    .cross_axis_alignment(CrossAxisAlignment::Center);
    Button::with_child(
        label,
        Container::new()
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .child(row)
            .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .background(white_color())
            .border_radius(6.0)
            .alignment(Alignment::CENTER_LEFT)
            .fixed_size(Size::new(160.0, 28.0))
            .padding(EdgeInsets::ZERO),
    )
    .on_click(activate)
    .into()
}
