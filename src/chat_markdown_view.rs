//! Renders an agent reply. Sizes, margins and colors follow ChatMarkdown and
//! the `.chat-markdown` rules in T3 Code v0.1.11's index.css (light theme).

use crate::{
    empty_workspace::{ink_color, muted_color, rule_color},
    file_markdown_view::{css_text, markdown_ink_color},
    thread_details::ClipboardWriter,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    chat_markdown::{Alert, Align as ColumnAlign, Block, ListItem, Span, parse},
    file_markdown_links::{FileReference, LocalTarget, inline_code_candidate},
};
use incular::{
    prelude::*,
    text::{TextSpanGesture, TextSpanGestureKind},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
};
use syntect::{easy::HighlightLines, highlighting::ThemeSet, parsing::SyntaxSet};

fn link_color() -> Color {
    crate::theme::rgba(27, 78, 216, 255)
}
fn code_fill_color() -> Color {
    crate::theme::rgba(244, 244, 245, 255)
}
fn code_rule_color() -> Color {
    crate::theme::rgba(228, 228, 231, 179)
}
fn inline_code_color() -> Color {
    crate::theme::rgba(229, 229, 230, 255)
}
/// Highlighting a very long block would stall the frame it appears in.
const HIGHLIGHT_LIMIT: usize = 100 * 1024;
const CACHE_LIMIT: usize = 256;

pub(crate) fn mono() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "Liberation Mono"
    }
}

type Highlighted = Rc<Vec<(String, Color)>>;

#[derive(Default)]
struct Caches {
    blocks: HashMap<u64, Rc<Vec<Block>>>,
    code: HashMap<u64, Highlighted>,
    wrap: HashMap<u64, Signal<bool>>,
}

thread_local! {
    static WRAP: Cell<bool> = const { Cell::new(true) };
    static CACHES: RefCell<Caches> = RefCell::default();
}

fn key(parts: &[&str]) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

fn cached<T: Clone>(
    pick: impl Fn(&mut Caches) -> &mut HashMap<u64, T>,
    key: u64,
    make: impl FnOnce() -> T,
) -> T {
    if let Some(found) = CACHES.with_borrow_mut(|caches| pick(caches).get(&key).cloned()) {
        return found;
    }
    let made = make();
    CACHES.with_borrow_mut(|caches| {
        let map = pick(caches);
        if map.len() >= CACHE_LIMIT {
            map.clear();
        }
        map.insert(key, made.clone());
    });
    made
}

/// Whether code blocks start wrapped. A change applies to all of them.
pub fn wrap_code(wrap: bool) {
    if WRAP.replace(wrap) != wrap {
        CACHES.with_borrow_mut(|caches| caches.wrap.clear());
    }
}

/// What a reply can reach outside its own text.
#[derive(Clone, Copy)]
pub struct Page<'a> {
    pub clipboard: &'a ClipboardWriter,
    pub files: Option<&'a FileLinks>,
}

/// Opens the project files that a reply names, beside the chat.
#[derive(Clone)]
pub struct FileLinks {
    pub root: PathBuf,
    pub open: Rc<dyn Fn(PathBuf, Option<usize>)>,
}

impl FileLinks {
    /// The words shown for a file of this project and where it is. The path
    /// is checked again when it is opened.
    fn target(&self, span: &Span) -> Option<(String, LocalTarget)> {
        let written = match &span.link {
            Some(link) => link.strip_prefix("file://").unwrap_or(link).to_owned(),
            None if span.style.code => inline_code_candidate(&span.text)?,
            None => return None,
        };
        let inside = Path::new(&written)
            .strip_prefix(&self.root)
            .ok()
            .and_then(Path::to_str)
            .map(|path| format!("./{path}"));
        let reference = FileReference::parse(inside.as_deref().unwrap_or(&written))?;
        let target = reference.resolve_in(Path::new(""))?;
        let label = if span.link.is_none() || reference.label_names_file(&span.text) {
            reference.chip_label()
        } else {
            span.text.clone()
        };
        Some((label, target))
    }
}

thread_local! {
    // A span's tap handler has to be Send, which the window's state is not
    // (INCULAR-GAPS.md, IG-025). One chat is on screen, so one slot is enough.
    static OPEN_FILE: RefCell<Option<Rc<dyn Fn(PathBuf, Option<usize>)>>> = const { RefCell::new(None) };
}

