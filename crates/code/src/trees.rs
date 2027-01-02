//! Reading code as a tree, with the grammars of the Tree-sitter project. A
//! change reads again only the part of the tree that it is in.

use crate::{Ink, LONGEST_LINE, PAINTS, Piece, Pieces};
use std::{
    cell::Cell,
    ops::{ControlFlow, Range},
    sync::LazyLock,
    time::{Duration, Instant},
};
use streaming_iterator::StreamingIterator;
use syntect::parsing::Scope;
use tree_sitter::{
    InputEdit, ParseOptions, Parser, Point, Query, QueryCursor, QueryCursorOptions, Tree,
};

/// A language whose grammar is kept up well.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Bash,
    C,
    Cpp,
    Css,
    Go,
    JavaScript,
    Json,
    Python,
    Rust,
    Toml,
    Tsx,
    TypeScript,
    Yaml,
}

impl Kind {
    pub const ALL: [Self; 13] = [
        Self::Bash,
        Self::C,
        Self::Cpp,
        Self::Css,
        Self::Go,
        Self::JavaScript,
        Self::Json,
        Self::Python,
        Self::Rust,
        Self::Toml,
        Self::Tsx,
        Self::TypeScript,
        Self::Yaml,
    ];

    /// By the name that bat's grammar for it has.
    pub fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Bourne Again Shell (bash)" => Self::Bash,
            "C" => Self::C,
            "C++" => Self::Cpp,
            "CSS" => Self::Css,
            "Go" => Self::Go,
            "JavaScript" | "JavaScript (Babel)" => Self::JavaScript,
            "JSON" => Self::Json,
            "Python" => Self::Python,
            "Rust" => Self::Rust,
            "TOML" => Self::Toml,
            "TypeScript" => Self::TypeScript,
            "TypeScriptReact" => Self::Tsx,
            "YAML" => Self::Yaml,
            _ => return None,
        })
    }

    fn grammar(self) -> &'static Grammar {
        static KNOWN: [LazyLock<Grammar>; Kind::ALL.len()] = {
            macro_rules! each {
                ($($kind:ident)*) => { [$(LazyLock::new(|| Grammar::new(Kind::$kind))),*] };
            }
            each!(Bash C Cpp Css Go JavaScript Json Python Rust Toml Tsx TypeScript Yaml)
        };
        &KNOWN[self as usize]
    }

    fn language(self) -> tree_sitter::Language {
        match self {
            Self::Bash => tree_sitter_bash::LANGUAGE,
            Self::C => tree_sitter_c::LANGUAGE,
            Self::Cpp => tree_sitter_cpp::LANGUAGE,
            Self::Css => tree_sitter_css::LANGUAGE,
            Self::Go => tree_sitter_go::LANGUAGE,
            Self::JavaScript => tree_sitter_javascript::LANGUAGE,
            Self::Json => tree_sitter_json::LANGUAGE,
            Self::Python => tree_sitter_python::LANGUAGE,
            Self::Rust => tree_sitter_rust::LANGUAGE,
            Self::Toml => tree_sitter_toml_ng::LANGUAGE,
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            Self::Yaml => tree_sitter_yaml::LANGUAGE,
        }
        .into()
    }

    /// What the grammar comes with, and then what Butler says otherwise.
    fn queries(self) -> Vec<&'static str> {
        macro_rules! own {
            ($name:literal) => {
                include_str!(concat!("../queries/", $name, ".scm"))
            };
        }
        use {tree_sitter_javascript as javascript, tree_sitter_typescript as typescript};
        match self {
            Self::Bash => vec![tree_sitter_bash::HIGHLIGHT_QUERY, own!("bash")],
            Self::C => vec![tree_sitter_c::HIGHLIGHT_QUERY, own!("c")],
            Self::Cpp => vec![
                tree_sitter_c::HIGHLIGHT_QUERY,
                tree_sitter_cpp::HIGHLIGHT_QUERY,
                own!("c"),
                own!("cpp"),
            ],
            Self::Css => vec![tree_sitter_css::HIGHLIGHTS_QUERY, own!("css")],
            Self::Go => vec![tree_sitter_go::HIGHLIGHTS_QUERY, own!("go")],
            Self::JavaScript => vec![
                javascript::HIGHLIGHT_QUERY,
                javascript::JSX_HIGHLIGHT_QUERY,
                own!("ecma"),
                own!("jsx"),
                own!("javascript"),
            ],
            Self::Json => vec![tree_sitter_json::HIGHLIGHTS_QUERY, own!("json")],
            Self::Python => vec![tree_sitter_python::HIGHLIGHTS_QUERY, own!("python")],
            Self::Rust => vec![tree_sitter_rust::HIGHLIGHTS_QUERY, own!("rust")],
            Self::Toml => vec![tree_sitter_toml_ng::HIGHLIGHTS_QUERY, own!("toml")],
            Self::Tsx => vec![
                javascript::HIGHLIGHT_QUERY,
                javascript::JSX_HIGHLIGHT_QUERY,
                typescript::HIGHLIGHTS_QUERY,
                own!("ecma"),
                own!("jsx"),
                own!("typescript"),
            ],
            Self::TypeScript => vec![
                javascript::HIGHLIGHT_QUERY,
                typescript::HIGHLIGHTS_QUERY,
                own!("ecma"),
                own!("typescript"),
            ],
            Self::Yaml => vec![tree_sitter_yaml::HIGHLIGHTS_QUERY, own!("yaml")],
        }
    }
}

