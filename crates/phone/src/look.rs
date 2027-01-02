//! Colors and sizes. The neutral grays and the blue are Butler's own, in the
//! roles that Android's Material widgets read.

use incular::{
    config::TargetPlatform,
    material::{
        ColorScheme, InputBorder, InputDecorationThemeData, MaterialIcon, ThemeData, ThemeDataPatch,
    },
    prelude::*,
    widgets::{BuildContext, MergeSemantics, Semantics},
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone)]
pub struct Look {
    pub theme: Rc<ThemeData>,
    pub colors: ColorScheme,
}

const fn gray(level: [u8; 3]) -> Color {
    Color::rgba(level[0], level[1], level[2], 255)
}

const INK: Color = gray([24, 24, 27]);
const BLUE: Color = gray([37, 87, 224]);

fn light() -> ColorScheme {
    ColorScheme {
        primary: BLUE,
        on_primary: Color::WHITE,
        primary_container: gray([224, 232, 255]),
        on_primary_container: gray([21, 48, 128]),
        secondary_container: gray([232, 238, 254]),
        on_secondary_container: gray([28, 52, 120]),
        surface: gray([252, 252, 252]),
        on_surface: INK,
        surface_container_lowest: Color::WHITE,
        surface_container_low: gray([250, 250, 250]),
        surface_container: gray([244, 244, 245]),
        surface_container_high: gray([238, 238, 240]),
        surface_container_highest: gray([228, 228, 231]),
        on_surface_variant: gray([95, 95, 104]),
        outline: gray([161, 161, 170]),
        outline_variant: gray([224, 224, 228]),
        background: gray([252, 252, 252]),
        on_background: INK,
        surface_tint: Color::TRANSPARENT,
        ..ColorScheme::from_seed_with_brightness(BLUE, Brightness::Light)
    }
}

fn dark() -> ColorScheme {
    const PAGE: Color = gray([18, 18, 20]);
    const PAPER: Color = gray([244, 244, 245]);
    const SKY: Color = gray([137, 170, 255]);
    ColorScheme {
        primary: SKY,
        on_primary: gray([12, 24, 66]),
        primary_container: gray([34, 50, 98]),
        on_primary_container: gray([220, 229, 255]),
        secondary_container: gray([38, 46, 74]),
        on_secondary_container: gray([214, 224, 255]),
        surface: PAGE,
        on_surface: PAPER,
        surface_container_lowest: gray([12, 12, 14]),
        surface_container_low: gray([25, 25, 28]),
        surface_container: gray([32, 32, 36]),
        surface_container_high: gray([39, 39, 43]),
        surface_container_highest: gray([52, 52, 58]),
        on_surface_variant: gray([168, 168, 178]),
        outline: gray([113, 113, 122]),
        outline_variant: gray([50, 50, 56]),
        background: PAGE,
        on_background: PAPER,
        surface_tint: Color::TRANSPARENT,
        ..ColorScheme::from_seed_with_brightness(SKY, Brightness::Dark)
    }
}

fn theme(colors: ColorScheme) -> Rc<ThemeData> {
    let outline = |color, width| InputBorder::outline(12.0, Border::new(width, color));
    Rc::new(
        ThemeData::from_color_scheme(colors)
            .with_platform(TargetPlatform::Android)
            .copy_with(
                ThemeDataPatch::builder()
                    .input_decoration_theme(
                        InputDecorationThemeData::new()
                            .content_padding(EdgeInsets::symmetric(16.0, 16.0))
                            .border(outline(colors.outline, 1.0))
                            .enabled_border(outline(colors.outline, 1.0))
                            .focused_border(outline(colors.primary, 2.0)),
                    )
                    .build(),
            ),
    )
}

thread_local! {
    static THEMES: [Rc<ThemeData>; 2] = [theme(light()), theme(dark())];
}

impl Look {
    /// Whoever builds with it builds again when the phone turns dark.
    pub fn of(context: &BuildContext<'_>) -> Self {
        Self::with(context.brightness())
    }

    pub fn with(brightness: Brightness) -> Self {
        let dark = brightness == Brightness::Dark;
        let theme = THEMES.with(|themes| themes[usize::from(dark)].clone());
        Self {
            colors: theme.core().color_scheme,
            theme,
        }
    }

    /// Something that waits for the user.
    pub fn amber(&self) -> Color {
        match self.colors.brightness {
            Brightness::Light => gray([168, 84, 0]),
            Brightness::Dark => gray([255, 185, 80]),
        }
    }

    pub fn green(&self) -> Color {
        match self.colors.brightness {
            Brightness::Light => gray([0, 130, 80]),
            Brightness::Dark => gray([74, 210, 140]),
        }
    }

    /// Behind a line of code that is new.
    pub fn added(&self) -> Color {
        match self.colors.brightness {
            Brightness::Light => gray([220, 246, 228]),
            Brightness::Dark => gray([18, 52, 34]),
        }
    }

    /// Behind a line of code that is gone.
    pub fn removed(&self) -> Color {
        match self.colors.brightness {
            Brightness::Light => gray([255, 228, 226]),
            Brightness::Dark => gray([68, 28, 31]),
        }
    }

