//! An agent's words, laid out for a narrow screen: wide code and tables
//! scroll sideways in place.

use crate::{
    look::{Look, stack},
    phone::Phone,
};
use butler_markdown::{Align as Side, Block, ListItem, Span, parse, plain_text};
use incular::{
    material::Icons,
    prelude::*,
    text::{InlineSpan, TextSpanGesture, TextSpanGestureKind},
    widgets::{Table, TableBorder, TableColumnWidth},
};

const TEXT: f32 = 16.0;

pub fn view(look: &Look, phone: &Phone, source: &str) -> Widget {
    flow(look, phone, &parse(source))
}

fn flow(look: &Look, phone: &Phone, blocks: &[Block]) -> Widget {
    stack(blocks.iter().map(|one| block(look, phone, one)), 12.0)
}

fn block(look: &Look, phone: &Phone, block: &Block) -> Widget {
    match block {
        Block::Paragraph(spans) => prose(look, spans, TEXT, FontWeight::W400),
        Block::Heading { level, spans } => {
            let size = match level {
                1 => 22.0,
                2 => 20.0,
                3 => 18.0,
                _ => TEXT,
            };
            let text = prose(look, spans, size, FontWeight::W600);
            Padding::new(EdgeInsets::only(0.0, 4.0, 0.0, 0.0), text).into()
        }
        Block::List { start, items } => list(look, phone, *start, items),
        Block::Quote { blocks, .. } => Container::new()
            .padding(EdgeInsets::only(12.0, 0.0, 0.0, 0.0))
            .decoration(
                BoxDecoration::new().directional_border(BorderDirectional::only(
                    BorderSide::NONE,
                    BorderSide::solid(look.colors.outline_variant, 3.0),
                    BorderSide::NONE,
                    BorderSide::NONE,
                )),
            )
            .child(flow(look, phone, blocks))
            .into(),
        Block::Code { language, text } => code(look, phone, language, text),
        Block::Table {
            align,
            header,
            rows,
        } => table(look, align, header, rows),
        Block::Rule => Container::new()
            .height(1.0)
            .color(look.colors.outline_variant)
            .into(),
    }
}

/// Only web and mail addresses leave the app; a reply can contain anything.
fn external(link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.into())
}

fn open(url: &str) {
    #[cfg(target_os = "android")]
    let opened = webbrowser::open(url).is_ok();
    #[cfg(not(target_os = "android"))]
    let opened = open::that_detached(url).is_ok();
    if !opened {
        crate::phone::here(|phone| phone.say("No app could open that link."));
    }
}

fn prose(look: &Look, spans: &[Span], size: f32, weight: FontWeight) -> Widget {
    let base = look.style(size, weight, look.colors.on_surface);
    let children: Vec<InlineSpan> = spans
        .iter()
        .map(|span| {
            let mut style = TextStyle::new();
            if span.style.strong {
                style = style.font_weight(FontWeight::W700);
            }
            if span.style.emphasis {
                style = style.font_style(FontStyle::Italic);
            }
            if span.style.struck {
                style = style.decoration(TextDecoration::LINE_THROUGH);
            }
            if span.style.code {
                style = style
                    .family(crate::look::code_font())
                    .fallback_family(FontFamily::Monospace)
                    .font_size(size * 0.9)
                    .background_color(look.colors.surface_container_high);
            }
            let target = span.link.as_deref().and_then(external);
            if target.is_some() {
                style = style
                    .color(look.colors.primary)
                    .decoration(TextDecoration::UNDERLINE);
            }
            let piece = TextSpan::new(&span.text).style(style);
            match target {
                Some(url) => piece
                    .recognizer(TextSpanGesture::new(TextSpanGestureKind::Tap, move || {
                        open(&url);
                    }))
                    .into(),
                None => piece.into(),
            }
        })
        .collect();
    Text::rich(TextSpan::empty().children(children))
        .style(base)
        .into()
}

