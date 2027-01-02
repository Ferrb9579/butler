//! Where the lines of a file stand, measured again only where it changed.

use super::{CARET_INSET, monospace};
use incular::{prelude::*, text::TextPainter};
use std::{fmt::Write, ops::Range, rc::Rc};

pub(super) struct GutterGeometry {
    pub starts: Vec<usize>,
    pub numbers: String,
    pub ranges: Vec<(f32, f32)>,
}

impl GutterGeometry {
    pub fn height(&self) -> f32 {
        self.ranges.last().map_or(0.0, |(top, size)| top + size)
    }

    pub fn line_at(&self, byte: usize) -> usize {
        self.starts.partition_point(|&start| start <= byte)
    }

    pub fn range(&self, one_based: usize) -> Option<(f32, f32)> {
        self.ranges.get(one_based.checked_sub(1)?).copied()
    }
}

#[derive(Default)]
pub(super) struct Measures {
    font: (String, f32),
    text: String,
    /// How wide each line is when it may be as wide as it likes.
    widths: Vec<f32>,
    /// How many rows each line takes in a room of this width.
    rows: Option<(f32, Vec<usize>)>,
    geometry: Option<(Option<f32>, Rc<GutterGeometry>)>,
}

impl Measures {
    pub fn read(&mut self, text: &str) {
        let font = (
            crate::typography::code_family(),
            crate::typography::code_size(),
        );
        if self.font != font {
            *self = Self {
                font,
                ..Self::default()
            };
        } else if self.text == text && !self.widths.is_empty() {
            return;
        }
        self.geometry = None;
        let changed = changed_lines(&self.text, text, self.widths.len());
        let new = &text[changed.bytes];
        let lines: Vec<&str> = new.split('\n').collect();
        let widths = widths(new, &lines);
        if let Some((room, rows)) = &mut self.rows {
            let new = lines.iter().zip(&widths);
            let new: Vec<_> = new
                .map(|(line, width)| count(line, *width, *room))
                .collect();
            rows.splice(changed.old.clone(), new);
        }
        self.widths.splice(changed.old, widths);
        text.clone_into(&mut self.text);
    }

    /// The width at which no line wraps, and no less than `least`.
    pub fn widest(&self, least: f32) -> f32 {
        // An additional caret width avoids wrapping the last glyph on a
        // subpixel boundary. The editor, not the gutter, owns horizontal
        // scroll.
        let widest = self.widths.iter().copied().fold(0.0, f32::max);
        least.max(widest.ceil() + CARET_INSET)
    }

    pub fn lines(&self) -> usize {
        self.widths.len()
    }

    pub fn geometry(&mut self, room: Option<f32>) -> Rc<GutterGeometry> {
        if let Some((known, geometry)) = &self.geometry
            && *known == room
        {
            return geometry.clone();
        }
        if let Some(room) = room
            && self.rows.as_ref().is_none_or(|(known, _)| *known != room)
        {
            let lines = self.text.split('\n').zip(&self.widths);
            let rows = lines.map(|(line, width)| count(line, *width, room));
            self.rows = Some((room, rows.collect()));
        }
        let rows = self.rows.as_ref().filter(|_| room.is_some());
        let mut numbers = String::with_capacity(self.widths.len() * 5);
        let mut ranges = Vec::with_capacity(self.widths.len());
        let mut above = 0;
        for line in 0..self.widths.len() {
            let rows = rows.map_or(1, |(_, rows)| rows[line]);
            if line > 0 {
                numbers.push('\n');
            }
            let _ = write!(numbers, "{}", line + 1);
            numbers.extend(std::iter::repeat_n('\n', rows - 1));
            ranges.push((above as f32 * 20.0, rows as f32 * 20.0));
            above += rows;
        }
        let ends = self.text.match_indices('\n').map(|(offset, _)| offset + 1);
        let geometry = Rc::new(GutterGeometry {
            starts: std::iter::once(0).chain(ends).collect(),
            numbers,
            ranges,
        });
        self.geometry = Some((room, geometry.clone()));
        geometry
    }
}

struct Changed {
    /// Which of the lines before are gone.
    old: Range<usize>,
    /// Where the lines in their place are in the new text.
    bytes: Range<usize>,
}