    /// A color of code, so that it reads on the page and on both of these.
    pub fn code_ink(&self, [light, night]: [butler_code::Rgb; 2]) -> Color {
        let dark = self.colors.brightness == Brightness::Dark;
        let ink = if dark { night } else { light };
        thread_local! {
            static KNOWN: RefCell<HashMap<(butler_code::Rgb, bool), Color>> = RefCell::default();
        }
        KNOWN.with_borrow_mut(|known| {
            *known.entry((ink, dark)).or_insert_with(|| {
                let plain = |color: Color| [color.red, color.green, color.blue];
                let page = plain(self.colors.surface);
                let marked = plain(if dark { self.added() } else { self.removed() });
                let [red, green, blue] = butler_code::readable(ink, page, Some(marked), dark);
                gray([red, green, blue])
            })
        })
    }

    pub fn style(&self, size: f32, weight: FontWeight, color: Color) -> TextStyle {
        TextStyle::new()
            .font_size(size)
            .line_height_multiplier(1.45)
            .font_weight(weight)
            .color(color)
    }

    pub fn body(&self) -> TextStyle {
        self.style(16.0, FontWeight::W400, self.colors.on_surface)
    }

    pub fn mono(&self, size: f32) -> TextStyle {
        self.style(size, FontWeight::W400, self.colors.on_surface)
            .family(code_font())
            .fallback_family(FontFamily::Monospace)
    }

    pub fn text(&self, words: impl Into<String>) -> Text {
        Text::new(words).style(self.body())
    }

    pub fn strong(&self, words: impl Into<String>) -> Text {
        Text::new(words).style(self.style(16.0, FontWeight::W500, self.colors.on_surface))
    }

    pub fn muted(&self, words: impl Into<String>) -> Text {
        Text::new(words).style(self.style(14.0, FontWeight::W400, self.colors.on_surface_variant))
    }

    /// Over a group of rows.
    pub fn label(&self, words: impl Into<String>) -> Widget {
        Padding::new(
            EdgeInsets::only(16.0, 20.0, 16.0, 6.0),
            Text::new(words).style(self.style(14.0, FontWeight::W600, self.colors.primary)),
        )
        .into()
    }

    pub fn icon(&self, icon: MaterialIcon, size: f32, color: Color) -> Widget {
        Icon::from(icon).size(size).brush(color).into()
    }
}

/// One line that ends in dots where it does not fit.
pub fn line(text: Text) -> Text {
    text.max_lines(Some(1)).overflow(TextOverflow::Ellipsis)
}

/// Something to press, with the name that a screen reader says. Incular does
/// not take it from the words inside, see IG-027 in INCULAR-GAPS.md.
pub fn named(what: impl Into<Widget>, name: impl Into<String>) -> Widget {
    MergeSemantics::new(Semantics::new(what).label(name).button(true)).into()
}

/// One of several things to pick from.
pub fn option(what: impl Into<Widget>, name: impl Into<String>, on: bool) -> Widget {
    let what = Semantics::new(what).label(name).button(true).selected(on);
    MergeSemantics::new(what).into()
}

/// Rows below each other, as wide as there is room.
pub fn stack(children: impl IntoIterator<Item = Widget>, spacing: f32) -> Widget {
    Column::new(children)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .spacing(spacing)
        .into()
}

/// A button's words, in a button as wide as there is room.
pub fn wide(words: &str) -> Widget {
    Row::new([Widget::from(Text::new(words))])
        .main_axis_alignment(MainAxisAlignment::Center)
        .into()
}

/// Android's own. Its name has to be said, see IG-026 in INCULAR-GAPS.md.
pub fn code_font() -> FontFamily {
    FontFamily::named("Droid Sans Mono")
}

#[cfg(test)]
mod tests {
    use super::*;
    use incular::{
        material::{IconButton, Icons, InkWell, MaterialApp},
        semantics::{Role, SemanticActionKind},
    };
    use std::time::Instant;

    #[test]
    fn what_can_be_pressed_has_a_name_and_presses() {
        let mut app = Application::new(|_| {
            let icon = Icon::from(Icons::ADD);
            MaterialApp::new(Column::new([
                named(IconButton::new(icon).on_click(|| {}), "Send"),
                named(
                    InkWell::new(Text::new("web-shop")).on_tap(|| {}),
                    "web-shop",
                ),
            ]))
            .into()
        })
        .unwrap();
        let window = app.active_window_ids()[0];
        let _kept = app.ensure_semantics(window);
        let size = Constraints::tight(Size::new(400.0, 800.0));
        for _ in 0..2 {
            app.process_runtime_work();
            app.run_window_frame_at(window, size, Instant::now())
                .unwrap();
        }
        let (send, found) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            while let Some(id) = ids.pop() {
                let node = tree.node(id).unwrap();
                ids.extend(node.children.iter().rev().copied());
                if node.supports_action(SemanticActionKind::Activate) {
                    send.send((node.role, node.label.clone())).unwrap();
                }
            }
        });
        app.process_runtime_work();
        let found: Vec<_> = found.try_iter().collect();
        let button = |name: &str| (Role::Button, Some(name.to_owned()));
        assert_eq!(found, [button("Send"), button("web-shop")]);
    }
}
