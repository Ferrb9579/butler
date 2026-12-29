//! T3 Code's bundled Latin Inter variable face, with native platform fallback.

use incular::prelude::*;
use std::cell::{Cell, RefCell};

const INTER_LATIN: &[u8] = include_bytes!("../assets/Inter-Latin-Variable.ttf");

/// Fonts that the user chose; empty names stand for the bundled ones.
#[derive(Clone, Default, PartialEq)]
struct Fonts {
    interface: String,
    code: String,
    code_size: Option<f32>,
    prompt_size: Option<f32>,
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
pub fn choose(interface: &str, code: &str, code_size: u8, prompt_size: u8) {
    FONTS.with_borrow_mut(|fonts| {
        if fonts.interface != interface {
            interface.clone_into(&mut fonts.interface);
        }
        if fonts.code != code {
            code.clone_into(&mut fonts.code);
        }
        fonts.prompt_size = Some(f32::from(prompt_size.clamp(12, 20)));
        fonts.code_size = Some(f32::from(code_size.clamp(10, 18)));
    });
    butler::terminal_view::choose_font(code);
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

/// 13 unless the user chose another.
pub fn code_size() -> f32 {
    FONTS.with_borrow(|fonts| fonts.code_size).unwrap_or(13.0)
}

/// 14 unless the user chose another.
pub fn prompt_size() -> f32 {
    FONTS.with_borrow(|fonts| fonts.prompt_size).unwrap_or(14.0)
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
    let family = if own.is_empty() { "Inter".into() } else { own };
    TextStyle::new()
        .font_family(family)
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
