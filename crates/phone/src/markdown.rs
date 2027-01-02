//! An agent's words, laid out for a narrow screen: wide code and tables
//! scroll sideways in place.

use crate::{
    look::{Look, named, stack},
    phone::Phone,
};
use butler_markdown::{Align as Side, Block, Growing, ListItem, Replies, Span, plain_text};
use incular::{
    material::{ColorScheme, Icons},
    prelude::*,
    text::{InlineSpan, TextSpanGesture, TextSpanGestureKind},
    widgets::{Table, TableBorder, TableColumnWidth},
};

use std::{cell::RefCell, mem::ManuallyDrop};

const TEXT: f32 = 16.0;

/// More messages than a phone shows at once.
const KEPT: usize = 24;
const GAP: f32 = 12.0;

/// What was shown before, and in which colors.
#[derive(Default)]
struct Shown {
    colors: Option<ColorScheme>,
    blocks: Growing<Widget>,
}

thread_local! {
    /// Never dropped: widgets need others of Incular's own values of this
    /// thread to go, and when the thread ends those may be gone already.
    static SHOWN: RefCell<ManuallyDrop<Replies<Shown>>> =
        const { RefCell::new(ManuallyDrop::new(Replies::new(KEPT))) };
}

/// A chat is built again with every few words of a reply. What was there
/// before keeps its widgets, so that only the new words are laid out.
pub fn view(look: &Look, phone: &Phone, source: &str) -> Widget {
    SHOWN.with_borrow_mut(|shown| {
        let known = shown.find(|known| known.blocks.grows_into(source));
        known.blocks.read(source);
        if known.colors.as_ref() != Some(&look.colors) {
            known.colors = Some(look.colors);
            known.blocks.forget();
        }
        let blocks = known
            .blocks
            .make(|blocks, at| block(look, phone, &blocks[at]));
        stack(blocks.iter().cloned(), GAP)
    })
}

fn flow(look: &Look, phone: &Phone, blocks: &[Block]) -> Widget {
    stack(blocks.iter().map(|one| block(look, phone, one)), GAP)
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
        named(
            incular::material::IconButton::new(look.icon(
                Icons::CONTENT_COPY,
                18.0,
                look.colors.on_surface_variant,
            ))
            .on_click(move || copier.copy(copied.clone())),
            "Copy code",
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        rc::Rc,
        time::{Duration, Instant},
    };

    /// Each of `steps` has a few more letters, and is one frame.
    fn write(source: &str, view: fn(&Look, &Phone, &str) -> Widget) -> Duration {
        let text = Signal::new(source.to_owned());
        let holder = Rc::new(RefCell::new(None::<Phone>));
        let (shown, phone) = (text.clone(), holder.clone());
        let mut app = Application::new(move |_| {
            let text = shown.get();
            let Some(phone) = &*phone.borrow() else {
                return SizedBox::shrink().into();
            };
            let look = Look::with(Brightness::Light);
            let reply = view(&look, phone, &text);
            let page = SingleChildScrollView::new(reply).reverse(true);
            Directionality::new(TextDirection::Ltr, page).into()
        })
        .expect("window");
        *holder.borrow_mut() = Some(Phone::open(app.tokio_handle(), app.dispatcher()));
        let window = app.primary_window();
        let mut times = Vec::new();
        for step in 0..60 {
            let began = Instant::now();
            text.set(format!("{source}{}", "more words ".repeat(step + 1)));
            app.process_runtime_work();
            let bounds = Constraints::tight(Size::new(412.0, 892.0));
            app.run_window_frame_at(window, bounds, began)
                .expect("frame");
            times.push(began.elapsed());
        }
        times.sort_unstable();
        times[times.len() / 2]
    }

    /// `cargo test --release -p butler-phone -- --ignored --nocapture speed_`
    #[test]
    #[ignore = "prints measurements"]
    fn speed_replies() {
        let part = "## Part\n\nI changed **two** files, and [the guide](https://example.com) says why.\n\n1. Read the list once.\n2. Keep what was read:\n   - by name\n\n```rust\nfn part(input: &str) -> usize {\n    input.len()\n}\n```\n\n| Step | Time |\n|---|---:|\n| after | 1 ms |\n\n";
        for parts in [10, 80, 400] {
            let source = part.repeat(parts);
            let all = |look: &Look, phone: &Phone, source: &str| {
                flow(look, phone, &butler_markdown::parse(source))
            };
            eprintln!(
                "PHONE reply of {} KB, a few more words: {:.1?}, or {:.1?} with all of it made again",
                source.len() / 1000,
                write(&source, view),
                write(&source, all),
            );
        }
    }
}
