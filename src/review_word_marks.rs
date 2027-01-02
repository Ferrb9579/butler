//! Settled T3 v0.1.11 review uses the Pierre worker's `word-alt` settings.
//! The worker options take precedence over the viewer's plain fallback.
//! Return UTF-8 byte ranges over the displayed line, not Git path offsets.
//! The edit ordering and tokenizer follow jsdiff 9; see LICENSES/JSDiff-BSD-3-Clause.txt.
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    // jsdiff 9 WordsWithSpaceDiff: Latin word runs, ECMAScript whitespace
    // runs, atomic newlines and individual other Unicode code points.
    Regex::new(concat!(
        r"\r?\n|[a-zA-Z0-9_\u{AD}\u{C0}-\u{D6}\u{D8}-\u{F6}",
        r"\u{F8}-\u{2C6}\u{2C8}-\u{2D7}\u{2DE}-\u{2FF}\u{1E00}-\u{1EFF}]+",
        r"|[\t\x0B\x0C \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}",
        r"\u{202F}\u{205F}\u{3000}\u{FEFF}]+|(?s:.)"
    ))
    .unwrap()
});

/// The same for lines with words in other scripts, which jsdiff would cut into
/// letters. Scripts that put no space between words go by character, each with
/// its marks. From `computeLineDiffRanges.ts` in Pierre's `packages/diffs`.
static UNICODE_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    const UNSPACED: &str = r"\p{Han}\p{Hiragana}\p{Katakana}\p{Thai}\p{Lao}\p{Khmer}\p{Myanmar}";
    Regex::new(&format!(
        "{}{}{}",
        format_args!(r"\r?\n|[{UNSPACED}]\p{{M}}*"),
        format_args!(r"|[[_\u{{AD}}\u{{2DE}}-\u{{2FF}}\p{{L}}\p{{M}}\p{{N}}]--[{UNSPACED}]]+"),
        r"|[[\s\u{FEFF}]--[\r\n\u{85}]]+|(?s:.)",
    ))
    .expect("the pattern is valid")
});

static OTHER_SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"[[\p{L}\p{M}\p{N}]--[a-zA-Z0-9_\u{AD}\u{C0}-\u{D6}\u{D8}-\u{F6}",
        r"\u{F8}-\u{2C6}\u{2C8}-\u{2D7}\u{2DE}-\u{2FF}\u{1E00}-\u{1EFF}]]"
    ))
    .expect("the pattern is valid")
});

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    Keep,
    Add,
    Remove,
}

#[derive(Clone, Copy, Default)]
struct Path {
    old: usize,
    last: Option<usize>,
}

#[derive(Clone, Copy)]
struct Part {
    step: Step,
    count: usize,
    previous: Option<usize>,
}

fn advance(parts: &mut Vec<Part>, path: &mut Path, step: Step, count: usize) {
    if count == 0 {
        return;
    }
    let mut part = Part {
        step,
        count,
        previous: path.last,
    };
    if let Some(last) = path.last.map(|i| parts[i]).filter(|last| last.step == step) {
        part.count += last.count;
        part.previous = last.previous;
    }
    if step != Step::Add {
        path.old += count;
    }
    path.last = Some(parts.len());
    parts.push(part);
}

fn common(
    old: &[&str],
    new: &[&str],
    path: &mut Path,
    diagonal: isize,
    parts: &mut Vec<Part>,
) -> usize {
    let start_new = (path.old as isize - diagonal) as usize;
    let count = old[path.old..]
        .iter()
        .zip(&new[start_new..])
        .take_while(|(a, b)| a == b)
        .count();
    advance(parts, path, Step::Keep, count);
    start_new + count
}

fn edit_parts(old: &[&str], new: &[&str]) -> Vec<Part> {
    let size = old.len() + new.len();
    let zero = size as isize + 1;
    let at = |diagonal: isize| (zero + diagonal) as usize;
    let mut frontier = vec![None; size * 2 + 3];
    let mut parts = Vec::new();
    let mut head = Path::default();
    let initial = common(old, new, &mut head, 0, &mut parts);
    if head.old != old.len() || initial != new.len() {
        frontier[at(0)] = Some(head);
        let mut min = -(size as isize);
        let mut max = size as isize;
        'outer: for distance in 1..=size as isize {
            let mut k = min.max(-distance);
            while k <= max.min(distance) {
                let down: Option<Path> = frontier[at(k + 1)];
                let right: Option<Path> = frontier[at(k - 1)].take();
                let add = down.filter(|path| {
                    let new_next = path.old as isize - k;
                    (1..=new.len() as isize).contains(&new_next)
                });
                let remove = right.filter(|path| path.old < old.len());
                let (mut path, step) = match (add, remove) {
                    (Some(a), Some(r)) if r.old < a.old => (a, Step::Add),
                    (_, Some(r)) => (r, Step::Remove),
                    (Some(a), None) => (a, Step::Add),
                    (None, None) => {
                        frontier[at(k)] = None;
                        k += 2;
                        continue;
                    }
                };
                advance(&mut parts, &mut path, step, 1);
                let new_pos = common(old, new, &mut path, k, &mut parts);
                if path.old == old.len() && new_pos == new.len() {
                    head = path;
                    break 'outer;
                }
                frontier[at(k)] = Some(path);
                if path.old == old.len() {
                    max = max.min(k - 1);
                }
                if new_pos == new.len() {
                    min = min.max(k + 1);
                }
                k += 2;
            }
        }
    }
    let mut output = Vec::new();
    let mut current = head.last;
    while let Some(index) = current {
        let part = parts[index];
        output.push(part);
        current = part.previous;
    }
    output.reverse();
    output
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Marked {
    pub old: Vec<Range<usize>>,
    pub new: Vec<Range<usize>>,
}