/// What lies between the lines that two texts begin with and end with alike.
fn changed_lines(old: &str, new: &str, lines: usize) -> Changed {
    if lines == 0 {
        return Changed {
            old: 0..0,
            bytes: 0..new.len(),
        };
    }
    let (from, to) = (old.as_bytes(), new.as_bytes());
    let alike = from.iter().zip(to).take_while(|(a, b)| a == b).count();
    let start = from[..alike]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    let (from, to) = (&from[start..], &to[start..]);
    let alike = from
        .iter()
        .rev()
        .zip(to.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    // Only whole lines count, so the same end begins after a line end.
    let same = &from[from.len() - alike..];
    let end = same
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(0, |at| alike - at);
    let count = |text: &[u8]| text.iter().filter(|byte| **byte == b'\n').count();
    let first = count(&old.as_bytes()[..start]);
    let gone = count(&from[..from.len() - end]) + 1;
    Changed {
        old: first..first + gone,
        bytes: start..new.len() - end,
    }
}

/// Many lines are measured in one go, which takes half the time.
fn widths(text: &str, lines: &[&str]) -> Vec<f32> {
    if lines.len() < 8 {
        return lines.iter().map(|line| width(line)).collect();
    }
    let span = TextSpan::new(text).style(monospace(crate::typography::code_size()));
    let mut painter = TextPainter::with_span(span, TextDirection::Ltr);
    let rows = match painter.layout(0.0, f32::INFINITY) {
        Ok(_) => painter.line_metrics().ok(),
        Err(_) => None,
    };
    let mut rows = rows.into_iter().flat_map(|rows| rows.iter());
    lines
        .iter()
        .map(|line| match rows.next() {
            // What is blank at the end of a row is not in its width.
            Some(row) if !line.ends_with(char::is_whitespace) => row.width,
            _ => width(line),
        })
        .collect()
}

fn width(line: &str) -> f32 {
    if line.is_empty() {
        return 0.0;
    }
    TextPainter::compute_max_intrinsic_width(
        TextSpan::new(line).style(monospace(crate::typography::code_size())),
        TextDirection::Ltr,
        0.0,
        f32::INFINITY,
    )
    .unwrap_or(0.0)
}

fn count(line: &str, width: f32, room: f32) -> usize {
    if width <= room {
        return 1;
    }
    let span = TextSpan::new(line).style(monospace(crate::typography::code_size()));
    let mut painter = TextPainter::with_span(span, TextDirection::Ltr);
    match painter.layout(0.0, room) {
        Ok(_) => painter.line_metrics().map_or(1, |rows| rows.len().max(1)),
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows and the width of a text that is measured as a whole.
    fn whole(text: &str, room: f32) -> (Vec<usize>, f32) {
        let span = TextSpan::new(text).style(monospace(crate::typography::code_size()));
        let mut painter = TextPainter::with_span(span.clone(), TextDirection::Ltr);
        painter.layout(0.0, room).unwrap();
        let mut rows = vec![0; text.split('\n').count()];
        for row in painter.line_metrics().unwrap().iter() {
            rows[text[..row.start].matches('\n').count()] += 1;
        }
        // The last line has a row for the caret even when it is empty.
        let rows = rows.into_iter().map(|rows| rows.max(1)).collect();
        let direction = TextDirection::Ltr;
        let width =
            TextPainter::compute_max_intrinsic_width(span, direction, 0.0, f32::INFINITY).unwrap();
        (rows, width)
    }

    #[test]
    fn edited_text_measures_the_same_as_a_new_one() {
        let mut measures = Measures::default();
        let mut text = String::from("one line\n\nanother line that is longer\n");
        let mut number = 5_u64;
        let mut pick = |most: usize| {
            number = number
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(number >> 33).unwrap() % most
        };
        let pieces = [
            "\n",
            "\n\n",
            "x",
            " ",
            "word ",
            "é",
            "日本語",
            "\t",
            "a longer row of words\n",
            "\ny\n",
            "unbreakable_name_of_a_thing",
        ];
        for step in 0..250 {
            measures.read(&text);
            let room = [120.0, 200.0][step / 20 % 2];
            let (rows, width) = whole(&text, room);
            let geometry = measures.geometry(Some(room));
            let found: Vec<_> = geometry
                .ranges
                .iter()
                .map(|(_, size)| size / 20.0)
                .collect();
            let wanted: Vec<_> = rows.iter().map(|rows| *rows as f32).collect();
            assert_eq!(found, wanted, "{text:?}");
            assert_eq!(geometry.height(), rows.iter().sum::<usize>() as f32 * 20.0);
            assert_eq!(
                geometry.numbers.split('\n').count(),
                rows.iter().sum::<usize>()
            );
            assert_eq!(measures.widest(0.0), width.ceil() + CARET_INSET, "{text:?}");

            let start = text.floor_char_boundary(pick(text.len() + 1));
            let end = text.floor_char_boundary((start + pick(12)).min(text.len()));
            let new = if pick(4) == 0 {
                ""
            } else {
                pieces[pick(pieces.len())]
            };
            text.replace_range(start..end.max(start), new);
        }
    }
}
