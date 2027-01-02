//! Source-derived components for committed and working-tree diff rows.
use crate::code_colors::{self, Language, Piece};
use crate::empty_workspace::{ink_color, muted_color, page_color};
use crate::review_word_marks::changed_spans;
use crate::settings_icons::{diff_file_icon, icon};
use crate::typography::{code_cell, code_size};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::diff_metadata::{ChangeType, DiffFileStat};
use butler::review_patch::{DiffLayout, Hunk, Line, LineKind};
use butler::review_search::Side;
use incular::prelude::*;
use incular::widgets::internal::{
    ActionInteractionController, ActionPolicy, ActionSplashPolicy, ActionSurface, ExplicitSemantics,
};
use std::{
    cell::RefCell, collections::BTreeMap, ops::Range, path::Path, rc::Rc, sync::mpsc::Receiver,
    time::Duration,
};

const FILE_HEADER_HEIGHT: f32 = 32.0;
const LINE_HEIGHT: f32 = 20.0;
const NUMBER_SEAM: f32 = 2.0;

fn number_gutter_width(digits: u32) -> f32 {
    (digits.max(1) + 3) as f32 * code_cell() + NUMBER_SEAM
}
fn additions_color() -> Color {
    crate::theme::added(Color::rgba(4, 120, 87, 255))
}
fn deletions_color() -> Color {
    crate::theme::removed(Color::rgba(185, 28, 28, 255))
}

type PendingCopy = (String, Receiver<bool>);

#[derive(Clone)]
pub struct PathCopy {
    clipboard: crate::thread_details::ClipboardWriter,
    generation: Signal<u64>,
    active: Signal<Option<String>>,
    pending: Rc<RefCell<Option<PendingCopy>>>,
    task: Rc<RefCell<Option<incular::runtime::TaskHandle>>>,
    expiry: Rc<RefCell<Option<incular::animation::scheduler::FrameDeadlineHandle>>>,
}

impl PathCopy {
    pub fn new(clipboard: crate::thread_details::ClipboardWriter) -> Self {
        Self {
            clipboard,
            generation: Signal::new(0),
            active: Signal::new(None),
            pending: Default::default(),
            task: Default::default(),
            expiry: Default::default(),
        }
    }

    pub fn reset(&self) {
        self.pending.take();
        self.task.take();
        self.expiry.take();
        self.active.set(None);
        self.generation
            .update(|value| *value = value.wrapping_add(1));
    }

    fn start(&self, path: String) {
        self.reset();
        // T3's formatFilePathForClipboard preserves the relative path on
        // Unix hosts. It does not concatenate the workspace root.
        let receipt = self.clipboard.write_with_receipt(path.clone());
        self.pending.replace(Some((path, receipt)));
    }

    pub fn observe(&self, cx: &incular::runtime::BuildContext) {
        let expected = self.generation.get();
        let Some((path, receipt)) = self.pending.take() else {
            return;
        };
        let controller = self.clone();
        let task = cx.spawn_blocking(
            move || {
                receipt
                    .recv_timeout(Duration::from_secs(1))
                    .unwrap_or(false)
            },
            move |result, _| {
                if !matches!(result, Ok(true)) || controller.generation.get() != expected {
                    return;
                }
                controller.active.set(Some(path));
                let status = controller.active.clone();
                let generation = controller.generation.clone();
                let when = incular::core::time::Instant::now() + Duration::from_secs(1);
                let handle =
                    incular::animation::scheduler::schedule_frame_deadline(when, move |_| {
                        if generation.get() == expected {
                            status.set(None);
                        }
                    });
                controller.expiry.replace(Some(handle));
            },
        );
        self.task.replace(Some(task));
    }

    fn button(&self, path: &str, row_hover: Signal<bool>) -> Widget {
        let path = path.to_owned();
        let controller = self.clone();
        let interactions = ActionInteractionController::new();
        let content = {
            let interactions = interactions.clone();
            let selected = controller.active.clone();
            let path = path.clone();
            Widget::stateful_builder(interactions.revision(), move |_| {
                let state = interactions.state();
                let copied = selected.get().as_deref() == Some(path.as_str());
                let visible = row_hover.get() || state.focused || copied;
                Container::new()
                    .width(20.0)
                    .height(20.0)
                    .alignment(Alignment::CENTER)
                    .decoration(
                        BoxDecoration::new()
                            .color(if state.hovered {
                                rgb(244, 244, 245)
                            } else {
                                Color::TRANSPARENT
                            })
                            .border_radius(BorderRadius::circular(4.0)),
                    )
                    .child(icon(
                        if copied { "check" } else { "copy" },
                        12.0,
                        if visible {
                            if copied {
                                additions_color()
                            } else {
                                muted_color()
                            }
                        } else {
                            Color::TRANSPARENT
                        },
                    ))
                    .into()
            })
        };
        let clicked_path = path.clone();
        let action = ActionSurface::with_child(content)
            .label("Copy file path")
            .mouse_cursor(MouseCursor::Click)
            .interaction_controller(interactions)
            .policy(ActionPolicy {
                feedback_enabled: false,
                splash: ActionSplashPolicy::None,
                transition_duration: Duration::ZERO,
            })
            .on_press(move || controller.start(clicked_path.clone()));
        path_for_tip(action.into(), self.active.clone(), path.as_str())
    }
}

fn path_for_tip(action: Widget, copied: Signal<Option<String>>, path: &str) -> Widget {
    let path = path.to_owned();
    Builder::new(move |_| {
        let text = if copied.get().as_deref() == Some(path.as_str()) {
            "Copied"
        } else {
            "Copy path"
        };
        crate::tooltip::tip(text, action.clone())
            .prefer_below(false)
            .enable_tap_to_dismiss(false)
            .into()
    })
    .into()
}

