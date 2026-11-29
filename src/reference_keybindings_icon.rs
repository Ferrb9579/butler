//! Lucide 0.564.0 file-json -> file-braces, from T3 Code's locked ISC package.
use incular::prelude::*;
use incular::rendering::{LineCap, LineJoin, Stroke};
use std::sync::OnceLock;

fn shape() -> Path {
    let mut b = Path::builder();
    b.move_to(Offset::new(6.000000, 22.000000));
    b.cubic_to(
        Offset::new(4.895431, 22.000000),
        Offset::new(4.000000, 21.104569),
        Offset::new(4.000000, 20.000000),
    );
    b.line_to(Offset::new(4.000000, 4.000000));
    b.cubic_to(
        Offset::new(4.000000, 2.895431),
        Offset::new(4.895431, 2.000000),
        Offset::new(6.000000, 2.000000),
    );
    b.line_to(Offset::new(14.000000, 2.000000));
    b.cubic_to(
        Offset::new(14.639365, 1.998964),
        Offset::new(15.252715, 2.253086),
        Offset::new(15.704000, 2.706000),
    );
    b.line_to(Offset::new(19.292000, 6.294000));
    b.cubic_to(
        Offset::new(19.746140, 6.745444),
        Offset::new(20.001040, 7.359653),
        Offset::new(20.000000, 8.000000),
    );
    b.line_to(Offset::new(20.000000, 20.000000));
    b.cubic_to(
        Offset::new(20.000000, 21.104569),
        Offset::new(19.104569, 22.000000),
        Offset::new(18.000000, 22.000000),
    );
    b.line_to(Offset::new(6.000000, 22.000000));
    b.close();
    b.move_to(Offset::new(14.000000, 2.000000));
    b.line_to(Offset::new(14.000000, 7.000000));
    b.cubic_to(
        Offset::new(14.000000, 7.552285),
        Offset::new(14.447715, 8.000000),
        Offset::new(15.000000, 8.000000),
    );
    b.line_to(Offset::new(20.000000, 8.000000));
    b.move_to(Offset::new(10.000000, 12.000000));
    b.cubic_to(
        Offset::new(9.447715, 12.000000),
        Offset::new(9.000000, 12.447715),
        Offset::new(9.000000, 13.000000),
    );
    b.line_to(Offset::new(9.000000, 14.000000));
    b.cubic_to(
        Offset::new(9.000000, 14.552285),
        Offset::new(8.552285, 15.000000),
        Offset::new(8.000000, 15.000000),
    );
    b.cubic_to(
        Offset::new(8.552285, 15.000000),
        Offset::new(9.000000, 15.447715),
        Offset::new(9.000000, 16.000000),
    );
    b.line_to(Offset::new(9.000000, 17.000000));
    b.cubic_to(
        Offset::new(9.000000, 17.552285),
        Offset::new(9.447715, 18.000000),
        Offset::new(10.000000, 18.000000),
    );
    b.move_to(Offset::new(14.000000, 18.000000));
    b.cubic_to(
        Offset::new(14.552285, 18.000000),
        Offset::new(15.000000, 17.552285),
        Offset::new(15.000000, 17.000000),
    );
    b.line_to(Offset::new(15.000000, 16.000000));
    b.cubic_to(
        Offset::new(15.000000, 15.447715),
        Offset::new(15.447715, 15.000000),
        Offset::new(16.000000, 15.000000),
    );
    b.cubic_to(
        Offset::new(15.447715, 15.000000),
        Offset::new(15.000000, 14.552285),
        Offset::new(15.000000, 14.000000),
    );
    b.line_to(Offset::new(15.000000, 13.000000));
    b.cubic_to(
        Offset::new(15.000000, 12.447715),
        Offset::new(14.552285, 12.000000),
        Offset::new(14.000000, 12.000000),
    );
    b.build()
}

pub(super) fn file_json(color: Color) -> Widget {
    static PATH: OnceLock<Path> = OnceLock::new();
    Icon::new(PATH.get_or_init(shape).clone())
        .view_box(Rect::from_origin_size(Offset::ZERO, Size::new(24.0, 24.0)))
        .size(16.0)
        .brush(color)
        .stroke(Stroke {
            width: 1.75,
            cap: LineCap::Round,
            join: LineJoin::Round,
            ..Stroke::default()
        })
        .into()
}
