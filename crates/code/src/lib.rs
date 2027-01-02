//! Reads code for its colors: Tree-sitter's grammars, and bat's for the other
//! languages, painted with the Pierre themes T3 Code uses, in light and dark at
//! once.

mod lines;
mod trees;

use serde::Deserialize;
use std::{
    path::Path,
    str::FromStr,
    sync::{Arc, LazyLock},
};
use syntect::{
    highlighting::{
        Color as Slot, Highlighter, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings,
    },
    parsing::{Scope, SyntaxReference},
};

/// A longer line is generated code; reading it would hold the window up.
const LONGEST_LINE: usize = 4_000;
/// Past this a file keeps its plain color.
pub const LARGEST_TEXT: usize = 256 * 1024;
/// The same for a patch, which is read after it is already on screen.
pub const LARGEST_PATCH: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Rule {
    scope: String,
    light: String,
    dark: String,
}

/// Red, green and blue.
pub type Rgb = [u8; 3];

/// In light and in dark. `None` leaves the color of the text around it.
type Ink = Option<[Rgb; 2]>;

struct Paints {
    theme: Theme,
    inks: Vec<[Rgb; 2]>,
}

impl Paints {
    fn ink(&self, Slot { r, g, a, .. }: Slot) -> Ink {
        (a != 0).then(|| self.inks[usize::from(u16::from_be_bytes([r, g]))])
    }

    fn of_scope(&self, scope: Scope) -> Ink {
        self.ink(
            Highlighter::new(&self.theme)
                .style_for_stack(&[scope])
                .foreground,
        )
    }
}

/// Every color that code can have, in light and in dark.
pub fn inks() -> impl Iterator<Item = [Rgb; 2]> {
    PAINTS.inks.iter().copied()
}

/// The theme's "color" of a rule is its place in `inks`, so that one reading
/// of the code serves both schemes. Transparent stands for no rule.
static PAINTS: LazyLock<Paints> = LazyLock::new(|| {
    let rules: Vec<Rule> = serde_json::from_str(include_str!("../code-colors.json"))
        .expect("the bundled code colors are valid");
    let slot = |[r, g]: [u8; 2], a| Slot { r, g, b: 0, a };
    let mut paints = Paints {
        theme: Theme {
            settings: ThemeSettings {
                foreground: Some(slot([0, 0], 0)),
                ..ThemeSettings::default()
            },
            ..Theme::default()
        },
        inks: Vec::with_capacity(rules.len()),
    };
    for (index, rule) in rules.iter().enumerate() {
        let index = u16::try_from(index)
            .expect("few enough rules")
            .to_be_bytes();
        paints.theme.scopes.push(ThemeItem {
            scope: ScopeSelectors::from_str(&rule.scope).expect("a bundled scope is valid"),
            style: StyleModifier {
                foreground: Some(slot(index, 255)),
                ..StyleModifier::default()
            },
        });
        paints.inks.push([hex(&rule.light), hex(&rule.dark)]);
    }
    paints
});

fn hex(color: &str) -> Rgb {
    let value =
        u32::from_str_radix(color.trim_start_matches('#'), 16).expect("a bundled color is #rrggbb");
    let [_, red, green, blue] = value.to_be_bytes();
    [red, green, blue]
}

/// Part of a line, from the end of the one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub end: usize,
    /// In light and in dark. `None` leaves the color of the text around it.
    pub inks: Option<[Rgb; 2]>,
}

/// The parts of one line.
pub type Pieces = Arc<[Piece]>;

/// The gray of brackets, commas and dots. Comments are the other gray, so
/// this one is kept further from the page than they are.
pub const PUNCTUATION: [Rgb; 2] = [[0x4b; 3], [0x63; 3]];

