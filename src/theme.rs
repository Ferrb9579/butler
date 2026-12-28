//! Light and dark colors. Butler's views name T3 Code's light colors; in dark
//! mode each is replaced by the dark value of the same role, from the tokens
//! in T3 Code v0.1.11 apps/web/src/index.css.

use incular::prelude::*;
use std::cell::Cell;

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(false) };
    static BLUE_ORANGE: Cell<bool> = const { Cell::new(false) };
    static CLOCK: Cell<butler::places::Clock> =
        const { Cell::new(butler::places::Clock::Hours12) };
}

/// Set while the window's root builds, before any color is read.
pub fn set_dark(dark: bool) {
    DARK.set(dark);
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
    if is_dark() { dark(color) } else { color }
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

fn dark(color: Color) -> Color {
    let channels = [color.red, color.green, color.blue].map(f32::from);
    let high = channels.iter().copied().fold(0.0, f32::max);
    let low = channels.iter().copied().fold(255.0, f32::min);
    let middle = f32::midpoint(high, low);
    // Pale tints have little chroma, but it is all that they say.
    if high - low <= if middle > 190.0 { 6.0 } else { 16.0 } {
        let average = channels.iter().sum::<f32>() / 3.0;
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
    fn light_colors_are_unchanged() {
        assert_eq!(rgba(1, 2, 3, 4), Color::rgba(1, 2, 3, 4));
    }
}
