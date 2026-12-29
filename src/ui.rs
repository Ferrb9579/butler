//! Butler's buttons: composition from Incular widgets, not a framework design system.
//! Light variants are sourced from T3 v0.1.11 components/ui/button.tsx and index.css.

use incular::{
    prelude::*,
    widgets::{
        ClipShape, CustomClipper, MouseCursor,
        internal::{ActionInteractionController, ActionPolicy, ActionSplashPolicy, ActionSurface},
    },
};
use std::{rc::Rc, sync::Arc, time::Duration};

fn accent_color() -> Color {
    crate::theme::rgba(244, 244, 245, 255)
}
fn primary_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}
fn input_color() -> Color {
    crate::theme::rgba(212, 212, 216, 255)
}
// Light-mode --destructive resolves to Tailwind red-500.
pub(crate) fn destructive_color() -> Color {
    crate::theme::rgba(251, 44, 54, 255)
}

#[derive(Clone, Copy, Default)]
pub enum ButtonVariant {
    #[default]
    Outline,
    Ghost,
    Primary,
    Destructive,
    DestructiveOutline,
}

#[derive(Clone)]
pub struct ButtonStyle {
    background: Option<Color>,
    foreground: Color,
    border_color: Option<Color>,
    padding: EdgeInsets,
    height: f32,
    width: Option<f32>,
    radius: f32,
    variant: ButtonVariant,
    alignment: Alignment,
    text: TextStyle,
}

impl ButtonStyle {
    pub fn new() -> Self {
        Self {
            background: None,
            foreground: crate::theme::rgba(24, 24, 27, 255),
            border_color: None,
            padding: EdgeInsets::symmetric(12.0, 0.0),
            height: 32.0,
            width: None,
            radius: 8.0,
            variant: ButtonVariant::Outline,
            alignment: Alignment::CENTER,
            text: crate::typography::interface()
                .font_size(14.0)
                .line_height_absolute(20.0)
                .font_weight(FontWeight::W500),
        }
    }

    /// A quiet button shows what is behind it until it is pointed at.
    fn fill(&self) -> Color {
        self.background.unwrap_or(match self.variant {
            ButtonVariant::Ghost => Color::TRANSPARENT,
            _ => crate::theme::white(),
        })
    }

    pub fn variant(mut self, value: ButtonVariant) -> Self {
        self.variant = value;
        self
    }
    pub fn height(mut self, value: f32) -> Self {
        self.height = value;
        self
    }
    pub fn fixed_size(mut self, value: Size) -> Self {
        self.width = Some(value.width);
        self.height = value.height;
        self
    }
    pub fn background(mut self, value: Color) -> Self {
        self.background = Some(value);
        self
    }
    pub fn foreground(mut self, value: Color) -> Self {
        self.foreground = value;
        self
    }
    pub fn padding(mut self, value: EdgeInsets) -> Self {
        self.padding = value;
        self
    }
    pub fn border_color(mut self, value: Color) -> Self {
        self.border_color = Some(value);
        self
    }
    pub fn border_radius(mut self, value: f32) -> Self {
        self.radius = value;
        self
    }
    pub fn alignment(mut self, value: Alignment) -> Self {
        self.alignment = value;
        self
    }
    pub fn text_style(mut self, value: TextStyle) -> Self {
        self.text = value;
        self
    }
}

pub struct Button {
    label: String,
    child: Option<Widget>,
    style: ButtonStyle,
    click: Option<Rc<dyn Fn()>>,
    enabled: bool,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            child: None,
            style: ButtonStyle::new(),
            click: None,
            enabled: true,
        }
    }

    pub fn with_child(label: impl Into<String>, child: Widget) -> Self {
        Self {
            child: Some(child),
            ..Self::new(label)
        }
    }

    pub fn style(mut self, value: ButtonStyle) -> Self {
        self.style = value;
        self
    }
    pub fn enabled(mut self, value: bool) -> Self {
        self.enabled = value;
        self
    }
    pub fn on_click(mut self, click: impl Fn() + 'static) -> Self {
        self.click = Some(Rc::new(click));
        self
    }
}

