//! Source-derived components for the native diff pane. All data passed here
//! has already been read from the selected immutable Git commit.
use crate::empty_workspace::{INK, MUTED, WHITE};
use crate::settings_icons::icon;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::diff_metadata::DiffFileStat;
use butler::review_patch::{Hunk, LineKind};
use incular::prelude::*;

const FILE_HEADER_HEIGHT: f32 = 32.0;
const LINE_HEIGHT: f32 = 20.0;
const CODE_SIZE: f32 = 13.0;
const MONO_CELL_WIDTH: f32 = CODE_SIZE * 0.6;
const ADDITIONS: Color = Color::rgba(4, 120, 87, 255);
const DELETIONS: Color = Color::rgba(185, 28, 28, 255);

pub fn file_header(
    file: &DiffFileStat<'_>,
    expanded: bool,
    on_toggle: impl Fn() + 'static,
    on_open: impl Fn() + 'static,
) -> Widget {
    let file_name = String::from_utf8_lossy(file.path);
    let fold = Button::with_child(
        if expanded {
            "Collapse diff"
        } else {
            "Expand diff"
        },
        icon(
            if expanded {
                "chevron-down"
            } else {
                "chevron-right"
            },
            10.0,
            MUTED,
        ),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .fixed_size(Size::new(20.0, 20.0))
            .padding(EdgeInsets::ZERO),
    )
    .on_click(on_toggle);
    let path = Text::new(file_name.as_ref())
        .style(
            crate::typography::interface()
                .font_size(12.0)
                .line_height_absolute(16.0)
                .color(INK),
        )
        .soft_wrap(false)
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis);
    let open = Button::with_child(format!("Open {}", file_name), path.into())
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(FILE_HEADER_HEIGHT)
                .padding(EdgeInsets::ZERO)
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(on_open);
    let count = |text: String, color| {
        Text::new(text)
            .style(code(color).font_size(11.0).line_height_absolute(11.0))
            .max_lines(Some(1))
            .into()
    };
    Container::new()
        .height(FILE_HEADER_HEIGHT)
        .color(WHITE)
        .padding(EdgeInsets::only(8.0, 0.0, 12.0, 0.0))
        .child(
            Row::new(vec![
                fold.into(),
                icon("file-diff", 20.0, MUTED),
                Expanded::new(open).into(),
                count(format!("+{}", file.additions), ADDITIONS),
                count(format!("-{}", file.deletions), DELETIONS),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

/// The reference's unified layout paints only one line number: the old
/// number for a deletion, otherwise the new number. The alternate number
/// remains route data, not a second visible gutter.
pub fn stacked_hunk(hunk: &Hunk<'_>, line_digits: u32, wrap: bool, palette: DiffPalette) -> Widget {
    let mut rows = Vec::with_capacity(hunk.lines.len());
    for line in &hunk.lines {
        rows.push(stacked_line(
            line.new.or(line.old),
            line.text,
            line.kind,
            line_digits,
            wrap,
            palette,
        ));
        if line.no_newline_at_end {
            rows.push(stacked_line(
                None,
                b"No newline at end of file",
                line.kind,
                line_digits,
                false,
                palette,
            ));
        }
    }
    Column::new(rows)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

#[derive(Clone, Copy)]
pub struct DiffPalette {
    pub surface: Color,
    pub text: Color,
    pub gutter_text: Color,
    pub addition: Color,
    pub deletion: Color,
}
fn code(color: Color) -> TextStyle {
    TextStyle::new()
        .font_family("Liberation Mono")
        .fallback_family(FontFamily::Monospace)
        .font_size(CODE_SIZE)
        .line_height_absolute(LINE_HEIGHT)
        .color(color)
}

fn mix(base: Color, weight: f32, overlay: Color) -> Color {
    let channel =
        |a: u8, b: u8| (f32::from(a) * weight + f32::from(b) * (1.0 - weight)).round() as u8;
    Color::rgba(
        channel(base.red, overlay.red),
        channel(base.green, overlay.green),
        channel(base.blue, overlay.blue),
        255,
    )
}

#[derive(Clone, Copy, PartialEq)]
struct Bar {
    fill: Color,
    striped: bool,
}

impl incular::widgets::CustomPainter for Bar {
    fn paint(&self, size: Size) -> incular::rendering::DisplayList {
        use incular::rendering::Canvas;
        let mut canvas = Canvas::default();
        if !size.width.is_finite()
            || !size.height.is_finite()
            || size.width <= 0.0
            || size.height <= 0.0
        {
            return canvas.finish();
        }
        if self.striped {
            let mut y = 0.0;
            while y < size.height {
                canvas.rect(
                    Rect::from_origin_size(
                        Offset::new(0.0, y),
                        Size::new(size.width, (size.height - y).min(1.0)),
                    ),
                    self.fill,
                );
                y += 2.0;
            }
        } else {
            canvas.rect(Rect::from_origin_size(Offset::ZERO, size), self.fill);
        }
        canvas.finish()
    }

    fn should_repaint(&self, old: &Self) -> bool {
        self != old
    }
}

fn stacked_line(
    number: Option<u64>,
    text: &[u8],
    kind: LineKind,
    digits: u32,
    wrap: bool,
    palette: DiffPalette,
) -> Widget {
    let (gutter, background, bar) = match kind {
        LineKind::Context => (palette.surface, palette.surface, None),
        LineKind::Addition => (
            mix(palette.surface, 0.35, palette.addition),
            mix(palette.surface, 0.50, palette.addition),
            Some(Bar {
                fill: palette.addition,
                striped: false,
            }),
        ),
        LineKind::Deletion => (
            mix(palette.surface, 0.35, palette.deletion),
            mix(palette.surface, 0.50, palette.deletion),
            Some(Bar {
                fill: palette.deletion,
                striped: true,
            }),
        ),
    };
    let width = (digits.max(1) + 3) as f32 * MONO_CELL_WIDTH;
    let number = Container::new()
        .width(width)
        .height(LINE_HEIGHT)
        .alignment(Alignment::CENTER_RIGHT)
        .padding(EdgeInsets::only(
            2.0 * MONO_CELL_WIDTH,
            0.0,
            MONO_CELL_WIDTH,
            0.0,
        ))
        .child(
            Text::new(number.map(|n| n.to_string()).unwrap_or_default())
                .style(code(palette.gutter_text))
                .max_lines(Some(1)),
        );
    let cells = Row::new(vec![
        Widget::from(number),
        Expanded::new(
            Text::new(String::from_utf8_lossy(text).as_ref())
                .style(code(palette.text))
                .soft_wrap(wrap)
                .max_lines(if wrap { None } else { Some(1) }),
        )
        .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Start);
    let mut layers = Vec::<Widget>::from([
        Positioned::new(
            Container::new().color(if bar.is_some_and(|bar| bar.striped) {
                background
            } else {
                gutter
            }),
        )
        .left(0.0)
        .top(0.0)
        .bottom(0.0)
        .width(4.0)
        .into(),
        Positioned::new(Container::new().color(gutter))
            .left(4.0)
            .top(0.0)
            .bottom(0.0)
            .width(width - 4.0)
            .into(),
        cells.into(),
    ]);
    if let Some(bar) = bar {
        layers.push(
            Positioned::new(incular::widgets::CustomPaint::from_painter(Size::ZERO, bar))
                .left(0.0)
                .top(0.0)
                .bottom(0.0)
                .width(4.0)
                .into(),
        );
    }
    ConstrainedBox::new(
        Constraints::new(0.0, f32::INFINITY, LINE_HEIGHT, f32::INFINITY),
        Container::new().color(background).child(Stack::new(layers)),
    )
    .into()
}