/// The scope, as themes know it, for a name that the grammars' queries use.
/// Butler's own queries name scopes themselves.
fn scope_of(name: &str) -> &str {
    match name {
        "attribute" => "entity.other.attribute-name",
        "boolean" | "constant.builtin" => "constant.language",
        "comment.documentation" => "comment",
        "constructor" | "type" => "entity.name.type",
        "delimiter" | "punctuation.special" => "punctuation",
        "escape" | "string.escape" => "constant.character.escape",
        "function" | "function.method" | "function.special" => "entity.name.function",
        "function.builtin" | "function.macro" | "function.method.builtin" => "support.function",
        "label" => "entity.name.label",
        "number" => "constant.numeric",
        "operator" => "keyword.operator",
        "property" => "variable.other.property",
        "string.special" => "string",
        "string.special.key" => "support.type.property-name",
        "string.special.regex" => "string.regexp",
        "string.special.symbol" => "constant.other.symbol",
        "tag" => "entity.name.tag",
        "type.builtin" => "support.type",
        "variable.builtin" => "variable.language",
        // Code within a string.
        "embedded" => "source",
        scope => scope,
    }
}

struct Grammar {
    language: tree_sitter::Language,
    query: Query,
    /// For each name that the query gives.
    inks: Vec<Ink>,
}

impl Grammar {
    fn new(kind: Kind) -> Self {
        let language = kind.language();
        let query = Query::new(&language, &kind.queries().join("\n"))
            .unwrap_or_else(|error| panic!("the bundled query for {kind:?}: {error}"));
        let inks = query.capture_names().iter().map(|name| {
            let scope = Scope::new(scope_of(name)).expect("a bundled scope is valid");
            PAINTS.of_scope(scope)
        });
        Self {
            inks: inks.collect(),
            language,
            query,
        }
    }
}

/// A part of the text, and the color that all of it has except for the parts
/// within that have their own.
struct Span {
    bytes: Range<usize>,
    pattern: usize,
    ink: Ink,
}

/// Where the lines of a text begin.
fn starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(memchr::memchr_iter(b'\n', text.as_bytes()).map(|at| at + 1))
        .collect()
}

fn point(starts: &[usize], at: usize) -> Point {
    let row = starts.partition_point(|start| *start <= at) - 1;
    Point::new(row, at - starts[row])
}

/// How long a reading may take. Code takes about a tenth of this. Text that is
/// no code at all, like a thousand open brackets, could take minutes.
struct Patience {
    until: Instant,
    over: Cell<bool>,
}

impl Patience {
    /// The tests share a busy computer, and compare what a grammar found.
    const LEAST: Duration = Duration::from_millis(if cfg!(test) { 2_000 } else { 250 });

    fn with(text: &str) -> Self {
        let bytes = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let time = Self::LEAST + Duration::from_micros(2) * bytes;
        Self {
            until: Instant::now() + time,
            over: Cell::new(false),
        }
    }

    fn check(&self) -> ControlFlow<()> {
        if self.over.get() || Instant::now() > self.until {
            self.over.set(true);
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }
}

pub struct Reading {
    grammar: &'static Grammar,
    parser: Parser,
    known: Option<Known>,
}

struct Known {
    text: String,
    starts: Vec<usize>,
    tree: Tree,
}

impl Reading {
    pub fn new(kind: Kind) -> Self {
        let grammar = kind.grammar();
        let mut parser = Parser::new();
        parser
            .set_language(&grammar.language)
            .expect("the grammar is of a version that the parser reads");
        Self {
            grammar,
            parser,
            known: None,
        }
    }