fn list(look: &Look, phone: &Phone, start: Option<u64>, items: &[ListItem]) -> Widget {
    let digits = start.map_or(0, |start| (start + items.len() as u64).to_string().len());
    let gutter = if start.is_some() {
        14.0 + 9.0 * digits as f32
    } else {
        20.0
    };
    let rows = items.iter().enumerate().map(|(index, item)| {
        let muted = look.colors.on_surface_variant;
        let mark: Widget = match (item.checked, start) {
            (Some(done), _) => {
                let (icon, color) = if done {
                    (Icons::CHECK_BOX, look.colors.primary)
                } else {
                    (Icons::CHECK_BOX_OUTLINE_BLANK, muted)
                };
                Padding::new(
                    EdgeInsets::only(0.0, 3.0, 0.0, 0.0),
                    look.icon(icon, 17.0, color),
                )
                .into()
            }
            (None, Some(start)) => Text::new(format!("{}.", start + index as u64))
                .style(look.style(TEXT, FontWeight::W400, muted))
                .into(),
            (None, None) => Text::new("•")
                .style(look.style(TEXT, FontWeight::W400, muted))
                .into(),
        };
        let gutter = if item.checked.is_some() { 26.0 } else { gutter };
        Row::new([
            SizedBox::new().width(gutter).child(mark).into(),
            Widget::from(Expanded::new(flow(look, phone, &item.blocks))),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into()
    });
    stack(rows, 6.0)
}

/// Scrolls sideways on its own.
pub fn sideways(child: impl Into<Widget>) -> Widget {
    SingleChildScrollView::new(child)
        .scroll_direction(Axis::Horizontal)
        .into()
}

fn code(look: &Look, phone: &Phone, language: &str, text: &str) -> Widget {
    let label = if language.is_empty() {
        "Code"
    } else {
        language
    };
    let (copier, copied) = (phone.clone(), text.to_owned());
    let head = Row::new([
        Expanded::new(look.muted(label)).into(),
        Widget::from(
            incular::material::IconButton::new(look.icon(
                Icons::CONTENT_COPY,
                18.0,
                look.colors.on_surface_variant,
            ))
            .tooltip("Copy code")
            .on_click(move || copier.copy(copied.clone())),
        ),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Center);
    Container::new()
        .decoration(
            BoxDecoration::new()
                .color(look.colors.surface_container)
                .border_radius(BorderRadius::circular(12.0)),
        )
        .child(stack(
            [
                Padding::new(EdgeInsets::only(14.0, 0.0, 2.0, 0.0), head).into(),
                sideways(Padding::new(
                    EdgeInsets::only(14.0, 0.0, 14.0, 14.0),
                    Text::new(text).style(look.mono(13.5)).soft_wrap(false),
                )),
            ],
            0.0,
        ))
        .into()
}

fn table(look: &Look, align: &[Side], header: &[Vec<Span>], rows: &[Vec<Vec<Span>>]) -> Widget {
    let columns = header.len();
    if columns == 0 {
        return SizedBox::shrink().into();
    }
    let cell = |spans: &[Span], column: usize, weight| -> Widget {
        // A long cell wraps rather than making the table endless.
        let long = plain_text(spans).chars().count() > 32;
        let text = prose(look, spans, 14.0, weight);
        let text = if long {
            SizedBox::new().width(240.0).child(text).into()
        } else {
            text
        };
        let side = match align.get(column) {
            Some(Side::Center) => Alignment::CENTER,
            Some(Side::End) => Alignment::CENTER_RIGHT,
            _ => Alignment::CENTER_LEFT,
        };
        Padding::new(
            EdgeInsets::symmetric(12.0, 8.0),
            Align::new(side, text).width_factor(1.0).height_factor(1.0),
        )
        .into()
    };
    let mut cells: Vec<Widget> = Vec::new();
    for (column, spans) in header.iter().enumerate() {
        cells.push(cell(spans, column, FontWeight::W600));
    }
    for row in rows {
        for column in 0..columns {
            let spans = row.get(column).map_or(&[][..], Vec::as_slice);
            cells.push(cell(spans, column, FontWeight::W400));
        }
    }
    let table = Table::new(columns, cells)
        .default_column_width(TableColumnWidth::Intrinsic)
        .border(TableBorder::all(BorderSide::solid(
            look.colors.outline_variant,
            1.0,
        )));
    sideways(table)
}