/// `live` text changes with every delta, so it is not worth remembering.
pub fn view(source: &str, live: bool, page: &Page<'_>) -> Widget {
    let blocks = if live {
        Rc::new(parse(source))
    } else {
        cached(
            |caches| &mut caches.blocks,
            key(&[source]),
            || Rc::new(parse(source)),
        )
    };
    if let Some(files) = page.files {
        OPEN_FILE.set(Some(files.open.clone()));
    }
    flow(&blocks, page)
}

/// CSS margins collapse: the gap is the larger of the two neighbours'.
fn margins(block: &Block) -> (f32, f32) {
    match block {
        Block::Heading { .. } => (20.0, 8.0),
        Block::Rule => (16.0, 16.0),
        _ => (10.4, 10.4),
    }
}

fn flow(blocks: &[Block], page: &Page<'_>) -> Widget {
    let mut previous = 0.0_f32;
    let rows = blocks.iter().enumerate().map(|(index, item)| {
        let (top, bottom) = margins(item);
        let gap = if index == 0 { 0.0 } else { previous.max(top) };
        previous = bottom;
        Container::new()
            .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
            .child(block(item, page))
            .into()
    });
    Column::new(rows.collect::<Vec<Widget>>())
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn block(block: &Block, page: &Page<'_>) -> Widget {
    match block {
        Block::Paragraph(spans) => inline(
            spans,
            css_text(14.0, 22.75).color(markdown_ink_color()),
            page.files,
        ),
        Block::Heading { level, spans } => {
            let size = match level {
                1 => 20.0,
                2 => 18.0,
                3 => 16.0,
                _ => 14.0,
            };
            inline(
                spans,
                css_text(size, size * 1.3)
                    .font_weight(FontWeight::W600)
                    .color(if *level == 6 {
                        muted_color()
                    } else {
                        ink_color()
                    }),
                page.files,
            )
            .semantics(incular::widgets::internal::ExplicitSemantics::new(
                SemanticRole::Heading,
            ))
        }
        Block::List { start, items } => list(*start, items, page),
        Block::Quote { alert, blocks } => quote(*alert, blocks, page),
        Block::Code { language, text } => code(language, text, page),
        Block::Table {
            align,
            header,
            rows,
        } => table(page.files, align, header, rows),
        Block::Rule => Container::new().height(1.0).color(rule_color()).into(),
    }
}

fn inline(spans: &[Span], base: TextStyle, files: Option<&FileLinks>) -> Widget {
    if let [only] = spans
        && only.style == Default::default()
        && only.link.is_none()
    {
        return Text::new(&only.text).style(base).into();
    }
    let size = base.size;
    let children = spans.iter().map(|span| {
        if let Some((label, target)) = files.and_then(|files| files.target(span)) {
            return TextSpan::new(label)
                .style(TextStyle::new().color(link_color()))
                .mouse_cursor(MouseCursor::Click)
                .recognizer(TextSpanGesture::new(TextSpanGestureKind::Tap, move || {
                    let open = OPEN_FILE.with_borrow(Clone::clone);
                    if let Some(open) = open {
                        open(target.path.clone(), target.line);
                    }
                }));
        }
        let mut style = TextStyle::new();
        if span.style.strong {
            style = style.font_weight(FontWeight::W600);
        }
        if span.style.emphasis {
            style = style.font_style(FontStyle::Italic);
        }
        if span.style.struck {
            style = style.decoration(TextDecoration::LINE_THROUGH);
        }
        if span.style.code {
            style = style
                .font_family(mono())
                .font_size(size * 0.85)
                .color(ink_color())
                .background_color(inline_code_color());
        }
        let target = span.link.as_deref().and_then(external);
        if target.is_some() {
            style = style.color(link_color());
        }
        let piece = TextSpan::new(&span.text).style(style);
        match target {
            Some(url) => piece
                .mouse_cursor(MouseCursor::Click)
                .recognizer(TextSpanGesture::new(TextSpanGestureKind::Tap, move || {
                    if open::that_detached(&url).is_err() {
                        eprintln!("Butler could not open a link in the browser.");
                    }
                })),
            None => piece,
        }
    });
    RichText::new(TextSpan::empty().style(base).children(children)).into()
}

/// Only web and mail addresses leave the app. A reply can contain anything,
/// so file paths and custom schemes stay plain text.
fn external(link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.into())
}