pub fn file_header(
    file: &DiffFileStat<'_>,
    expanded: bool,
    on_toggle: impl Fn() + 'static,
    on_open: impl Fn() + 'static,
    copies: Option<&PathCopy>,
) -> Widget {
    let file_name = String::from_utf8_lossy(file.path);
    let fold_label = format!(
        "{} {file_name}",
        if expanded { "Collapse" } else { "Expand" }
    );
    let fold = Button::with_child(
        fold_label.clone(),
        icon(
            if expanded {
                "chevron-down"
            } else {
                "chevron-right"
            },
            16.0,
            crate::theme::rgba(
                muted_color().red,
                muted_color().green,
                muted_color().blue,
                204,
            ),
        ),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Ghost)
            .fixed_size(Size::new(20.0, 20.0))
            .padding(EdgeInsets::ZERO),
    )
    .on_click(on_toggle);
    let fold = Widget::from(fold).semantics(
        ExplicitSemantics::new(SemanticRole::Button)
            .label(fold_label)
            .state(SemanticState {
                expanded: Some(expanded),
                ..SemanticState::default()
            }),
    );
    let path = Text::new(file_name.as_ref())
        .style(
            crate::typography::interface()
                .font_size(12.0)
                .line_height_absolute(16.0)
                .color(ink_color()),
        )
        .soft_wrap(false)
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis);
    let open = Button::with_child(format!("Open {}", file_name), path.into())
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(FILE_HEADER_HEIGHT)
                .background(Color::TRANSPARENT)
                .padding(EdgeInsets::ZERO)
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(on_open);
    let count = |text: String, color| {
        Text::new(text)
            .style(code(color).font_size(11.0).line_height_absolute(11.0))
            .max_lines(Some(1))
            .into()
    };
    let (glyph, tint) = match file.change {
        Some(ChangeType::New) => ("review-added", additions_color()),
        Some(ChangeType::Deleted) => ("review-deleted", deletions_color()),
        Some(ChangeType::Change) => ("review-modified", rgb(45, 76, 161)),
        Some(ChangeType::RenamePure | ChangeType::RenameChanged) => {
            ("review-moved", rgb(45, 76, 161))
        }
        None => ("review-file", muted_color()),
    };
    let mut items = vec![fold, diff_file_icon(glyph, 16.0, tint)];
    if let Some(previous) = file.previous_path {
        items.push(
            Container::new()
                .constraints(Constraints::new(0.0, 140.0, 0.0, 16.0))
                .child(
                    Text::new(String::from_utf8_lossy(previous).as_ref())
                        .style(
                            crate::typography::interface()
                                .font_size(12.0)
                                .line_height_absolute(16.0)
                                .color(muted_color()),
                        )
                        .soft_wrap(false)
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis),
                )
                .into(),
        );
        items.push(diff_file_icon("rename-arrow", 16.0, muted_color()));
    }
    let hovered = Signal::new(false);
    let mut name_row = vec![Widget::from(Flexible::new(open))];
    if let (Some(copies), Ok(raw)) = (copies, std::str::from_utf8(file.path)) {
        name_row.push(copies.button(raw, hovered.clone()));
    }
    items.extend([
        Expanded::new(Row::new(name_row).cross_axis_alignment(CrossAxisAlignment::Center)).into(),
        count(format!("+{}", file.additions), additions_color()),
        count(format!("-{}", file.deletions), deletions_color()),
    ]);
    let row = Container::new()
        .height(FILE_HEADER_HEIGHT)
        .color(page_color())
        .padding(EdgeInsets::only(8.0, 0.0, 12.0, 0.0))
        .child(
            Row::new(items)
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
        );
    let enter = hovered.clone();
    MouseRegion::new(row)
        .opaque(false)
        .on_enter(move |_| {
            enter.set(true);
        })
        .on_exit(move |_| {
            hovered.set(false);
        })
        .into()
}

#[derive(Default)]
struct HunkMarks {
    deletion: BTreeMap<u64, Vec<Range<usize>>>,
    addition: BTreeMap<u64, Vec<Range<usize>>>,
    /// Code colors by old line number for deletions, else by the new one.
    old_inks: BTreeMap<u64, Vec<Piece>>,
    new_inks: BTreeMap<u64, Vec<Piece>>,
}

impl HunkMarks {
    fn new(hunk: &Hunk<'_>) -> Self {
        let mut marks = Self::default();
        for row in hunk.split_rows() {
            let (Some(old), Some(new)) = (row.old, row.new) else {
                continue;
            };
            let (LineKind::Deletion, LineKind::Addition, Some(old_number), Some(new_number)) =
                (old.kind, new.kind, old.old, new.new)
            else {
                continue;
            };
            let changed = changed_spans(
                &String::from_utf8_lossy(old.text),
                &String::from_utf8_lossy(new.text),
            );
            if !changed.old.is_empty() {
                marks.deletion.insert(old_number, changed.old);
            }
            if !changed.new.is_empty() {
                marks.addition.insert(new_number, changed.new);
            }
        }
        marks
    }

    fn color(&mut self, hunk: &Hunk<'_>, language: Language) {
        let (mut old, mut new) = (language.reader(), language.reader());
        for line in &hunk.lines {
            let text = String::from_utf8_lossy(line.text);
            if line.kind != LineKind::Addition {
                let pieces = old.line(&text);
                if let Some(number) = line.old.filter(|_| line.kind == LineKind::Deletion) {
                    self.old_inks.insert(number, pieces);
                }
            }
            if line.kind != LineKind::Deletion {
                let pieces = new.line(&text);
                self.new_inks
                    .extend(line.new.map(|number| (number, pieces)));
            }
        }
    }

    fn inks(&self, line: &Line<'_>) -> &[Piece] {
        match line.kind {
            LineKind::Deletion => line.old.and_then(|number| self.old_inks.get(&number)),
            _ => line.new.and_then(|number| self.new_inks.get(&number)),
        }
        .map_or(&[], Vec::as_slice)
    }

    fn row(&self, line: &Line<'_>) -> &[Range<usize>] {
        match line.kind {
            LineKind::Deletion => line.old.and_then(|index| self.deletion.get(&index)),
            LineKind::Addition => line.new.and_then(|index| self.addition.get(&index)),
            LineKind::Context => None,
        }
        .map_or(&[], Vec::as_slice)
    }
}

#[derive(Default)]
pub struct PreparedMarks(Vec<HunkMarks>);

impl PreparedMarks {
    pub fn from_patch(bytes: &[u8], path: &Path) -> Self {
        let Ok(patch) = butler::review_patch::parse_file_patch(bytes) else {
            return Self::default();
        };
        let lines = patch
            .hunks
            .iter()
            .map(|hunk| hunk.lines.len())
            .sum::<usize>();
        if lines > 2_500 {
            return Self::default();
        }
        let mut marks: Vec<_> = patch.hunks.iter().map(HunkMarks::new).collect();
        if let Some(language) = Language::of_file(path) {
            for (marks, hunk) in marks.iter_mut().zip(&patch.hunks) {
                marks.color(hunk, language);
            }
        }
        Self(marks)
    }

