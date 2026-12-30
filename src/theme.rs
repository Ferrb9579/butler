//! Light and dark colors. Butler's views name T3 Code's light colors; in dark
//! mode each is replaced by the dark value of the same role, from the tokens
//! in T3 Code v0.1.11 apps/web/src/index.css.

use butler::themes::{Colors, Rgb};
use incular::prelude::*;
use std::cell::{Cell, RefCell};

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(false) };
    static COLORS: RefCell<Option<Colors>> = const { RefCell::new(None) };
    static CONTRAST: Cell<u8> = const { Cell::new(100) };
    static BLUE_ORANGE: Cell<bool> = const { Cell::new(false) };
    static CLOCK: Cell<butler::places::Clock> =
        const { Cell::new(butler::places::Clock::Hours12) };
}

/// Set while the window's root builds, before any color is read.
pub fn set_dark(dark: bool) {
    DARK.set(dark);
}

/// Set with `set_dark`: the chosen theme, or none for the standard look.
pub fn set_colors(colors: Option<&Colors>) {
    COLORS.with_borrow_mut(|current| {
        if current.as_ref() != colors {
            *current = colors.cloned();
        }
    });
}

/// Set with `set_dark`: percent, from 50 to 200.
pub fn set_contrast(percent: u8) {
    CONTRAST.set(percent.clamp(50, 200));
}

/// The chosen theme's colors, where it has any of its own.
pub fn themed<T>(read: impl FnOnce(&Colors) -> T) -> Option<T> {
    COLORS.with_borrow(|colors| colors.as_ref().map(read))
}

pub fn opaque(Rgb([red, green, blue]): Rgb) -> Color {
    Color::rgba(red, green, blue, 255)
}

/// Differs whenever `rgba` would answer differently.
pub fn stamp() -> String {
    let own = themed(|colors| format!("{colors:?}")).unwrap_or_default();
    format!("{} {} {own}", is_dark(), CONTRAST.get())
}

/// Set with `set_dark`: blue and orange stand in for green and red in diffs.
pub fn set_blue_orange(blue_orange: bool) {
    BLUE_ORANGE.set(blue_orange);
}

pub fn is_blue_orange() -> bool {
    BLUE_ORANGE.get()
}

/// Counts and marks of added and removed lines (--diff-addition-foreground).
/// `light` is the usual green or red for the place; the other scheme has one
/// blue and one orange.
fn change(light: Color, [day, night]: [Color; 2]) -> Color {
    match (is_blue_orange(), is_dark()) {
        (false, _) => rgba(light.red, light.green, light.blue, light.alpha),
        (true, false) => day,
        (true, true) => night,
    }
}

/// blue-600 and blue-400, orange-600 and orange-400.
pub const BLUE: [Color; 2] = [
    Color::rgba(21, 93, 252, 255),
    Color::rgba(81, 162, 255, 255),
];
pub const ORANGE: [Color; 2] = [Color::rgba(245, 74, 0, 255), Color::rgba(255, 137, 4, 255)];

pub fn added(green: Color) -> Color {
    change(green, BLUE)
}

pub fn removed(red: Color) -> Color {
    change(red, ORANGE)
}

pub fn set_clock(clock: butler::places::Clock) {
    CLOCK.set(clock);
}

/// How the window writes times of day.
pub fn clock() -> butler::places::Clock {
    CLOCK.get()
}

pub fn is_dark() -> bool {
    DARK.get()
}

pub fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Color {
    let color = Color::rgba(red, green, blue, alpha);
    contrasted(color, resolved(color))
}

fn resolved(color: Color) -> Color {
    match themed(|colors| in_theme(color, colors)) {
        Some(Some(own)) => own,
        _ if is_dark() => dark(color),
        _ => color,
    }
}

/// T3 appearanceContrast.ts: below 100 words fade into the page and lines
/// away; above it words near black or white, and lines near the words.
fn contrasted(light: Color, shown: Color) -> Color {
    let percent = f32::from(CONTRAST.get()) / 100.0;
    let Some(level) = gray_level(light).filter(|_| percent != 1.0) else {
        return shown;
    };
    let (keep, boost) = (percent.min(1.0), (percent - 1.0).max(0.0));
    let faint = light.alpha < 128 && level < 128.0;
    if faint {
        let alpha = f32::from(shown.alpha) * keep;
        let alpha = alpha + (255.0 - alpha) * boost / 4.0;
        return Color::rgba(shown.red, shown.green, shown.blue, alpha.round() as u8);
    }
    let page = resolved(Color::rgba(252, 252, 252, 255));
    if level < 200.0 {
        let end = if is_dark() { 255 } else { 0 };
        let target = Color::rgba(end, end, end, 255);
        mix(mix(page, shown, keep), target, boost)
    } else if (208.0..=232.0).contains(&level) {
        let words = resolved(Color::rgba(39, 39, 42, 255));
        mix(mix(page, shown, keep), words, boost / 4.0)
    } else {
        shown
    }
}

