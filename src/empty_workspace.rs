//! Native empty workspace, matched against the pinned Linux desktop reference.

use crate::settings_icons::icon;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use incular::{
    prelude::*,
    widgets::{
        MouseCursor,
        internal::{ActionInteractionController, ActionPolicy, ActionSplashPolicy, ActionSurface},
    },
};
use std::rc::Rc;
use std::time::Duration;

pub(crate) fn page_color() -> Color {
    crate::theme::rgba(252, 252, 252, 255)
}
pub(crate) fn sidebar_color() -> Color {
    crate::theme::rgba(249, 249, 249, 255)
}
pub(crate) fn rule_color() -> Color {
    crate::theme::rgba(228, 228, 231, 255)
}
pub(crate) fn ink_color() -> Color {
    crate::theme::rgba(38, 38, 38, 255)
}
pub(crate) fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 122, 255)
}
fn faint_color() -> Color {
    crate::theme::rgba(161, 161, 170, 255)
}
fn blue_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}
pub(crate) fn white_color() -> Color {
    crate::theme::rgba(255, 255, 255, 255)
}

pub fn view(
    sidebar_open: bool,
    scratch_available: bool,
    open_scratch: impl Fn() + 'static,
    open_project: impl Fn() + Clone + 'static,
    open_settings: impl Fn() + 'static,
) -> Widget {
    let mut buttons = vec![project_button(
        "Add project",
        116.0,
        28.0,
        blue_color(),
        Color::WHITE,
        open_project.clone(),
    )];
    if scratch_available {
        buttons.push(SizedBox::new().width(8.0).into());
        buttons.push(
            Button::with_child(
                "Start without a project",
                icon_label(
                    "message-square-dashed",
                    16.0,
                    "Start without a project",
                    14.0,
                    ink_color(),
                ),
            )
            .style(
                style(28.0, white_color(), ink_color())
                    .fixed_size(Size::new(186.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(open_scratch)
            .into(),
        );
    }
    let hero = Column::new(vec![
        label(
            "What should we work on?",
            30.0,
            FontWeight::W600,
            ink_color(),
        ),
        space(4.0),
        label(
            if scratch_available {
                "Add a project, or start without one."
            } else {
                "Add a project to start your first thread."
            },
            14.0,
            FontWeight::W400,
            muted_color(),
        ),
        space(24.0),
        Row::new(buttons)
            .main_axis_alignment(MainAxisAlignment::Center)
            .into(),
    ])
    .main_axis_size(MainAxisSize::Min);
    let sidebar = if sidebar_open {
        let empty = Column::new([
            Container::new()
                .height(16.0)
                .alignment(Alignment::CENTER)
                .child(label(
                    "No projects yet",
                    12.0,
                    FontWeight::W400,
                    muted_color(),
                ))
                .into(),
            space(8.0),
            Widget::from(
                Container::new()
                    .alignment(Alignment::CENTER)
                    .child(sidebar_project_button(open_project)),
            ),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
        sidebar(
            Vec::new(),
            None,
            Container::new()
                .padding(EdgeInsets::symmetric(8.0, 24.0))
                .alignment(Alignment::TOP_CENTER)
                .child(empty)
                .into(),
            open_settings,
            None,
            None,
        )
    } else {
        SizedBox::new().width(0.0).into()
    };
    Row::new(vec![
        sidebar,
        Container::new()
            .width(if sidebar_open { 1.0 } else { 0.0 })
            .color(rule_color())
            .into(),
        Expanded::new(
            Container::new().color(page_color()).child(
                Column::new(vec![
                    space(40.0),
                    Expanded::new(Container::new().alignment(Alignment::CENTER).child(hero)).into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            ),
        )
        .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

/// What the arrows over the sidebar do. An empty one has nowhere to go.
#[derive(Clone, Default)]
pub(crate) struct Visits {
    pub back: Option<Rc<dyn Fn()>>,
    pub forward: Option<Rc<dyn Fn()>>,
    /// Pages that open in place of a thread, beside Settings.
    pub pages: Vec<PageButton>,
    /// Set while such a page is open.
    pub leave: Option<(&'static str, Rc<dyn Fn()>)>,
}

#[derive(Clone)]
pub(crate) struct PageButton {
    pub label: &'static str,
    pub glyph: &'static str,
    pub open: Rc<dyn Fn()>,
}

fn arrow(label: &str, glyph: &str, go: Option<Rc<dyn Fn()>>) -> Widget {
    let enabled = go.is_some();
    let ink = if enabled {
        muted_color()
    } else {
        faint_color()
    };
    Button::with_child(label, icon(glyph, 14.0, ink))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(28.0, 28.0))
                .padding(EdgeInsets::ZERO)
                .background(Color::TRANSPARENT),
        )
        .enabled(enabled)
        .on_click(move || {
            if let Some(go) = &go {
                go();
            }
        })
        .into()
}

/// `controls` stand beside the search field; `body` fills the rest.
pub(crate) fn sidebar(
    controls: Vec<Widget>,
    search_input: Option<Widget>,
    body: Widget,
    open_settings: impl Fn() + 'static,
    archive_notice: Option<Widget>,
    visits: Option<&Visits>,
) -> Widget {
    let search_field = if let Some(field) = search_input {
        field
    } else {
        Container::new()
            .height(32.0)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(icon_label("search", 16.0, "Search", 14.0, muted_color()))
            .into()
    };
    let search = Container::new()
        .height(48.0)
        .padding(EdgeInsets::symmetric(8.0, 0.0))
        .child(
            Row::new([
                Widget::from(Expanded::new(search_field)),
                SizedBox::new()
                    .width(if controls.is_empty() { 0.0 } else { 4.0 })
                    .into(),
                Row::new(controls).main_axis_size(MainAxisSize::Min).into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center),
        );
    let visits = visits.cloned().unwrap_or_default();
    let footer_notice = archive_notice.map_or_else(
        || Widget::from(SizedBox::shrink()),
        |notice| Widget::from(Expanded::new(notice)),
    );
    let page_button = |label: &str, glyph: &str| {
        Button::with_child(label, icon(glyph, 16.0, muted_color())).style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(32.0, 32.0))
                .padding(EdgeInsets::ZERO)
                .background(sidebar_color()),
        )
    };
    let mut footer: Vec<Widget> = Vec::new();
    if let Some((label, leave)) = visits.leave {
        footer.push(
            Button::with_child(
                label,
                icon_label("arrow-left", 16.0, "Back", 14.0, ink_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(32.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .background(sidebar_color()),
            )
            .on_click(move || leave())
            .into(),
        );
    } else {
        footer.push(
            page_button("Settings", "settings")
                .on_click(open_settings)
                .into(),
        );
        footer.extend(visits.pages.into_iter().map(|page| {
            page_button(page.label, page.glyph)
                .on_click(move || (page.open)())
                .into()
        }));
    }
    footer.push(footer_notice);
    Container::new()
        .width(255.0)
        .color(sidebar_color())
        .child(Column::new(vec![
            line(
                Row::new(vec![
                    SizedBox::new().width(36.0).into(),
                    label("Butler", 14.0, FontWeight::W500, ink_color()),
                    SizedBox::new().width(8.0).into(),
                    arrow("Go back", "arrow-left", visits.back),
                    arrow("Go forward", "arrow-right", visits.forward),
                ])
                .main_axis_size(MainAxisSize::Min)
                .into(),
                40.0,
                16.0,
            ),
            search.into(),
            Expanded::new(body).into(),
            line(
                Row::new(footer).main_axis_size(MainAxisSize::Min).into(),
                48.0,
                8.0,
            ),
        ]))
        .into()
}

fn line(child: Widget, height: f32, inset: f32) -> Widget {
    Container::new()
        .width(255.0)
        .height(height)
        .padding(EdgeInsets::symmetric(inset, 0.0))
        .alignment(Alignment::CENTER_LEFT)
        .child(child)
        .into()
}

fn project_button(
    text: &str,
    width: f32,
    height: f32,
    background: Color,
    ink: Color,
    click: impl Fn() + 'static,
) -> Widget {
    Button::with_child(
        text,
        icon_label(
            "plus",
            if width < 100.0 { 12.0 } else { 16.0 },
            text,
            if width < 100.0 { 12.0 } else { 14.0 },
            ink,
        ),
    )
    .style(
        style(height, background, ink)
            .variant(if width == 116.0 {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Ghost
            })
            .fixed_size(Size::new(width, height))
            .padding(EdgeInsets::ZERO),
    )
    .on_click(click)
    .into()
}

/// A 28px icon control beside the sidebar's search field.
pub(crate) fn sidebar_control(name: &str, glyph: &str, click: impl Fn() + 'static) -> Widget {
    Button::with_child(name, icon(glyph, 16.0, muted_color()))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(28.0, 28.0))
                .background(Color::TRANSPARENT),
        )
        .on_click(click)
        .into()
}

// Sidebar.tsx:3336–3349: this is an intrinsically sized button, not
// the fixed-width Add project action in the main workspace.
fn sidebar_project_button(click: impl Fn() + 'static) -> Widget {
    let state = ActionInteractionController::new();
    let observed = state.clone();
    let presentation = Widget::stateful_builder(state.revision(), move |_| {
        let appearance = observed.state();
        let _ = observed.take_ink_events();
        let foreground = if appearance.hovered {
            crate::theme::rgba(24, 24, 27, 255)
        } else {
            muted_color()
        };
        Container::new()
            // The source's -2 px lateral icon margins reduce left padding
            // (10→8) and the gap to the caption (6→4).
            .padding(EdgeInsets::from_ltrb(8.0, 4.0, 10.0, 4.0))
            .decoration(
                BoxDecoration::new()
                    .color(if appearance.hovered {
                        page_color()
                    } else {
                        Color::TRANSPARENT
                    })
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(
                Row::new(vec![
                    icon("plus", 12.0, foreground),
                    Text::new("Add project")
                        .style(
                            crate::typography::interface()
                                .font_size(11.0)
                                .line_height_absolute(16.0)
                                .font_weight(FontWeight::W500)
                                .color(foreground),
                        )
                        .into(),
                ])
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into()
    });
    ActionSurface::with_child(presentation)
        .label("Add project")
        .mouse_cursor(MouseCursor::Click)
        .interaction_controller(state)
        .policy(ActionPolicy {
            feedback_enabled: false,
            splash: ActionSplashPolicy::None,
            transition_duration: Duration::ZERO,
        })
        .on_press(click)
        .into()
}

pub(crate) fn icon_label(
    name: &str,
    size: f32,
    text: &str,
    text_size: f32,
    color: Color,
) -> Widget {
    Row::new(vec![
        icon(name, size, color),
        SizedBox::new().width(6.0).into(),
        label(text, text_size, FontWeight::W500, color),
    ])
    .main_axis_size(MainAxisSize::Min)
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}

fn style(height: f32, background: Color, ink: Color) -> ButtonStyle {
    ButtonStyle::new()
        .height(height)
        .background(background)
        .foreground(ink)
        .padding(EdgeInsets::symmetric(8.0, 0.0))
        .text_style(crate::typography::interface().font_size(14.0))
        .border_radius(8.0)
}

pub(crate) fn label(text: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(text)
        .style(
            crate::typography::interface()
                .font_size(size)
                .font_weight(weight)
                .color(color),
        )
        .into()
}

pub(crate) fn space(height: f32) -> Widget {
    SizedBox::new().height(height).into()
}
