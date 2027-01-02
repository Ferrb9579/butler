//! Incular primitive viewport for a terminal cell grid, translated from
//! the pinned T3Code Ghostty terminal's geometry and theme defaults.
use incular::prelude::*;
use incular::{
    rendering::{Brush, Canvas, FillRule, Path},
    widgets::{CustomPaint, StackFit},
};
use std::{cell::RefCell, sync::Arc};

const PADDING: f32 = 4.0;
const LIGHT: [u32; 16] = [
    0x000000, 0xcd3131, 0x107c10, 0x949800, 0x0451a5, 0xbc05bc, 0x0598bc, 0x555555, 0x666666,
    0xcd3131, 0x14ce14, 0xb5ba00, 0x0451a5, 0xbc05bc, 0x0598bc, 0xa5a5a5,
];
const DARK: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666,
    0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xe5e5e5,
];

const fn rgb(hex: u32) -> Color {
    Color::rgba((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub background: Color,
    pub foreground: Color,
    pub cursor: Color,
}

impl Theme {
    pub const fn default_for(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                background: rgb(0),
                foreground: rgb(0xf5f5f5),
                cursor: rgb(0xb4cbff),
            }
        } else {
            Self {
                dark,
                background: rgb(0xfcfcfc),
                foreground: rgb(0x18181b),
                cursor: rgb(0x26384e),
            }
        }
    }

    fn color(self, value: vt100::Color, fallback: Color) -> Color {
        match value {
            vt100::Color::Default => fallback,
            vt100::Color::Rgb(r, g, b) => Color::rgba(r, g, b, 255),
            vt100::Color::Idx(index) if index < 16 => {
                rgb((if self.dark { DARK } else { LIGHT })[usize::from(index)])
            }
            vt100::Color::Idx(index) if index < 232 => {
                let index = index - 16;
                let component = |part| if part == 0 { 0 } else { 55 + 40 * part };
                Color::rgba(
                    component(index / 36),
                    component((index / 6) % 6),
                    component(index % 6),
                    255,
                )
            }
            vt100::Color::Idx(index) => {
                let gray = 8 + 10 * (index - 232);
                Color::rgba(gray, gray, gray, 255)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub font_size: f32,
    pub cell: Size,
}

impl Geometry {
    pub fn measure(requested_size: f32) -> Self {
        let font_size = if requested_size.is_finite() {
            requested_size.round().clamp(6.0, 32.0)
        } else {
            12.0
        };
        let width = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new("M").style(font(font_size, Color::BLACK, false, false)),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or(font_size * 0.6)
        .max(1.0);
        Self {
            font_size,
            cell: Size::new(width, (font_size * 1.35).round().max(1.0)),
        }
    }

    pub fn grid_size(self, viewport: Size) -> (u16, u16) {
        use butler_workspace::terminal_grid::{MAX_COLS, MAX_ROWS};
        let count = |pixels: f32, step: f32, limit: u16| {
            (((pixels - 2.0 * PADDING) / step).floor() as u16).clamp(1, limit)
        };
        (
            count(viewport.height, self.cell.height, MAX_ROWS),
            count(viewport.width, self.cell.width, MAX_COLS),
        )
    }

    fn origin_y(self, screen: &vt100::Screen, viewport_height: f32) -> f32 {
        if !viewport_height.is_finite() || screen.alternate_screen() || screen.scrollback_len() == 0
        {
            return PADDING;
        }
        let rows = f32::from(screen.size().0.get());
        let slack = viewport_height - 2.0 * PADDING - rows * self.cell.height;
        // The acknowledged PTY viewport can briefly lag behind the layout.
        // Until then keep overflow clipped; do not move the row origin up.
        PADDING + slack.max(0.0)
    }

    fn rect(self, origin_y: f32, row: u16, from: u16, to: u16) -> Rect {
        Rect::from_origin_size(
            Offset::new(
                PADDING + f32::from(from) * self.cell.width,
                origin_y + f32::from(row) * self.cell.height,
            ),
            Size::new(f32::from(to - from) * self.cell.width, self.cell.height),
        )
    }
}

thread_local! {
    static CHOSEN: RefCell<String> = RefCell::default();
}

/// The font for every terminal; empty for the usual ones.
pub fn choose_font(family: &str) {
    CHOSEN.with_borrow_mut(|chosen| {
        if chosen != family {
            family.clone_into(chosen);
        }
    });
}

fn font(size: f32, color: Color, bold: bool, italic: bool) -> TextStyle {
    let chosen = CHOSEN.with_borrow(String::clone);
    let first = if chosen.is_empty() {
        "SF Mono".into()
    } else {
        chosen
    };
    TextStyle::new()
        .font_family(first)
        .fallback_family(FontFamily::Named("SFMono-Regular".into()))
        .fallback_family(FontFamily::Named("Menlo".into()))
        .fallback_family(FontFamily::Named("Consolas".into()))
        .fallback_family(FontFamily::Named("Liberation Mono".into()))
        .fallback_family(FontFamily::Named("Symbols Nerd Font Mono".into()))
        .fallback_family(FontFamily::Named("Symbols Nerd Font".into()))
        .fallback_family(FontFamily::Named("JetBrainsMono Nerd Font".into()))
        .fallback_family(FontFamily::Named("JetBrainsMono NF".into()))
        .fallback_family(FontFamily::Named("FiraCode Nerd Font".into()))
        .fallback_family(FontFamily::Named("Hack Nerd Font".into()))
        .fallback_family(FontFamily::Named("MesloLGS NF".into()))
        .fallback_family(FontFamily::Named("CaskaydiaCove Nerd Font".into()))
        .fallback_family(FontFamily::Named("PowerlineSymbols".into()))
        .fallback_family(FontFamily::Monospace)
        .font_size(size)
        .font_weight(if bold {
            FontWeight::W700
        } else {
            FontWeight::W400
        })
        .font_style(if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        })
        .line_height_absolute((size * 1.35).round())
        // A theme's own spacing would push the letters out of their cells.
        .letter_spacing(0.0)
        .color(color)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ink {
    foreground: Color,
    background: Color,
    bold: bool,
    italic: bool,
    underline: bool,
}

fn ink(cell: &vt100::Cell, theme: Theme) -> Ink {
    let fg = theme.color(cell.fgcolor(), theme.foreground);
    let bg = theme.color(cell.bgcolor(), theme.background);
    let (foreground, background) = if cell.inverse() { (bg, fg) } else { (fg, bg) };
    Ink {
        foreground,
        background,
        bold: cell.bold(),
        italic: cell.italic(),
        underline: cell.underline(),
    }
}

/// What a layer of the grid is, which together with its place names it.
#[derive(Clone, Copy)]
enum Layer {
    Background,
    Text,
    Separator,
    Rule,
    Cursor,
    CursorText,
    CursorRule,
}

/// A layer that moved can later paint at its old place (INCULAR-GAPS.md,
/// IG-028), so each place gets a layer of its own instead.
fn positioned(child: impl Into<Widget>, bounds: Rect, layer: Layer, at: (u16, u16)) -> Widget {
    let key = (layer as u64) << 32 | u64::from(at.0) << 16 | u64::from(at.1);
    Widget::from(
        Positioned::new(child)
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .width(bounds.size.width)
            .height(bounds.size.height),
    )
    .with_key(ValueKey::new(key))
}

#[derive(Clone, Copy)]
enum Separator {
    TriangleRight,
    TriangleLeft,
    RoundRight,
    RoundLeft,
}

impl Separator {
    fn from_text(text: &str) -> Option<Self> {
        match text {
            "\u{e0b0}" => Some(Self::TriangleRight),
            "\u{e0b2}" => Some(Self::TriangleLeft),
            "\u{e0b4}" => Some(Self::RoundRight),
            "\u{e0b6}" => Some(Self::RoundLeft),
            _ => None,
        }
    }

    fn paint(self, size: Size, color: Color, seam: f32) -> Widget {
        let (w, h) = (size.width, size.height);
        let mid = h / 2.0;
        let (base, tip) = match self {
            Self::TriangleRight | Self::RoundRight => (0.0, w),
            Self::TriangleLeft | Self::RoundLeft => (w, 0.0),
        };
        let rounded = matches!(self, Self::RoundRight | Self::RoundLeft);
        let mut outline = Path::builder();
        outline.move_to(Offset::new(base, 0.0));
        if rounded {
            // Two quarter-ellipses from the cell edge to the midpoint and back.
            // Conic controls keep the path proportional at fractional cell sizes.
            let weight = std::f32::consts::FRAC_1_SQRT_2;
            outline.conic_to(Offset::new(tip, 0.0), Offset::new(tip, mid), weight);
            outline.conic_to(Offset::new(tip, h), Offset::new(base, h), weight);
        } else {
            outline
                .line_to(Offset::new(tip, mid))
                .line_to(Offset::new(base, h));
        }
        outline.close();
        let mut canvas = Canvas::default();
        canvas.fill_path(
            Arc::new(outline.build()),
            Brush::Solid(color),
            FillRule::NonZero,
        );
        if rounded && seam > 0.0 {
            // Reference normal-pass overlap is inward, not into the next cell.
            let seam = seam.min(w);
            let x = if base == 0.0 { 0.0 } else { w - seam };
            canvas.rect(
                Rect::from_origin_size(Offset::new(x, 0.0), Size::new(seam, h)),
                color,
            );
        }
        Widget::from(CustomPaint::new(size, canvas.finish())).exclude_semantics()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CursorShape {
    Outline,
    Block,
    Underline,
    Bar,
}

fn cursor_shape(style: vt100::CursorStyle, focused: bool) -> CursorShape {
    if !focused {
        return CursorShape::Outline;
    }
    match style {
        vt100::CursorStyle::BlinkUnderline | vt100::CursorStyle::SteadyUnderline => {
            CursorShape::Underline
        }
        vt100::CursorStyle::BlinkVerticalBar | vt100::CursorStyle::SteadyVerticalBar => {
            CursorShape::Bar
        }
        _ => CursorShape::Block,
    }
}

/// One mounted surface using low-level widgets, not a design-system terminal.
/// Scroll position and focus come from the owner. The model never executes
/// anything recorded in the grid.
pub fn viewport(
    screen: &vt100::Screen,
    geometry: Geometry,
    theme: Theme,
    cursor_on: bool,
    cursor_focused: bool,
    viewport_height: f32,
) -> Widget {
    let origin_y = geometry.origin_y(screen, viewport_height);
    let (rows, cols) = screen.size();
    let (rows, cols) = (rows.get(), cols.get());
    let mut layers = Vec::<Widget>::new();
    let paint_cell = |color| Container::new().color(color);
    for row in 0..rows {
        let mut col = 0;
        while col < cols {
            let Some(cell) = screen.cell(row, col) else {
                break;
            };
            let current = ink(cell, theme).background;
            let from = col;
            col += 1;
            while col < cols
                && screen
                    .cell(row, col)
                    .is_some_and(|next| ink(next, theme).background == current)
            {
                col += 1;
            }
            if current != theme.background {
                layers.push(positioned(
                    paint_cell(current),
                    geometry.rect(origin_y, row, from, col),
                    Layer::Background,
                    (row, from),
                ));
            }
        }
        col = 0;
        while col < cols {
            let Some(cell) = screen.cell(row, col) else {
                break;
            };
            if !cell.has_contents() {
                col += 1;
                continue;
            }
            let current = ink(cell, theme);
            if let Some(shape) = Separator::from_text(cell.contents()) {
                let bounds = geometry.rect(origin_y, row, col, col + 1);
                layers.push(positioned(
                    shape.paint(bounds.size, current.foreground, 1.0),
                    bounds,
                    Layer::Separator,
                    (row, col),
                ));
                if current.underline {
                    layers.push(positioned(
                        paint_cell(current.foreground),
                        Rect::from_origin_size(
                            bounds.origin + Offset::new(0.0, bounds.size.height - 2.0),
                            Size::new(bounds.size.width, 1.0),
                        ),
                        Layer::Rule,
                        (row, col),
                    ));
                }
                col += 1;
                continue;
            }
            let from = col;
            let mut text = String::new();
            let mut wide = cell.is_wide();
            while let Some(next) = screen.cell(row, col) {
                if !next.has_contents()
                    || ink(next, theme) != current
                    || Separator::from_text(next.contents()).is_some()
                    || (col > from && (wide || next.is_wide()))
                {
                    break;
                }
                text.push_str(next.contents());
                wide = next.is_wide();
                col = (col + if wide { 2 } else { 1 }).min(cols);
                if col == cols || wide {
                    break;
                }
            }
            let bounds = geometry.rect(origin_y, row, from, col);
            if !text.trim().is_empty() {
                layers.push(positioned(
                    // A row is read on its own, not run together with the next.
                    incular::widgets::Semantics::new(
                        Text::new(text)
                            .style(font(
                                geometry.font_size,
                                current.foreground,
                                current.bold,
                                current.italic,
                            ))
                            .align(if wide {
                                TextAlign::Center
                            } else {
                                TextAlign::Start
                            })
                            // A font without this weight can be wider than its cells,
                            // and text that may not wrap has no middle to be in.
                            .soft_wrap(wide)
                            .max_lines(Some(1))
                            .overflow(TextOverflow::Clip),
                    )
                    .container(true),
                    bounds,
                    Layer::Text,
                    (row, from),
                ));
            }
            if current.underline {
                let rule = Rect::from_origin_size(
                    bounds.origin + Offset::new(0.0, bounds.size.height - 2.0),
                    Size::new(bounds.size.width, 1.0),
                );
                layers.push(positioned(
                    paint_cell(current.foreground),
                    rule,
                    Layer::Rule,
                    (row, from),
                ));
            }
        }
    }
    if cursor_on && !screen.hide_cursor() && screen.scrollback() == 0 {
        let (row, col) = screen.cursor_position();
        let col = col.min(cols.saturating_sub(1));
        let wide = screen.cell(row, col).is_some_and(vt100::Cell::is_wide);
        let cursor = geometry.rect(
            origin_y,
            row,
            col,
            (col + if wide { 2 } else { 1 }).min(cols),
        );
        let shape = cursor_shape(screen.cursor_style(), cursor_focused);
        match shape {
            CursorShape::Outline => layers.push(positioned(
                Container::new()
                    .decoration(BoxDecoration::new().border(Border::new(1.0, theme.cursor))),
                cursor,
                Layer::Cursor,
                (row, col),
            )),
            CursorShape::Bar => layers.push(positioned(
                paint_cell(theme.cursor),
                Rect::from_origin_size(cursor.origin, Size::new(2.0, cursor.size.height)),
                Layer::Cursor,
                (row, col),
            )),
            CursorShape::Underline => layers.push(positioned(
                paint_cell(theme.cursor),
                Rect::from_origin_size(
                    cursor.origin + Offset::new(0.0, cursor.size.height - 2.0),
                    Size::new(cursor.size.width, 2.0),
                ),
                Layer::Cursor,
                (row, col),
            )),
            CursorShape::Block => {
                layers.push(positioned(
                    paint_cell(theme.cursor),
                    cursor,
                    Layer::Cursor,
                    (row, col),
                ));
                if let Some(cell) = screen.cell(row, col).filter(|cell| cell.has_contents()) {
                    let current = ink(cell, theme);
                    if let Some(shape) = Separator::from_text(cell.contents()) {
                        layers.push(positioned(
                            shape.paint(cursor.size, theme.background, 0.0),
                            cursor,
                            Layer::CursorText,
                            (row, col),
                        ));
                    } else {
                        layers.push(positioned(
                            Text::new(cell.contents())
                                .style(font(
                                    geometry.font_size,
                                    theme.background,
                                    current.bold,
                                    current.italic,
                                ))
                                .align(if wide {
                                    TextAlign::Center
                                } else {
                                    TextAlign::Start
                                })
                                .max_lines(Some(1))
                                .overflow(TextOverflow::Clip),
                            cursor,
                            Layer::CursorText,
                            (row, col),
                        ));
                    }
                    if current.underline {
                        layers.push(positioned(
                            paint_cell(theme.background),
                            Rect::from_origin_size(
                                cursor.origin + Offset::new(0.0, cursor.size.height - 2.0),
                                Size::new(cursor.size.width, 1.0),
                            ),
                            Layer::CursorRule,
                            (row, col),
                        ));
                    }
                }
            }
        }
    }
    Container::new()
        .color(theme.background)
        .child(incular::widgets::Directionality::new(
            TextDirection::Ltr,
            Stack::new(layers).fit(StackFit::Expand),
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_retains_reference_named_colors_and_resolves_extended_cells() {
        let light = Theme::default_for(false);
        let dark = Theme::default_for(true);
        for (theme, expected) in [(light, rgb(0x107c10)), (dark, rgb(0x0dbc79))] {
            assert_eq!(
                theme.color(vt100::Color::Idx(2), theme.foreground),
                expected
            );
        }
        assert_eq!(
            dark.color(vt100::Color::Idx(196), dark.foreground),
            rgb(0xff0000)
        );
        assert_eq!(
            light.color(vt100::Color::Idx(255), light.background),
            rgb(0xeeeeee)
        );
        assert_eq!(
            light.color(vt100::Color::Rgb(12, 34, 56), light.foreground),
            rgb(0x0c2238)
        );
    }

    #[test]
    fn viewport_grid_uses_four_pixel_inset_and_measured_mono_width() {
        let geometry = Geometry::measure(13.0);
        assert_eq!(geometry.cell.height, 18.0);
        assert!(geometry.cell.width >= 6.0 && geometry.cell.width <= 10.0);
        let viewport = Size::new(8.01 + 20.0 * geometry.cell.width, 80.0);
        assert_eq!(geometry.grid_size(viewport), (4, 20));
        assert_eq!(
            geometry.rect(PADDING, 0, 0, 1).origin,
            Offset::new(4.0, 4.0)
        );
    }

    #[test]
    fn terminal_padding_anchors_only_a_primary_grid_with_history() {
        let geometry = Geometry::measure(13.0);
        let mut grid = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
        let full = 2.0 * PADDING + 4.0 * geometry.cell.height;
        let view_height = full + 5.0;
        grid.push(b"one\r\ntwo\r\nthree\r\nfour");
        assert_eq!(geometry.origin_y(grid.screen(), view_height), 4.0);
        grid.push(b"\r\nfive");
        assert_eq!(grid.screen().scrollback(), 0);
        assert_eq!(geometry.origin_y(grid.screen(), view_height), 9.0);
        assert_eq!(geometry.rect(9.0, 0, 0, 1).origin, Offset::new(4.0, 9.0));
        assert_eq!(geometry.origin_y(grid.screen(), full - 1.0), 4.0);
        grid.scrollback(1);
        assert_eq!(geometry.origin_y(grid.screen(), view_height), 9.0);
        grid.push(b"\x1b[?1049h");
        assert_eq!(geometry.origin_y(grid.screen(), view_height), 4.0);
        grid.push(b"\x1b[?1049l");
        assert_eq!(geometry.origin_y(grid.screen(), view_height), 9.0);
    }

    #[test]
    fn retained_history_moves_painted_background_text_and_cursor_together() {
        use incular::{
            rendering::{Brush, PaintCommand},
            widgets::internal::WidgetTree,
        };
        let geometry = Geometry::measure(13.0);
        let theme = Theme::default_for(false);
        let size = Size::new(220.0, 85.0);
        let mut fresh = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
        let mut with_history = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
        fresh.push(b"\x1b[31;44mX\x1b[0m");
        with_history.push(b"old\r\n\r\n\r\n\r\n\x1b[H\x1b[31;44mX\x1b[0m");

        let positions = |grid: &butler_workspace::terminal_grid::TerminalGrid| {
            let mut tree = WidgetTree::new();
            tree.mount(viewport(
                grid.screen(),
                geometry,
                theme,
                true,
                false,
                size.height,
            ))
            .unwrap();
            tree.layout(Constraints::tight(size)).unwrap();
            let mut transforms = vec![AffineTransform::IDENTITY];
            let (mut background, mut text, mut cursor) = (None, None, None);
            for command in tree.paint().expanded().commands() {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == rgb(0x0451a5) => {
                        background = Some(
                            transforms
                                .last()
                                .unwrap()
                                .transform_point(rrect.rect.origin)
                                .y,
                        );
                    }
                    PaintCommand::GlyphRun { run, color } if *color == rgb(0xcd3131) => {
                        text = Some(transforms.last().unwrap().transform_point(run.origin).y);
                    }
                    PaintCommand::Border { rrect, border } if border.color == theme.cursor => {
                        cursor = Some(
                            transforms
                                .last()
                                .unwrap()
                                .transform_point(rrect.rect.origin)
                                .y,
                        );
                    }
                    _ => {}
                }
            }
            [background.unwrap(), text.unwrap(), cursor.unwrap()]
        };
        let before = positions(&fresh);
        let after = positions(&with_history);
        for (a, b) in before.into_iter().zip(after) {
            assert!((b - a - 5.0).abs() < 0.01, "{a} -> {b}");
        }
    }

    #[test]
    fn ansi_cursor_shapes_paint_native_dimensions_without_changing_cell_layout() {
        use incular::{
            rendering::{Brush, PaintCommand},
            widgets::internal::WidgetTree,
        };
        let geometry = Geometry::measure(13.0);
        let theme = Theme::default_for(false);
        let size = Size::new(220.0, 85.0);
        let cell_size = geometry.rect(4.0, 0, 0, 1).size;
        let capture = |bytes: &[u8], focused| {
            let mut grid = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
            grid.push(bytes);
            let mut tree = WidgetTree::new();
            tree.mount(viewport(
                grid.screen(),
                geometry,
                theme,
                true,
                focused,
                size.height,
            ))
            .unwrap();
            tree.layout(Constraints::tight(size)).unwrap();
            let (mut blocks, mut outlines, mut inverted) = (Vec::new(), Vec::new(), false);
            for cmd in tree.paint().expanded().commands() {
                match cmd {
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == theme.cursor => blocks.push(rrect.rect.size),
                    PaintCommand::Border { rrect, border } if border.color == theme.cursor => {
                        outlines.push(rrect.rect.size)
                    }
                    PaintCommand::GlyphRun { color, .. } if *color == theme.background => {
                        inverted = true
                    }
                    _ => {}
                }
            }
            (blocks, outlines, inverted)
        };
        let block = b"X\x1b[1;1H\x1b[2 q";
        assert_eq!(capture(block, true), (vec![cell_size], vec![], true));
        for focused in [false, true] {
            assert_eq!(
                capture(b"X\x1b[1;1H\x1b[?25l", focused),
                (vec![], vec![], false)
            );
        }
        assert_eq!(
            capture(b"\x1b[6 q", false),
            (vec![], vec![cell_size], false)
        );
        assert_eq!(
            capture(b"\x1b[6 q", true),
            (vec![Size::new(2.0, cell_size.height)], vec![], false)
        );
        assert_eq!(
            capture(b"\x1b[4 q", true),
            (vec![Size::new(cell_size.width, 2.0)], vec![], false)
        );
    }

    #[test]
    fn terminal_wide_glyph_centers_without_shifting_the_next_cell_or_cursor_overlay() {
        use incular::{
            rendering::{Brush, PaintCommand},
            widgets::internal::WidgetTree,
        };
        let mut geometry = Geometry::measure(13.0);
        geometry.cell.width = 16.0; // leave measurable inset regardless of local font fallback
        let theme = Theme::default_for(false);
        let size = Size::new(360.0, 85.0);
        let capture = |position: u16| {
            let mut grid = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
            grid.push(format!("界\x1b[31mA\x1b[0m\x1b[1;{position}H\x1b[2 q").as_bytes());
            let mut tree = WidgetTree::new();
            tree.mount(viewport(
                grid.screen(),
                geometry,
                theme,
                true,
                true,
                size.height,
            ))
            .unwrap();
            tree.layout(Constraints::tight(size)).unwrap();
            let mut transforms = vec![AffineTransform::IDENTITY];
            let (mut wide, mut following, mut inverted, mut cursor) = (None, None, None, None);
            for command in tree.paint().expanded().commands() {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform))
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::GlyphRun { run, color } => {
                        let x = transforms
                            .last()
                            .unwrap()
                            .transform_point(run.origin + run.glyphs[0].offset)
                            .x;
                        if *color == theme.foreground {
                            wide = Some(x);
                        }
                        if *color == rgb(0xcd3131) {
                            following = Some(x);
                        }
                        if *color == theme.background {
                            inverted = Some(x);
                        }
                    }
                    PaintCommand::RRect {
                        rrect,
                        brush: Brush::Solid(color),
                    } if *color == theme.cursor => {
                        let x = transforms
                            .last()
                            .unwrap()
                            .transform_point(rrect.rect.origin)
                            .x;
                        cursor = Some((x, rrect.rect.size.width));
                    }
                    _ => {}
                }
            }
            (wide.unwrap(), following.unwrap(), inverted, cursor.unwrap())
        };
        let (wide_x, next_x, inverted_x, leading_cursor) = capture(1);
        assert!(
            wide_x > PADDING + 1.0 && wide_x < PADDING + 16.0,
            "{wide_x}"
        );
        assert_eq!(next_x, PADDING + 32.0);
        assert_eq!(inverted_x, Some(wide_x));
        assert_eq!(leading_cursor, (PADDING, 32.0));
        let (_, following_x, continuation_glyph, continuation_cursor) = capture(2);
        assert_eq!(following_x, next_x);
        assert_eq!(continuation_glyph, None);
        assert_eq!(continuation_cursor, (PADDING + 16.0, 16.0));
    }

    #[test]
    fn terminal_powerline_separators_paint_cell_edges_and_invert_under_the_block_cursor() {
        use incular::{rendering::PaintCommand, widgets::internal::WidgetTree};
        let mut geometry = Geometry::measure(13.0);
        geometry.cell = Size::new(10.0, 18.0);
        let theme = Theme::default_for(false);
        let input = "A\u{e0b0}\u{e0b2}\u{e0b4}\u{e0b6}\x1b[31mZ\x1b[0m\x1b[1;4H\x1b[2 q";
        let mut grid = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
        grid.push(input.as_bytes());
        let mut tree = WidgetTree::new();
        tree.mount(viewport(grid.screen(), geometry, theme, true, true, 85.0))
            .unwrap();
        tree.layout(Constraints::tight(Size::new(220.0, 85.0)))
            .unwrap();
        let mut transforms = vec![AffineTransform::IDENTITY];
        let mut paths = Vec::new();
        let mut seams = Vec::new();
        let mut following = None;
        for cmd in tree.paint().expanded().commands() {
            match cmd {
                PaintCommand::PushTransform { transform } => {
                    transforms.push(transforms.last().unwrap().then(*transform))
                }
                PaintCommand::PopTransform => {
                    transforms.pop();
                }
                PaintCommand::FillPath {
                    path,
                    brush: Brush::Solid(color),
                    ..
                } => {
                    let bounds = path.tight_bounds().unwrap();
                    assert_eq!(bounds, Rect::from_origin_size(Offset::ZERO, geometry.cell));
                    let x = transforms.last().unwrap().transform_point(bounds.origin).x;
                    let left_corner = path.contains_filled(Offset::new(1.0, 1.0));
                    let right_corner = path.contains_filled(Offset::new(9.0, 1.0));
                    paths.push((x, *color, left_corner, right_corner));
                }
                PaintCommand::Rect { rect, color }
                    if *color == theme.foreground && rect.size == Size::new(1.0, 18.0) =>
                {
                    seams.push(transforms.last().unwrap().transform_point(rect.origin).x);
                }
                PaintCommand::GlyphRun { run, color } if *color == rgb(0xcd3131) => {
                    following = Some(transforms.last().unwrap().transform_point(run.origin).x);
                }
                _ => {}
            }
        }
        assert_eq!(
            paths,
            [
                (14.0, theme.foreground, true, false),
                (24.0, theme.foreground, false, true),
                (34.0, theme.foreground, true, false),
                (44.0, theme.foreground, false, true),
                (34.0, theme.background, true, false),
            ]
        );
        assert_eq!(seams, [34.0, 53.0]);
        assert_eq!(following, Some(54.0));
    }

    #[test]
    fn a_line_that_gains_colors_paints_where_a_fresh_grid_would() {
        use incular::{rendering::PaintCommand, runtime::Runtime};
        use std::rc::Rc;
        let geometry = Geometry::measure(13.0);
        let theme = Theme::default_for(false);
        let size = Constraints::tight(Size::new(420.0, 90.0));
        let steps: Rc<Vec<butler_workspace::terminal_grid::TerminalGrid>> = {
            let mut sent = b"$ ".to_vec();
            let mut steps = Vec::new();
            for part in b"git status".iter().map(|byte| vec![*byte]).chain([
                b"\r\n".to_vec(),
                b" \x1b[31mM\x1b[m src/a.rs\r\n \x1b[31mM\x1b[m b.rs\r\n".to_vec(),
                b"$ ".to_vec(),
            ]) {
                sent.extend(part);
                let mut grid = butler_workspace::terminal_grid::TerminalGrid::new(4, 40).unwrap();
                grid.push(&sent);
                steps.push(grid);
            }
            Rc::new(steps)
        };
        let window = |step: Signal<usize>| {
            let steps = steps.clone();
            Runtime::new(
                Builder::new(move |_| {
                    viewport(
                        steps[step.get()].screen(),
                        geometry,
                        theme,
                        true,
                        true,
                        90.0,
                    )
                })
                .into(),
            )
            .unwrap()
        };
        let painted = |runtime: &mut Runtime| {
            let (display, _) = runtime.run_frame(size).unwrap();
            let mut transforms = vec![AffineTransform::IDENTITY];
            let mut found = Vec::new();
            for command in incular::rendering::expand_pictures(display.commands()) {
                match command {
                    PaintCommand::PushTransform { transform } => {
                        transforms.push(transforms.last().unwrap().then(*transform));
                    }
                    PaintCommand::PopTransform => {
                        transforms.pop();
                    }
                    PaintCommand::GlyphRun { run, color } => {
                        let at = transforms.last().unwrap().transform_point(run.origin);
                        found.push(format!("{:.1} {:.1} {color:?}", at.x, at.y));
                    }
                    _ => {}
                }
            }
            found
        };
        let step = Signal::new(0);
        let mut kept = window(step.clone());
        for index in 0..steps.len() {
            step.set(index);
            assert_eq!(
                painted(&mut kept),
                painted(&mut window(Signal::new(index))),
                "step {index}"
            );
        }
    }

    #[test]
    fn viewport_mounts_real_ansi_colors_text_and_cursor_in_incular() {
        use incular::{
            rendering::{Brush, PaintCommand},
            widgets::internal::WidgetTree,
        };
        let geometry = Geometry::measure(13.0);
        let theme = Theme::default_for(false);
        let mut grid = butler_workspace::terminal_grid::TerminalGrid::new(4, 20).unwrap();
        grid.push(b"\x1b[31;44;4mAB\x1b[0mC");
        let mut tree = WidgetTree::new();
        tree.mount(viewport(grid.screen(), geometry, theme, true, false, 90.0))
            .unwrap();
        tree.layout(Constraints::tight(Size::new(220.0, 90.0)))
            .unwrap();
        let display = tree.paint();
        let display = display.expanded();
        let commands = display.commands();
        assert!(commands.iter().any(|command| matches!(command, PaintCommand::GlyphRun { color, .. } if *color == rgb(0xcd3131))), "styled terminal text must paint");
        assert!(commands.iter().any(|command| matches!(command, PaintCommand::RRect { rrect, brush: Brush::Solid(color) } if *color == rgb(0x0451a5) && (rrect.rect.size.width - geometry.cell.width * 2.0).abs() < 0.01)), "two ANSI blue background cells coalesce");
        assert!(commands.iter().any(|command| matches!(command, PaintCommand::RRect { rrect, brush: Brush::Solid(color) } if *color == rgb(0xcd3131) && rrect.rect.size.height == 1.0)), "underline is separately painted");
        assert!(commands.iter().any(|command| matches!(command, PaintCommand::Border { rrect, border } if border.color == theme.cursor && rrect.rect.size == geometry.cell)), "cursor occupies one cell");
    }
}