/// This share of `to`; as see-through as whichever is less so.
fn mix(from: Color, to: Color, share: f32) -> Color {
    let part = |from: u8, to: u8| {
        let (from, to) = (f32::from(from), f32::from(to));
        (from + (to - from) * share).round() as u8
    };
    Color::rgba(
        part(from.red, to.red),
        part(from.green, to.green),
        part(from.blue, to.blue),
        from.alpha.min(to.alpha),
    )
}

/// The theme's color for the role that the light color names. Reds, greens
/// and other marks are not a theme's to say.
fn in_theme(color: Color, colors: &Colors) -> Option<Color> {
    let own = |Rgb([red, green, blue]): Rgb| Color::rgba(red, green, blue, color.alpha);
    match (color.red, color.green, color.blue) {
        (27, 78, 216) => return Some(own(colors.accent)),
        (50, 96, 220) => return Some(own(colors.message_action_hover)),
        _ => {}
    }
    let level = gray_level(color)?;
    if color.alpha < 128 && level < 128.0 {
        return Some(own(colors.text));
    }
    // From the darkest light-scheme gray to white, as `T3_CODE_LIGHT_THEME_COLORS`
    // gives them to the roles.
    let ramp = [
        (39.0, colors.text),
        (114.0, colors.text_muted),
        (161.0, colors.placeholder),
        (213.0, colors.input),
        (229.0, colors.border),
        (238.0, colors.message_surface),
        (244.4, colors.accent_surface),
        (249.0, colors.sidebar),
        (250.5, colors.sidebar),
        (252.0, colors.canvas),
        (253.0, colors.canvas),
        (255.0, colors.surface),
    ];
    let next = ramp
        .iter()
        .position(|(at, _)| *at >= level)
        .unwrap_or(ramp.len() - 1);
    let Some(before) = next.checked_sub(1) else {
        return Some(own(ramp[0].1));
    };
    let ((from, low), (to, high)) = (ramp[before], ramp[next]);
    let share = ((level - from) / (to - from)).clamp(0.0, 1.0);
    let mut mixed = [0; 3];
    for (mixed, (low, high)) in mixed.iter_mut().zip(low.0.into_iter().zip(high.0)) {
        *mixed = (f32::from(low) + (f32::from(high) - f32::from(low)) * share).round() as u8;
    }
    Some(own(Rgb(mixed)))
}

/// Cards, menus and inputs.
pub fn white() -> Color {
    rgba(255, 255, 255, 255)
}

/// Gray levels of the light theme and the dark gray for the same role.
/// Between two levels the value is interpolated.
const GRAYS: &[(f32, f32)] = &[
    (0.0, 255.0),
    // foreground: zinc-900 to neutral-100
    (38.0, 245.0),
    (82.0, 200.0),
    // muted-foreground: zinc-500 to neutral-400
    (115.0, 163.0),
    (161.0, 115.0),
    // input and border: white at 11% and 8%
    (212.0, 45.0),
    (229.0, 36.0),
    // message-surface
    (236.0, 30.0),
    // accent: white at 4%
    (245.0, 27.0),
    // sidebar, card
    (249.0, 17.0),
    (250.0, 17.0),
    // background
    (251.0, 0.0),
    (253.0, 0.0),
    (254.0, 17.0),
    (255.0, 17.0),
];

fn dark_gray(level: f32) -> f32 {
    let next = GRAYS
        .iter()
        .position(|(light, _)| *light >= level)
        .unwrap_or(GRAYS.len() - 1)
        .max(1);
    let ((from, low), (to, high)) = (GRAYS[next - 1], GRAYS[next]);
    low + (high - low) * ((level - from) / (to - from)).clamp(0.0, 1.0)
}

/// How light a gray is; none for a color.
fn gray_level(color: Color) -> Option<f32> {
    let channels = [color.red, color.green, color.blue].map(f32::from);
    let high = channels.iter().copied().fold(0.0, f32::max);
    let low = channels.iter().copied().fold(255.0, f32::min);
    // Pale tints have little chroma, but it is all that they say.
    let chroma = if f32::midpoint(high, low) > 190.0 {
        6.0
    } else {
        16.0
    };
    (high - low <= chroma).then(|| channels.iter().sum::<f32>() / 3.0)
}

