//! Colors for code in chats, diffs and files: bat's grammars painted with the
//! Pierre themes T3 Code uses, in light and dark at once.

use incular::prelude::Color;
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::HashMap,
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

static GRAMMARS: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

#[derive(Deserialize)]
struct Rule {
    scope: String,
    light: String,
    dark: String,
}

struct Paints {
    theme: Theme,
    inks: Vec<[Color; 2]>,
}

/// The theme's "color" of a rule is its place in `inks`, so that one reading
/// of the code serves both schemes. Transparent stands for no rule.
static PAINTS: LazyLock<Paints> = LazyLock::new(|| {
    let rules: Vec<Rule> = serde_json::from_str(include_str!("../assets/code-colors.json"))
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

fn hex(color: &str) -> Color {
    let value =
        u32::from_str_radix(color.trim_start_matches('#'), 16).expect("a bundled color is #rrggbb");
    let [_, red, green, blue] = value.to_be_bytes();
    Color::rgba(red, green, blue, 255)
}

/// Part of a line, from the end of the one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub end: usize,
    inks: Option<[Color; 2]>,
}

impl Piece {
    /// `None` leaves the color of the text around it.
    pub fn color(&self) -> Option<Color> {
        self.inks
            .map(|[light, dark]| readable(if crate::theme::is_dark() { dark } else { light }))
    }
}

/// The gray of brackets, commas and dots. Comments are the other gray, so
/// this one is kept further from the page than they are.
const PUNCTUATION: [Color; 2] = [
    Color::rgba(0x4b, 0x4b, 0x4b, 255),
    Color::rgba(0x63, 0x63, 0x63, 255),
];

/// Pierre's dark colors are made for a black page. Here each is moved toward
/// white until it reads on what code stands on: its box in a reply, and a
/// changed word in a diff. A light theme's box can be darker than the usual
/// one, so there the colors may move toward black.
fn readable(ink: Color) -> Color {
    let dark = crate::theme::is_dark();
    if !dark && crate::theme::themed(|_| ()).is_none() {
        return ink; // The bundled light colors already allow for all this.
    }
    let surface = crate::theme::rgba(244, 244, 245, 255);
    let page = crate::theme::rgba(252, 252, 252, 255);
    thread_local! {
        static KNOWN: RefCell<HashMap<[Color; 3], Color>> = RefCell::default();
    }
    let key = [ink, surface, page];
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).copied()) {
        return known;
    }
    let least = if PUNCTUATION.contains(&ink) { 5.5 } else { 4.5 };
    // The green of an added word is the lightest that a dark diff has.
    let word = toward(page, Color::rgba(94, 204, 113, 255), 0.34);
    let reads =
        |ink| contrast(ink, surface) >= least && (!dark || contrast(ink, word) >= least * 0.75);
    let end = if dark { 255 } else { 0 };
    let end = Color::rgba(end, end, end, 255);
    let shown = (0..=25_u8)
        .map(|step| toward(ink, end, f32::from(step) / 25.0))
        .find(|ink| reads(*ink))
        .unwrap_or(end);
    KNOWN.with_borrow_mut(|known| {
        if known.len() > 4096 {
            known.clear();
        }
        known.insert(key, shown);
    });
    shown
}

fn toward(from: Color, to: Color, share: f32) -> Color {
    let part = |from: u8, to: u8| {
        let (from, to) = (f32::from(from), f32::from(to));
        (from + (to - from) * share).round() as u8
    };
    Color::rgba(
        part(from.red, to.red),
        part(from.green, to.green),
        part(from.blue, to.blue),
        255,
    )
}

/// The contrast of WCAG 2, from 1 to 21.
fn contrast(one: Color, other: Color) -> f32 {
    let luminance = |color: Color| {
        let [red, green, blue] = [color.red, color.green, color.blue].map(|channel| {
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
) -> impl Iterator<Item = (&'text str, Option<Color>)> {
    let mut parts = Vec::with_capacity(pieces.len() + 1);
    let mut start = 0;
    for piece in pieces {
        if let Some(part) = text.get(start..piece.end).filter(|part| !part.is_empty()) {
            parts.push((part, piece.color()));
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
    fn code_reads_on_every_theme_and_brackets_stand_out_from_comments() {
        let library = butler::themes::Library::open(None);
        for theme in library.all() {
            for dark in [false, true] {
                crate::theme::set_dark(dark);
                crate::theme::set_colors(theme.colors(dark));
                let surface = crate::theme::rgba(244, 244, 245, 255);
                for [light, night] in &PAINTS.inks {
                    let shown = readable(if dark { *night } else { *light });
                    assert!(contrast(shown, surface) >= 4.4, "{} {dark}", theme.name);
                }
                let comment = readable(if dark {
                    Color::rgba(0x73, 0x73, 0x73, 255)
                } else {
                    Color::rgba(0x5c, 0x5c, 0x5c, 255)
                });
                let bracket = readable(PUNCTUATION[usize::from(dark)]);
                assert!(contrast(bracket, surface) > contrast(comment, surface));
            }
        }
        crate::theme::set_colors(None);
        crate::theme::set_dark(false);
    }

    #[test]
    fn the_grammars_bring_their_notices() {
        let listing = two_face::acknowledgement::listing().to_md();
        if std::env::var_os("BUTLER_WRITE_NOTICES").is_some() {
            std::fs::write("LICENSES/Bat-Grammars.txt", &listing).unwrap();
        }
        assert_eq!(include_str!("../LICENSES/Bat-Grammars.txt"), listing);
    }

    fn inks(name: &str, line: &str) -> Vec<(String, Option<Color>)> {
        let mut reader = Language::named(name).unwrap().reader();
        let pieces = reader.line(line);
        cut(line, &pieces)
            .map(|(part, color)| (part.to_owned(), color))
            .collect()
    }

    fn ink_of(name: &str, line: &str, word: &str) -> Option<Color> {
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
        let string = Some(hex("#106a2b"));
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
        assert_eq!(ink_of("rust", "a(\"text\")", "text"), string);
        assert_eq!(ink_of("toml", "name = \"text\"", "text"), string);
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