impl From<Button> for Widget {
    fn from(button: Button) -> Self {
        let Button {
            label,
            child,
            style,
            click,
            enabled,
        } = button;
        let active = enabled && click.is_some();
        let state = ActionInteractionController::new();
        let presentation = {
            let label = label.clone();
            let interaction = state.clone();
            Widget::stateful_builder(state.revision(), move |_| {
                let s = interaction.state();
                let _ = interaction.take_ink_events();
                let (fill, border) = match style.variant {
                    ButtonVariant::Outline => (
                        if s.hovered || s.pressed {
                            crate::theme::rgba(249, 249, 250, 255)
                        } else {
                            style.fill()
                        },
                        input_color(),
                    ),
                    ButtonVariant::Ghost => (
                        if s.hovered || s.pressed {
                            accent_color()
                        } else {
                            style.fill()
                        },
                        Color::TRANSPARENT,
                    ),
                    ButtonVariant::Primary => (
                        if s.hovered || s.pressed {
                            crate::theme::rgba(50, 96, 220, 255)
                        } else {
                            style.fill()
                        },
                        primary_color(),
                    ),
                    ButtonVariant::Destructive => (
                        if s.hovered || s.pressed {
                            // button.tsx hover/data-pressed bg-destructive/90.
                            Color {
                                alpha: 230,
                                ..style.fill()
                            }
                        } else {
                            style.fill()
                        },
                        style.fill(),
                    ),
                    ButtonVariant::DestructiveOutline => {
                        if s.hovered || s.pressed {
                            // bg-destructive/4 and border-destructive/32.
                            (
                                Color {
                                    alpha: 10,
                                    ..destructive_color()
                                },
                                Color {
                                    alpha: 82,
                                    ..destructive_color()
                                },
                            )
                        } else {
                            (style.fill(), input_color())
                        }
                    }
                };
                let decoration = BoxDecoration::new()
                    .color(fill)
                    .border(if s.focused && active {
                        Border::new(2.0, primary_color())
                    } else {
                        Border::new(1.0, style.border_color.unwrap_or(border))
                    })
                    .border_radius(BorderRadius::all(Radius::circular(style.radius)));
                let label = child.clone().unwrap_or_else(|| {
                    Text::new(label.clone())
                        .style(style.text.clone().color(style.foreground))
                        .into()
                });
                let mut view = Container::new()
                    .height(style.height)
                    .padding(style.padding)
                    .alignment(style.alignment)
                    .decoration(decoration)
                    .child(label);
                if let Some(width) = style.width {
                    view = view.width(width);
                }
                let view: Widget = view.into();
                if active {
                    view
                } else {
                    Opacity::new(0.64, view).into()
                }
            })
        };
        let mut surface = ActionSurface::with_child(presentation)
            .label(label)
            .enabled(active)
            .mouse_cursor(if active {
                MouseCursor::Click
            } else {
                MouseCursor::Basic
            })
            .interaction_controller(state)
            .policy(ActionPolicy {
                feedback_enabled: false,
                splash: ActionSplashPolicy::None,
                transition_duration: Duration::ZERO,
            });
        if let Some(callback) = click.filter(|_| active) {
            surface = surface.on_press(move || callback());
        }
        surface.into()
    }
}

/// CSS outer box-shadow is clipped at the unshifted border box. The
/// normal box shadow alone also paints through a translucent fill, so give
/// the shadow its own paint clip rather than flattening the dialog glass.
pub(crate) struct OutsideDialog;
pub(crate) struct OutsideMenu;

pub(crate) fn outside_dialog_path(size: Size) -> Path {
    outside_rounded_box_path(size, 16.0)
}

fn outside_rounded_box_path(size: Size, radius: f32) -> Path {
    let w = size.width;
    let h = size.height;
    let r = radius.min(w / 2.0).min(h / 2.0);
    let k = r * 0.552_284_8;
    let mut b = Path::builder();
    // Nonzero clip: an outer clockwise contour and an inner counterclockwise hole.
    b.move_to(Offset::new(-160.0, -160.0));
    b.line_to(Offset::new(w + 160.0, -160.0));
    b.line_to(Offset::new(w + 160.0, h + 160.0));
    b.line_to(Offset::new(-160.0, h + 160.0));
    b.close();
    b.move_to(Offset::new(r, 0.0));
    b.cubic_to(
        Offset::new(r - k, 0.0),
        Offset::new(0.0, r - k),
        Offset::new(0.0, r),
    );
    b.line_to(Offset::new(0.0, h - r));
    b.cubic_to(
        Offset::new(0.0, h - r + k),
        Offset::new(r - k, h),
        Offset::new(r, h),
    );
    b.line_to(Offset::new(w - r, h));
    b.cubic_to(
        Offset::new(w - r + k, h),
        Offset::new(w, h - r + k),
        Offset::new(w, h - r),
    );
    b.line_to(Offset::new(w, r));
    b.cubic_to(
        Offset::new(w, r - k),
        Offset::new(w - r + k, 0.0),
        Offset::new(w - r, 0.0),
    );
    b.close();
    b.build()
}

