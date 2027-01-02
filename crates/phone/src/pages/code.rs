//! Lines of code, of a file or of what changed in one.

use crate::{
    look::{Look, code_font, line, named},
    phone::{Page, Phone},
    reading::{Code, CodeLine, Mark},
};
use incular::{
    material::{IconButton, Icons, SelectionArea},
    prelude::*,
    text::TextPainter,
    widgets::SelectionContainer,
};
use std::sync::Arc;

const SIZE: f32 = 12.5;
const HEIGHT: f32 = 19.0;
/// Before and after the line's number.
const EDGE: f32 = 10.0;

/// How wide every sign of the code font is.
fn cell(look: &Look) -> f32 {
    thread_local! {
        static WIDTH: std::cell::OnceCell<f32> = const { std::cell::OnceCell::new() };
    }
    WIDTH.with(|width| {
        *width.get_or_init(|| {
            TextPainter::compute_max_intrinsic_width(
                TextSpan::new("0").style(look.mono(SIZE)),
                TextDirection::Ltr,
                0.0,
                f32::INFINITY,
            )
            .unwrap_or(SIZE * 0.6)
        })
    })
}

/// The switch for long lines, for the bar over the code.
pub fn wrap_button(look: &Look, phone: &Phone) -> Widget {
    let wraps = phone.wraps();
    let color = if wraps {
        look.colors.primary
    } else {
        look.colors.on_surface_variant
    };
    let phone = phone.clone();
    named(
        IconButton::new(look.icon(Icons::WRAP_TEXT, 22.0, color))
            .on_click(move || phone.wrap(!wraps)),
        if wraps {
            "Keep long lines in one row"
        } else {
            "Wrap long lines"
        },
    )
}

/// `found` is the number of a line that was searched for. It is known where
/// that one is only while every line takes one row.
pub fn view(
    look: &Look,
    phone: &Phone,
    page: &Page,
    code: Arc<Code>,
    found: Option<usize>,
) -> Widget {
    let wraps = phone.wraps() && found.is_none();
    let at = code
        .lines
        .iter()
        .position(|line| found.is_some() && line.number == found.map(|it| it as u64));
    let start = at.map_or(0.0, |at| (at.saturating_sub(6) as f32) * HEIGHT);
    let scroll = phone.reading(page, start);
    let digits = code.widest_number().max(1).ilog10() + 1;
    let gutter = digits as f32 * cell(look) + 2.0 * EDGE;
    let count = code.lines.len();
    let needed = gutter + code.columns as f32 * cell(look) + 3.0 * EDGE;
    let look = look.clone();
    let rows = move |index: usize| row(&look, &code.lines[index], gutter, wraps, at == Some(index));
    let list = ListView::builder(count, rows)
        .controller(scroll)
        .padding(EdgeInsets::only(0.0, 4.0, 0.0, 32.0));
    if wraps {
        return SelectionArea::new(list).into();
    }
    let list = Widget::from(SelectionArea::new(list.item_extent(HEIGHT)));
    LayoutBuilder::new(move |_, constraints| {
        let room = constraints.biggest();
        SingleChildScrollView::new(
            SizedBox::new()
                .width(needed.max(room.width))
                .height(room.height)
                .child(list.clone()),
        )
        .scroll_direction(Axis::Horizontal)
        .into()
    })
    .into()
}

fn row(look: &Look, code: &CodeLine, gutter: f32, wraps: bool, found: bool) -> Widget {
    let muted = look.colors.on_surface_variant;
    if matches!(code.mark, Mark::Gap | Mark::Note) {
        let words = if code.mark == Mark::Gap {
            format!("⋯  {}", code.text)
        } else {
            code.text.clone()
        };
        let words = Text::new(words.trim_end()).style(mono(look).color(muted));
        return Container::new()
            .color(look.colors.surface_container)
            .padding(EdgeInsets::only(EDGE, 0.0, EDGE, 0.0))
            .child(SelectionContainer::disabled(line(words)))
            .into();
    }
    let (fill, sign, ink) = match code.mark {
        Mark::Added => (Some(look.added()), "+", look.green()),
        Mark::Removed => (Some(look.removed()), "-", look.colors.error),
        _ if found => (Some(look.colors.primary_container), "", muted),
        _ => (None, "", muted),
    };
    // Beside its color, a screen reader says what happened to the line.
    let number = code.number.map(|number| number.to_string());
    let number = Text::new(format!("{sign}{}", number.unwrap_or_default()))
        .style(mono(look).color(ink))
        .align(TextAlign::End);
    let spans = butler_code::cut(&code.text, &code.pieces).map(|(part, inks)| {
        let span = TextSpan::new(part);
        match inks {
            Some(inks) => span.style(TextStyle::new().color(look.code_ink(inks))),
            None => span,
        }
    });
    let text = Text::rich(TextSpan::empty().style(mono(look)).children(spans)).soft_wrap(wraps);
    let text = Widget::from(text);
    let row = Row::new([
        SizedBox::new()
            .width(gutter - EDGE)
            .child(SelectionContainer::disabled(number))
            .into(),
        if wraps {
            Expanded::new(text).into()
        } else {
            text
        },
    ])
    .spacing(EDGE)
    .cross_axis_alignment(CrossAxisAlignment::Start);
    let mut line = Container::new()
        .padding(EdgeInsets::only(
            0.0,
            0.0,
            if wraps { 6.0 } else { 0.0 },
            0.0,
        ))
        .child(row);
    if let Some(fill) = fill {
        line = line.color(fill);
    }
    line.into()
}

fn mono(look: &Look) -> TextStyle {
    TextStyle::new()
        .family(code_font())
        .fallback_family(FontFamily::Monospace)
        .font_size(SIZE)
        .line_height_absolute(HEIGHT)
        .color(look.colors.on_surface)
}