/// Pierre's dark colors are made for a black page. This moves one toward
/// white, or on a light page toward black, until it reads on what the code
/// stands on, and nearly so on what marks a changed word in it.
pub fn readable(ink: Rgb, surface: Rgb, word: Option<Rgb>, dark: bool) -> Rgb {
    let least = if PUNCTUATION.contains(&ink) { 5.5 } else { 4.5 };
    let reads = |ink| {
        contrast(ink, surface) >= least
            && word.is_none_or(|word| contrast(ink, word) >= least * 0.75)
    };
    let end = if dark { [255; 3] } else { [0; 3] };
    (0..=25_u8)
        .map(|step| toward(ink, end, f32::from(step) / 25.0))
        .find(|ink| reads(*ink))
        .unwrap_or(end)
}

pub fn toward(from: Rgb, to: Rgb, share: f32) -> Rgb {
    std::array::from_fn(|at| {
        let (from, to) = (f32::from(from[at]), f32::from(to[at]));
        (from + (to - from) * share).round() as u8
    })
}

/// The contrast of WCAG 2, from 1 to 21.
pub fn contrast(one: Rgb, other: Rgb) -> f32 {
    let luminance = |color: Rgb| {
        let [red, green, blue] = color.map(|channel| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    };
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[derive(Clone, Copy)]
pub struct Language(Grammar);

#[derive(Clone, Copy)]
enum Grammar {
    /// The other grammar is for text that the first cannot read in good time.
    Tree(trees::Kind, &'static SyntaxReference),
    Lines(&'static SyntaxReference),
}

impl Language {
    pub fn of_file(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let ending = path.extension().and_then(|ending| ending.to_str());
        lines::GRAMMARS
            .find_syntax_by_extension(name)
            .or_else(|| Self::token(ending?))
            .map(Self::by)
    }

    /// The word after a code fence.
    pub fn named(name: &str) -> Option<Self> {
        Self::token(&name.to_ascii_lowercase()).map(Self::by)
    }

    fn token(token: &str) -> Option<&'static SyntaxReference> {
        // Names in use that the grammars list under another one.
        let token = match token {
            "mjs" | "cjs" | "jsx" => "js",
            "mts" | "cts" => "ts",
            "jsonc" | "json5" => "json",
            "shell" | "console" | "zsh" | "shellscript" => "sh",
            other => other,
        };
        lines::GRAMMARS
            .find_syntax_by_token(token)
            .filter(|syntax| syntax.name != "Plain Text")
    }

    fn by(syntax: &'static SyntaxReference) -> Self {
        Self(match trees::Kind::of(&syntax.name) {
            Some(kind) => Grammar::Tree(kind, syntax),
            None => Grammar::Lines(syntax),
        })
    }

    /// The colors of each line.
    pub fn read(self, text: &str) -> Vec<Pieces> {
        let mut pieces = Vec::new();
        let syntax = match self.0 {
            Grammar::Tree(kind, syntax) => {
                if trees::Reading::new(kind).read(text, &mut pieces).is_some() {
                    return pieces;
                }
                pieces.clear();
                syntax
            }
            Grammar::Lines(syntax) => syntax,
        };
        lines::Lines::new(syntax).read(text, &mut pieces);
        pieces
    }

    /// The colors of the lines of a change. What was there and what is there
    /// are each read as code of their own.
    pub fn read_change(self, lines: &[(Change, impl AsRef<str>)]) -> Vec<Pieces> {
        let side = |other: Change| {
            let of_it = lines.iter().filter(|(change, _)| *change != other);
            let text: Vec<_> = of_it.map(|(_, text)| text.as_ref()).collect();
            self.read(&text.join("\n")).into_iter()
        };
        let goes = lines.iter().any(|(change, _)| *change == Change::Removed);
        let mut before = goes.then(|| side(Change::Added)).into_iter().flatten();
        let mut after = side(Change::Removed);
        let pieces = lines.iter().map(|(change, _)| {
            let was = (*change != Change::Added).then(|| before.next()).flatten();
            let is = (*change != Change::Removed).then(|| after.next()).flatten();
            is.or(was).unwrap_or_default()
        });
        pieces.collect()
    }
}

/// What a change does to a line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Kept,
    Added,
    Removed,
}

/// `text` cut where its color changes.
pub fn cut<'text>(
    text: &'text str,
    pieces: &[Piece],
) -> impl Iterator<Item = (&'text str, Option<[Rgb; 2]>)> {
    let mut parts = Vec::with_capacity(pieces.len() + 1);
    let mut start = 0;
    for piece in pieces {
        if let Some(part) = text.get(start..piece.end).filter(|part| !part.is_empty()) {
            parts.push((part, piece.inks));
            start = piece.end;
        }
    }
    if let Some(rest) = text.get(start..).filter(|rest| !rest.is_empty()) {
        parts.push((rest, None));
    }
    parts.into_iter()
}

enum Reading {
    Tree(trees::Reading, &'static SyntaxReference),
    Lines(lines::Apart),
}

/// The colors of a text that is being edited or still written. Only what a
/// change can have colored otherwise is read again.
pub struct Living {
    reading: Reading,
    pieces: Vec<Pieces>,
    kept: usize,
}

impl Living {
    pub fn new(language: Language) -> Self {
        Self {
            reading: match language.0 {
                Grammar::Tree(kind, syntax) => Reading::Tree(trees::Reading::new(kind), syntax),
                Grammar::Lines(syntax) => Reading::Lines(lines::Apart::new(syntax)),
            },
            pieces: Vec::new(),
            kept: 0,
        }
    }

    /// The colors of each line of `text`.
    pub fn read(&mut self, text: &str) -> &[Pieces] {
        if let Reading::Tree(reading, syntax) = &mut self.reading {
            if let Some(kept) = reading.read(text, &mut self.pieces) {
                self.kept = kept;
                return &self.pieces;
            }
            // From here on line by line. All of it can have other colors.
            self.reading = Reading::Lines(lines::Apart::new(syntax));
        }
        if let Reading::Lines(reading) = &mut self.reading {
            self.kept = reading.read(text, &mut self.pieces);
        }
        &self.pieces
    }

    /// The colors of each line, as they were read last.
    pub fn pieces(&self) -> &[Pieces] {
        &self.pieces
    }

    /// How many lines at the beginning have the words and the colors that they
    /// had before the last reading. New words can change what came before them.
    pub fn kept(&self) -> usize {
        self.kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grammars_bring_their_notices() {
        let listing = two_face::acknowledgement::listing().to_md();
        if std::env::var_os("BUTLER_WRITE_NOTICES").is_some() {
            std::fs::write("../../LICENSES/Bat-Grammars.txt", &listing).unwrap();
        }
        assert_eq!(include_str!("../../../LICENSES/Bat-Grammars.txt"), listing);
    }

    fn inks(name: &str, line: &str) -> Vec<(String, Option<[Rgb; 2]>)> {
        let pieces = Language::named(name).unwrap().read(line);
        cut(line, &pieces[0])
            .map(|(part, color)| (part.to_owned(), color))
            .collect()
    }

    fn ink_of(name: &str, line: &str, word: &str) -> Option<[Rgb; 2]> {
        let found = inks(name, line);
        assert_eq!(
            found
                .iter()
                .map(|(part, _)| part.as_str())
                .collect::<String>(),
            line
        );
        found
            .into_iter()
            .find(|(part, _)| part.trim() == word || part.contains(word))
            .unwrap()
            .1
    }

    #[test]
    fn words_strings_and_types_have_t3s_colors() {
        let string = [0x10, 0x6a, 0x2b];
        for (name, line, word) in [
            ("rust", "fn main() {}", "fn"),
            ("rust", "    let value = 3;", "let"),
            ("typescript", "const value: string = 3;", "const"),
            ("tsx", "return <Card />;", "return"),
            ("python", "return 3", "return"),
        ] {
            let found = ink_of(name, line, word);
            assert_eq!(
                found,
                ink_of("rust", "return 3;", "return"),
                "{name}: {word}"
            );
            assert!(found.is_some());
        }
        assert_eq!(ink_of("rust", "a(\"text\")", "text").unwrap()[0], string);
        assert_eq!(
            ink_of("toml", "name = \"text\"", "text").unwrap()[0],
            string
        );
        assert_eq!(ink_of("rust", "other", "other"), None);
    }

    #[test]
    fn files_find_their_grammar_by_name_and_ending() {
        for name in [
            "a.rs",
            "a.ts",
            "a.tsx",
            "a.mjs",
            "Dockerfile",
            "Makefile",
            "Cargo.toml",
            "a.yml",
            "a.vue",
            "a.kt",
            "a.swift",
            "a.css",
            "a.md",
        ] {
            assert!(Language::of_file(Path::new(name)).is_some(), "{name}");
        }
        assert!(Language::of_file(Path::new("a.unknown")).is_none());
        assert!(Language::of_file(Path::new("notes.txt")).is_none());
    }

    #[test]
    fn an_edit_gives_the_same_colors_as_a_fresh_reading() {
        for name in ["rust", "swift"] {
            edit(Language::named(name).unwrap());
        }
    }

    fn edit(language: Language) {
        let mut living = Living::new(language);
        let first = "fn a() {}\nlet b = 1;\nlet c = \"x\";\n// end\nfn d() {}";
        for text in [
            first,
            "fn a() {}\n/* let b = 1;\nlet c = \"x\";\n// end\nfn d() {}",
            "fn a() {}\n/* let b = 1;\nlet */ c = \"x\";\n// end\nfn d() {}",
            "fn a() {}\nfn d() {}",
            "",
            first,
            "fn a() {}\nlet b = 1;\nlet b = 1;\nlet c = \"x\";\n// end\nfn d() {}",
        ] {
            let fresh = language.read(text);
            assert_eq!(living.read(text), fresh, "{text}");
        }
    }

    #[test]
    fn text_that_is_no_code_is_still_read_in_good_time() {
        let bad = format!("// note\n{}", "{".repeat(200_000));
        for name in ["rust", "tsx"] {
            let language = Language::named(name).unwrap();
            let start = std::time::Instant::now();
            let fresh = language.read(&bad);
            let mut living = Living::new(language);
            living.read("// note\nlet a = 1;");
            assert_eq!(living.read(&bad), fresh, "{name}");
            assert_eq!(living.kept(), 0, "{name}");
            assert!(start.elapsed().as_secs() < 60, "{name}");
            assert_eq!(fresh.len(), 2);
            assert!(!fresh[0].is_empty(), "{name}");
            living.read("// note\nreturn 1;");
            assert!(!living.pieces()[1].is_empty(), "{name}");
        }
    }

    #[test]
    fn an_editor_moves_between_threads() {
        fn sent<T: Send>(value: T) -> T {
            value
        }
        for name in ["rust", "ruby"] {
            let mut living = sent(Living::new(Language::named(name).unwrap()));
            assert!(!living.read("return 1\nlast")[0].is_empty(), "{name}");
            living.read("return 1\nlast\nmore");
            assert!(living.kept() >= 1, "{name}");
        }
    }

    #[test]
    fn a_change_is_read_as_what_was_and_what_is() {
        use Change::{Added, Kept, Removed};
        let lines = [
            (Kept, "let a = 1;"),
            (Removed, "/* let b = 2;"),
            (Removed, "*/"),
            (Added, "let b = 2;"),
            (Kept, "let c = 3;"),
        ];
        for name in ["rust", "swift"] {
            let language = Language::named(name).unwrap();
            let pieces = language.read_change(&lines);
            let after = language.read("let a = 1;\nlet b = 2;\nlet c = 3;");
            assert_eq!(
                [&pieces[0], &pieces[3], &pieces[4]],
                [&after[0], &after[1], &after[2]]
            );
            let comment = language.read("// note")[0][0].inks;
            assert_eq!(pieces[1][0].inks, comment, "{name}");
        }
    }
}