impl CustomClipper for OutsideDialog {
    fn get_clip(&self, size: Size) -> ClipShape {
        ClipShape::Path(Arc::new(outside_dialog_path(size)))
    }
}

impl CustomClipper for OutsideMenu {
    fn get_clip(&self, size: Size) -> ClipShape {
        ClipShape::Path(Arc::new(outside_rounded_box_path(size, 8.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use incular::{
        core::{InputEvent, PointerPhase, time::Instant},
        rendering::{Brush, PaintCommand},
        runtime::Runtime,
    };

    #[test]
    fn destructive_buttons_paint_the_reference_idle_and_hover_fills() {
        for (variant, idle, hover, idle_border, hover_border) in [
            (
                ButtonVariant::DestructiveOutline,
                Color::WHITE,
                Color::rgba(251, 44, 54, 10),
                input_color(),
                Color::rgba(251, 44, 54, 82),
            ),
            (
                ButtonVariant::Destructive,
                destructive_color(),
                Color::rgba(251, 44, 54, 230),
                destructive_color(),
                destructive_color(),
            ),
        ] {
            let button = Button::new("Act")
                .style(
                    ButtonStyle::new()
                        .variant(variant)
                        .background(idle)
                        .fixed_size(Size::new(80.0, 32.0)),
                )
                .on_click(|| panic!("hover must not activate the action"));
            let root =
                Directionality::new(TextDirection::Ltr, Align::new(Alignment::CENTER, button));
            let mut runtime = Runtime::new(root.into()).unwrap();
            let start = Instant::now();
            let bounds = Constraints::tight(Size::new(180.0, 100.0));
            let has_colors = |runtime: &mut Runtime, elapsed, fill, edge: Color| {
                let (paint, _) = runtime.run_frame_at(bounds, start + elapsed).unwrap();
                let fill_size = if edge.alpha == 255 {
                    Size::new(79.0, 31.0)
                } else {
                    Size::new(80.0, 32.0)
                };
                let painted_fill =
                    incular::rendering::expand_pictures(paint.commands()).any(|command| {
                        matches!(command, PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == fill && rrect.rect.size == fill_size)
                    });
                let painted_border =
                    incular::rendering::expand_pictures(paint.commands()).any(|command| {
                        matches!(command, PaintCommand::Border {
                        rrect,
                        border,
                    } if border.color == edge && border.width == 1.0
                        && rrect.rect.size == Size::new(80.0, 32.0))
                    });
                if !(painted_fill && painted_border) {
                    eprintln!(
                        "Expected fill {fill:?} and edge {edge:?}: {:?}",
                        incular::rendering::expand_pictures(paint.commands())
                            .filter(|c| matches!(
                                c,
                                PaintCommand::RRect { .. } | PaintCommand::Border { .. }
                            ))
                            .collect::<Vec<_>>()
                    );
                }
                painted_fill && painted_border
            };
            assert!(has_colors(&mut runtime, Duration::ZERO, idle, idle_border));
            let _ = runtime.handle_input(InputEvent::Pointer {
                phase: PointerPhase::Move,
                position: Offset::new(90.0, 50.0),
            });
            assert!(has_colors(
                &mut runtime,
                Duration::from_millis(16),
                hover,
                hover_border
            ));
            let _ = runtime.handle_input(InputEvent::Pointer {
                phase: PointerPhase::Move,
                position: Offset::new(8.0, 8.0),
            });
            assert!(has_colors(
                &mut runtime,
                Duration::from_millis(32),
                idle,
                idle_border
            ));
        }
    }
}
