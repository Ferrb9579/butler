//! Whole themes from a background and an accent, or from a VS Code theme.
//! Pinned T3 themePalette.ts (createVividThemeColors) and
//! vscodeThemeImport.ts.

use crate::themes::{Appearance, BadTheme, Colors, Rgb, standard};
use csscolorparser::Color;
use serde_json::{Map, Value};

/// Where black and white text are equally easy to read.
const MIDDLE: f64 = 0.179;

/// Channels from 0 to 255, unrounded.
type Channels = [f64; 3];

#[derive(Clone, Copy)]
struct Oklch {
    lightness: f64,
    chroma: f64,
    /// In degrees.
    hue: f64,
}

fn linear(channel: f64) -> f64 {
    let part = channel / 255.0;
    if part <= 0.04045 {
        part / 12.92
    } else {
        ((part + 0.055) / 1.055).powf(2.4)
    }
}

fn encoded(channel: f64) -> f64 {
    let part = if channel <= 0.003_130_8 {
        channel * 12.92
    } else {
        channel.powf(1.0 / 2.4).mul_add(1.055, -0.055)
    };
    part.clamp(0.0, 1.0) * 255.0
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a byte"
)]
fn rounded(channels: Channels) -> Rgb {
    Rgb(channels.map(|channel| channel.round().clamp(0.0, 255.0) as u8))
}

fn channels(color: Rgb) -> Channels {
    color.0.map(f64::from)
}

#[expect(
    clippy::many_single_char_names,
    reason = "the names of the color space"
)]
fn to_oklch(color: Channels) -> Oklch {
    let [r, g, b] = color.map(linear);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    let a = 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s;
    let bb = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s;
    Oklch {
        lightness: 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        chroma: a.hypot(bb),
        hue: bb.atan2(a).to_degrees(),
    }
}

