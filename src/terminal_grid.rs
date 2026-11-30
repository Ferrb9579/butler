//! Bounded terminal cell state. Feed it raw PTY output, not independently
//! decoded strings: UTF-8 and control sequences can span read boundaries.
use std::{io, num::NonZeroU16};

pub const MAX_ROWS: u16 = 240;
pub const MAX_COLS: u16 = 480;
pub const SCROLLBACK_ROWS: usize = 1_000;

pub struct TerminalGrid {
    parser: vt100::Parser,
}

impl TerminalGrid {
    pub fn new(rows: u16, cols: u16) -> io::Result<Self> {
        let (rows, cols) = validate_size(rows, cols)?;
        Ok(Self {
            parser: vt100::Parser::new(rows, cols, SCROLLBACK_ROWS),
        })
    }

    /// Pure display processing: no callbacks to the shell, OS clipboard,
    /// hyperlinks, audio, or host control from output escape sequences.
    pub fn push(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) -> io::Result<()> {
        let (rows, cols) = validate_size(rows, cols)?;
        let screen = self.parser.screen_mut();
        let offset = screen.scrollback();
        let cursor_before = screen.cursor_position().0;
        screen.set_size(rows, cols);
        if offset > 0 {
            // vt100 pushes live rows into history when shrinking and pulls
            // them back when growing. The live cursor row moves by exactly
            // the number shifted, including when history is at capacity.
            // Offset zero is deliberately left following the live tail.
            let cursor_after = screen.cursor_position().0;
            let shifted =
                isize::try_from(cursor_before).unwrap() - isize::try_from(cursor_after).unwrap();
            screen.set_scrollback(offset.saturating_add_signed(shifted));
        }
        Ok(())
    }

    pub fn scrollback(&mut self, rows_from_bottom: usize) {
        self.parser.screen_mut().set_scrollback(rows_from_bottom);
    }

    /// A borrowed grid avoids an allocation for every cell on each PTY
    /// read. The controller can paint the latest screen once per frame.
    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }
}

fn validate_size(rows: u16, cols: u16) -> io::Result<(NonZeroU16, NonZeroU16)> {
    if (1..=MAX_ROWS).contains(&rows) && (1..=MAX_COLS).contains(&cols) {
        Ok((
            NonZeroU16::new(rows).unwrap(),
            NonZeroU16::new(cols).unwrap(),
        ))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Terminal viewport exceeds the supported cell dimensions",
        ))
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
        assert_eq!(a.contents_formatted(), b.contents_formatted());
        assert_eq!(a.cursor_position(), b.cursor_position());
        let wide = b.cell(0, 1).unwrap();
        assert_eq!(wide.contents(), "界");
        assert_eq!(wide.fgcolor(), vt100::Color::Idx(1));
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
        assert_eq!(
            grid.screen().size(),
            (NonZeroU16::new(6).unwrap(), NonZeroU16::new(18).unwrap())
        );
        assert_eq!(grid.screen().cell(5, 17).unwrap().contents(), "Y");
        assert!(grid.resize(0, 1).is_err());
        assert!(grid.resize(6, MAX_COLS + 1).is_err());
        assert_eq!(
            grid.screen().size(),
            (NonZeroU16::new(6).unwrap(), NonZeroU16::new(18).unwrap())
        );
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
}