    /// Brings `pieces`, one for each line that was read, up to `text`, and
    /// says how many lines at its beginning are as they were. Gives up with
    /// `None` on a text that it cannot read in good time; `pieces` are then
    /// of no use, and neither is this reading.
    pub fn read(&mut self, text: &str, pieces: &mut Vec<Pieces>) -> Option<usize> {
        let patience = Patience::with(text);
        let starts = starts(text);
        let old = self.known.take();
        let old = old.map(|mut old| {
            let (from, until) = difference(&old.text, text);
            let edit = InputEdit {
                start_byte: from,
                old_end_byte: old.text.len() - until,
                new_end_byte: text.len() - until,
                start_position: point(&starts, from),
                old_end_position: point(&old.starts, old.text.len() - until),
                new_end_position: point(&starts, text.len() - until),
            };
            old.tree.edit(&edit);
            (old, edit)
        });
        let tree = self.parser.parse_with_options(
            &mut |at, _| text.as_bytes().get(at..).unwrap_or_default(),
            old.as_ref().map(|(old, _)| &old.tree),
            Some(ParseOptions::new().progress_callback(&mut |_| patience.check())),
        )?;
        let mut changed = Vec::new();
        let mut kept = 0;
        match &old {
            Some((old, edit)) => {
                let (first, last) = (edit.start_position.row, edit.new_end_position.row);
                kept = first;
                pieces.splice(
                    first..=edit.old_end_position.row,
                    std::iter::repeat_n(Pieces::default(), last + 1 - first),
                );
                changed.push(first..last + 1);
                changed.extend(
                    old.tree
                        .changed_ranges(&tree)
                        .map(|range| range.start_point.row..range.end_point.row + 1),
                );
            }
            None => {
                pieces.clear();
                pieces.resize(starts.len(), Pieces::default());
                changed.push(0..starts.len());
            }
        }
        for lines in joined(changed) {
            kept = kept.min(self.paint(text, &starts, &tree, lines, &patience, pieces)?);
        }
        self.known = Some(Known {
            text: text.to_owned(),
            starts,
            tree,
        });
        Some(kept)
    }

    /// Gives the first line whose colors are others now.
    fn paint(
        &self,
        text: &str,
        starts: &[usize],
        tree: &Tree,
        lines: Range<usize>,
        patience: &Patience,
        pieces: &mut [Pieces],
    ) -> Option<usize> {
        let lines = lines.start..lines.end.min(starts.len());
        let end = starts.get(lines.end).copied().unwrap_or(text.len());
        let bytes = starts[lines.start]..end;
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(bytes.clone());
        let mut spans = Vec::new();
        let mut check = |_: &_| patience.check();
        let mut found = cursor.captures_with_options(
            &self.grammar.query,
            tree.root_node(),
            text.as_bytes(),
            QueryCursorOptions::new().progress_callback(&mut check),
        );
        while let Some((found, index)) = found.next() {
            let capture = found.captures()[*index];
            spans.push(Span {
                bytes: capture.node.byte_range(),
                pattern: found.pattern_index,
                ink: self.grammar.inks[capture.index as usize],
            });
        }
        if patience.over.get() {
            return None;
        }
        // Outer before inner, and for the same words the later pattern last.
        spans.sort_by_key(|span| (span.bytes.start, usize::MAX - span.bytes.end, span.pattern));
        let mut painter = Painter {
            text,
            starts,
            line: lines.start,
            at: bytes.start,
            until: end,
            open: Vec::new(),
            pieces,
            first: usize::MAX,
        };
        let mut within: Vec<(usize, Ink)> = Vec::new();
        for Span { bytes, ink, .. } in spans {
            while let Some((end, ink)) = within.last().copied()
                && end <= bytes.start
            {
                painter.fill(end, ink);
                within.pop();
            }
            let around = within.last().and_then(|(_, ink)| *ink);
            painter.fill(bytes.start, around);
            // Nothing reaches out of what it is in, but a broken tree might.
            let end = within
                .last()
                .map_or(bytes.end, |(end, _)| bytes.end.min(*end));
            within.push((end, ink));
        }
        while let Some((end, ink)) = within.pop() {
            painter.fill(end, ink);
        }
        Some(painter.finish())
    }
}

/// Cuts what it is told into lines.
struct Painter<'text> {
    text: &'text str,
    starts: &'text [usize],
    line: usize,
    at: usize,
    until: usize,
    open: Vec<Piece>,
    pieces: &'text mut [Pieces],
    /// The first line that had other colors.
    first: usize,
}

