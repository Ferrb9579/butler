//! From Pierre's `DiffRowCursor.test.ts` and `virtualDiffLayout.test.ts`.
use butler_diffs::{
    FileDiff, Gaps, LineRef, Metrics, Pages, Reveal, RevealFrom, Row, RowKind, RowTable, Side,
    Style, Trailing, cells, parse_patches, wrap_points,
};
use std::{collections::BTreeMap, fmt::Write, sync::Arc};

fn file(body: &str) -> FileDiff {
    let text = format!("--- a\n+++ a\n{body}");
    let mut parsed = parse_patches(&Arc::from(text.as_bytes()));
    assert_eq!(parsed.problems, [], "{body}");
    parsed.commits.remove(0).files.remove(0)
}

fn all(table: &RowTable) -> Vec<Row> {
    table.rows(0..table.len()).collect()
}

fn kinds(file: &FileDiff, style: Style, gaps: &Gaps<'_>) -> Vec<RowKind> {
    all(&RowTable::new(file, style, gaps))
        .iter()
        .map(|row| row.kind)
        .collect()
}

const fn at(index: u32, number: u32) -> LineRef {
    LineRef { index, number }
}

/// Small deterministic random numbers, so that failures repeat.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % sides
    }
}

/// A patch of a made-up file, with the lines each side should show.
fn made_up(seed: u64) -> String {
    let mut dice = Dice(seed);
    let (mut old, mut new) = (0, 0);
    let mut text = String::new();
    for hunk in 0..1 + dice.roll(6) {
        let skip = if hunk == 0 {
            dice.roll(3)
        } else {
            1 + dice.roll(40)
        };
        let (old_start, new_start) = (old + skip, new + skip);
        let (mut body, mut removed, mut added) = (String::new(), 0, 0);
        for _ in 0..1 + dice.roll(4) {
            for _ in 0..dice.roll(4) {
                let _ = writeln!(body, " same {removed}");
                removed += 1;
                added += 1;
            }
            for _ in 0..dice.roll(4) {
                let _ = writeln!(body, "-value = {removed};");
                removed += 1;
            }
            for _ in 0..dice.roll(4) {
                let _ = writeln!(body, "+value = {added};");
                added += 1;
            }
        }
        if removed + added == 0 {
            continue;
        }
        let first = |start: u64, count: u64| if count == 0 { start } else { start + 1 };
        let _ = write!(
            text,
            "@@ -{},{removed} +{},{added} @@\n{body}",
            first(old_start, removed),
            first(new_start, added)
        );
        (old, new) = (old_start + removed, new_start + added);
    }
    text
}

/// Every line of both sides shows once, in order, whichever the view.
#[test]
fn each_line_has_one_row_in_either_view() {
    for seed in 0..300 {
        let body = made_up(seed);
        if body.is_empty() {
            continue;
        }
        let file = file(&body);
        for style in [Style::Unified, Style::Split] {
            let table = RowTable::new(&file, style, &Gaps::HIDDEN);
            let (mut old, mut new) = (Vec::new(), Vec::new());
            for (place, row) in (0..).zip(all(&table)) {
                let (left, right) = match row.kind {
                    RowKind::Context { old, new } | RowKind::Pair { old, new } => {
                        (Some(old), Some(new))
                    }
                    RowKind::Removed(line) => (Some(line), None),
                    RowKind::Added(line) => (None, Some(line)),
                    other => panic!("{other:?}"),
                };
                for (side, line) in [(Side::Old, left), (Side::New, right)] {
                    if let Some(line) = line {
                        assert_eq!(table.row_of(side, line.number), Some(place), "{seed}");
                    }
                }
                old.extend(left.map(|line| line.index));
                new.extend(right.map(|line| line.index));
                // A row by itself is the same as in the walk.
                assert_eq!(table.row(place), Some(row));
            }
            assert!(
                old.iter().copied().eq(0..file.line_count(Side::Old)),
                "{seed}"
            );
            assert!(
                new.iter().copied().eq(0..file.line_count(Side::New)),
                "{seed}"
            );
            let rows = all(&table);
            for start in (0..table.len()).step_by(3) {
                let window: Vec<_> = table.rows(start..start + 5).collect();
                let end = (start as usize + 5).min(rows.len());
                assert_eq!(window, rows[start as usize..end]);
            }
        }
        // The two sides of a pair know each other.
        let split = RowTable::new(&file, Style::Split, &Gaps::HIDDEN);
        for row in all(&split) {
            match row.kind {
                RowKind::Pair { old, new } => {
                    assert_eq!(file.partner(Side::Old, old.index), Some(new.index));
                    assert_eq!(file.partner(Side::New, new.index), Some(old.index));
                }
                RowKind::Removed(line) => assert_eq!(file.partner(Side::Old, line.index), None),
                RowKind::Added(line) => assert_eq!(file.partner(Side::New, line.index), None),
                _ => {}
            }
        }
    }
}

