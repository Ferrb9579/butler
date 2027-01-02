//! The colors of code on this app's themes. `butler_code` reads the code.

pub use butler_code::{LARGEST_PATCH, LARGEST_TEXT, Language, Living, Piece, Reader};

use butler_code::Rgb;
use incular::prelude::Color;
use std::{cell::RefCell, collections::HashMap};

fn rgb([red, green, blue]: Rgb) -> Color {
    Color::rgba(red, green, blue, 255)
}

/// `text` cut where its color changes. `None` leaves the color around it.
pub fn cut<'text>(
    text: &'text str,
    pieces: &[Piece],
) -> impl Iterator<Item = (&'text str, Option<Color>)> {
    butler_code::cut(text, pieces).map(|(part, inks)| (part, inks.map(shown)))
}

/// The one of a light and a dark color that fits the page.
pub fn shown([light, dark]: [Rgb; 2]) -> Color {
    readable(if crate::theme::is_dark() { dark } else { light })
}

/// What code stands on here: its box in a reply, and a changed word in a
/// diff. A light theme's box can be darker than the usual one.
fn readable(ink: Rgb) -> Color {
    let dark = crate::theme::is_dark();
    if !dark && crate::theme::themed(|_| ()).is_none() {
        return rgb(ink); // The bundled light colors already allow for all this.
    }
    let surface = plain(crate::theme::rgba(244, 244, 245, 255));
    let page = plain(crate::theme::rgba(252, 252, 252, 255));
    thread_local! {
        static KNOWN: RefCell<HashMap<[Rgb; 3], Rgb>> = RefCell::default();
    }
    let key = [ink, surface, page];
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).copied()) {
        return rgb(known);
    }
    // The green of an added word is the lightest that a dark diff has.
    let word = dark.then(|| butler_code::toward(page, [94, 204, 113], 0.34));
    let shown = butler_code::readable(ink, surface, word, dark);
    KNOWN.with_borrow_mut(|known| {
        if known.len() > 4096 {
            known.clear();
        }
        known.insert(key, shown);
    });
    rgb(shown)
}

fn plain(color: Color) -> Rgb {
    [color.red, color.green, color.blue]
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler_code::{PUNCTUATION, contrast};

    #[test]
    fn code_reads_on_every_theme_and_brackets_stand_out_from_comments() {
        let library = butler::themes::Library::open(None);
        for theme in library.all() {
            for dark in [false, true] {
                crate::theme::set_dark(dark);
                crate::theme::set_colors(theme.colors(dark));
                let surface = plain(crate::theme::rgba(244, 244, 245, 255));
                let readable = |ink| plain(readable(ink));
                for [light, night] in butler_code::inks() {
                    let shown = readable(if dark { night } else { light });
                    assert!(contrast(shown, surface) >= 4.4, "{} {dark}", theme.name);
                }
                let comment = readable(if dark { [0x73; 3] } else { [0x5c; 3] });
                let bracket = readable(PUNCTUATION[usize::from(dark)]);
                assert!(contrast(bracket, surface) > contrast(comment, surface));
            }
        }
        crate::theme::set_colors(None);
        crate::theme::set_dark(false);
    }
}
