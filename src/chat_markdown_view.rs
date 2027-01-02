//! Renders an agent reply. Sizes, margins and colors follow ChatMarkdown and
//! the `.chat-markdown` rules in T3 Code v0.1.11's index.css (light theme).

use crate::{
    code_colors::{self, Language, Piece},
    empty_workspace::{ink_color, muted_color, rule_color},
    file_markdown_view::{TaskToggle, css_text, file_chip, markdown_ink_color},
    thread_details::ClipboardWriter,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    chat_markdown::{Alert, Align as ColumnAlign, Block, ListItem, Span, parse},
    file_markdown_links::{FileReference, LocalTarget, inline_code_candidate, parent_suffixes},
    file_markdown_source::TaskMarker,
};
use incular::{
    prelude::*,
    text::{InlineSpan, TextSpanGesture, TextSpanGestureKind, WidgetSpan, WidgetSpanAlignment},
    widgets::ExcludeSemantics,
};
mod live;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
};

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
    /// Checks and unchecks a task, where the text can be edited.
    pub tasks: Option<&'a TaskToggle>,
}

/// A page, and what is known of the code on it while a reply is written.
struct Paper<'a> {
    page: Page<'a>,
    codes: Option<&'a live::Codes>,
}

impl<'a> std::ops::Deref for Paper<'a> {
    type Target = Page<'a>;

    fn deref(&self) -> &Self::Target {
        &self.page
    }
}

/// Opens the project files that a reply names, beside the chat.
#[derive(Clone)]
pub struct FileLinks {
    pub root: PathBuf,
    /// Where links start from, inside the root. Inline code always names a
    /// file from the root itself.
    pub folder: PathBuf,
    pub open: Rc<dyn Fn(PathBuf, Option<usize>)>,
    /// Filled in for each reply: what tells files of one name apart.
    pub folders: Rc<HashMap<String, String>>,
}

/// A file of this project that a reply names.
#[derive(Debug, PartialEq)]
struct Named {
    /// Words of the reply's own, which stand before the chip.
    words: Option<String>,
    label: String,
    name: String,
    target: LocalTarget,
}

impl FileLinks {
    fn reference(&self, span: &Span) -> Option<FileReference> {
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
        FileReference::parse(inside.as_deref().unwrap_or(&written))
    }

    fn resolve(&self, span: &Span, file: &FileReference) -> Option<LocalTarget> {
        let absolute = |link: &String| {
            let path = link.strip_prefix("file://").unwrap_or(link);
            Path::new(path).starts_with(&self.root)
        };
        let from = match &span.link {
            Some(link) if !absolute(link) => self.folder.as_path(),
            _ => Path::new(""),
        };
        file.resolve_in(from)
    }

    fn full_path(&self, target: &LocalTarget) -> String {
        let path = self.root.join(&target.path);
        path.to_string_lossy().replace('\\', "/")
    }

    /// The path is checked again when the file is opened.
    fn target(&self, span: &Span) -> Option<Named> {
        let reference = self.reference(span)?;
        let target = self.resolve(span, &reference)?;
        let folders = self.folders.get(&self.full_path(&target));
        Some(Named {
            words: (span.link.is_some() && !reference.label_names_file(&span.text))
                .then(|| span.text.clone()),
            label: reference.label_beside(folders.map(String::as_str)),
            name: reference.basename().to_owned(),
            target,
        })
    }

    /// Ready for a reply with these blocks.
    fn for_reply(&self, blocks: &[Block]) -> Self {
        let mut paths = BTreeSet::new();
        spans(blocks, &mut |span| {
            if let Some(target) = self
                .reference(span)
                .and_then(|file| self.resolve(span, &file))
            {
                paths.insert(self.full_path(&target));
            }
        });
        Self {
            folders: Rc::new(parent_suffixes(&paths)),
            ..self.clone()
        }
    }
}

fn spans(blocks: &[Block], visit: &mut impl FnMut(&Span)) {
    for block in blocks {
        match block {
            Block::Paragraph(line) | Block::Heading { spans: line, .. } => {
                line.iter().for_each(&mut *visit);
            }
            Block::List { items, .. } => {
                for item in items {
                    spans(&item.blocks, visit);
                }
            }
            Block::Quote { blocks, .. } => spans(blocks, visit),
            Block::Table { header, rows, .. } => header
                .iter()
                .chain(rows.iter().flatten())
                .flatten()
                .for_each(&mut *visit),
            Block::Code { .. } | Block::Rule => {}
        }
    }
}

/// `live` text is still being written, and comes again with every few words.
pub fn view(source: &str, live: bool, page: &Page<'_>) -> Widget {
    if live && page.tasks.is_none() {
        return live::view(source, page);
    }
    let blocks = cached(
        |caches| &mut caches.blocks,
        key(&[source]),
        || Rc::new(parse(source)),
    );
    let files = page.files.map(|files| files.for_reply(&blocks));
    flow(
        &blocks,
        &Paper {
            page: Page {
                files: files.as_ref(),
                ..*page
            },
            codes: None,
        },
    )
}

