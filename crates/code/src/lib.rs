//! Reads code for its colors: bat's grammars painted with the Pierre themes T3
//! Code uses, in light and dark at once.

use serde::Deserialize;
use std::{
    path::Path,
    str::FromStr,
    sync::{Arc, LazyLock},
};
use syntect::{
    highlighting::{
        Color as Slot, HighlightIterator, HighlightState, Highlighter, ScopeSelectors,
        StyleModifier, Theme, ThemeItem, ThemeSettings,
    },
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
};

/// A longer line is generated code; reading it would hold the window up.
const LONGEST_LINE: usize = 4_000;
/// Past this a file keeps its plain color.
pub const LARGEST_TEXT: usize = 256 * 1024;
/// The same for a patch, which is read after it is already on screen.
pub const LARGEST_PATCH: usize = 1024 * 1024;

static GRAMMARS: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

#[derive(Deserialize)]
struct Rule {
    scope: String,
    light: String,
    dark: String,
}

/// Red, green and blue.
pub type Rgb = [u8; 3];

struct Paints {
    theme: Theme,
    inks: Vec<[Rgb; 2]>,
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
pub struct Language(&'static SyntaxReference);

impl Language {
    pub fn of_file(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let ending = path.extension().and_then(|ending| ending.to_str());
        GRAMMARS
            .find_syntax_by_extension(name)
            .or_else(|| Self::token(ending?))
            .map(Self)
    }

    /// The word after a code fence.
    pub fn named(name: &str) -> Option<Self> {
        Self::token(&name.to_ascii_lowercase()).map(Self)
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
        GRAMMARS
            .find_syntax_by_token(token)
            .filter(|syntax| syntax.name != "Plain Text")
    }

    pub fn reader(self) -> Reader {
        Reader {
            grammar: ParseState::new(self.0),
            paint: HighlightState::new(&Highlighter::new(&PAINTS.theme), ScopeStack::new()),
        }
    }
}

/// Where the reading of a text stands after some of its lines.
#[derive(Clone, PartialEq)]
pub struct Reader {
    grammar: ParseState,
    paint: HighlightState,
}

impl Reader {
    /// `line` comes without its line break.
    pub fn line(&mut self, line: &str) -> Vec<Piece> {
        if line.len() > LONGEST_LINE {
            return Vec::new();
        }
        let line = format!("{line}\n");
        let Ok(steps) = self.grammar.parse_line(&line, &GRAMMARS) else {
            return Vec::new();
        };
        let painter = Highlighter::new(&PAINTS.theme);
        let mut pieces: Vec<Piece> = Vec::new();
        for (style, part) in HighlightIterator::new(&mut self.paint, &steps, &line, &painter) {
            let Slot { r, g, a, .. } = style.foreground;
            let inks = (a != 0).then(|| PAINTS.inks[usize::from(u16::from_be_bytes([r, g]))]);
            let start = pieces.last().map_or(0, |piece| piece.end);
            let end = (start + part.len()).min(line.len() - 1);
            match pieces.last_mut() {
                Some(last) if last.inks == inks || start == end => last.end = end,
                _ => pieces.push(Piece { end, inks }),
            }
        }
        if pieces.iter().all(|piece| piece.inks.is_none()) {
            pieces.clear();
        }
        pieces
    }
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

struct ReadLine {
    text: String,
    pieces: Arc<[Piece]>,
    after: Reader,
}

/// The colors of a text that is being edited. A change reads again only from
/// its first line to where the reading meets the old one.
pub struct Living {
    language: Language,
    lines: Vec<ReadLine>,
}

impl Living {
    pub fn new(language: Language) -> Self {
        Self {
            language,
            lines: Vec::new(),
        }
    }

    pub fn read(&mut self, text: &str) -> Vec<Arc<[Piece]>> {
        let wanted = text.split('\n').collect::<Vec<_>>();
        let same = |(line, text): &(&ReadLine, &&str)| line.text == **text;
        let head = self.lines.iter().zip(&wanted).take_while(same).count();
        let tail = self.lines[head..]
            .iter()
            .rev()
            .zip(wanted[head..].iter().rev())
            .take_while(same)
            .count();
        let mut old = self.lines.split_off(head);
        let end = old.split_off(old.len() - tail);
        // What the old reading knew where the unchanged end begins.
        let known = old.last().map(|line| line.after.clone());
        let mut reader = self
            .lines
            .last()
            .map_or_else(|| self.language.reader(), |line| line.after.clone());
        let known = known.unwrap_or_else(|| reader.clone());
        for text in &wanted[head..wanted.len() - tail] {
            self.push(&mut reader, text);
        }
        let mut meets = reader == known;
        for line in end {
            if meets {
                self.lines.push(line);
            } else {
                self.push(&mut reader, &line.text);
                meets = reader == line.after;
            }
        }
        self.lines.iter().map(|line| line.pieces.clone()).collect()
    }

    fn push(&mut self, reader: &mut Reader, text: &str) {
        let pieces = reader.line(text).into();
        self.lines.push(ReadLine {
            text: text.to_owned(),
            pieces,
            after: reader.clone(),
        });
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
        let mut reader = Language::named(name).unwrap().reader();
        let pieces = reader.line(line);
        cut(line, &pieces)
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
        let language = Language::named("rust").unwrap();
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
            let fresh = Living::new(language).read(text);
            assert_eq!(living.read(text), fresh, "{text}");
        }
    }
}