    /// Only the colors, for a whole file around its changes.
    pub fn inks_of(bytes: &[u8], path: &Path) -> Self {
        let language = Language::of_file(path).filter(|_| bytes.len() <= code_colors::LARGEST_TEXT);
        let Some((language, patch)) =
            language.zip(butler::review_patch::parse_file_patch(bytes).ok())
        else {
            return Self::default();
        };
        let mut marks = HunkMarks::default();
        for hunk in &patch.hunks {
            marks.color(hunk, language);
        }
        Self(vec![marks])
    }

    pub fn retained_bytes(&self) -> usize {
        let maps = self
            .0
            .iter()
            .flat_map(|hunk| [&hunk.addition, &hunk.deletion]);
        let inks = self
            .0
            .iter()
            .flat_map(|hunk| [&hunk.old_inks, &hunk.new_inks])
            .flat_map(BTreeMap::values)
            .map(|pieces| 48 + pieces.capacity() * std::mem::size_of::<Piece>())
            .sum::<usize>();
        maps.flat_map(|map| map.values())
            .map(|ranges| {
                128usize.saturating_add(
                    ranges
                        .capacity()
                        .saturating_mul(std::mem::size_of::<Range<usize>>()),
                )
            })
            .sum::<usize>()
            .saturating_add(inks)
            .saturating_add(self.0.capacity() * std::mem::size_of::<HunkMarks>())
    }
}

#[derive(Clone)]
pub struct FindPaint {
    pub range: Range<usize>,
    pub anchor: Option<incular::widgets::GlobalKey>,
}
pub type FileFind = BTreeMap<(Side, u64), Vec<FindPaint>>;

fn find_line(find: &FileFind, side: Side, number: Option<u64>) -> &[FindPaint] {
    number
        .and_then(|line| find.get(&(side, line)))
        .map_or(&[], Vec::as_slice)
}

fn stacked_side(kind: LineKind) -> Side {
    if kind == LineKind::Deletion {
        Side::Before
    } else {
        Side::After
    }
}

fn paint_code(
    raw: &str,
    inks: &[Piece],
    marks: &[Range<usize>],
    found: &[FindPaint],
    kind: LineKind,
    wrap: bool,
    palette: DiffPalette,
) -> Widget {
    let style = code(palette.text);
    if inks.is_empty() && marks.is_empty() && found.is_empty() {
        return Text::new(expand_code_tabs(raw))
            .style(style)
            .soft_wrap(wrap)
            .max_lines(if wrap { None } else { Some(1) })
            .into();
    }
    let word = match kind {
        LineKind::Addition => palette.addition.word,
        LineKind::Deletion => palette.deletion.word,
        LineKind::Context => palette.surface,
    };
    let valid = |range: &Range<usize>| {
        range.start < range.end
            && raw.is_char_boundary(range.start)
            && raw.is_char_boundary(range.end)
    };
    let marks: Vec<_> = marks.iter().filter(|range| valid(range)).collect();
    let found: Vec<_> = found.iter().filter(|hit| valid(&hit.range)).collect();
    let mut bounds = vec![0, raw.len()];
    for range in marks
        .iter()
        .copied()
        .chain(found.iter().map(|hit| &hit.range))
    {
        bounds.extend([range.start, range.end]);
    }
    bounds.extend(
        inks.iter()
            .map(|piece| piece.end)
            .filter(|end| *end < raw.len() && raw.is_char_boundary(*end)),
    );
    bounds.sort_unstable();
    bounds.dedup();
    let mut spans = Vec::with_capacity(bounds.len());
    let (mut column, mut marked, mut matched, mut inked) = (0, 0, 0, 0);
    for pair in bounds.windows(2) {
        let start = pair[0];
        while marks.get(marked).is_some_and(|range| range.end <= start) {
            marked += 1;
        }
        while found.get(matched).is_some_and(|hit| hit.range.end <= start) {
            matched += 1;
        }
        while inks.get(inked).is_some_and(|piece| piece.end <= start) {
            inked += 1;
        }
        let ink = inks
            .get(inked)
            .and_then(|piece| piece.inks)
            .map(code_colors::shown);
        let color = if let Some(hit) = found.get(matched).filter(|hit| hit.range.contains(&start)) {
            Some(if hit.anchor.is_some() {
                crate::theme::rgba(0, 159, 255, 115)
            } else {
                crate::theme::rgba(255, 150, 50, 136)
            })
        } else {
            marks
                .get(marked)
                .filter(|range| range.contains(&start))
                .map(|_| word)
        };
        let mut span = TextSpan::new(expand_tab_piece(&raw[start..pair[1]], &mut column));
        if ink.is_some() || color.is_some() {
            let mut style = TextStyle::new();
            if let Some(ink) = ink {
                style = style.color(ink);
            }
            if let Some(color) = color {
                style = style.background_color(color);
            }
            span = span.style(style);
        }
        spans.push(span);
    }
    let content = Widget::from(
        RichText::new(TextSpan::empty().style(style).children(spans))
            .soft_wrap(wrap)
            .max_lines(if wrap { None } else { Some(1) }),
    );
    if let Some(key) = found.iter().find_map(|hit| hit.anchor) {
        content.with_key(key)
    } else {
        content
    }
}

/// The reference's unified layout paints only one line number: the old
/// number for a deletion, otherwise the new number. The alternate number
/// remains route data, not a second visible gutter.
#[cfg(all(test, target_os = "linux"))]
fn stacked_hunk(hunk: &Hunk<'_>, line_digits: u32, wrap: bool, palette: DiffPalette) -> Widget {
    stacked_prepared(
        hunk,
        line_digits,
        wrap,
        palette,
        &HunkMarks::new(hunk),
        &FileFind::new(),
    )
}

