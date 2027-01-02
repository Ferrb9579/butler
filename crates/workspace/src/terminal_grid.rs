//! Bounded terminal cell state, kept by Alacritty's terminal. Feed it raw PTY
//! output, not independently decoded strings: UTF-8 and control sequences can
//! span read boundaries.
pub use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};
use alacritty_terminal::{
    Term,
    event::VoidListener,
    grid::{Dimensions, Scroll},
    index::{Column, Line},
    term::{Config, Osc52, TermMode, cell},
    vte::ansi::{self, Processor, Timeout},
};
use std::{io, ops::Range, time::Duration};

pub const MAX_ROWS: u16 = 240;
pub const MAX_COLS: u16 = 480;
pub const SCROLLBACK_ROWS: usize = 1_000;
/// More marks than this on one letter are not handed out. No language has as
/// many, and a file that is no text can have thousands.
const MAX_MARKS: usize = 8;

/// Programs can ask that an update is shown only once it is whole. That would
/// take a clock here, and what is painted each frame is whole enough.
#[derive(Default)]
struct AtOnce;

impl Timeout for AtOnce {
    fn set_timeout(&mut self, _: Duration) {}
    fn clear_timeout(&mut self) {}
    fn pending_timeout(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy)]
struct Size {
    rows: u16,
    cols: u16,
}

impl Size {
    fn new(rows: u16, cols: u16) -> io::Result<Self> {
        if (1..=MAX_ROWS).contains(&rows) && (1..=MAX_COLS).contains(&cols) {
            Ok(Self { rows, cols })
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Terminal viewport exceeds the supported cell dimensions",
            ))
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.rows.into()
    }

    /// A wide letter has to fit, or Alacritty writes beside the row.
    fn columns(&self) -> usize {
        self.cols.max(2).into()
    }
}

pub struct TerminalGrid {
    // No listener: nothing in the output reaches the shell, the clipboard,
    // the window's title, or the speaker.
    term: Term<VoidListener>,
    parser: Processor<AtOnce>,
    size: Size,
}

impl TerminalGrid {
    pub fn new(rows: u16, cols: u16) -> io::Result<Self> {
        let size = Size::new(rows, cols)?;
        let config = Config {
            scrolling_history: SCROLLBACK_ROWS,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        Ok(Self {
            term: Term::new(config, &size, VoidListener),
            parser: Processor::new(),
            size,
        })
    }

    /// Pure display processing: no callbacks to the shell, OS clipboard,
    /// hyperlinks, audio, or host control from output escape sequences.
    pub fn push(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.stay_in_history();
    }

    /// When rows above go away, Alacritty can go on pointing at where they
    /// were.
    fn stay_in_history(&mut self) {
        if self.term.grid().display_offset() > self.term.history_size() {
            self.term.scroll_display(Scroll::Top);
        }
    }

    /// Long lines wrap anew, and whoever reads further up stays there.
    pub fn resize(&mut self, rows: u16, cols: u16) -> io::Result<()> {
        self.size = Size::new(rows, cols)?;
        self.term.resize(self.size);
        self.stay_in_history();
        Ok(())
    }

    pub fn scrollback(&mut self, rows_from_bottom: usize) {
        let now = self.term.grid().display_offset();
        let wanted = rows_from_bottom.min(self.term.history_size());
        // Both are at most `SCROLLBACK_ROWS`.
        let by = wanted as i32 - now as i32;
        self.term.scroll_display(Scroll::Delta(by));
    }

    /// A borrowed grid avoids an allocation for every cell on each PTY
    /// read. The controller can paint the latest screen once per frame.
    pub fn screen(&self) -> Screen<'_> {
        Screen {
            term: &self.term,
            size: self.size,
        }
    }
}

/// What a terminal shows, at the place that it is scrolled to.
#[derive(Clone, Copy)]
pub struct Screen<'grid> {
    term: &'grid Term<VoidListener>,
    size: Size,
}

impl<'grid> Screen<'grid> {
    /// Rows and columns.
    pub fn size(self) -> (u16, u16) {
        (self.size.rows, self.size.cols)
    }

