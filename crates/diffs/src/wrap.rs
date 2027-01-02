//! How wide lines are, and where they break, in cells of a code font.
use unicode_width::UnicodeWidthChar;

/// Tabs go on to the next even column.
pub const TAB: usize = 2;

fn advance(character: char, column: usize) -> usize {
    match character {
        '\t' => TAB - column % TAB,
        _ => character.width().unwrap_or(1),
    }
}

pub fn cells(text: &str) -> usize {
    if text.bytes().all(|byte| (b' '..0x7f).contains(&byte)) {
        return text.len();
    }
    text.chars()
        .fold(0, |column, character| column + advance(character, column))
}

/// Where a line goes on in the next row: after a space if the row has one, and
/// anywhere otherwise. Spaces at the end of a row hang over its edge.
pub fn wrap_points(text: &str, width: usize) -> Vec<usize> {
    let width = width.max(2);
    let mut points = Vec::new();
    if text.len() <= width && cells(text) <= width {
        return points;
    }
    // Columns count from the start of the line, as tabs do.
    let (mut column, mut row_column) = (0, 0);
    let mut after_space: Option<(usize, usize)> = None;
    for (at, character) in text.char_indices() {
        let next = column + advance(character, column);
        let space = character == ' ' || character == '\t';
        if !space && next - row_column > width {
            let (point, from) = after_space
                .filter(|(point, _)| *point > points.last().copied().unwrap_or(0))
                .unwrap_or((at, column));
            if point > points.last().copied().unwrap_or(0) {
                points.push(point);
                row_column = from;
                after_space = None;
                // A word longer than a row breaks again inside itself.
                if next - row_column > width && at > point {
                    points.push(at);
                    row_column = column;
                }
            }
        }
        column = next;
        if space {
            after_space = Some((at + character.len_utf8(), column));
        }
    }
    points
}