#[expect(
    clippy::many_single_char_names,
    reason = "the names of the color space"
)]
fn to_linear(color: Oklch) -> Channels {
    let (sine, cosine) = color.hue.to_radians().sin_cos();
    let (a, b) = (color.chroma * cosine, color.chroma * sine);
    let l = (color.lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (color.lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (color.lightness - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
}

/// The nearest color that a screen can show, with less chroma if need be.
fn shown(color: Oklch) -> Channels {
    let fits = |chroma: f64| {
        to_linear(Oklch { chroma, ..color })
            .iter()
            .all(|channel| (-0.0001..=1.0001).contains(channel))
    };
    let mut chroma = color.chroma;
    if !fits(chroma) {
        let (mut low, mut high) = (0.0, chroma);
        for _ in 0..24 {
            let middle = f64::midpoint(low, high);
            if fits(middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        chroma = low;
    }
    let linear = to_linear(Oklch { chroma, ..color });
    channels(rounded(linear.map(encoded)))
}

fn luminance(color: Channels) -> f64 {
    let [r, g, b] = color.map(linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(one: Channels, other: Channels) -> f64 {
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

/// Moves only the lightness until the color can be read on `against`.
fn readable(base: Oklch, against: Channels, ratio: f64, lighter: bool) -> Channels {
    let at = |lightness: f64| shown(Oklch { lightness, ..base });
    if contrast(at(base.lightness), against) >= ratio {
        return at(base.lightness);
    }
    // `far` can always be read best, `near` never quite.
    let (mut near, mut far) = (base.lightness, if lighter { 1.0 } else { 0.0 });
    for _ in 0..18 {
        let middle = f64::midpoint(near, far);
        if contrast(at(middle), against) >= ratio {
            far = middle;
        } else {
            near = middle;
        }
    }
    at(far)
}

fn mixed(base: Channels, over: Channels, amount: f64) -> Channels {
    std::array::from_fn(|at| (over[at] - base[at]).mul_add(amount, base[at]))
}

/// `text`, faded into the background as far as `ratio` lets it.
fn faded(background: Channels, text: Channels, ratio: f64) -> Channels {
    let mut found = text;
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let middle = f64::midpoint(low, high);
        let candidate = mixed(text, background, middle);
        if contrast(candidate, background) >= ratio {
            found = candidate;
            low = middle;
        } else {
            high = middle;
        }
    }
    found
}

/// All the colors that follow from a background and an accent.
pub fn vivid(background: Rgb, accent_color: Rgb) -> Colors {
    let canvas_channels = channels(background);
    let (canvas, accent) = (to_oklch(canvas_channels), to_oklch(channels(accent_color)));
    let dark = luminance(canvas_channels) < MIDDLE;
    let hue = if accent.chroma < 0.02 {
        canvas.hue
    } else {
        accent.hue
    };
    let tint = (accent.chroma * 0.22).clamp(0.008, 0.045);
    // How far a surface stands off the background, in the dark and the light.
    let surface = |in_dark: f64, in_light: f64, chroma: f64| {
        let lightness = if dark {
            canvas.lightness + in_dark
        } else {
            canvas.lightness - in_light
        };
        shown(Oklch {
            lightness: lightness.clamp(0.05, 0.98),
            chroma,
            hue,
        })
    };
    let words = Oklch {
        lightness: if dark { 0.95 } else { 0.2 },
        chroma: (accent.chroma * 0.25).min(0.035),
        hue,
    };
    let text = readable(words, canvas_channels, 7.0, dark);
    let action = Oklch {
        lightness: (accent.lightness + if dark { 0.06 } else { -0.02 }).clamp(0.35, 0.85)
            + if dark { 0.06 } else { -0.06 },
        chroma: (accent.chroma * 0.9).max(0.06),
        hue: (hue + 50.0).rem_euclid(360.0),
    };
    let raised = surface(0.05, 0.05, tint);
    Colors {
        canvas: background,
        surface: rounded(surface(0.015, 0.015, tint)),
        sidebar: rounded(surface(0.045, 0.045, tint * 1.4)),
        text: rounded(text),
        text_muted: rounded(faded(
            canvas_channels,
            text,
            if dark { 5.082 } else { 4.705 },
        )),
        placeholder: rounded(faded(raised, text, 4.6)),
        border: rounded(surface(0.16, 0.12, (accent.chroma * 0.35).min(0.07))),
        input: rounded(surface(0.21, 0.16, (accent.chroma * 0.4).min(0.08))),
        accent: accent_color,
        accent_surface: rounded(surface(0.13, 0.08, (accent.chroma * 0.55).min(0.11))),
        message_surface: rounded(surface(0.16, 0.1, (accent.chroma * 0.6).min(0.13))),
        message_action_hover: rounded(shown(action)),
        terminal_background: background,
        terminal_foreground: rounded(text),
        terminal_cursor: accent_color,
    }
}

fn file(name: &str, appearance: Appearance, colors: &Colors) -> Value {
    serde_json::json!({
        "version": 1,
        "name": name,
        "appearance": appearance,
        "colors": colors.named(),
    })
}

/// A color as people write it: `#1b4ed8`, `orange`, `oklch(…)`.
pub fn color(text: &str) -> Result<Rgb, BadTheme> {
    let parsed =
        csscolorparser::parse(text.trim()).map_err(|_| BadTheme::Color(text.trim().to_owned()))?;
    let [red, green, blue, _] = parsed.to_rgba8();
    Ok(Rgb([red, green, blue]))
}

/// A theme file from what the user typed.
pub fn made(name: &str, background: &str, accent: &str) -> Result<String, BadTheme> {
    let (background, accent) = (color(background)?, color(accent)?);
    let appearance = if luminance(channels(background)) < MIDDLE {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    let colors = vivid(background, accent);
    Ok(format!("{:#}\n", file(name.trim(), appearance, &colors)))
}

/// Whether a file is a VS Code theme and not one of T3 Code's own.
pub fn is_vscode(file: &Value) -> bool {
    let colors = file.get("colors").and_then(Value::as_object);
    file.get("version").is_none_or(|version| version != 1)
        && (colors.is_some_and(|colors| colors.keys().any(|key| key.contains('.')))
            || file.get("tokenColors").is_some_and(Value::is_array))
}

/// The colors of a VS Code theme that say something about Butler's.
struct Workbench<'a>(Option<&'a Map<String, Value>>);

impl Workbench<'_> {
    fn pick(&self, keys: &[&str]) -> Option<Color> {
        keys.iter()
            .filter_map(|key| self.0?.get(*key)?.as_str())
            .find_map(|text| csscolorparser::parse(text).ok())
    }

    /// Flattened on what it lies on, since Butler's colors are opaque.
    fn over(&self, base: Channels, keys: &[&str]) -> Option<Channels> {
        self.pick(keys).map(|color| flat(&color, base))
    }

    /// Words that can be read on `base`: the theme's, or else `fallback`.
    fn words(&self, base: Channels, fallback: Rgb, keys: &[&str]) -> Rgb {
        let readable = |color: &Channels| contrast(*color, base) >= 4.5;
        let own = self.over(base, keys).filter(readable);
        let color = own.or_else(|| Some(channels(fallback)).filter(readable));
        rounded(color.unwrap_or(if luminance(base) < MIDDLE {
            [255.0; 3]
        } else {
            [0.0; 3]
        }))
    }
}

fn flat(color: &Color, base: Channels) -> Channels {
    let over = [color.r, color.g, color.b].map(|channel| f64::from(channel) * 255.0);
    mixed(base, over, f64::from(color.a))
}

fn stands_apart(one: Channels, other: Channels) -> bool {
    contrast(one, other) >= 1.1
}

/// "tokyo-night" as "Tokyo Night"; names with spaces stay as they are.
fn readable_name(raw: &str) -> String {
    let raw = raw.trim();
    if raw.contains(char::is_whitespace) || !raw.contains(['-', '_', '.']) {
        return raw.to_owned();
    }
    let words = raw.split(['-', '_', '.']).filter(|word| !word.is_empty());
    let words = words.map(|word| {
        let mut letters = word.chars();
        letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect::<String>())
            .unwrap_or_default()
    });
    words.collect::<Vec<_>>().join(" ")
}

/// A theme file from a VS Code theme.
pub fn from_vscode(theme: &Value) -> Result<Value, BadTheme> {
    let own = Workbench(theme.get("colors").and_then(Value::as_object));
    let background = own
        .pick(&["editor.background", "editorPane.background"])
        .ok_or(BadTheme::NoBackground)?;
    let canvas = flat(
        &Color {
            a: 1.0,
            ..background
        },
        [0.0; 3],
    );
    let kind = theme.get("type").and_then(Value::as_str).unwrap_or("");
    let dark = match kind.to_lowercase().as_str() {
        "light" | "hc-light" => false,
        "dark" | "hc-black" => true,
        _ => luminance(canvas) < MIDDLE,
    };
    let raised = own.over(canvas, &["editorWidget.background", "dropdown.background"]);
    let seen = |color: &Channels| {
        stands_apart(*color, canvas) && raised.is_none_or(|raised| stands_apart(*color, raised))
    };
    let usual = &standard()[usize::from(dark)];
    let accent = [
        "focusBorder",
        "button.background",
        "textLink.foreground",
        "activityBarBadge.background",
        "progressBar.background",
        "badge.background",
    ]
    .iter()
    .filter_map(|key| own.over(canvas, &[key]))
    .chain([channels(usual.accent), [255.0; 3], [0.0; 3]])
    .find(seen)
    .unwrap_or_else(|| channels(usual.accent));
    // Its surfaces are quiet, so the rest is made from a muted accent.
    let made = vivid(rounded(canvas), rounded(mixed(canvas, accent, 0.2)));
    let or = |keys: &[&str], fallback: Rgb| own.over(canvas, keys).map_or(fallback, rounded);
    let terminal = or(
        &["terminal.background", "panel.background"],
        made.terminal_background,
    );
    let action = own.over(canvas, &["button.background"]).filter(seen);
    let action = action.unwrap_or(accent);
    let apart = |color: &Channels| stands_apart(*color, canvas) && stands_apart(*color, action);
    let input = own
        .over(canvas, &["input.background"])
        .filter(apart)
        .or_else(|| own.over(canvas, &["input.border"]).filter(apart))
        .or_else(|| {
            [made.input, usual.input]
                .map(channels)
                .into_iter()
                .chain([[0.0; 3], [255.0; 3]])
                .find(apart)
        });
    let beneath = raised.unwrap_or(canvas);
    let colors = Colors {
        canvas: rounded(canvas),
        surface: or(&["editorWidget.background"], made.surface),
        sidebar: or(
            &["sideBar.background", "activityBar.background"],
            made.sidebar,
        ),
        text: own.words(canvas, made.text, &["editor.foreground", "foreground"]),
        text_muted: own.words(
            canvas,
            made.text_muted,
            &["descriptionForeground", "disabledForeground"],
        ),
        placeholder: own.words(beneath, made.placeholder, &["input.placeholderForeground"]),
        border: or(
            &["panel.border", "editorGroup.border", "contrastBorder"],
            made.border,
        ),
        input: rounded(input.unwrap_or([128.0; 3])),
        accent: rounded(accent),
        accent_surface: or(
            &["list.activeSelectionBackground", "list.hoverBackground"],
            made.accent_surface,
        ),
        message_surface: made.message_surface,
        message_action_hover: rounded(action),
        terminal_background: terminal,
        terminal_foreground: own.words(
            channels(terminal),
            made.terminal_foreground,
            &["terminal.foreground"],
        ),
        terminal_cursor: own
            .over(
                channels(terminal),
                &["terminalCursor.foreground", "editorCursor.foreground"],
            )
            .map_or(made.terminal_cursor, rounded),
    };
    let name = ["displayName", "name"]
        .iter()
        .filter_map(|key| theme.get(*key)?.as_str())
        .map(readable_name)
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| "VS Code theme".into());
    let name = name.chars().take(48).collect::<String>();
    let appearance = if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    Ok(file(&name, appearance, &colors))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_colors_make_a_theme_that_can_be_read() {
        for (background, accent) in [
            ("#101418", "#ff8800"),
            ("white", "rebeccapurple"),
            ("#777777", "#777777"),
        ] {
            let (background, accent) = (color(background).unwrap(), color(accent).unwrap());
            let made = vivid(background, accent);
            let on = |one: Rgb, other: Rgb| contrast(channels(one), channels(other));
            assert!(on(made.text, made.canvas) >= 4.4, "{made:?}");
            assert!(on(made.text_muted, made.canvas) >= 4.4, "{made:?}");
            assert_ne!(made.surface, made.border);
        }
        assert!(made("Mine", "#101418", "nope").is_err());
        let text = made(" Mine ", "#101418", "#ff8800").unwrap();
        let theme: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(theme["name"], "Mine");
        assert_eq!(theme["appearance"], "dark");
        assert_eq!(theme["colors"]["accent"], "#ff8800");
        assert_eq!(theme["colors"]["terminalBackground"], "#101418");
    }

    /// What createVividThemeColors answers for the same colors.
    #[test]
    fn the_other_colors_are_those_of_t3_code() {
        let hex = |background: &str, accent: &str| {
            let named = vivid(color(background).unwrap(), color(accent).unwrap()).named();
            [
                "surface",
                "sidebar",
                "border",
                "input",
                "messageSurface",
                "textMuted",
                "placeholder",
            ]
            .map(|role| named[role].clone())
        };
        assert_eq!(
            hex("#101418", "#ff8800"),
            [
                "#241204", "#311601", "#533116", "#653c1d", "#5a2c00", "#8e847f", "#978375"
            ]
        );
        assert_eq!(
            hex("white", "rebeccapurple"),
            [
                "#faf7ff", "#f4ecff", "#dfcff7", "#d3c1ee", "#e6d5ff", "#76727c", "#6f677a"
            ]
        );
    }

    #[test]
    fn a_vs_code_theme_keeps_its_colors_where_they_can_be_seen() {
        let theme = serde_json::json!({
            "name": "tokyo-night",
            "type": "dark",
            "colors": {
                "editor.background": "#1a1b26",
                "editor.foreground": "#a9b1d6",
                "focusBorder": "#1a1b2600",
                "button.background": "#3d59a1dd",
                "sideBar.background": "#16161e",
                "descriptionForeground": "#1b1c27",
                "terminalCursor.foreground": "#c0caf5",
            },
            "tokenColors": [],
        });
        assert!(is_vscode(&theme));
        let made = from_vscode(&theme).unwrap();
        assert_eq!(made["name"], "Tokyo Night");
        let colors = &made["colors"];
        assert_eq!(colors["canvas"], "#1a1b26");
        assert_eq!(colors["sidebar"], "#16161e");
        assert_eq!(colors["text"], "#a9b1d6");
        assert_eq!(colors["accent"], "#385191", "laid over the background");
        assert_eq!(colors["terminalCursor"], "#c0caf5");
        assert_ne!(colors["textMuted"], "#1b1c27", "nobody could read it");
        assert!(!is_vscode(&made));
        assert!(from_vscode(&serde_json::json!({"tokenColors": []})).is_err());
    }
}