fn list(start: Option<u64>, items: &[ListItem], page: &Page<'_>) -> Widget {
    let digits = start.map_or(0, |start| (start + items.len() as u64).to_string().len());
    let gutter = if start.is_some() {
        12.0 + 8.0 * digits as f32
    } else {
        20.0
    };
    let rows = items.iter().enumerate().map(|(index, item)| {
        let marker: Widget = match (item.checked, start) {
            (Some(done), _) => Container::new()
                .padding(EdgeInsets::only(0.0, 4.4, 0.0, 0.0))
                .child(checkbox(done))
                .into(),
            (None, Some(start)) => Text::new(format!("{}.", start + index as u64))
                .style(css_text(14.0, 22.75).color(muted_color()))
                .into(),
            (None, None) => Text::new("•")
                .style(css_text(14.0, 22.75).color(muted_color()))
                .into(),
        };
        Row::new([
            Widget::from(Container::new().width(gutter).child(marker)),
            Expanded::new(flow(&item.blocks, page)).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into()
    });
    Column::new(rows.collect::<Vec<Widget>>())
        .spacing(4.0)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

pub(crate) fn checkbox(done: bool) -> Widget {
    let mut face = Container::new()
        .width(14.0)
        .height(14.0)
        .alignment(Alignment::CENTER)
        .decoration(
            BoxDecoration::new()
                .color(if done {
                    link_color()
                } else {
                    Color::TRANSPARENT
                })
                .border(Border::new(
                    1.0,
                    if done {
                        link_color()
                    } else {
                        crate::theme::rgba(212, 212, 216, 255)
                    },
                ))
                .border_radius(BorderRadius::circular(4.0)),
        );
    if done {
        face = face.child(crate::settings_icons::icon(
            "check",
            10.0,
            crate::theme::rgba(255, 255, 255, 255),
        ));
    }
    face.into()
}

fn quote(alert: Option<Alert>, blocks: &[Block], page: &Page<'_>) -> Widget {
    let mut rows = Vec::new();
    let line = match alert {
        None => crate::theme::rgba(47, 47, 49, 89),
        Some(kind) => {
            let (label, icon, [r, g, b], title) = match kind {
                Alert::Note => ("Note", "info", [43, 127, 255], [21, 93, 252]),
                Alert::Tip => ("Tip", "lightbulb", [0, 188, 125], [0, 153, 102]),
                Alert::Important => (
                    "Important",
                    "message-square-warning",
                    [173, 70, 255],
                    [152, 16, 250],
                ),
                Alert::Warning => ("Warning", "triangle-alert", [254, 154, 0], [225, 113, 0]),
                Alert::Caution => ("Caution", "octagon-alert", [251, 44, 54], [231, 0, 11]),
            };
            let title = crate::theme::rgba(title[0], title[1], title[2], 255);
            rows.push(
                Row::new([
                    crate::settings_icons::icon(icon, 14.0, title),
                    Text::new(label)
                        .style(
                            css_text(14.0, 22.75)
                                .font_weight(FontWeight::W500)
                                .color(title),
                        )
                        .into(),
                ])
                .spacing(6.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            );
            crate::theme::rgba(r, g, b, 179)
        }
    };
    rows.push(flow(blocks, page));
    let body = Container::new()
        .padding(EdgeInsets::only(12.0, 0.0, 0.0, 0.0))
        .decoration(
            BoxDecoration::new().directional_border(BorderDirectional::only(
                BorderSide::NONE,
                BorderSide::solid(line, 2.0),
                BorderSide::NONE,
                BorderSide::NONE,
            )),
        )
        .child(
            Column::new(rows)
                .spacing(6.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        );
    body.into()
}

fn code(language: &str, text: &str, page: &Page<'_>) -> Widget {
    let scheme = if crate::theme::is_dark() {
        "dark"
    } else {
        "light"
    };
    let id = key(&[language, text, scheme]);
    let wrapped = cached(|caches| &mut caches.wrap, id, || Signal::new(WRAP.get()));
    let pieces = cached(
        |caches| &mut caches.code,
        id,
        || Rc::new(highlight(language, text)),
    );
    let label = if language.is_empty() {
        "text"
    } else {
        language
    }
    .to_owned();
    let payload = text.to_owned();
    let clipboard = page.clipboard.clone();
    Builder::new(move |_| {
        let wrap = wrapped.get();
        let toggle = wrapped.clone();
        let button = |label: &str, name: &str, fill: Color| {
            Button::with_child(
                label,
                crate::settings_icons::icon(name, 12.0, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(24.0, 24.0))
                    .padding(EdgeInsets::ZERO)
                    .background(fill),
            )
        };
        let (action, copied) = (clipboard.clone(), payload.clone());
        let header = Container::new()
            .padding(EdgeInsets::only(12.0, 6.0, 6.0, 0.0))
            .child(
                Row::new([
                    Widget::from(Expanded::new(
                        Text::new(&label).style(
                            css_text(10.0, 13.75)
                                .font_family(mono())
                                .color(muted_color()),
                        ),
                    )),
                    button(
                        if wrap {
                            "Disable line wrap"
                        } else {
                            "Wrap lines"
                        },
                        "text-wrap",
                        if wrap {
                            rule_color()
                        } else {
                            Color::TRANSPARENT
                        },
                    )
                    .on_click(move || toggle.update(|wrap| *wrap = !*wrap))
                    .into(),
                    button("Copy code", "copy", Color::TRANSPARENT)
                        .on_click(move || action.write(copied.clone()))
                        .into(),
                ])
                .spacing(2.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let spans = pieces
            .iter()
            .map(|(text, color)| TextSpan::new(text).style(TextStyle::new().color(*color)));
        let text = RichText::new(
            TextSpan::empty()
                .style(
                    css_text(13.0, 17.875)
                        .font_family(mono())
                        .color(ink_color()),
                )
                .children(spans),
        )
        .soft_wrap(wrap);
        let content: Widget = if wrap {
            text.into()
        } else {
            SingleChildScrollView::new(text)
                .scroll_direction(Axis::Horizontal)
                .into()
        };
        Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(code_fill_color())
                    .border(Border::new(1.0, code_rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Column::new([
                    Widget::from(header),
                    Container::new()
                        .padding(EdgeInsets::symmetric(14.4, 12.8))
                        .child(content)
                        .into(),
                ])
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    })
    .into()
}

fn highlight(language: &str, text: &str) -> Vec<(String, Color)> {
    static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
    static THEMES: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);
    let plain = || vec![(text.to_owned(), ink_color())];
    if language.is_empty() || text.len() > HIGHLIGHT_LIMIT {
        return plain();
    }
    // Names agents use that the bundled grammars list under another name.
    let token = match language.to_ascii_lowercase().as_str() {
        "typescript" | "ts" | "tsx" | "jsx" | "mjs" | "cjs" => "js".to_owned(),
        "jsonc" | "json5" => "json".to_owned(),
        "shell" | "console" | "zsh" | "fish" => "sh".to_owned(),
        other => other.to_owned(),
    };
    let Some(syntax) = SYNTAXES.find_syntax_by_token(&token) else {
        return plain();
    };
    let mut lines = HighlightLines::new(
        syntax,
        &THEMES.themes[if crate::theme::is_dark() {
            "base16-ocean.dark"
        } else {
            "InspiredGitHub"
        }],
    );
    let mut pieces: Vec<(String, Color)> = Vec::new();
    for line in syntect::util::LinesWithEndings::from(text) {
        let Ok(ranges) = lines.highlight_line(line, &SYNTAXES) else {
            return plain();
        };
        for (style, part) in ranges {
            let ink = style.foreground;
            let color = Color::rgba(ink.r, ink.g, ink.b, 255);
            match pieces.last_mut() {
                Some((text, last)) if *last == color => text.push_str(part),
                _ => pieces.push((part.to_owned(), color)),
            }
        }
    }
    pieces
}

fn table(
    files: Option<&FileLinks>,
    align: &[ColumnAlign],
    header: &[Vec<Span>],
    rows: &[Vec<Vec<Span>>],
) -> Widget {
    let cell = |spans: &[Span], column: usize, weight: FontWeight| -> Widget {
        let text = inline(
            spans,
            css_text(13.0, 20.0)
                .font_weight(weight)
                .color(markdown_ink_color()),
            files,
        );
        Expanded::new(
            Container::new()
                .padding(EdgeInsets::symmetric(10.0, 6.0))
                .alignment(match align.get(column) {
                    Some(ColumnAlign::Center) => Alignment::TOP_CENTER,
                    Some(ColumnAlign::End) => Alignment::TOP_RIGHT,
                    _ => Alignment::TOP_LEFT,
                })
                .child(text),
        )
        .into()
    };
    let line = |cells: &[Vec<Span>], weight: FontWeight| -> Widget {
        let columns = (0..align.len())
            .map(|column| cell(cells.get(column).map_or(&[], Vec::as_slice), column, weight))
            .collect::<Vec<_>>();
        Row::new(columns)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .into()
    };
    let mut body = vec![
        Container::new()
            .color(code_fill_color())
            .child(line(header, FontWeight::W600))
            .into(),
    ];
    for row in rows {
        body.push(Container::new().height(1.0).color(rule_color()).into());
        body.push(line(row, FontWeight::W400));
    }
    Container::new()
        .decoration(
            BoxDecoration::new()
                .border(Border::new(1.0, rule_color()))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(ClipRRect::new(
            8.0,
            Column::new(body)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        ))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use incular::{
        core::{InputEvent, PointerPhase},
        rendering::PaintCommand,
        runtime::Runtime,
    };

    #[test]
    fn only_web_and_mail_links_can_be_opened() {
        assert!(external("https://example.com/a").is_some());
        assert!(external("mailto:a@example.com").is_some());
        for link in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "src/main.rs",
            "vscode://x",
        ] {
            assert_eq!(external(link), None, "{link}");
        }
    }

    #[test]
    fn replies_name_project_files_but_not_ones_outside() {
        let files = FileLinks {
            root: "/work/app".into(),
            open: Rc::new(|_, _| {}),
        };
        let target = |text: &str, code, link: Option<&str>| {
            files
                .target(&Span {
                    text: text.into(),
                    style: butler::chat_markdown::Style {
                        code,
                        ..Default::default()
                    },
                    link: link.map(Into::into),
                })
                .map(|(label, target)| (label, target.path, target.line))
        };
        let main = |label: &str, line| Some((label.to_owned(), "src/main.rs".into(), line));
        assert_eq!(target("src/main.rs", true, None), main("main.rs", None));
        assert_eq!(
            target("src/main.rs:7", true, None),
            main("main.rs · L7", Some(7))
        );
        assert_eq!(
            target("/work/app/src/main.rs", true, None),
            main("main.rs", None)
        );
        assert_eq!(
            target("the entry point", false, Some("/work/app/src/main.rs#L3")),
            main("the entry point", Some(3))
        );
        for (text, code, link) in [
            ("src/main.rs", false, None),
            ("cargo test", true, None),
            ("/etc/passwd", true, None),
            ("../secret.txt", true, None),
            ("site", false, Some("https://example.com/a.txt")),
        ] {
            assert_eq!(target(text, code, link), None, "{text}");
        }
    }

    #[test]
    fn known_languages_are_colored_and_no_text_is_lost() {
        let source = "fn main() {\n    let x = \"é\";\n}";
        for language in ["rust", "ts", "unknown-language", ""] {
            let pieces = highlight(language, source);
            let text = pieces
                .iter()
                .map(|(text, _)| text.as_str())
                .collect::<String>();
            assert_eq!(text, source);
        }
        assert!(highlight("rust", source).len() > 2);
        assert_eq!(highlight("unknown-language", source).len(), 1);
    }

    #[test]
    fn a_reply_with_every_block_lays_out_within_its_lane_and_code_can_unwrap() {
        crate::typography::register();
        let source = format!(
            "# Title\n\nText with `code` and [a link](https://example.com).\n\n- [x] done\n1. one\n   - two\n\n> [!TIP]\n> Tip\n\n```rust\nlet long = \"{}\";\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n---\n",
            "word ".repeat(60)
        );
        let clipboard = ClipboardWriter::default();
        let page = Page {
            clipboard: &clipboard,
            files: None,
        };
        let reply = view(&source, false, &page);
        let mut runtime = Runtime::new(
            Directionality::new(TextDirection::Ltr, SingleChildScrollView::new(reply)).into(),
        )
        .unwrap();
        let bounds = Constraints::tight(Size::new(600.0, 900.0));
        let (display, _) = runtime.run_frame(bounds).unwrap();
        let widths = display
            .commands()
            .iter()
            .filter_map(|command| match command {
                PaintCommand::RRect { rrect, .. } => Some(rrect.rect.size.width),
                _ => None,
            });
        assert!(widths.fold(0.0_f32, f32::max) <= 600.0);

        // Alone, the block starts at the origin, so its buttons are in reach.
        let block = view(
            &format!("```rust\n{}\n```", "word ".repeat(60)),
            false,
            &Page {
                clipboard: &clipboard,
                files: None,
            },
        );
        let mut runtime = Runtime::new(
            Directionality::new(TextDirection::Ltr, SingleChildScrollView::new(block)).into(),
        )
        .unwrap();
        let height = |runtime: &mut Runtime| {
            let (display, _) = runtime.run_frame(bounds).unwrap();
            display
                .commands()
                .iter()
                .find_map(|command| match command {
                    PaintCommand::RRect { rrect, .. } if rrect.radii.top_left == 8.0 => {
                        Some(rrect.rect.size.height)
                    }
                    _ => None,
                })
                .expect("the code block paints its panel")
        };
        let wrapped = height(&mut runtime);
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            let _ = runtime.handle_input(InputEvent::Pointer {
                phase,
                position: Offset::new(556.0, 18.0),
            });
        }
        assert!(height(&mut runtime) < wrapped);
    }
}
