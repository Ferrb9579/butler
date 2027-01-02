//! T3 Code's bundled Latin Inter variable face, with native platform fallback.

use butler::settings::Settings;
use incular::{prelude::*, widgets::MediaQuery};
use std::cell::{Cell, RefCell};

const INTER_LATIN: &[u8] = include_bytes!("../assets/Inter-Latin-Variable.ttf");

/// What the user chose; empty names stand for the usual ones.
#[derive(Clone, Debug, PartialEq)]
pub struct Fonts {
    interface: String,
    interface_size: f32,
    prompt: String,
    prompt_size: f32,
    code: String,
    code_size: f32,
    terminal_size: f32,
}

impl Default for Fonts {
    fn default() -> Self {
        (&Settings::default()).into()
    }
}

impl From<&Settings> for Fonts {
    fn from(settings: &Settings) -> Self {
        Self {
            interface: settings.interface_font.clone(),
            interface_size: f32::from(settings.interface_font_size.clamp(12, 20)),
            prompt: settings.prompt_font.clone(),
            prompt_size: f32::from(settings.prompt_font_size.clamp(12, 20)),
            code: settings.code_font.clone(),
            code_size: f32::from(settings.code_font_size.clamp(10, 18)),
            terminal_size: f32::from(settings.terminal_font_size.clamp(8, 20)),
        }
    }
}

thread_local! {
    static FONTS: RefCell<Fonts> = RefCell::default();

    static REGISTERED: Cell<bool> = const { Cell::new(false) };
}

pub fn register() {
    REGISTERED.with(|flag| {
        if !flag.replace(true) {
            incular::text::register_application_font(INTER_LATIN);
        }
    });
}

/// Set while the window's root builds, before any text is styled.
pub fn choose(settings: &Settings) {
    FONTS.set(settings.into());
    let terminal = &settings.terminal_font;
    butler::terminal_view::choose_font(if terminal.is_empty() {
        &settings.code_font
    } else {
        terminal
    });
}

/// Differs whenever text would be styled differently.
pub fn chosen() -> Fonts {
    FONTS.with_borrow(Fonts::clone)
}

/// The window's words, larger or smaller by the size of the interface font.
pub fn scaled(window: Widget) -> Widget {
    let factor = FONTS.with_borrow(|fonts| fonts.interface_size) / 16.0;
    if factor == 1.0 {
        return window;
    }
    Builder::new(move |context| {
        let system = MediaQuery::text_scaler_of(context).factor();
        let factor = system * factor;
        MediaQuery::with_clamped_text_scaling(factor, factor, window.clone())
    })
    .into()
}

/// Incular applies the window's text size to `Text` alone.
pub fn rich(span: TextSpan) -> RichText {
    let factor = FONTS.with_borrow(|fonts| fonts.interface_size) / 16.0;
    RichText::new(span).text_scale_factor(factor)
}

/// Code, terminals and prompts have a size of their own.
pub fn own_size(part: impl Into<Widget>) -> Widget {
    let part = part.into();
    if FONTS.with_borrow(|fonts| fonts.interface_size) == 16.0 {
        return part;
    }
    MediaQuery::with_clamped_text_scaling(1.0, 1.0, part)
}

pub fn code_family() -> String {
    const OWN: &str = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "Liberation Mono"
    };
    FONTS.with_borrow(|fonts| {
        if fonts.code.is_empty() {
            OWN.to_owned()
        } else {
            fonts.code.clone()
        }
    })
}

pub fn code_size() -> f32 {
    FONTS.with_borrow(|fonts| fonts.code_size)
}

pub fn prompt_size() -> f32 {
    FONTS.with_borrow(|fonts| fonts.prompt_size)
}

pub fn terminal_size() -> f32 {
    FONTS.with_borrow(|fonts| fonts.terminal_size)
}

/// The box that prompts are written in; the interface font unless chosen.
pub fn prompt() -> TextStyle {
    let own = FONTS.with_borrow(|fonts| fonts.prompt.clone());
    if own.is_empty() {
        interface()
    } else {
        family(own)
    }
}

/// How wide one character of code is.
pub fn code_cell() -> f32 {
    thread_local! {
        static LAST: RefCell<Option<(String, f32, f32)>> = const { RefCell::new(None) };
    }
    let (family, size) = (code_family(), code_size());
    if family == "Liberation Mono" {
        return size * 0.6;
    }
    LAST.with_borrow_mut(|last| {
        if let Some((known, at, cell)) = last
            && *known == family
            && *at == size
        {
            return *cell;
        }
        let cell = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new("0").style(monospace().font_size(size)),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or(size * 0.6);
        *last = Some((family, size, cell));
        cell
    })
}

pub fn monospace() -> TextStyle {
    TextStyle::new()
        .font_family(code_family())
        .fallback_family(FontFamily::Monospace)
}

pub fn interface() -> TextStyle {
    let own = FONTS.with_borrow(|fonts| fonts.interface.clone());
    family(if own.is_empty() { "Inter".into() } else { own })
}

fn family(name: String) -> TextStyle {
    TextStyle::new()
        .font_family(name)
        .fallback_family(FontFamily::Named("Inter".into()))
        .fallback_family(FontFamily::SystemUi)
        .fallback_family(FontFamily::SansSerif)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_text_resolves_to_bundled_inter_in_regular_and_semibold() {
        register();
        let mut engine = incular::text::TextEngine::new();
        for weight in [FontWeight::W400, FontWeight::W600] {
            let layout = engine.layout(
                "Provider display name",
                &interface().font_size(14.0).font_weight(weight),
                None,
                TextAlign::Start,
            );
            let line = &layout.lines[0];
            assert!(!line.runs.is_empty());
            assert!(
                line.runs
                    .iter()
                    .all(|run| run.font.bytes().as_ref() == INTER_LATIN)
            );
        }
    }
}
