//! What a test sees of a frame.
use incular::{
    core::Transform,
    prelude::*,
    rendering::{DisplayList, PaintCommand, expand_pictures},
};

/// Where every letter that can be seen is, and in which color.
pub fn letters(display: &DisplayList, size: Size) -> Vec<(i32, i32, u16, [u8; 4])> {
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
                        let place = |at: f32| (at * 4.0).round() as i32;
                        let color = [color.red, color.green, color.blue, color.alpha];
                        letters.push((place(at.y), place(at.x), glyph.id, color));
                    }
                }
            }
            _ => {}
        }
    }
    letters.sort_unstable();
    letters
}