#[test]
fn a_changed_block_pairs_side_by_side_and_then_goes_on_alone() {
    let file = file("@@ -3,5 +3,3 @@\n a\n-b\n-c\n-d\n+B\n e\n");
    assert_eq!(
        kinds(&file, Style::Split, &Gaps::HIDDEN),
        [
            RowKind::Context {
                old: at(0, 3),
                new: at(0, 3)
            },
            RowKind::Pair {
                old: at(1, 4),
                new: at(1, 4)
            },
            RowKind::Removed(at(2, 5)),
            RowKind::Removed(at(3, 6)),
            RowKind::Context {
                old: at(4, 7),
                new: at(2, 5)
            },
        ]
    );
    assert_eq!(
        kinds(&file, Style::Unified, &Gaps::HIDDEN)[1..5],
        [
            RowKind::Removed(at(1, 4)),
            RowKind::Removed(at(2, 5)),
            RowKind::Removed(at(3, 6)),
            RowKind::Added(at(1, 4)),
        ]
    );
}

#[test]
fn surplus_lines_come_first_where_that_pairs_similar_ones() {
    let file =
        file("@@ -3 +7,2 @@\n-const name = alpha;\n+ZZZZZZZZZZZZZZZZZZZ\n+const name = alphas;\n");
    assert_eq!(
        kinds(&file, Style::Split, &Gaps::HIDDEN),
        [
            RowKind::Added(at(0, 7)),
            RowKind::Pair {
                old: at(0, 3),
                new: at(1, 8)
            },
        ]
    );
    // The stacked view stays as Git wrote it.
    assert_eq!(
        kinds(&file, Style::Unified, &Gaps::HIDDEN)[0],
        RowKind::Removed(at(0, 3))
    );
    assert_eq!(file.partner(Side::Old, 0), Some(1));
}

#[test]
fn hidden_lines_show_from_either_end() {
    let file = file("@@ -7 +8 @@\n-a\n+b\n@@ -20 +21 @@\n-c\n+d\n");
    let reveals = BTreeMap::from([
        (
            0,
            Reveal {
                from_start: 2,
                from_end: 1,
            },
        ),
        (
            2,
            Reveal {
                from_start: 2,
                from_end: 0,
            },
        ),
    ]);
    let gaps = Gaps {
        shown: true,
        known: true,
        reveals: &reveals,
        trailing: Trailing::Lines(5),
    };
    let rows = kinds(&file, Style::Unified, &gaps);
    assert_eq!(
        rows,
        [
            RowKind::Revealed { old: 1, new: 1 },
            RowKind::Revealed { old: 2, new: 2 },
            RowKind::Gap {
                before: 0,
                hidden: Some(4)
            },
            RowKind::Revealed { old: 7, new: 7 },
            RowKind::Removed(at(0, 7)),
            RowKind::Added(at(0, 8)),
            RowKind::Gap {
                before: 1,
                hidden: Some(12)
            },
            RowKind::Removed(at(1, 20)),
            RowKind::Added(at(1, 21)),
            RowKind::Revealed { old: 21, new: 22 },
            RowKind::Revealed { old: 22, new: 23 },
            RowKind::Gap {
                before: 2,
                hidden: Some(3)
            },
        ]
    );
    let table = RowTable::new(&file, Style::Unified, &gaps);
    assert_eq!(table.row_of(Side::New, 23), Some(10));
    assert_eq!(table.row_of(Side::New, 24), None);
    assert_eq!(table.row_of(Side::New, 15), None);
    assert_eq!(table.gap_rows().collect::<Vec<_>>(), [2, 6, 11]);
}

