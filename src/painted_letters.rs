//! What a test sees of a frame.
use std::collections::HashMap;

use incular::{
    core::Transform,
    prelude::*,
    rendering::{DisplayList, PaintCommand, expand_pictures},
};

/// A letter that can be seen: where it is, and its glyph and color.
#[derive(Clone, Copy, Debug)]
pub struct Letter {
    at: Offset,
    kind: (u16, [u8; 4]),
}

impl Letter {
    pub fn at(&self) -> Offset {
        self.at
    }
}

/// The letter of `wanted` or `found` that the other does not have, and the
/// nearest one that it has.
pub fn difference(
    wanted: &[Letter],
    found: &[Letter],
) -> Option<(&'static str, Letter, Option<Letter>)> {
    let missing = |from: &[Letter], other: &[Letter]| {
        let mut places = HashMap::<_, Vec<Offset>>::new();
        for letter in other {
            places.entry(letter.kind).or_default().push(letter.at);
        }
        let same = |letter: &Letter, at: &Offset| {
            (letter.at.x - at.x).abs() < 0.1 && (letter.at.y - at.y).abs() < 0.1
        };
        let lost = from.iter().copied().find(|letter| {
            let places = places.get(&letter.kind);
            places.is_none_or(|places| !places.iter().any(|at| same(letter, at)))
        })?;
        let far = |one: &&Letter| (one.at.x - lost.at.x).hypot(one.at.y - lost.at.y);
        let near = other.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
        Some((lost, near.copied()))
    };
    let lost = missing(wanted, found).map(|(letter, near)| ("missing", letter, near));
    lost.or_else(|| missing(found, wanted).map(|(letter, near)| ("not expected", letter, near)))
}

/// Where every letter that can be seen is, and in which color.
pub fn letters(display: &DisplayList, size: Size) -> Vec<Letter> {
    let mut transforms = vec![Transform::IDENTITY];
    let mut letters = Vec::new();
    for command in expand_pictures(display.commands()) {
        match command {
            PaintCommand::PushTransform { transform } => {
                transforms.push(transforms.last().unwrap().then(*transform));
            }
            PaintCommand::PopTransform => {
                transforms.pop();
            }
            PaintCommand::GlyphRun { run, color } if color.alpha > 0 => {
                for glyph in run.glyphs.iter() {
                    let at =
                        Offset::new(run.origin.x + glyph.offset.x, run.origin.y - glyph.offset.y);
                    let at = transforms.last().unwrap().transform_point(at);
                    if (0.0..size.width).contains(&at.x)
                        && (20.0..size.height - 20.0).contains(&at.y)
                    {
                        let color = [color.red, color.green, color.blue, color.alpha];
                        letters.push(Letter {
                            at,
                            kind: (glyph.id, color),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    letters
}