    fn has(self, mode: TermMode) -> bool {
        self.term.mode().intersects(mode)
    }

    /// How many rows there are above the newest ones.
    pub fn scrollback_len(self) -> usize {
        self.term.history_size()
    }

    /// How many rows further up it is scrolled.
    pub fn scrollback(self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn alternate_screen(self) -> bool {
        self.has(TermMode::ALT_SCREEN)
    }

    pub fn application_cursor(self) -> bool {
        self.has(TermMode::APP_CURSOR)
    }

    pub fn application_keypad(self) -> bool {
        self.has(TermMode::APP_KEYPAD)
    }

    pub fn bracketed_paste(self) -> bool {
        self.has(TermMode::BRACKETED_PASTE)
    }

    /// Whether a program wants to hear of the mouse itself.
    pub fn mouse_reporting(self) -> bool {
        self.has(TermMode::MOUSE_MODE)
    }

    pub fn hide_cursor(self) -> bool {
        !self.has(TermMode::SHOW_CURSOR)
    }

    pub fn cursor_style(self) -> CursorStyle {
        self.term.cursor_style()
    }

    /// Row and column among the newest rows.
    pub fn cursor_position(self) -> (u16, u16) {
        let point = self.term.grid().cursor.point;
        let row = u16::try_from(point.line.0).unwrap_or(0);
        let col = u16::try_from(point.column.0).unwrap_or(u16::MAX);
        (row, col.min(self.size.cols - 1))
    }

    pub fn row(self, row: u16) -> Option<Row<'grid>> {
        (row < self.size.rows).then(|| {
            let line = Line(i32::from(row)) - self.scrollback();
            Row(&self.term.grid()[line][..Column(self.size.cols.into())])
        })
    }

    pub fn cell(self, row: u16, col: u16) -> Option<Cell<'grid>> {
        self.row(row)?.cell(col)
    }

    /// The text in view.
    pub fn contents(self) -> String {
        let top = -(self.scrollback() as i32);
        self.text_of(top..top + i32::from(self.size.rows))
    }

    /// All there is, oldest first.
    pub fn text(self) -> String {
        let top = -(self.scrollback_len() as i32);
        self.text_of(top..self.size.rows.into())
    }

    /// Without the ends that are empty. A line that wrapped is one line.
    fn text_of(self, lines: Range<i32>) -> String {
        let mut text = String::new();
        for line in lines {
            let row = Row(&self.term.grid()[Line(line)][..]);
            let start = text.len();
            for cell in row.cells() {
                cell.write_to(&mut text);
            }
            if !row.is_wrapped() {
                let end = text[start..].trim_end_matches(' ').len();
                text.truncate(start + end);
                text.push('\n');
            }
        }
        text.truncate(text.trim_end().len());
        text
    }
}

#[derive(Clone, Copy)]
pub struct Row<'grid>(&'grid [cell::Cell]);

impl<'grid> Row<'grid> {
    pub fn cell(self, col: u16) -> Option<Cell<'grid>> {
        self.0.get(usize::from(col)).map(Cell)
    }

    fn cells(self) -> impl DoubleEndedIterator<Item = Cell<'grid>> + ExactSizeIterator {
        self.0.iter().map(Cell)
    }

    /// Whether its last word goes on in the next row.
    fn is_wrapped(self) -> bool {
        let last = self.0.last();
        last.is_some_and(|cell| cell.flags.contains(cell::Flags::WRAPLINE))
    }

    /// The columns up to the last one that has anything to paint over the
    /// background.
    pub fn filled(self) -> u16 {
        let filled = self.cells().rposition(|cell| !cell.is_blank());
        filled.map_or(0, |last| last as u16 + 1)
    }
}