#[test]
fn gaps_are_counted_left_out_or_open_ended() {
    let file = file("@@ -3 +3 @@\n-a\n+b\n@@ -5 +5 @@\n-c\n+d\n");
    assert_eq!(kinds(&file, Style::Split, &Gaps::HIDDEN).len(), 2);
    assert_eq!(
        kinds(&file, Style::Split, &Gaps::COUNTED)[0],
        RowKind::Gap {
            before: 0,
            hidden: Some(2)
        }
    );
    let open = Gaps {
        trailing: Trailing::Unknown,
        ..Gaps::COUNTED
    };
    let rows = kinds(&file, Style::Split, &open);
    assert_eq!(
        rows[2],
        RowKind::Gap {
            before: 1,
            hidden: Some(1)
        }
    );
    assert_eq!(
        rows.last(),
        Some(&RowKind::Gap {
            before: 2,
            hidden: None
        })
    );
    // One hidden line is shown in place of the note about it.
    let known = Gaps {
        known: true,
        ..open
    };
    assert_eq!(
        kinds(&file, Style::Split, &known)[2],
        RowKind::Revealed { old: 4, new: 4 }
    );
}

#[test]
fn lines_around_a_removal_without_context_are_all_there() {
    let file = file("@@ -5 +4,0 @@\n-line 5\n");
    let reveals = (0..2)
        .map(|gap| {
            (
                gap,
                Reveal {
                    from_start: 9,
                    from_end: 0,
                },
            )
        })
        .collect();
    let gaps = Gaps {
        shown: true,
        known: true,
        reveals: &reveals,
        trailing: Trailing::Lines(2),
    };
    let numbers: Vec<_> = kinds(&file, Style::Split, &gaps)
        .iter()
        .filter_map(|row| match row {
            RowKind::Revealed { old, new } => Some((*old, *new)),
            _ => None,
        })
        .collect();
    assert_eq!(numbers, [(1, 1), (2, 2), (3, 3), (4, 4), (6, 5), (7, 6)]);
}

#[test]
fn a_missing_line_break_has_its_own_row() {
    let no = "\\ No newline at end of file\n";
    let file = file(&format!("@@ -1,2 +1,2 @@\n a\n-b\n{no}+c\n{no}"));
    let unified = kinds(&file, Style::Unified, &Gaps::HIDDEN);
    assert_eq!(
        unified[2],
        RowKind::NoNewline {
            old: true,
            new: false
        }
    );
    assert_eq!(
        unified[4],
        RowKind::NoNewline {
            old: false,
            new: true
        }
    );
    let split = kinds(&file, Style::Split, &Gaps::HIDDEN);
    assert_eq!(
        split[2..],
        [RowKind::NoNewline {
            old: true,
            new: true
        }]
    );
    let same = self::file(&format!("@@ -1,2 +1,2 @@\n-a\n+b\n c\n{no}"));
    assert_eq!(
        kinds(&same, Style::Unified, &Gaps::HIDDEN)[3],
        RowKind::NoNewline {
            old: true,
            new: true
        }
    );
}

#[test]
fn more_lines_show_a_hundred_at_a_time() {
    let mut reveal = Reveal::default();
    reveal.more(250, RevealFrom::Start);
    reveal.more(250, RevealFrom::End);
    assert_eq!(reveal.split(250), (100, 50, 100));
    reveal.more(250, RevealFrom::End);
    assert_eq!(reveal.split(250), (250, 0, 0));
    assert_eq!(Reveal::default().split(0), (0, 0, 0));
}