fn stacked_prepared(
    hunk: &Hunk<'_>,
    line_digits: u32,
    wrap: bool,
    palette: DiffPalette,
    marks: &HunkMarks,
    find: &FileFind,
) -> Widget {
    let mut rows = Vec::with_capacity(hunk.lines.len());
    for line in &hunk.lines {
        rows.push(stacked_line(
            line.new.or(line.old),
            line.text,
            line.kind,
            line_digits,
            wrap,
            palette,
            marks.inks(line),
            marks.row(line),
            find_line(find, stacked_side(line.kind), line.new.or(line.old)),
        ));
        if line.no_newline_at_end {
            rows.push(stacked_line(
                None,
                b"No newline at end of file",
                line.kind,
                line_digits,
                false,
                palette,
                &[],
                &[],
                &[],
            ));
        }
    }
    Column::new(rows)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

#[cfg(all(test, target_os = "linux"))]
fn split_hunk(hunk: &Hunk<'_>, digits: u32, wrap: bool, palette: DiffPalette) -> Widget {
    split_prepared(
        hunk,
        digits,
        wrap,
        palette,
        &HunkMarks::new(hunk),
        &FileFind::new(),
    )
}

fn split_prepared(
    hunk: &Hunk<'_>,
    digits: u32,
    wrap: bool,
    palette: DiffPalette,
    marks: &HunkMarks,
    find: &FileFind,
) -> Widget {
    let pair = |old: Widget, new: Widget| -> Widget {
        incular::widgets::IntrinsicHeight::new(
            Row::new([Widget::from(Expanded::new(old)), Expanded::new(new).into()])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
    };
    let side = |line: Option<&Line<'_>>, old: bool| -> Widget {
        match line {
            Some(line) => stacked_line(
                if old { line.old } else { line.new },
                line.text,
                line.kind,
                digits,
                wrap,
                palette,
                marks.inks(line),
                marks.row(line),
                if old {
                    find_line(find, Side::Before, line.old)
                } else {
                    find_line(find, Side::After, line.new)
                },
            ),
            None => Container::new()
                .constraints(Constraints::new(
                    0.0,
                    f32::INFINITY,
                    LINE_HEIGHT,
                    f32::INFINITY,
                ))
                .color(mix(palette.surface, 0.90, palette.text))
                .into(),
        }
    };
    let marker = |line: Option<&Line<'_>>| -> Widget {
        match line.filter(|line| line.no_newline_at_end) {
            Some(line) => stacked_line(
                None,
                b"No newline at end of file",
                line.kind,
                digits,
                false,
                palette,
                &[],
                &[],
                &[],
            ),
            None => side(None, false),
        }
    };
    let mut widgets = Vec::new();
    for row in hunk.split_rows() {
        widgets.push(pair(side(row.old, true), side(row.new, false)));
        if row.old.is_some_and(|line| line.no_newline_at_end)
            || row.new.is_some_and(|line| line.no_newline_at_end)
        {
            widgets.push(pair(marker(row.old), marker(row.new)));
        }
    }
    Column::new(widgets)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

/// Each line of one hunk by itself, so that more can stand between them.
pub fn stacked_rows(
    hunk: &Hunk<'_>,
    index: usize,
    digits: u32,
    palette: DiffPalette,
    marks: &PreparedMarks,
) -> Vec<Widget> {
    let neutral = HunkMarks::default();
    let marks = marks.0.get(index).unwrap_or(&neutral);
    let row = |line: &Line<'_>| {
        stacked_line(
            line.new.or(line.old),
            line.text,
            line.kind,
            digits,
            true,
            palette,
            marks.inks(line),
            marks.row(line),
            &[],
        )
    };
    hunk.lines.iter().map(row).collect()
}

#[derive(Default)]
pub struct ContextBand<'view, 'text> {
    pub before: &'view [Line<'text>],
    pub separator: Option<Widget>,
    pub after: &'view [Line<'text>],
    pub inks: Option<&'view PreparedMarks>,
}

pub fn patch_with_context(
    hunks: &[Hunk<'_>],
    bands: &[ContextBand<'_, '_>],
    marks: &PreparedMarks,
    find: &FileFind,
    layout: DiffLayout,
    digits: u32,
    wrap: bool,
    palette: DiffPalette,
) -> Widget {
    if !wrap {
        return unwrapped_with_context(hunks, bands, marks, find, layout, digits, palette);
    }
    let mut widgets = Vec::new();
    let draw = match layout {
        DiffLayout::Stacked => stacked_prepared,
        DiffLayout::Split => split_prepared,
    };
    let neutral = HunkMarks::default();
    let mut append =
        |band: Option<&ContextBand<'_, '_>>, hunk: Option<&Hunk<'_>>, mark: &HunkMarks| {
            if let Some(band) = band {
                let draw_slice = |lines: &[Line<'_>]| {
                    draw(
                        &Hunk {
                            old_start: 0,
                            old_count: 0,
                            new_start: 0,
                            new_count: 0,
                            heading: b"",
                            lines: lines.to_vec(),
                        },
                        digits,
                        true,
                        palette,
                        band.inks
                            .and_then(|inks| inks.0.first())
                            .unwrap_or(&neutral),
                        find,
                    )
                };
                if !band.before.is_empty() {
                    widgets.push(draw_slice(band.before));
                }
                if let Some(separator) = &band.separator {
                    widgets.push(separator.clone());
                }
                if !band.after.is_empty() {
                    widgets.push(draw_slice(band.after));
                }
            }
            if let Some(hunk) = hunk {
                widgets.push(draw(hunk, digits, true, palette, mark, find));
            }
        };
    for (index, hunk) in hunks.iter().enumerate() {
        append(
            bands.get(index),
            Some(hunk),
            marks.0.get(index).unwrap_or(&neutral),
        );
    }
    append(bands.get(hunks.len()), None, &neutral);
    Column::new(widgets)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

struct UnwrappedLine<'a> {
    side: Side,
    number: Option<u64>,
    text: &'a [u8],
    kind: LineKind,
    inks: Vec<Piece>,
    marks: Vec<Range<usize>>,
}

