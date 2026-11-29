use incular::prelude::*;
use incular::rendering::{Brush, PaintCommand};

fn source() -> BoxDecoration {
    BoxDecoration::new()
        .color(Color::WHITE)
        .border(Border::new(1.0, Color::rgba(228, 228, 231, 255)))
        .border_radius(BorderRadius::circular(8.0))
}

#[test]
fn ordinary_opaque_border_keeps_the_nonempty_background() {
    let paint = source()
        .paint_background_for_direction(Size::new(320.0, 288.0), TextDirection::Ltr)
        .unwrap();
    assert!(paint.commands().iter().any(|draw| matches!(draw,
        PaintCommand::RRect {rrect, brush: Brush::Solid(color)}
         if *color == Color::WHITE && rrect.rect.size == Size::new(319.0, 287.0)
    )));
}

#[test]
#[ignore = "IG-021: opt in until Incular safely handles a border inset larger than the paint box"]
fn opaque_border_larger_than_the_background_does_not_panic() {
    for size in [Size::new(0.5, 0.5), Size::ZERO] {
        let _ = source().paint_background_for_direction(size, TextDirection::Ltr);
    }
}

#[test]
#[ignore = "IG-021: opt in until Incular preserves the source-derived Flutter rounded draw bounds"]
fn rounded_background_with_one_crossed_axis_retains_normalized_draw_bounds() {
    let paint = source()
        .paint_background_for_direction(Size::new(0.5, 8.0), TextDirection::Ltr)
        .expect("crossing one edge pair must not discard the rounded background draw");
    assert!(paint.commands().iter().any(|draw| matches!(draw,
        PaintCommand::RRect { rrect, brush: Brush::Solid(color) }
          if *color == Color::WHITE
          && rrect.rect.origin.x == 0.0 && rrect.rect.origin.y == 0.5
          && rrect.rect.size == Size::new(0.5, 7.0)
    )));
}