#[test]
fn pages_cover_every_row_once_with_its_height() {
    const SIZES: Metrics = Metrics { line: 20, gap: 24 };
    for seed in 0..100 {
        let body = made_up(seed);
        if body.is_empty() {
            continue;
        }
        let file = file(&body);
        let table = RowTable::new(&file, Style::Unified, &Gaps::COUNTED);
        let lines = |row: &Row| match row.kind {
            RowKind::Added(line) => line.index % 5,
            _ => 1,
        };
        for (pages, tall) in [
            (Pages::even(&table, SIZES), false),
            (Pages::wrapped(&table, SIZES, lines), true),
        ] {
            let (mut row, mut top) = (0, 0);
            for at in 0..pages.len() {
                let page = pages.page(at).unwrap();
                assert_eq!((page.rows.start, page.top), (row, top));
                assert!(page.rows.len() <= Pages::ROWS as usize);
                let height: u32 = table
                    .rows(page.rows.clone())
                    .map(|row| {
                        Pages::row_height(&row, SIZES, |row| if tall { lines(row) } else { 1 })
                    })
                    .sum();
                assert_eq!(page.height, height);
                for inside in page.rows.clone() {
                    assert_eq!(pages.page_of_row(inside), at);
                }
                assert_eq!(pages.page_at(page.top), at);
                (row, top) = (page.rows.end, top + height);
            }
            assert_eq!((row, top), (table.len(), pages.height()));
        }
    }
}

#[test]
fn lines_break_after_spaces_and_inside_long_words() {
    let parts = |text: &str, width| -> Vec<String> {
        let mut points = wrap_points(text, width);
        points.insert(0, 0);
        points.push(text.len());
        points
            .windows(2)
            .map(|pair| text[pair[0]..pair[1]].to_owned())
            .collect()
    };
    assert_eq!(parts("one two three", 8), ["one two ", "three"]);
    assert_eq!(parts("one two", 7), ["one two"]);
    assert_eq!(parts("abcdefghij", 4), ["abcd", "efgh", "ij"]);
    assert_eq!(parts("ab abcdefghij", 4), ["ab ", "abcd", "efgh", "ij"]);
    assert_eq!(parts("", 4), [""]);
    assert_eq!(parts("漢字漢字", 4), ["漢字", "漢字"]);
    for seed in 0..500 {
        let mut dice = Dice(seed);
        let text: String = (0..dice.roll(90))
            .map(|_| ['a', 'b', ' ', '\t', 'é', '漢'][dice.roll(6) as usize])
            .collect();
        let width = 2 + dice.roll(20) as usize;
        for part in parts(&text, width) {
            // Tabs depend on the column, so leave a cell for one.
            assert!(
                cells(part.trim_end()) <= width + 1 + part.matches('\t').count(),
                "{text:?}"
            );
            assert!(!part.is_empty() || text.is_empty());
        }
    }
}

#[test]
fn a_whole_file_is_taken_only_for_the_same_change() {
    let part = file("@@ -2 +2 @@\n-old a\n+new a\n@@ -5 +5 @@\n-old b\n+new b\n");
    let whole =
        "@@ -1,6 +1,6 @@\n before\n-old a\n+new a\n middle a\n middle b\n-old b\n+new b\n after\n";
    assert_eq!(part.lines_after(&file(whole)), Some(1));
    for other in [
        whole.replace("+new a", "+a later draft"),
        whole.replace(" middle a", "-old middle\n+changed since"),
        whole.replace("@@ -1,6 +1,6", "@@ -3,6 +3,6"),
    ] {
        assert_eq!(part.lines_after(&file(&other)), None);
    }
    // Lines that only go away leave the two sides with other numbers.
    let part = file("@@ -3,2 +2,0 @@\n-c\n-d\n");
    let whole = file("@@ -1,5 +1,3 @@\n a\n b\n-c\n-d\n e\n");
    assert_eq!(part.lines_after(&whole), Some(1));
    assert_eq!(part.lines_after(&part), None);
}

#[test]
fn removed_surplus_moves_as_added_surplus_does() {
    let file = file("@@ -8,2 +3 @@\n-XXXXX\n-call(zebra);\n+call( zebras );\n");
    assert_eq!(
        kinds(&file, Style::Split, &Gaps::HIDDEN),
        [
            RowKind::Removed(at(0, 8)),
            RowKind::Pair {
                old: at(1, 9),
                new: at(0, 3)
            },
        ]
    );
}
