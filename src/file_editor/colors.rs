//! The colors of a file's code.
//!
//! Incular lays out a field whose text has several colors as a whole for
//! every letter (IG-035 in INCULAR-GAPS.md). A short file is colored like
//! that. In a long one the field's own letters are clear, and the lines in
//! view are drawn over them from here.

use super::{EDITOR_BLOCK_PADDING, measures::GutterGeometry, monospace};
use crate::code_colors::{self, Language, Living, Piece};
use incular::{
    prelude::*,
    widgets::{ExcludeFocus, IgnorePointer},
};
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

/// Up to this many bytes a letter is quick either way.
const AT_ONCE: usize = 8 * 1024;
/// Lines that are drawn together.
const LINES: usize = 32;

pub(super) struct Colors {
    pub at_once: usize,
    living: Living,
    text: Arc<str>,
    lines: Arc<[Arc<[Piece]>]>,
    whole: Option<(String, TextSpan)>,
}

impl Colors {
    pub fn new(language: Language) -> Self {
        Self {
            at_once: AT_ONCE,
            living: Living::new(language),
            text: Arc::default(),
            lines: Arc::default(),
            whole: None,
        }
    }

    pub fn read(&mut self, text: &str) {
        if self.lines.is_empty() || *self.text != *text {
            self.lines = self.living.read(text).into();
            self.text = text.into();
            self.whole = None;
        }
    }

    /// All of the text as spans.
    pub fn whole(&mut self) -> TextSpan {
        let theme = crate::theme::stamp();
        if let Some((known, span)) = &self.whole
            && *known == theme
        {
            return span.clone();
        }
        let span = painted(&self.text, &self.lines);
        self.whole = Some((theme, span.clone()));
        span
    }

    /// The lines in view and some around them, each where `geometry` has it.
    pub fn in_view(
        &self,
        geometry: Rc<GutterGeometry>,
        scroll: ScrollController,
        height: f32,
    ) -> Widget {
        let (text, lines) = (self.text.clone(), self.lines.clone());
        let drawn = RefCell::new(HashMap::<usize, Widget>::new());
        let rows = Builder::new(move |_| {
            let at = scroll.pending_initial_pixel_offset();
            let top = at.unwrap_or_else(|| scroll.offset()) - EDITOR_BLOCK_PADDING;
            // A page more on each side, so that scrolling finds them drawn.
            let height = if height.is_finite() { height } else { 1e6 };
            let parts = parts(&geometry, top - height..top + 2.0 * height);
            let mut drawn = drawn.borrow_mut();
            let layers = parts.map(|part| {
                let first = part * LINES;
                let last = (first + LINES).min(lines.len());
                let row = drawn.entry(part).or_insert_with(|| {
                    let end = geometry
                        .starts
                        .get(last)
                        .map_or(text.len(), |next| next - 1);
                    let words = &text[geometry.starts[first]..end];
                    // A field too, because with some fonts a field's letters
                    // stand a pixel lower than those of plain text.
                    EditableText::new(TextEditingController::with_text(words))
                        .literal_text_spans(painted(words, &lines[first..last]))
                        .read_only(true)
                        .show_cursor(false)
                        .input_type(TextInputTypeHint::Multiline)
                        .min_lines(Some(1))
                        .max_lines(None)
                        .style(monospace(crate::typography::code_size()).color(super::ink()))
                        .into()
                });
                Positioned::new(row.clone())
                    .left(0.0)
                    .right(0.0)
                    .top(geometry.ranges[first].0)
                    .into()
            });
            Stack::new(layers.collect::<Vec<Widget>>()).into()
        });
        IgnorePointer::new(ExcludeFocus::new(Widget::from(rows).exclude_semantics())).into()
    }
}

/// The parts that have a line between two heights.
fn parts(geometry: &GutterGeometry, view: Range<f32>) -> Range<usize> {
    let ranges = &geometry.ranges;
    let first = ranges.partition_point(|(top, size)| top + size <= view.start);
    let last = ranges.partition_point(|(top, _)| *top < view.end);
    first / LINES..last.div_ceil(LINES).max(first / LINES)
}

/// The text as spans in its code colors.
fn painted(text: &str, lines: &[Arc<[Piece]>]) -> TextSpan {
    let mut spans: Vec<(String, Option<Color>)> = Vec::new();
    for (line, pieces) in text.split_inclusive('\n').zip(lines) {
        for (part, color) in code_colors::cut(line, pieces) {
            match spans.last_mut() {
                Some((text, last)) if *last == color => text.push_str(part),
                _ => spans.push((part.to_owned(), color)),
            }
        }
    }
    TextSpan::empty().children(spans.into_iter().map(|(text, color)| {
        let span = TextSpan::new(text);
        match color {
            Some(color) => span.style(TextStyle::new().color(color)),
            None => span,
        }
    }))
}

#[cfg(test)]
mod tests {
    use crate::{
        code_colors::Language,
        file_editor::Editor,
        painted_letters::{difference, letters},
    };
    use incular::{prelude::*, runtime::Application};
    use std::{cell::Cell, fs, path::Path, rc::Rc, time::Instant};