pub fn changed_spans(before: &str, after: &str) -> Marked {
    if before == after
        || before.encode_utf16().count() > 1000
        || after.encode_utf16().count() > 1000
    {
        return Marked::default();
    }
    let other = |text: &str| !text.is_ascii() && OTHER_SCRIPT.is_match(text);
    let tokens = if other(before) || other(after) {
        &UNICODE_TOKENS
    } else {
        &TOKENS
    };
    let old: Vec<_> = tokens.find_iter(before).map(|m| m.as_str()).collect();
    let new: Vec<_> = tokens.find_iter(after).map(|m| m.as_str()).collect();
    let steps = edit_parts(&old, &new);
    let side = |tokens: &[&str], edited: Step| {
        let mut entries: Vec<(bool, Range<usize>)> = Vec::new();
        let mut index = 0;
        let mut offset = 0;
        for (i, step) in steps.iter().enumerate() {
            if step.step != Step::Keep && step.step != edited {
                continue;
            }
            let values = &tokens[index..index + step.count];
            let len = values.iter().map(|token| token.len()).sum::<usize>();
            index += step.count;
            let changed = step.step == edited;
            let join = i + 1 < steps.len()
                && entries.last().is_some_and(|last| {
                    last.0 == changed
                        || (!changed
                            && last.0
                            && values
                                .iter()
                                .flat_map(|token| token.encode_utf16())
                                .take(2)
                                .count()
                                == 1)
                });
            if join {
                entries.last_mut().unwrap().1.end = offset + len;
            } else {
                entries.push((changed, offset..offset + len));
            }
            offset += len;
        }
        debug_assert_eq!(index, tokens.len());
        entries
            .into_iter()
            .filter_map(|(changed, range)| changed.then_some(range))
            .collect()
    };
    Marked {
        old: side(&old, Step::Remove),
        new: side(&new, Step::Add),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_locked_reference_word_alt_oracle_and_native_fixture() {
        for (before, after, old, new) in [
            (
                "Vermilion before review",
                "Turquoise after review",
                vec![0..16],
                vec![0..15],
            ),
            (
                "fn f(x) { a + x }",
                "fn f(x) { b - x }",
                vec![10..13],
                vec![10..13],
            ),
            (
                "question question end",
                "question old question end",
                vec![],
                vec![9..13],
            ),
            ("a,b;c", "a:c;d", vec![1..5], vec![1..3, 3..5]),
            ("foo\tbar  end", "foo  baz  end", vec![3..7], vec![5..10]),
            ("trailing a", "trailing b", vec![9..10], vec![9..10]),
            ("one🐈two", "one🐕two", vec![3..7], vec![3..7]),
            ("á old – clean", "á new – clean", vec![3..6], vec![3..6]),
            ("AAA ! A", "B ! AAA", vec![0..3, 6..7], vec![0..1, 4..7]),
            ("a+b", "a-b", vec![1..2], vec![1..2]),
            ("faithful", "faithful", vec![], vec![]),
            ("", "new only", vec![], vec![0..8]),
        ] {
            assert_eq!(
                changed_spans(before, after),
                Marked { old, new },
                "{before:?} -> {after:?}"
            );
        }
        assert_eq!(changed_spans(&"🐈".repeat(501), "new"), Marked::default());
    }

    #[test]
    fn words_of_other_scripts_stay_whole() {
        for (before, after, old, new) in [
            ("привет мир", "привет друг", "мир", "друг"),
            // Both words start with the same letter, each with its own sign.
            ("नमस्ते दुनिया", "नमस्ते दोस्त", "दुनिया", "दोस्त"),
            (
                "const greeting = \"नमस्ते\";",
                "const greeting = \"धन्यवाद\";",
                "नमस्ते",
                "धन्यवाद",
            ),
            ("今日は雨", "今日は雪", "雨", "雪"),
        ] {
            let marks = changed_spans(before, after);
            let [old_mark, new_mark] = [&marks.old[..], &marks.new[..]].map(|marks| match marks {
                [mark] => mark.clone(),
                other => panic!("{other:?}"),
            });
            assert_eq!((&before[old_mark], &after[new_mark]), (old, new));
        }
    }
}