impl Painter<'_> {
    /// From where it stands until `end`.
    fn fill(&mut self, end: usize, inks: Ink) {
        let end = end.min(self.until);
        while self.at < end {
            let start = self.starts[self.line];
            let next = self.starts.get(self.line + 1).copied();
            let line_end = next.map_or(self.text.len(), |next| next - 1);
            let to = end.min(line_end);
            if to > self.at {
                self.add(to - start, inks, start);
            }
            self.at = to;
            if end <= line_end {
                break;
            }
            self.close();
            self.at = line_end + 1;
        }
    }

    /// The fewer pieces, the faster a line is laid out. The color of a space
    /// is not seen, so it takes the one of its neighbor.
    fn add(&mut self, end: usize, inks: Ink, start: usize) {
        let blank = |part: Range<usize>| {
            self.text[part]
                .bytes()
                .all(|letter| matches!(letter, b' ' | b'\t'))
        };
        let here = blank(self.at..start + end);
        let indented = self.open.len() == 1 && blank(start..start + self.open[0].end);
        match self.open.last_mut() {
            Some(last) if last.inks == inks || here => last.end = end,
            Some(last) if indented => *last = Piece { end, inks },
            _ => self.open.push(Piece { end, inks }),
        }
    }

    fn close(&mut self) {
        let start = self.starts[self.line];
        let next = self.starts.get(self.line + 1).copied();
        let length = next.map_or(self.text.len(), |next| next - 1) - start;
        if self.open.last().is_some_and(|piece| piece.inks.is_none()) {
            self.open.pop();
        }
        if length > LONGEST_LINE {
            self.open.clear();
        }
        if *self.pieces[self.line] != *self.open {
            self.pieces[self.line] = self.open.as_slice().into();
            self.first = self.first.min(self.line);
        }
        self.open.clear();
        self.line += 1;
    }

    fn finish(mut self) -> usize {
        self.fill(self.until, None);
        // The last line of a text has no end that would close it.
        if self.until == self.text.len() && self.line < self.starts.len() {
            self.close();
        }
        self.first
    }
}

/// How much two texts have in common at their beginning and at their end.
fn difference(old: &str, new: &str) -> (usize, usize) {
    /// Comparing this much at once is a lot faster than byte by byte.
    const BLOCK: usize = 64;
    let same = |(old, new): &(&u8, &u8)| old == new;
    let blocks = |(old, new): &(&[u8; BLOCK], &[u8; BLOCK])| old == new;
    let (one, other) = (old.as_bytes(), new.as_bytes());
    let (one_blocks, other_blocks) = (one.as_chunks().0, other.as_chunks().0);
    let pairs = one_blocks.iter().zip(other_blocks);
    let mut from = pairs.take_while(blocks).count() * BLOCK;
    from += one[from..]
        .iter()
        .zip(&other[from..])
        .take_while(same)
        .count();
    from = old.floor_char_boundary(from);
    let (one, other) = (&one[from..], &other[from..]);
    let (one_blocks, other_blocks) = (one.as_rchunks().1, other.as_rchunks().1);
    let pairs = one_blocks.iter().rev().zip(other_blocks.iter().rev());
    let mut until = pairs.take_while(blocks).count() * BLOCK;
    until += one[..one.len() - until]
        .iter()
        .rev()
        .zip(other[..other.len() - until].iter().rev())
        .take_while(same)
        .count();
    (from, old.len() - old.ceil_char_boundary(old.len() - until))
}