/// A whole Markdown file, which scrolls by itself.
pub fn document(source: &str, page: &Page<'_>) -> Widget {
    let text = view(source, false, page);
    let contents = LayoutBuilder::new(move |_, bounds| {
        SingleChildScrollView::new(incular::widgets::Align::new(
            Alignment::TOP_CENTER,
            Container::new()
                .width(bounds.max_width().min(896.0))
                .padding(EdgeInsets::symmetric(24.0, 20.0))
                .child(text.clone()),
        ))
        .into()
    });
    incular::widgets::SelectableRegion::new(contents).into()
}

/// CSS margins collapse: the gap is the larger of the two neighbours'.
fn margins(block: &Block) -> (f32, f32) {
    match block {
        Block::Heading { .. } => (20.0, 8.0),
        Block::Rule => (16.0, 16.0),
        _ => (10.4, 10.4),
    }
}

/// The room above a block.
fn gap(blocks: &[Block], at: usize) -> f32 {
    match at.checked_sub(1) {
        None => 0.0,
        Some(before) => margins(&blocks[before]).1.max(margins(&blocks[at]).0),
    }
}

fn row(gap: f32, block: Widget) -> Widget {
    Container::new()
        .padding(EdgeInsets::only(0.0, gap, 0.0, 0.0))
        .child(block)
        .into()
}

fn column(rows: Vec<Widget>) -> Widget {
    Column::new(rows)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn flow(blocks: &[Block], page: &Paper<'_>) -> Widget {
    let rows = blocks.iter().enumerate();
    column(
        rows.map(|(at, item)| row(gap(blocks, at), block(item, page)))
            .collect(),
    )
}

fn block(block: &Block, page: &Paper<'_>) -> Widget {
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
    let mut chips = Vec::new();
    let mut children: Vec<InlineSpan> = Vec::new();
    for span in spans {
        if let Some((files, named)) = files.and_then(|files| Some((files, files.target(span)?))) {
            if let Some(words) = named.words {
                children.push(TextSpan::new(format!("{words} ")).into());
            }
            let id = chips.len() as u64 + 1;
            children.push(
                WidgetSpan::new(id)
                    .alignment(WidgetSpanAlignment::Middle)
                    .into(),
            );
            let (open, target) = (files.open.clone(), named.target);
            let open: Rc<dyn Fn()> = Rc::new(move || open(target.path.clone(), target.line));
            chips.push((
                id,
                file_chip(named.label, &named.name, size, Some(open), |visual| {
                    ExcludeSemantics::new(visual).into()
                }),
            ));
            continue;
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
                .font_family(crate::typography::code_family())
                .font_size(size * 0.85)
                .color(ink_color())
                .background_color(inline_code_color());
        }
        let target = span.link.as_deref().and_then(external);
        if target.is_some() {
            style = style.color(link_color());
        }
        let piece = TextSpan::new(&span.text).style(style);
        let piece = match target {
            Some(url) => piece
                .mouse_cursor(MouseCursor::Click)
                .recognizer(TextSpanGesture::new(TextSpanGestureKind::Tap, move || {
                    if open::that_detached(&url).is_err() {
                        eprintln!("Butler could not open a link in the browser.");
                    }
                })),
            None => piece,
        };
        children.push(piece.into());
    }
    if chips.is_empty() {
        return crate::typography::rich(TextSpan::empty().style(base).children(children)).into();
    }
    let mut text = Text::rich(TextSpan::empty().children(children)).style(base);
    for (id, chip) in chips {
        text = text.inline_child(id, chip);
    }
    text.into()
}

/// Only web and mail addresses leave the app. A reply can contain anything,
/// so file paths and custom schemes stay plain text.
fn external(link: &str) -> Option<String> {
    let url = url::Url::parse(link).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.into())
}