/// Horizontal scrolling leaves the number column anchored. The split view
/// gives each code column its own viewport, so either side can be read
/// without horizontally moving the other lane or its gutter.
#[cfg(test)]
pub fn unwrapped_patch(
    hunks: &[Hunk<'_>],
    layout: DiffLayout,
    digits: u32,
    palette: DiffPalette,
) -> Widget {
    let marks = PreparedMarks(hunks.iter().map(HunkMarks::new).collect());
    unwrapped_with_context(
        hunks,
        &[],
        &marks,
        &FileFind::new(),
        layout,
        digits,
        palette,
    )
}

fn unwrapped_with_context<'text>(
    hunks: &[Hunk<'text>],
    bands: &[ContextBand<'_, 'text>],
    prepared: &PreparedMarks,
    find: &FileFind,
    layout: DiffLayout,
    digits: u32,
    palette: DiffPalette,
) -> Widget {
    let mut old = Vec::new();
    let mut current = Vec::new();
    let mut separators = BTreeMap::new();
    fn line<'a>(
        value: &Line<'a>,
        number: Option<u64>,
        marks: &HunkMarks,
        side: Side,
    ) -> UnwrappedLine<'a> {
        UnwrappedLine {
            side,
            number,
            text: value.text,
            kind: value.kind,
            inks: marks.inks(value).to_vec(),
            marks: marks.row(value).to_vec(),
        }
    }
    fn eof<'a>(value: &Line<'a>) -> UnwrappedLine<'a> {
        UnwrappedLine {
            side: Side::After,
            number: None,
            text: b"No newline at end of file",
            kind: value.kind,
            inks: Vec::new(),
            marks: Vec::new(),
        }
    }
    fn context<'text>(
        band: Option<&ContextBand<'_, 'text>>,
        layout: DiffLayout,
        old: &mut Vec<Option<UnwrappedLine<'text>>>,
        current: &mut Vec<Option<UnwrappedLine<'text>>>,
        separators: &mut BTreeMap<usize, Widget>,
    ) {
        let Some(band) = band else {
            return;
        };
        let inks = |line: &Line<'_>| {
            let known = band.inks.and_then(|inks| inks.0.first());
            known.map_or_else(Vec::new, |known| known.inks(line).to_vec())
        };
        for (index, group) in [band.before, band.after].into_iter().enumerate() {
            if index != 0
                && let Some(widget) = &band.separator
            {
                separators.insert(current.len(), widget.clone());
                if layout == DiffLayout::Split {
                    old.push(None);
                }
                current.push(None);
            }
            for value in group {
                if layout == DiffLayout::Split {
                    old.push(Some(UnwrappedLine {
                        side: Side::Before,
                        number: value.old,
                        text: value.text,
                        kind: value.kind,
                        inks: inks(value),
                        marks: Vec::new(),
                    }));
                }
                current.push(Some(UnwrappedLine {
                    side: Side::After,
                    number: value.new.or(value.old),
                    text: value.text,
                    kind: value.kind,
                    inks: inks(value),
                    marks: Vec::new(),
                }));
            }
        }
    }
    let neutral = HunkMarks::default();
    for (index, hunk) in hunks.iter().enumerate() {
        context(
            bands.get(index),
            layout,
            &mut old,
            &mut current,
            &mut separators,
        );
        let marks = prepared.0.get(index).unwrap_or(&neutral);
        match layout {
            DiffLayout::Stacked => {
                for value in &hunk.lines {
                    current.push(Some(line(
                        value,
                        value.new.or(value.old),
                        marks,
                        stacked_side(value.kind),
                    )));
                    if value.no_newline_at_end {
                        current.push(Some(eof(value)));
                    }
                }
            }
            DiffLayout::Split => {
                for row in hunk.split_rows() {
                    old.push(
                        row.old
                            .map(|value| line(value, value.old, marks, Side::Before)),
                    );
                    current.push(
                        row.new
                            .map(|value| line(value, value.new, marks, Side::After)),
                    );
                    let left = row.old.filter(|value| value.no_newline_at_end).map(eof);
                    let right = row.new.filter(|value| value.no_newline_at_end).map(eof);
                    if left.is_some() || right.is_some() {
                        old.push(left);
                        current.push(right);
                    }
                }
            }
        }
    }
    context(
        bands.get(hunks.len()),
        layout,
        &mut old,
        &mut current,
        &mut separators,
    );
    let heights: Vec<_> = (0..current.len())
        .map(|index| {
            if separators.contains_key(&index) {
                24.0
            } else {
                LINE_HEIGHT
            }
        })
        .collect();
    let body: Widget = match layout {
        DiffLayout::Stacked => unwrapped_lane(&current, &heights, digits, palette, find),
        DiffLayout::Split => Row::new([
            Widget::from(Expanded::new(unwrapped_lane(
                &old, &heights, digits, palette, find,
            ))),
            Container::new()
                .width(1.0)
                .height(heights.iter().sum())
                .color(palette.surface)
                .into(),
            Expanded::new(unwrapped_lane(&current, &heights, digits, palette, find)).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into(),
    };
    if separators.is_empty() {
        return body;
    }
    let mut layers = vec![body];
    let mut y = 0.0;
    for (index, height) in heights.into_iter().enumerate() {
        if let Some(separator) = separators.remove(&index) {
            layers.push(
                Positioned::new(separator)
                    .left(0.0)
                    .right(0.0)
                    .top(y)
                    .height(height)
                    .into(),
            );
        }
        y += height;
    }
    Stack::new(layers).into()
}

fn unwrapped_lane(
    lines: &[Option<UnwrappedLine<'_>>],
    heights: &[f32],
    digits: u32,
    palette: DiffPalette,
    find: &FileFind,
) -> Widget {
    let gutter_width = number_gutter_width(digits);
    let height = heights.iter().sum();
    let empty_bg = mix(palette.surface, 0.9, palette.text);
    let mut gutter = Vec::with_capacity(lines.len());
    let mut code_rows = Vec::with_capacity(lines.len());
    let mut min_body_width = 0.0_f32;
    for (line, row_height) in lines.iter().zip(heights.iter().copied()) {
        let Some(line) = line else {
            gutter.push(Widget::from(
                Container::new()
                    .width(gutter_width)
                    .height(row_height)
                    .color(empty_bg),
            ));
            code_rows.push(Widget::from(
                Container::new().height(row_height).color(empty_bg),
            ));
            continue;
        };
        let tint = match line.kind {
            LineKind::Context => RowTint {
                number: palette.gutter_text,
                gutter: palette.surface,
                line: palette.surface,
                bar_gap: palette.surface,
                word: palette.surface,
            },
            LineKind::Addition => palette.addition,
            LineKind::Deletion => palette.deletion,
        };
        let mark: Widget = match line.kind {
            LineKind::Context => SizedBox::shrink().into(),
            _ => incular::widgets::CustomPaint::from_painter(
                Size::new(4.0, LINE_HEIGHT),
                Bar {
                    fill: tint.number,
                    striped: line.kind == LineKind::Deletion,
                },
            )
            .into(),
        };
        gutter.push(
            Container::new()
                .width(gutter_width)
                .height(LINE_HEIGHT)
                .color(tint.gutter)
                .child(Stack::new([
                    Widget::from(
                        Positioned::new(Container::new().color(tint.bar_gap).child(mark))
                            .top(0.0)
                            .left(0.0)
                            .width(4.0)
                            .height(LINE_HEIGHT),
                    ),
                    Positioned::new(Container::new().color(palette.surface))
                        .top(0.0)
                        .right(0.0)
                        .width(NUMBER_SEAM)
                        .height(LINE_HEIGHT)
                        .into(),
                    Container::new()
                        .padding(EdgeInsets::only(0.0, 0.0, code_cell() + NUMBER_SEAM, 0.0))
                        .alignment(Alignment::CENTER_RIGHT)
                        .child(
                            Text::new(
                                line.number
                                    .map(|value| value.to_string())
                                    .unwrap_or_default(),
                            )
                            .max_lines(Some(1))
                            .style(code(tint.number)),
                        )
                        .into(),
                ]))
                .into(),
        );
        let raw = String::from_utf8_lossy(line.text);
        let text = expand_code_tabs(&raw);
        let style = code(palette.text);
        let width = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(&text).style(style.clone()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or(0.0);
        min_body_width = min_body_width.max(width.ceil() + code_cell() * 2.0);
        code_rows.push(
            Container::new()
                .height(LINE_HEIGHT)
                .color(tint.line)
                .padding(EdgeInsets::symmetric(code_cell(), 0.0))
                .alignment(Alignment::CENTER_LEFT)
                .child(paint_code(
                    &raw,
                    &line.inks,
                    &line.marks,
                    find_line(find, line.side, line.number),
                    line.kind,
                    false,
                    palette,
                ))
                .into(),
        );
    }
    let gutter = Container::new()
        .width(gutter_width)
        .height(height)
        .child(Column::new(gutter).cross_axis_alignment(CrossAxisAlignment::Stretch));
    let body: Widget = Column::new(code_rows)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into();
    let body = LayoutBuilder::new(move |_, constraints| {
        let viewport = if constraints.max_width().is_finite() {
            constraints.max_width()
        } else {
            0.0
        };
        SingleChildScrollView::new(
            Container::new()
                .width(min_body_width.max(viewport))
                .height(height)
                .child(body.clone()),
        )
        .scroll_direction(Axis::Horizontal)
        .into()
    });
    Row::new([Widget::from(gutter), Expanded::new(body).into()])
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into()
}

fn expand_code_tabs(text: &str) -> String {
    expand_tab_piece(text, &mut 0)
}

fn expand_tab_piece(text: &str, column: &mut usize) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        if character == '\t' {
            let advance = 2 - *column % 2;
            output.extend(std::iter::repeat_n(' ', advance));
            *column += advance;
        } else {
            output.push(character);
            *column += 1;
        }
    }
    output
}

#[derive(Clone, Copy)]
pub struct DiffPalette {
    surface: Color,
    text: Color,
    gutter_text: Color,
    addition: RowTint,
    deletion: RowTint,
}

#[derive(Clone, Copy)]
struct RowTint {
    number: Color,
    gutter: Color,
    line: Color,
    bar_gap: Color,
    word: Color,
}

impl RowTint {
    /// A row in any color, at the strengths of the measured green and red.
    fn of(surface: Color, color: Color, dark: bool) -> Self {
        let tint = |weight: f32| mix(surface, 1.0 - weight, color);
        let [row, gutter, word] = if dark {
            [0.13, 0.15, 0.34]
        } else {
            [0.08, 0.07, 0.2]
        };
        Self {
            number: color,
            gutter: tint(gutter),
            line: tint(row),
            bar_gap: tint(gutter),
            word: tint(word),
        }
    }
}

impl DiffPalette {
    // Pinned Linux reference, verified native run 46239621907. Read the
    // opaque pixels in the expanded fixture after the fade; the DOM
    // reports the row and gutter colors in Lab, not as raw sRGB.
    fn light() -> Self {
        Self {
            surface: page_color(),
            text: rgb(10, 10, 10),
            gutter_text: muted_color(),
            addition: RowTint {
                number: rgb(24, 164, 108),
                gutter: rgb(238, 249, 245),
                line: rgb(236, 249, 244),
                bar_gap: rgb(238, 249, 245),
                word: rgb(204, 236, 223),
            },
            deletion: RowTint {
                number: rgb(213, 44, 54),
                gutter: rgb(254, 241, 240),
                line: rgb(254, 240, 240),
                bar_gap: rgb(252, 229, 226),
                word: rgb(248, 211, 212),
            },
        }
    }

    // The same roles over T3's dark page: its green and red at the diff
    // viewer's dark strengths.
    fn dark() -> Self {
        Self {
            surface: page_color(),
            text: rgb(250, 250, 250),
            gutter_text: muted_color(),
            addition: RowTint {
                number: rgb(94, 204, 113),
                gutter: rgb(10, 34, 22),
                line: rgb(8, 30, 19),
                bar_gap: rgb(10, 34, 22),
                word: rgb(19, 74, 45),
            },
            deletion: RowTint {
                number: rgb(255, 103, 98),
                gutter: rgb(46, 14, 15),
                line: rgb(40, 12, 13),
                bar_gap: rgb(46, 14, 15),
                word: rgb(95, 28, 30),
            },
        }
    }

    pub fn current() -> Self {
        let dark = crate::theme::is_dark();
        let mut palette = if dark { Self::dark() } else { Self::light() };
        if let Some(ink) = crate::theme::themed(|colors| crate::theme::opaque(colors.text)) {
            // The usual rows are mixed for the standard page.
            palette.text = ink;
            let of = |tint: RowTint| RowTint::of(palette.surface, tint.number, dark);
            palette.addition = of(palette.addition);
            palette.deletion = of(palette.deletion);
        }
        if crate::theme::is_blue_orange() {
            let of = |[day, night]: [Color; 2]| {
                RowTint::of(palette.surface, if dark { night } else { day }, dark)
            };
            palette.addition = of(crate::theme::BLUE);
            palette.deletion = of(crate::theme::ORANGE);
        }
        palette
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::rgba(r, g, b, 255)
}

fn code(color: Color) -> TextStyle {
    TextStyle::new()
        .font_family(crate::typography::code_family())
        .fallback_family(FontFamily::Monospace)
        .font_size(code_size())
        .line_height_absolute(LINE_HEIGHT)
        .color(color)
}

fn mix(base: Color, weight: f32, overlay: Color) -> Color {
    let channel =
        |a: u8, b: u8| (f32::from(a) * weight + f32::from(b) * (1.0 - weight)).round() as u8;
    Color::rgba(
        channel(base.red, overlay.red),
        channel(base.green, overlay.green),
        channel(base.blue, overlay.blue),
        255,
    )
}

#[derive(Clone, Copy, PartialEq)]
struct Bar {
    fill: Color,
    striped: bool,
}

impl incular::widgets::CustomPainter for Bar {
    fn paint(&self, size: Size) -> incular::rendering::DisplayList {
        use incular::rendering::Canvas;
        let mut canvas = Canvas::default();
        if !size.width.is_finite()
            || !size.height.is_finite()
            || size.width <= 0.0
            || size.height <= 0.0
        {
            return canvas.finish();
        }
        if self.striped {
            let mut y = 0.0;
            while y < size.height {
                canvas.rect(
                    Rect::from_origin_size(
                        Offset::new(0.0, y),
                        Size::new(size.width, (size.height - y).min(1.0)),
                    ),
                    self.fill,
                );
                y += 2.0;
            }
        } else {
            canvas.rect(Rect::from_origin_size(Offset::ZERO, size), self.fill);
        }
        canvas.finish()
    }

    fn should_repaint(&self, old: &Self) -> bool {
        self != old
    }
}

fn stacked_line(
    number: Option<u64>,
    text: &[u8],
    kind: LineKind,
    digits: u32,
    wrap: bool,
    palette: DiffPalette,
    inks: &[Piece],
    marks: &[Range<usize>],
    found: &[FindPaint],
) -> Widget {
    let (gutter, background, number_color, leading, bar) = match kind {
        LineKind::Context => (
            palette.surface,
            palette.surface,
            palette.gutter_text,
            palette.surface,
            None,
        ),
        LineKind::Addition => (
            palette.addition.gutter,
            palette.addition.line,
            palette.addition.number,
            palette.addition.bar_gap,
            Some(Bar {
                fill: palette.addition.number,
                striped: false,
            }),
        ),
        LineKind::Deletion => (
            palette.deletion.gutter,
            palette.deletion.line,
            palette.deletion.number,
            palette.deletion.bar_gap,
            Some(Bar {
                fill: palette.deletion.number,
                striped: true,
            }),
        ),
    };
    let width = number_gutter_width(digits);
    let number = Container::new()
        .width(width)
        .height(LINE_HEIGHT)
        .alignment(Alignment::CENTER_RIGHT)
        .padding(EdgeInsets::only(
            2.0 * code_cell(),
            0.0,
            code_cell() + NUMBER_SEAM,
            0.0,
        ))
        .child(
            Text::new(number.map(|n| n.to_string()).unwrap_or_default())
                .style(code(number_color))
                // The column fits the digits exactly; rounding must not wrap them.
                .soft_wrap(false)
                .max_lines(Some(1)),
        );
    let cells = Row::new(vec![
        Widget::from(number),
        Expanded::new(
            Container::new()
                .padding(EdgeInsets::symmetric(code_cell(), 0.0))
                .child(paint_code(
                    &String::from_utf8_lossy(text),
                    inks,
                    marks,
                    found,
                    kind,
                    wrap,
                    palette,
                )),
        )
        .into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Start);
    let mut layers = Vec::<Widget>::from([
        Positioned::new(Container::new().color(leading))
            .left(0.0)
            .top(0.0)
            .bottom(0.0)
            .width(4.0)
            .into(),
        Positioned::new(Container::new().color(gutter))
            .left(4.0)
            .top(0.0)
            .bottom(0.0)
            .width(width - 4.0 - NUMBER_SEAM)
            .into(),
        Positioned::new(Container::new().color(palette.surface))
            .left(width - NUMBER_SEAM)
            .top(0.0)
            .bottom(0.0)
            .width(NUMBER_SEAM)
            .into(),
        cells.into(),
    ]);
    if let Some(bar) = bar {
        layers.push(
            Positioned::new(incular::widgets::CustomPaint::from_painter(Size::ZERO, bar))
                .left(0.0)
                .top(0.0)
                .bottom(0.0)
                .width(4.0)
                .into(),
        );
    }
    ConstrainedBox::new(
        Constraints::new(0.0, f32::INFINITY, LINE_HEIGHT, f32::INFINITY),
        Container::new().color(background).child(Stack::new(layers)),
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Other systems have code fonts of another width.
    #[cfg(target_os = "linux")]
    #[test]
    fn number_gutter_reserves_the_measured_seam_outside_the_character_cells() {
        assert!((number_gutter_width(1) - 33.2).abs() < 0.001);
        assert!((number_gutter_width(3) - 48.8).abs() < 0.001);
    }

    #[test]
    fn unwrapped_code_tabs_advance_to_two_column_stops() {
        assert_eq!(expand_code_tabs("\tfirst"), "  first");
        assert_eq!(expand_code_tabs("x\tfoo\tbar"), "x foo bar");
        assert_eq!(expand_code_tabs("xy\t\tz"), "xy    z");
    }

    #[test]
    fn a_patch_is_colored_by_the_name_of_its_file() {
        let patch =
            b"diff --git x y\n--- x\n+++ y\n@@ -1,2 +1,2 @@\n fn a() {\n-let b = 1;\n+let b = 2;\n";
        for (path, colored) in [("src/one.rs", true), ("one", false)] {
            let path = Path::new(path);
            for marks in [
                PreparedMarks::from_patch(patch, path),
                PreparedMarks::inks_of(patch, path),
            ] {
                let inks = marks
                    .0
                    .first()
                    .map(|hunk| (hunk.old_inks.len(), hunk.new_inks.len()));
                assert_eq!(inks == Some((1, 2)), colored, "{}", path.display());
            }
        }
    }

    #[test]
    fn workers_prepare_marks_only_for_the_retained_patch_budget() {
        let patch = b"diff --git a/x b/x\n@@ -1 +1 @@\n-old word\n+new word\n";
        let prepared = PreparedMarks::from_patch(patch, Path::new(""));
        assert_eq!(prepared.0[0].deletion[&1], [0..3]);
        assert_eq!(prepared.0[0].addition[&1], [0..3]);
        assert!(prepared.retained_bytes() >= 2 * std::mem::size_of::<Range<usize>>());
        let large = format!(
            "diff --git a/x b/x\n@@ -1,2501 +1,2501 @@\n{}",
            " old line\n".repeat(2501)
        );
        let limit = PreparedMarks::from_patch(large.as_bytes(), Path::new(""));
        assert!(limit.0.is_empty());
        assert_eq!(limit.retained_bytes(), 0);
    }

    // Other systems have code fonts of another width.
    #[cfg(target_os = "linux")]
    #[test]
    fn word_backgrounds_are_narrow_and_visible_in_all_four_review_layouts() {
        use incular::rendering::{Brush, PaintCommand};
        use incular::runtime::Application;
        const PATCH: &[u8] = b"diff --git a/sample b/sample\n@@ -1 +1,2 @@\n-Vermilion before review\n+Turquoise after review\n+Unpaired addition alone\n";
        for layout in [DiffLayout::Stacked, DiffLayout::Split] {
            for wrap in [true, false] {
                let mut app = Application::new(move |_| {
                    let patch = butler::review_patch::parse_file_patch(PATCH).unwrap();
                    let surface = match (layout, wrap) {
                        (DiffLayout::Stacked, true) => {
                            stacked_hunk(&patch.hunks[0], 1, true, DiffPalette::current())
                        }
                        (DiffLayout::Split, true) => {
                            split_hunk(&patch.hunks[0], 1, true, DiffPalette::current())
                        }
                        (_, false) => {
                            unwrapped_patch(&patch.hunks, layout, 1, DiffPalette::current())
                        }
                    };
                    Directionality::new(TextDirection::Ltr, surface).into()
                })
                .unwrap();
                let (display, _) = app
                    .run_window_frame_at(
                        app.primary_window(),
                        Constraints::tight(Size::new(520.0, 140.0)),
                        std::time::Instant::now(),
                    )
                    .unwrap()
                    .unwrap();
                let mut removed = Vec::new();
                let mut added = Vec::new();
                for command in incular::rendering::expand_pictures(display.commands()) {
                    let (rect, color) = match command {
                        PaintCommand::Rect { rect, color } => (*rect, *color),
                        PaintCommand::RRect {
                            rrect,
                            brush: Brush::Solid(color),
                        } => (rrect.rect, *color),
                        _ => continue,
                    };
                    if color == DiffPalette::current().deletion.word {
                        removed.push(rect.size.width);
                    }
                    if color == DiffPalette::current().addition.word {
                        added.push(rect.size.width);
                    }
                }
                assert_eq!(removed.len(), 1, "{layout:?}/{wrap:?}: {removed:?}");
                assert_eq!(added.len(), 1, "{layout:?}/{wrap:?}: {added:?}");
                assert!(
                    (122.0..=127.0).contains(&removed[0]),
                    "{layout:?}/{wrap:?}: {removed:?}"
                );
                assert!(
                    (114.0..=120.0).contains(&added[0]),
                    "{layout:?}/{wrap:?}: {added:?}"
                );
            }
        }
    }

    // Other systems have code fonts of another width.
    #[cfg(target_os = "linux")]
    #[test]
    fn search_paints_active_and_ordinary_hits_in_all_four_review_layouts() {
        use incular::rendering::{Brush, PaintCommand};
        use incular::runtime::Application;
        const PATCH: &[u8] =
            b"diff --git a/sample b/sample\n@@ -1 +1 @@\n-Exact removed\n+Exact added\n";
        for layout in [DiffLayout::Stacked, DiffLayout::Split] {
            for wrap in [true, false] {
                let mut app = Application::new(move |_| {
                    let patch = butler::review_patch::parse_file_patch(PATCH).unwrap();
                    let find = FileFind::from([
                        (
                            (Side::Before, 1),
                            vec![FindPaint {
                                range: 0..5,
                                anchor: None,
                            }],
                        ),
                        (
                            (Side::After, 1),
                            vec![FindPaint {
                                range: 0..5,
                                anchor: Some(incular::widgets::GlobalKey::new()),
                            }],
                        ),
                    ]);
                    Directionality::new(
                        TextDirection::Ltr,
                        patch_with_context(
                            &patch.hunks,
                            &[],
                            &PreparedMarks::from_patch(PATCH, Path::new("")),
                            &find,
                            layout,
                            1,
                            wrap,
                            DiffPalette::current(),
                        ),
                    )
                    .into()
                })
                .unwrap();
                let (display, _) = app
                    .run_window_frame_at(
                        app.primary_window(),
                        Constraints::tight(Size::new(520.0, 140.0)),
                        std::time::Instant::now(),
                    )
                    .unwrap()
                    .unwrap();
                let mut visible = [Vec::<f32>::new(), Vec::new()];
                for command in incular::rendering::expand_pictures(display.commands()) {
                    let (rect, color) = match command {
                        PaintCommand::Rect { rect, color } => (*rect, *color),
                        PaintCommand::RRect {
                            rrect,
                            brush: Brush::Solid(color),
                        } => (rrect.rect, *color),
                        _ => continue,
                    };
                    for (index, tint) in [
                        Color::rgba(255, 150, 50, 136),
                        Color::rgba(0, 159, 255, 115),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if tint == color {
                            visible[index].push(rect.size.width);
                        }
                    }
                }
                for widths in visible {
                    assert_eq!(widths.len(), 1, "{layout:?}/{wrap:?}: {widths:?}");
                    assert!((36.0..=44.0).contains(&widths[0]), "{widths:?}");
                }
            }
        }
    }

    // Other systems have code fonts of another width.
    #[cfg(target_os = "linux")]
    #[test]
    fn split_preview_places_deleted_and_added_text_in_opposite_lanes() {
        use incular::runtime::Application;
        const PATCH: &[u8] = b"diff --git a/sample b/sample\n@@ -1 +1 @@\n-OLD_SIDE\n+NEW_SIDE\n";
        let mut app = Application::new(|_| {
            let patch = butler::review_patch::parse_file_patch(PATCH).unwrap();
            let view = split_hunk(&patch.hunks[0], 1, true, DiffPalette::current());
            Directionality::new(TextDirection::Ltr, view).into()
        })
        .unwrap();
        let window = app.primary_window();
        app.run_window_frame_at(
            window,
            Constraints::tight(Size::new(520.0, 160.0)),
            std::time::Instant::now(),
        )
        .unwrap()
        .unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        app.dispatch(move |runtime| {
            let tree = runtime.tree().semantics();
            let mut ids = tree.roots().to_vec();
            let mut positioned = [None, None];
            while let Some(id) = ids.pop() {
                if let Some(node) = tree.node(id) {
                    for (index, text) in ["OLD_SIDE", "NEW_SIDE"].into_iter().enumerate() {
                        if node.label.as_deref() == Some(text)
                            || node.value.as_deref() == Some(text)
                        {
                            positioned[index] = Some(node.bounds.origin);
                        }
                    }
                    ids.extend(node.children.iter().copied());
                }
            }
            send.send(positioned).unwrap();
        });
        app.process_runtime_work();
        let [Some(old), Some(new)] = receive.try_recv().unwrap() else {
            panic!("both sides need accessible content in the native layout");
        };
        assert!(
            (old.x - 39.0).abs() <= 2.0 && (new.x - 299.0).abs() <= 2.0,
            "{old:?}, {new:?}"
        );
        assert!((old.y - new.y).abs() <= 1.0, "{old:?}, {new:?}");
    }
}