fn dark(color: Color) -> Color {
    // T3's --success-foreground and --error-foreground: the 700s, and the 600
    // of its marks, become the 400s.
    match (color.red, color.green, color.blue) {
        (4, 120, 87) | (5, 150, 105) => return Color::rgba(0, 212, 146, color.alpha),
        (185, 28, 28) => return Color::rgba(255, 100, 103, color.alpha),
        _ => {}
    }
    let channels = [color.red, color.green, color.blue].map(f32::from);
    let high = channels.iter().copied().fold(0.0, f32::max);
    let low = channels.iter().copied().fold(255.0, f32::min);
    let middle = f32::midpoint(high, low);
    if let Some(average) = gray_level(color) {
        // A translucent dark gray is a tint over the page: use white.
        let level = if color.alpha < 128 && average < 128.0 {
            255.0
        } else {
            dark_gray(average)
        };
        let level = level.round() as u8;
        return Color::rgba(level, level, level, color.alpha);
    }
    let target = if middle > 190.0 {
        // A pale tint behind text.
        255.0 - middle + 26.0
    } else {
        // Saturated text and marks, one step lighter.
        (middle + 24.0).min(170.0)
    };
    let keep = if middle > 190.0 { 0.55 } else { 0.92 };
    let [red, green, blue] = channels.map(|channel| {
        let spread = (channel - middle) * keep;
        (target + spread).round().clamp(0.0, 255.0) as u8
    });
    Color::rgba(red, green, blue, color.alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_moves_words_and_lines_but_not_the_page() {
        let (words, line, page) = (
            Color::rgba(113, 113, 122, 255),
            Color::rgba(228, 228, 231, 255),
            Color::rgba(252, 252, 252, 255),
        );
        let shown = |color: Color| rgba(color.red, color.green, color.blue, color.alpha);
        for dark in [false, true] {
            set_dark(dark);
            set_contrast(100);
            let usual = [words, line, page].map(shown);
            let away = |color: Color| (i32::from(color.red) - i32::from(shown(page).red)).abs();
            set_contrast(200);
            assert!(away(shown(words)) > away(usual[0]) && away(shown(line)) > away(usual[1]));
            assert_eq!(shown(page), usual[2]);
            let end = if dark { 255 } else { 0 };
            assert_eq!(shown(words), Color::rgba(end, end, end, 255));
            set_contrast(50);
            assert!(away(shown(words)) < away(usual[0]) && away(shown(line)) < away(usual[1]));
        }
        set_contrast(100);
        set_dark(false);
    }

    fn gray(level: u8) -> Color {
        Color::rgba(level, level, level, 255)
    }

    #[test]
    fn every_role_gets_the_reference_dark_value() {
        for (light, wanted) in [(252, 0), (255, 17), (249, 17), (38, 245), (245, 27)] {
            assert_eq!(dark(gray(light)), gray(wanted), "{light}");
        }
        // Muted text and rules stay readable on the dark page.
        assert!((160..=166).contains(&dark(Color::rgba(113, 113, 122, 255)).red));
        assert!((34..=38).contains(&dark(Color::rgba(228, 228, 231, 255)).red));
        assert_eq!(
            dark(Color::rgba(0, 0, 0, 20)),
            Color::rgba(255, 255, 255, 20)
        );
        let blue = dark(Color::rgba(27, 78, 216, 255));
        assert!(blue.blue > 216 && blue.red < 80, "{blue:?}");
        let tint = dark(Color::rgba(220, 252, 231, 255));
        assert!(tint.green > tint.red && tint.green < 80, "{tint:?}");
    }

    #[test]
    fn a_theme_paints_every_role_and_leaves_marks_alone() {
        let library = butler::themes::Library::open(None);
        let ocean = library.colors("ocean", true).unwrap();
        set_dark(true);
        let green = rgba(5, 150, 105, 255);
        set_colors(Some(ocean));
        assert_eq!(rgba(252, 252, 252, 255), opaque(ocean.canvas));
        assert_eq!(rgba(24, 24, 27, 255), opaque(ocean.text));
        assert_eq!(rgba(27, 78, 216, 255), opaque(ocean.accent));
        assert_eq!(rgba(24, 24, 27, 26).alpha, 26);
        assert_eq!(rgba(5, 150, 105, 255), green);
        let own = stamp();
        set_colors(None);
        assert_ne!(stamp(), own);
        assert_eq!(rgba(252, 252, 252, 255), gray(0));
        set_dark(false);
    }

    #[test]
    fn light_colors_are_unchanged() {
        assert_eq!(rgba(1, 2, 3, 4), Color::rgba(1, 2, 3, 4));
    }
}