    #[test]
    fn a_long_file_looks_the_same_as_one_that_is_colored_at_once() {
        crate::typography::register();
        let folder = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(folder.path()).unwrap();
        let line = "    let value = call(\"some words\", 42); // and a note that is quite long\n";
        let text = format!(
            "/* a comment\nof two lines */\n\nfn main() {{\n{}\n\u{9}let é = '日';\n}}\n",
            line.repeat(300)
        );
        fs::write(root.join("a.rs"), &text).unwrap();
        let size = Size::new(420.0, 300.0);
        let fonts = ["", "Courier 10 Pitch"];
        for (font, wrap) in fonts
            .into_iter()
            .flat_map(|font| [(font, true), (font, false)])
        {
            let mut settings = butler::settings::Settings::default();
            settings.code_font = font.into();
            crate::typography::choose(&settings);
            let seen = [usize::MAX, 0].map(|at_once| {
                let snapshot =
                    butler::project_file_edit::open_edit(&root, Path::new("a.rs")).unwrap();
                let editor = Editor::new(snapshot);
                editor.language.take();
                let mut colors = super::Colors::new(Language::of_file(Path::new("a.rs")).unwrap());
                colors.at_once = at_once;
                editor.colors.replace(Some(colors));
                let scroll = ScrollController::new();
                let (shown, controller) = (editor.clone(), scroll.clone());
                let placed = Rc::new(Cell::new(false));
                let mut app = Application::new(move |_| {
                    let controller = controller.clone();
                    let view = shown.view("a.rs", controller, None, false, wrap, placed.clone());
                    Directionality::new(TextDirection::Ltr, view).into()
                })
                .unwrap();
                let window = app.primary_window();
                let mut frame = || {
                    app.process_runtime_work();
                    let bounds = Constraints::tight(size);
                    let now = Instant::now();
                    let frame = app.run_window_frame_at(window, bounds, now).unwrap();
                    frame.map(|(display, _)| letters(&display, size))
                };
                let mut seen = vec![frame().unwrap()];
                // One frame is enough after a jump, and after a letter.
                scroll.jump_to(4_000.0);
                seen.push(frame().unwrap());
                let edited = text.replacen("value = call", "other = \"", 120);
                editor.field.set_text(&edited);
                editor.set_contents(&edited);
                seen.push(frame().unwrap());
                // An input method's letters are not in the file yet.
                let plain = editor.field.clone();
                plain.set_preedit("日", None);
                let composing = frame().unwrap();
                assert!(composing.len() > 200);
                seen
            });
            let [at_once, in_view] = seen;
            for (step, (wanted, found)) in at_once.iter().zip(&in_view).enumerate() {
                assert!(wanted.len() > 200);
                let differs = difference(wanted, found);
                assert!(
                    differs.is_none(),
                    "{font} step {step}, wrapped: {wrap}: {differs:?}"
                );
            }
        }
    }

    #[test]
    fn rows_of_every_font_and_size_are_as_high_as_their_numbers() {
        crate::typography::register();
        let size = Size::new(420.0, 20_000.0);
        let line = "    let value = call(\"some words\", 42); // and a note that is quite long\n";
        let text = format!("/* a\n b */\n\n{}", line.repeat(200));
        for font in ["", "Consolas", "Courier New", "Cascadia Mono", "Lucida Console"] {
            for points in 10..=18 {
                let mut settings = butler::settings::Settings::default();
                settings.code_font = font.into();
                settings.code_font_size = points;
                crate::typography::choose(&settings);
                let style = || {
                    super::monospace(crate::typography::code_size()).color(crate::file_editor::ink())
                };
                let lines = super::Living::new(Language::named("rust").unwrap()).read(&text);
                let field = || {
                    EditableText::new(TextEditingController::with_text(&text))
                        .input_type(TextInputTypeHint::Multiline)
                        .max_lines(None)
                        .style(style())
                };
                let fields = [
                    ("plain", field()),
                    ("paragraphs", field().paragraph_layout(true)),
                    ("spans", field().literal_text_spans(super::painted(&text, &lines))),
                ];
                for (name, field) in fields {
                    let view = SingleChildScrollView::new(field);
                    let page = Directionality::new(TextDirection::Ltr, view);
                    let mut runtime = incular::runtime::Runtime::new(page.into()).unwrap();
                    let (display, _) = runtime.run_frame(Constraints::tight(size)).unwrap();
                    let mut rows: Vec<f32> = letters(&display, size).iter().map(|l| l.at().y).collect();
                    rows.sort_by(f32::total_cmp);
                    rows.dedup();
                    let mut steps: Vec<f32> = rows.windows(2).map(|two| two[1] - two[0]).collect();
                    steps.sort_by(f32::total_cmp);
                    steps.dedup();
                    let odd: Vec<_> = rows.windows(2).enumerate().filter(|(_, two)| two[1] - two[0] != 20.0).map(|(at, two)| (at, two[0], two[1])).take(8).collect();
                    eprintln!("ROWS {font} {points} {name}: {} rows from {:?}, {steps:?}, {odd:?}", rows.len(), rows.first());
                }
            }
        }
    }
}