/// A color as a program asked for it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Color {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl From<ansi::Color> for Color {
    fn from(color: ansi::Color) -> Self {
        match color {
            ansi::Color::Spec(ansi::Rgb { r, g, b }) => Self::Rgb(r, g, b),
            ansi::Color::Indexed(index) => Self::Indexed(index),
            // After the first sixteen come names for the default colors.
            ansi::Color::Named(name) => match u8::try_from(name as usize) {
                Ok(index @ 0..16) => Self::Indexed(index),
                _ => Self::Default,
            },
        }
    }
}

#[derive(Clone, Copy)]
pub struct Cell<'grid>(&'grid cell::Cell);

impl Cell<'_> {
    fn has(self, flags: cell::Flags) -> bool {
        self.0.flags.intersects(flags)
    }

    pub fn letter(self) -> char {
        // A tab leaves its sign, for those who copy it.
        if self.0.c == '\t' { ' ' } else { self.0.c }
    }

    /// The letter with its marks. The second half of a wide one has none.
    pub fn write_to(self, text: &mut String) {
        if self.is_wide_continuation() {
            return;
        }
        text.push(self.letter());
        if let Some(marks) = self.0.zerowidth() {
            text.extend(marks.iter().take(MAX_MARKS));
        }
    }

    pub fn contents(self) -> String {
        let mut text = String::new();
        self.write_to(&mut text);
        text
    }

    /// Nothing but background.
    pub fn is_blank(self) -> bool {
        self.letter() == ' ' && self.0.zerowidth().is_none() && !self.underline()
    }

    pub fn is_wide(self) -> bool {
        self.has(cell::Flags::WIDE_CHAR)
    }

    pub fn is_wide_continuation(self) -> bool {
        self.has(cell::Flags::WIDE_CHAR_SPACER | cell::Flags::LEADING_WIDE_CHAR_SPACER)
    }

    pub fn fgcolor(self) -> Color {
        self.0.fg.into()
    }

    pub fn bgcolor(self) -> Color {
        self.0.bg.into()
    }

    pub fn bold(self) -> bool {
        self.has(cell::Flags::BOLD)
    }

    pub fn italic(self) -> bool {
        self.has(cell::Flags::ITALIC)
    }

    pub fn underline(self) -> bool {
        self.has(cell::Flags::ALL_UNDERLINES)
    }

    pub fn inverse(self) -> bool {
        self.has(cell::Flags::INVERSE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_unicode_and_color_stream_matches_whole_input() {
        let message = "\x1b[31mA界\x1b[0m\r\nCafe\u{0301}!\x1b[?25l";
        let mut whole = TerminalGrid::new(4, 12).unwrap();
        whole.push(message.as_bytes());
        let mut fragmented = TerminalGrid::new(4, 12).unwrap();
        for byte in message.as_bytes() {
            fragmented.push(std::slice::from_ref(byte));
        }
        let (a, b) = (whole.screen(), fragmented.screen());
        assert_eq!(a.contents(), b.contents());
        assert_eq!(a.cursor_position(), b.cursor_position());
        let wide = b.cell(0, 1).unwrap();
        assert_eq!(wide.contents(), "界");
        assert_eq!(wide.fgcolor(), Color::Indexed(1));
        assert!(wide.is_wide());
        assert!(b.cell(0, 2).unwrap().is_wide_continuation());
        assert_eq!(b.cell(1, 3).unwrap().contents(), "e\u{0301}");
        assert!(b.hide_cursor());
    }

    #[test]
    fn alternate_screen_and_resize_use_real_terminal_state() {
        let mut grid = TerminalGrid::new(4, 12).unwrap();
        grid.push(b"normal");
        grid.push(b"\x1b[?1049h\x1b[2J\x1b[Halternate");
        assert!(grid.screen().alternate_screen());
        assert_eq!(grid.screen().contents(), "alternate");
        grid.push(b"\x1b[?1049l");
        assert!(!grid.screen().alternate_screen());
        assert_eq!(grid.screen().contents(), "normal");
        grid.resize(6, 18).unwrap();
        grid.push(b"\x1b[6;17HXY");
        assert_eq!(grid.screen().size(), (6, 18));
        assert_eq!(grid.screen().cell(5, 17).unwrap().contents(), "Y");
        assert!(grid.resize(0, 1).is_err());
        assert!(grid.resize(6, MAX_COLS + 1).is_err());
        assert_eq!(grid.screen().size(), (6, 18));
    }

    #[test]
    fn scrollback_is_clamped_and_osc_does_not_become_visible_text() {
        let mut grid = TerminalGrid::new(3, 20).unwrap();
        grid.push(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\x1b]52;c;dGVzdA==\x07");
        assert_eq!(grid.screen().contents(), "three\nfour\nfive");
        grid.scrollback(usize::MAX);
        assert_eq!(grid.screen().scrollback(), 2);
        assert_eq!(grid.screen().contents(), "one\ntwo\nthree");
        grid.scrollback(0);
        assert_eq!(grid.screen().contents(), "three\nfour\nfive");
    }
    #[test]
    fn shrinking_height_keeps_the_live_output_and_allows_growth_to_recover_rows() {
        let mut grid = TerminalGrid::new(5, 12).unwrap();
        grid.push(b"one\r\ntwo\r\nthree\r\nfour\r\nfive");
        assert_eq!(grid.screen().cursor_position(), (4, 4));
        grid.resize(3, 12).unwrap();
        assert_eq!(grid.screen().contents(), "three\nfour\nfive");
        assert_eq!(grid.screen().cursor_position(), (2, 4));
        grid.scrollback(usize::MAX);
        assert_eq!(grid.screen().contents(), "one\ntwo\nthree");
        grid.scrollback(0);
        grid.resize(5, 12).unwrap();
        assert_eq!(grid.screen().contents(), "one\ntwo\nthree\nfour\nfive");
    }
    #[test]
    fn streaming_more_rows_preserves_the_anchored_view_and_reports_actual_extent() {
        let mut grid = TerminalGrid::new(10, 25).unwrap();
        for row in 1..=90 {
            grid.push(format!("row {row:02}\r\n").as_bytes());
        }
        grid.scrollback(30);
        let original = grid.screen().contents();
        let length = grid.screen().scrollback_len();
        for row in 91..=102 {
            grid.push(format!("row {row:02}\r\n").as_bytes());
        }
        assert_eq!(grid.screen().scrollback_len(), length + 12);
        assert_eq!(grid.screen().scrollback(), 42);
        assert_eq!(grid.screen().contents(), original);
    }
    #[test]
    fn terminal_resize_keeps_a_historical_row_anchored_but_live_stays_live() {
        let mut grid = TerminalGrid::new(10, 26).unwrap();
        for row in 1..=90 {
            grid.push(format!("row {row:02}\r\n").as_bytes());
        }
        grid.scrollback(30);
        let first =
            |grid: &TerminalGrid| grid.screen().contents().lines().next().unwrap().to_owned();
        let anchor = first(&grid);
        grid.resize(6, 30).unwrap();
        assert_eq!(grid.screen().scrollback(), 34);
        assert_eq!(first(&grid), anchor);
        grid.resize(10, 30).unwrap();
        assert_eq!(grid.screen().scrollback(), 30);
        assert_eq!(first(&grid), anchor);
        grid.resize(10, 20).unwrap();
        assert_eq!(first(&grid), anchor);
        grid.scrollback(0);
        grid.resize(5, 20).unwrap();
        assert_eq!(grid.screen().scrollback(), 0);
        assert!(grid.screen().contents().contains("row 90"));
    }

    #[test]
    fn terminal_resize_clamps_anchor_when_oldest_rows_are_evicted() {
        let mut grid = TerminalGrid::new(10, 20).unwrap();
        for row in 1..=1030 {
            grid.push(format!("row {row:04}\r\n").as_bytes());
        }
        assert_eq!(grid.screen().scrollback_len(), SCROLLBACK_ROWS);
        grid.scrollback(usize::MAX);
        let first =
            |grid: &TerminalGrid| grid.screen().contents().lines().next().unwrap().to_owned();
        let original = first(&grid);
        grid.resize(6, 20).unwrap();
        assert_eq!(grid.screen().scrollback(), SCROLLBACK_ROWS);
        assert_ne!(first(&grid), original);
    }

    #[test]
    fn long_lines_wrap_anew_at_another_width() {
        let mut grid = TerminalGrid::new(4, 12).unwrap();
        grid.push(b"one two three four\r\n$ ");
        assert_eq!(grid.screen().row(1).unwrap().filled(), 6);
        // A line that wrapped is one line of text.
        assert_eq!(grid.screen().contents(), "one two three four\n$");
        grid.resize(4, 30).unwrap();
        assert!(grid.screen().row(0).unwrap().filled() == 18);
        assert_eq!(grid.screen().cursor_position(), (1, 2));
        grid.resize(4, 5).unwrap();
        assert_eq!(grid.screen().text(), "one two three four\n$");
    }

    #[test]
    fn a_cleared_screen_goes_to_the_rows_above_and_clear_empties_those_too() {
        let mut grid = TerminalGrid::new(3, 12).unwrap();
        grid.push(b"one\r\ntwo\x1b[H\x1b[2J");
        assert_eq!(grid.screen().contents(), "");
        assert_eq!(grid.screen().text(), "one\ntwo");
        grid.push(b"\x1b[3J");
        assert_eq!(grid.screen().scrollback_len(), 0);
        assert_eq!(grid.screen().text(), "");
    }

    #[test]
    fn an_update_that_never_ends_is_shown_all_the_same() {
        let mut grid = TerminalGrid::new(3, 12).unwrap();
        grid.push(b"\x1b[?2026hhalf");
        assert_eq!(grid.screen().contents(), "half");
    }

    #[test]
    fn tabs_and_marks_take_the_room_that_they_need() {
        let mut grid = TerminalGrid::new(3, 20).unwrap();
        grid.push(b"a\tb\r\n\x1b[4m  \x1b[24m  ");
        assert_eq!(grid.screen().contents(), "a       b");
        assert_eq!(grid.screen().row(1).unwrap().filled(), 2, "underlined");
        grid.push(format!("\r\ne{}", "\u{301}".repeat(5_000)).as_bytes());
        let letter = grid.screen().cell(2, 0).unwrap().contents();
        assert_eq!(letter.chars().count(), 1 + MAX_MARKS);
    }

    /// Whatever a program writes, and however small the terminal is.
    #[test]
    fn nothing_that_is_written_can_stop_it() {
        const WORDS: [&str; 24] = [
            "a",
            "界",
            "\u{301}",
            "\r",
            "\n",
            "\t",
            "\x08",
            "\x1b[",
            "\x1b]",
            "\x07",
            "\x1b",
            "\x1b[?1049h",
            "\x1b[?1049l",
            "\x1b[2J",
            "\x1b[3J",
            "\x1bc",
            "\x1b[?7l",
            "\x1b[?7h",
            "\x1b[4h",
            "\x1b[9;9H",
            "\x1b[2;3r",
            "99",
            ";",
            "L",
        ];
        let mut seed = 3_u64;
        let mut random = move |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        let mut grid = TerminalGrid::new(1, 1).unwrap();
        for _ in 0..40_000 {
            match random(40) {
                0 => {
                    let (rows, cols) = (random(6) as u16 + 1, random(9) as u16 + 1);
                    grid.resize(rows, cols).unwrap();
                    assert_eq!(grid.screen().size(), (rows, cols));
                }
                1 => grid.scrollback(random(30)),
                2 => grid.push(&[random(256) as u8]),
                _ => grid.push(WORDS[random(WORDS.len())].as_bytes()),
            }
            let screen = grid.screen();
            let ((rows, cols), (row, col)) = (screen.size(), screen.cursor_position());
            assert!(row < rows && col < cols);
            assert!(screen.scrollback() <= screen.scrollback_len());
            assert!(screen.cell(rows - 1, cols - 1).is_some() && screen.row(rows).is_none());
        }
        assert!(grid.screen().text().len() < 1_000_000);
    }
}