fn list(start: Option<u64>, items: &[ListItem], page: &Paper<'_>) -> Widget {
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
                .child(match page.tasks {
                    Some(toggle) => task(item.mark, done, toggle.clone()),
                    None => checkbox(done),
                })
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

fn task(byte: usize, checked: bool, toggle: TaskToggle) -> Widget {
    Button::with_child("Toggle task", checkbox(checked))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(14.0, 14.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(move || toggle(TaskMarker { byte, checked }))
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

fn quote(alert: Option<Alert>, blocks: &[Block], page: &Paper<'_>) -> Widget {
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

fn code(language: &str, text: &str, page: &Paper<'_>) -> Widget {
    if let Some(codes) = page.codes {
        return codes.panel(language, text, page);
    }
    let id = key(&[language, text, &crate::theme::stamp()]);
    let mut wrap = WRAP.get();
    let pieces = cached(
        |caches| &mut caches.code,
        id,
        || {
            Rc::new(match live::finished(language, text) {
                Some((pieces, wrapped)) => {
                    wrap = wrapped;
                    pieces
                }
                None => highlight(language, text),
            })
        },
    );
    let wrapped = cached(|caches| &mut caches.wrap, id, || Signal::new(wrap));
    code_panel(language, text, wrapped, page, move |wrap| {
        code_text(&pieces, wrap)
    })
}

/// Code of one size and font, which `contents` lays out wrapped or not.
fn code_panel(
    language: &str,
    text: &str,
    wrapped: Signal<bool>,
    page: &Page<'_>,
    contents: impl Fn(bool) -> Widget + 'static,
) -> Widget {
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
                                .font_family(crate::typography::code_family())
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
        let text = contents(wrap);
        let content: Widget = if wrap {
            text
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

fn code_text(pieces: &[(String, Color)], wrap: bool) -> Widget {
    let spans = pieces
        .iter()
        .map(|(text, color)| TextSpan::new(text).style(TextStyle::new().color(*color)));
    let text = RichText::new(
        TextSpan::empty()
            .style(
                css_text(
                    crate::typography::code_size(),
                    crate::typography::code_size() * 1.375,
                )
                .font_family(crate::typography::code_family())
                .color(ink_color()),
            )
            .children(spans),
    )
    .soft_wrap(wrap);
    crate::typography::own_size(text)
}

/// Adds text in its colors to what came before it.
fn paint(pieces: &mut Vec<(String, Color)>, text: &str, inks: &[Piece]) {
    for (part, color) in code_colors::cut(text, inks) {
        let color = color.unwrap_or_else(ink_color);
        match pieces.last_mut() {
            Some((text, last)) if *last == color => text.push_str(part),
            _ => pieces.push((part.to_owned(), color)),
        }
    }
}

fn highlight(language: &str, text: &str) -> Vec<(String, Color)> {
    let mut pieces: Vec<(String, Color)> = Vec::new();
    let language = Language::named(language).filter(|_| text.len() <= HIGHLIGHT_LIMIT);
    let Some(mut reader) = language.map(Language::reader) else {
        return vec![(text.to_owned(), ink_color())];
    };
    for line in text.split_inclusive('\n') {
        let inks = reader.line(line.trim_end_matches('\n'));
        paint(&mut pieces, line, &inks);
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
            folder: PathBuf::new(),
            open: Rc::new(|_, _| {}),
            folders: Rc::default(),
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
                .map(|file| (file.words, file.label, file.target.path, file.target.line))
        };
        let main =
            |label: &str, line| Some((None, label.to_owned(), PathBuf::from("src/main.rs"), line));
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
            Some((
                Some("the entry point".into()),
                "main.rs · L3".into(),
                "src/main.rs".into(),
                Some(3)
            ))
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
    fn files_of_one_name_show_the_folders_that_differ() {
        let files = FileLinks {
            root: "/work/app".into(),
            folder: PathBuf::new(),
            open: Rc::new(|_, _| {}),
            folders: Rc::default(),
        };
        let blocks =
            parse("| `src/queue.rs` | `src/lib.rs` |\n|--|--|\n| `tests/queue.rs:4` | b |");
        let files = files.for_reply(&blocks);
        let mut labels = Vec::new();
        spans(&blocks, &mut |span| {
            labels.extend(files.target(span).map(|file| file.label));
        });
        assert_eq!(
            labels,
            ["queue.rs · app/src", "lib.rs", "queue.rs · app/tests · L4"]
        );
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
            tasks: None,
        };
        let reply = view(&source, false, &page);
        let mut runtime = Runtime::new(
            Directionality::new(TextDirection::Ltr, SingleChildScrollView::new(reply)).into(),
        )
        .unwrap();
        let bounds = Constraints::tight(Size::new(600.0, 900.0));
        let (display, _) = runtime.run_frame(bounds).unwrap();
        let widths =
            incular::rendering::expand_pictures(display.commands()).filter_map(|command| {
                match command {
                    PaintCommand::RRect { rrect, .. } => Some(rrect.rect.size.width),
                    _ => None,
                }
            });
        assert!(widths.fold(0.0_f32, f32::max) <= 600.0);

        // Alone, the block starts at the origin, so its buttons are in reach.
        let block = view(
            &format!("```rust\n{}\n```", "word ".repeat(60)),
            false,
            &Page {
                clipboard: &clipboard,
                files: None,
                tasks: None,
            },
        );
        let mut runtime = Runtime::new(
            Directionality::new(TextDirection::Ltr, SingleChildScrollView::new(block)).into(),
        )
        .unwrap();
        let height = |runtime: &mut Runtime| {
            let (display, _) = runtime.run_frame(bounds).unwrap();
            incular::rendering::expand_pictures(display.commands())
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
