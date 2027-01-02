//! Read-only search over code review lines. Row order and separators follow
//! the pinned Pierre CodeView. Search does not mutate any reviewed file.
pub use butler_diffs::Side;
use regex::{Regex, RegexBuilder};
use std::ops::Range;

const MAX_MATCHES: usize = 100_000;
const WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FindOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Hit {
    pub side: Side,
    pub line: u32,
    pub range: Range<usize>,
}

#[derive(Clone)]
enum Pattern {
    Exact(String),
    Folded {
        units: Vec<char>,
        prefix: Vec<usize>,
    },
    Regex(Regex),
}

#[derive(Clone)]
pub struct Query {
    text: String,
    options: FindOptions,
    pattern: Pattern,
}

impl PartialEq for Query {
    fn eq(&self, other: &Self) -> bool {
        (&self.text, self.options) == (&other.text, other.options)
    }
}

// A JS non-u case-insensitive literal applies a one-word canonical mapping:
// no length-changing uppercase and no folding non-ASCII to ASCII.
fn canonical(c: char) -> char {
    if c.len_utf16() > 1 {
        return c;
    }
    let mut up = c.to_uppercase();
    let first = up.next().unwrap_or(c);
    if up.next().is_some() || (!c.is_ascii() && first.is_ascii()) {
        c
    } else {
        first
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidQuery {
    EmptyOrMultiline,
    UnsupportedRegex,
}

impl Query {
    pub fn new(text: &str, options: FindOptions) -> Result<Self, InvalidQuery> {
        if text.is_empty()
            || text.contains(['\r', '\n'])
            || options.regex && (text.contains(r"\r") || text.contains(r"\n"))
        {
            return Err(InvalidQuery::EmptyOrMultiline);
        }
        let pattern = if options.regex {
            let rx = RegexBuilder::new(text)
                .case_insensitive(!options.match_case)
                .multi_line(true)
                .size_limit(1024 * 1024)
                .build()
                .map_err(|_| InvalidQuery::UnsupportedRegex)?;
            Pattern::Regex(rx)
        } else if options.match_case {
            Pattern::Exact(text.to_owned())
        } else {
            let units: Vec<_> = text.chars().map(canonical).collect();
            let mut prefix = vec![0; units.len()];
            for index in 1..units.len() {
                let mut equal = prefix[index - 1];
                while equal > 0 && units[index] != units[equal] {
                    equal = prefix[equal - 1];
                }
                if units[index] == units[equal] {
                    equal += 1;
                }
                prefix[index] = equal;
            }
            Pattern::Folded { units, prefix }
        };
        Ok(Self {
            text: text.to_owned(),
            options,
            pattern,
        })
    }

    pub fn line_ranges(&self, line: &str, limit: usize) -> Vec<Range<usize>> {
        let line = line.trim_end_matches(['\r', '\n']);
        let limit = limit.min(MAX_MATCHES);
        if limit == 0 || line.is_empty() {
            return Vec::new();
        }
        let separator = |ch: char| ch <= ' ' || ch == '\u{7f}' || WORD_SEPARATORS.contains(ch);
        let whole = |range: &Range<usize>| {
            !self.options.whole_word
                || line[..range.start]
                    .chars()
                    .next_back()
                    .is_none_or(separator)
                    && line[range.end..].chars().next().is_none_or(separator)
        };
        match &self.pattern {
            Pattern::Regex(rx) => rx
                .find_iter(line)
                .filter_map(|m| {
                    let range = m.range();
                    (!range.is_empty() && whole(&range)).then_some(range)
                })
                .take(limit)
                .collect(),
            Pattern::Exact(text) => line
                .match_indices(text)
                .filter_map(|(start, word)| {
                    let range = start..start + word.len();
                    whole(&range).then_some(range)
                })
                .take(limit)
                .collect(),
            Pattern::Folded { units, prefix } => {
                let length = units.len();
                if length > line.len() {
                    return Vec::new();
                }
                // Linear-time matching even for a repeated prefix. Retain
                // only the byte boundaries of the current search window.
                let mut offsets = vec![0; length];
                let mut out = Vec::new();
                let mut equal = 0;
                for (index, (byte, codepoint)) in line.char_indices().enumerate() {
                    offsets[index % length] = byte;
                    let folded = canonical(codepoint);
                    while equal > 0 && units[equal] != folded {
                        equal = prefix[equal - 1];
                    }
                    if units[equal] == folded {
                        equal += 1;
                    }
                    if equal == length {
                        let start = offsets[(index + 1 - length) % length];
                        let range = start..byte + codepoint.len_utf8();
                        if whole(&range) {
                            out.push(range);
                            if out.len() == limit {
                                break;
                            }
                        }
                        // The reference advances past the entire literal,
                        // even when its word-boundary check rejected the hit.
                        equal = 0;
                    }
                }
                out
            }
        }
    }
}

pub fn step(current: Option<usize>, total: usize, previous: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (current.filter(|i| *i < total), previous) {
        (None, false) => 0,
        (None, true) | (Some(0), true) => total - 1,
        (Some(i), true) => i - 1,
        (Some(i), false) => (i + 1) % total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honors_literal_case_and_pierre_word_boundaries_at_exact_byte_offsets() {
        let q = Query::new(
            "review",
            FindOptions {
                whole_word: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            q.line_ranges("a REVIEW, review_token and (review)", 20),
            [2..8, 28..34]
        );
        let q = Query::new("k", Default::default()).unwrap();
        assert_eq!(q.line_ranges("K K k", 20), [0..1, 6..7]);
        let q = Query::new("ss", Default::default()).unwrap();
        assert_eq!(q.line_ranges("ß SS ss", 20), [3..5, 6..8]);
        let q = Query::new(
            "ch",
            FindOptions {
                match_case: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(q.line_ranges("Ch ch\r\n", 20), [3..5]);
        assert_eq!(q.line_ranges("ch ch", 1), [0..2]);
    }

    #[test]
    fn repeated_folded_prefixes_keep_nonoverlapping_utf8_ranges() {
        let hay = format!("{}b", "a".repeat(65_536));
        let pattern = format!("{}B", "A".repeat(1_024));
        let q = Query::new(&pattern, Default::default()).unwrap();
        assert_eq!(q.line_ranges(&hay, 4), [64_512..65_537]);
        let q = Query::new("éÉ", Default::default()).unwrap();
        assert_eq!(q.line_ranges("ÉéÉééé", 8), [0..4, 4..8, 8..12]);
    }

    #[test]
    fn compiles_bounded_regex_without_empty_or_cross_line_marks() {
        let rx = FindOptions {
            regex: true,
            ..Default::default()
        };
        assert!(matches!(
            Query::new("[", rx),
            Err(InvalidQuery::UnsupportedRegex)
        ));
        assert!(matches!(
            Query::new(r"a\nb", rx),
            Err(InvalidQuery::EmptyOrMultiline)
        ));
        assert!(matches!(
            Query::new("a\nb", Default::default()),
            Err(InvalidQuery::EmptyOrMultiline)
        ));
        let q = Query::new(r"a|^|z+", rx).unwrap();
        assert_eq!(q.line_ranges("a zzz", 20), [0..1, 2..5]);
    }

    #[test]
    fn steps_go_round_in_both_directions() {
        assert_eq!(step(None, 0, false), None);
        assert_eq!(step(Some(2), 3, false), Some(0));
        assert_eq!(step(Some(0), 3, true), Some(2));
    }
}