/// Ranges that touch become one.
fn joined(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut whole: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match whole.last_mut() {
            Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
            _ => whole.push(range),
        }
    }
    whole
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    /// A short file in each language.
    fn samples() -> Vec<(Kind, String)> {
        let endings = [
            "c", "cpp", "css", "go", "js", "json", "py", "rs", "sh", "toml", "ts", "tsx", "yaml",
        ];
        assert_eq!(endings.len(), Kind::ALL.len());
        let read = |ending| {
            let path = format!("{}/samples/sample.{ending}", env!("CARGO_MANIFEST_DIR"));
            let Some(crate::Language(crate::Grammar::Tree(kind, _))) =
                crate::Language::of_file(Path::new(&path))
            else {
                panic!("{ending} is not read as a tree");
            };
            let text = fs::read_to_string(path).unwrap();
            (kind, text.replace('\r', ""))
        };
        endings.into_iter().map(read).collect()
    }

    fn fresh(kind: Kind, text: &str) -> Vec<Pieces> {
        let mut pieces = Vec::new();
        Reading::new(kind).read(text, &mut pieces).unwrap();
        pieces
    }

    #[test]
    fn each_language_has_its_grammar_and_its_colors() {
        // The scope whose color the first such word has, "" for plain.
        let wanted = |kind| match kind {
            Kind::Bash => {
                "local:keyword tar:entity.name.function --gzip:constant docs:string ||:keyword.operator"
            }
            Kind::C => {
                "typedef:keyword size_t:storage.type strcmp:entity.name.function LIMIT];:constant full:comment"
            }
            Kind::Cpp => {
                "namespace:keyword Shape:entity.name.type area:entity.name.function nullptr:constant.language side_):"
            }
            Kind::Css => {
                "@media:keyword rem:keyword.other.unit card.:comment calc:entity.name.function auto:constant hover:entity.other.attribute-name.pseudo-class"
            }
            Kind::Go => {
                "func:keyword Square:entity.name.type Area:entity.name.function nil:constant.language largest:entity.name.function has:comment"
            }
            Kind::JavaScript => {
                "class:keyword require:entity.name.function Echo:entity.name.type text/plain:string typeof:keyword PORT:variable.other.constant"
            }
            Kind::Json => {
                "name:support.type.property-name.json butler:string true:constant.language null:constant.language"
            }
            Kind::Python => {
                "Counts:comment class:keyword Words::entity.name.type property:entity.name.function.decorator most:entity.name.function utf-8:string MAX_WORDS:constant"
            }
            Kind::Rust => {
                "pub:keyword VecDeque:entity.name.type is_old:entity.name.function LIMIT:constant self:variable.language.rust queue.push_back: println:support.function trim:entity.name.function"
            }
            Kind::Toml => {
                "[[:punctuation dependencies:entity.name.type version:entity.name.tag 0.1.0:string true:constant.language"
            }
            Kind::Tsx => {
                "interface:keyword Props:entity.name.type useState(:entity.name.function section:entity.name.tag Header:support.class panel:string className:entity.other.attribute-name"
            }
            Kind::TypeScript => {
                "export:keyword Status:entity.name.type load:entity.name.function utf8:string undefined:constant.language newest:comment limit:variable.parameter"
            }
            Kind::Yaml => {
                "name:entity.name.tag Tests:string false:constant.language 20:constant.numeric cargo:string"
            }
        };
        for (kind, text) in samples() {
            let pieces = fresh(kind, &text);
            for wish in wanted(kind).split(' ') {
                let (word, scope) = wish.rsplit_once(':').unwrap();
                let at = text.find(word).unwrap();
                let point = point(&starts(&text), at);
                let (pieces, column) = (&pieces[point.row], point.column);
                let found = pieces.iter().find(|piece| piece.end > column);
                let ink = Scope::new(scope).ok().filter(|_| !scope.is_empty());
                assert_eq!(
                    found.and_then(|piece| piece.inks),
                    ink.and_then(|scope| PAINTS.of_scope(scope)),
                    "{kind:?}: {wish}"
                );
            }
        }
    }

    /// Typing leaves the same colors as opening the file again, also while
    /// what was typed is no code yet.
    #[test]
    fn a_change_gives_the_colors_of_a_fresh_reading() {
        const WORDS: [&str; 20] = [
            "x", "(", ")", "{", "}", "[", "\"", "'", "/*", "*/", "//", "#", "\n", " ", "if ", "=",
            ";", ":", "<", "日",
        ];
        let mut seed = 7_u64;
        let mut random = move |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        for (kind, mut text) in samples() {
            let mut living = Reading::new(kind);
            let mut pieces = Vec::new();
            living.read(&text, &mut pieces).unwrap();
            for _ in 0..40 {
                let at = text.floor_char_boundary(random(text.len() + 1));
                if random(3) == 0 {
                    let end = text.ceil_char_boundary(at + random(40));
                    text.replace_range(at..end, "");
                } else {
                    text.insert_str(at, WORDS[random(WORDS.len())]);
                }
                let before = pieces.clone();
                let kept = living.read(&text, &mut pieces).unwrap();
                assert_eq!(pieces, fresh(kind, &text), "{kind:?}: {text}");
                assert_eq!(before[..kept], pieces[..kept]);
            }
        }
    }
}
