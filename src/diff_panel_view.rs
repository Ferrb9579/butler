//! Source-derived components for committed and working-tree diff rows.
use crate::code_colors::{self, Piece};
use crate::empty_workspace::{ink_color, muted_color, page_color};
use crate::review_file::{Inks, LINE, ReviewFile, number};
use crate::review_word_marks::Marked;
use crate::settings_icons::{diff_file_icon, icon};
use crate::typography::{code_cell, code_size};
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::diff_metadata::{ChangeType, DiffFileStat};
use butler_diffs::{Pages, Row as DiffRow, RowKind, RowTable, Side, Style, wrap_points};
use incular::prelude::*;
use incular::widgets::internal::{
    ActionInteractionController, ActionPolicy, ActionSplashPolicy, ActionSurface, ExplicitSemantics,
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ops::Range,
    rc::Rc,
    sync::mpsc::Receiver,
    time::Duration,
};

pub const FILE_HEADER_HEIGHT: f32 = 32.0;
const LINE_HEIGHT: f32 = LINE as f32;
const NUMBER_SEAM: f32 = 2.0;
/// The mark of a changed line, at the left edge.
const BAR: f32 = 4.0;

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

#[derive(Clone, Debug)]
pub struct FindPaint {
    pub range: Range<usize>,
    pub active: bool,
}
pub type FileFind = BTreeMap<(Side, u32), Vec<FindPaint>>;

fn paint_code(
    raw: &str,
    inks: &[Piece],
    marks: &[Range<usize>],
    found: &[FindPaint],
    word: Color,
    breaks: &[usize],
    palette: DiffPalette,
) -> Widget {
    let style = code(palette.text);
    if inks.is_empty() && marks.is_empty() && found.is_empty() && breaks.is_empty() {
        return Text::new(expand_tab_piece(raw, &mut 0))
            .style(style)
            .soft_wrap(false)
            .max_lines(Some(1))
            .into();
    }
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
    bounds.extend(breaks);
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
            Some(if hit.active {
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
        if breaks.binary_search(&start).is_ok() {
            spans.push(TextSpan::new("\n"));
        }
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
    RichText::new(TextSpan::empty().style(style).children(spans))
        .soft_wrap(false)
        .max_lines(Some(breaks.len() + 1))
        .into()
}

/// What the background of a row says about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tone {
    Context,
    Removed,
    Added,
    /// The other side has a line here.
    Empty,
}

/// The backgrounds of a run of rows, painted at once.
#[derive(Clone, PartialEq)]
struct Strip {
    rows: Vec<(f32, Tone)>,
    gutter: f32,
    palette: DiffPalette,
}

impl incular::widgets::CustomPainter for Strip {
    fn paint(&self, size: Size) -> incular::rendering::DisplayList {
        use incular::rendering::Canvas;
        let mut canvas = Canvas::default();
        let mut rect = |left: f32, top: f32, right: f32, bottom: f32, color| {
            canvas.rect(
                Rect::from_origin_size(
                    Offset::new(left, top),
                    Size::new(right - left, bottom - top),
                ),
                color,
            );
        };
        let mut top = 0.0;
        for group in self.rows.chunk_by(|one, next| one.1 == next.1) {
            let bottom = top + group.iter().map(|(height, _)| height).sum::<f32>();
            let tint = match group[0].1 {
                Tone::Context => None,
                Tone::Empty => {
                    let empty = mix(self.palette.surface, 0.9, self.palette.text);
                    rect(0.0, top, size.width, bottom, empty);
                    None
                }
                Tone::Removed => Some((self.palette.deletion, true)),
                Tone::Added => Some((self.palette.addition, false)),
            };
            if let Some((tint, striped)) = tint {
                let seam = self.gutter - NUMBER_SEAM;
                rect(self.gutter, top, size.width, bottom, tint.line);
                rect(BAR, top, seam, bottom, tint.gutter);
                if striped {
                    rect(0.0, top, BAR, bottom, tint.bar_gap);
                    let mut y = top;
                    while y < bottom {
                        rect(0.0, y, BAR, (y + 1.0).min(bottom), tint.number);
                        y += 2.0;
                    }
                } else {
                    rect(0.0, top, BAR, bottom, tint.number);
                }
            }
            top = bottom;
        }
        canvas.finish()
    }

    fn should_repaint(&self, old: &Self) -> bool {
        self != old
    }
}

/// How far the code of one side of a file is scrolled to the side. Every
/// part of it on screen moves together, and the numbers stay.
#[derive(Clone, Default)]
pub struct Lane(Rc<LaneState>);

#[derive(Default)]
struct LaneState {
    offset: Cell<f32>,
    parts: RefCell<BTreeMap<u32, LanePart>>,
}

struct LanePart {
    scroll: ScrollController,
    _watch: incular::core::ChangeNotifierSubscription,
}

impl Lane {
    /// The controller of the part that starts at this row.
    fn part(&self, row: u32) -> ScrollController {
        let mut parts = self.0.parts.borrow_mut();
        if parts.len() > 64 {
            parts.retain(|_, part| part.scroll.has_clients());
        }
        parts
            .entry(row)
            .or_insert_with(|| {
                let scroll =
                    ScrollController::new().with_initial_scroll_offset(self.0.offset.get());
                let lane = Rc::downgrade(&self.0);
                let moved = scroll.clone();
                LanePart {
                    _watch: scroll.add_position_listener(move || {
                        if let Some(lane) = lane.upgrade() {
                            Self(lane).moved_to(moved.diagnostic_pixels());
                        }
                    }),
                    scroll,
                }
            })
            .scroll
            .clone()
    }

    fn moved_to(&self, offset: f32) {
        if self.0.offset.replace(offset) == offset {
            return;
        }
        let parts: Vec<_> = {
            let parts = self.0.parts.borrow();
            parts.values().map(|part| part.scroll.clone()).collect()
        };
        for part in parts {
            part.jump_to(offset);
        }
    }
}

/// How the rows of every file are shown.
#[derive(Clone, Copy, PartialEq)]
pub struct Look {
    pub style: Style,
    pub wrap: bool,
}

/// One file's rows, as wide as the pane.
#[derive(Clone)]
pub struct FileRows {
    pub file: Rc<ReviewFile>,
    pub rows: Rc<RowTable>,
    pub look: Look,
    pub width: f32,
    pub lanes: [Lane; 2],
    pub find: Rc<FileFind>,
    /// What stands for hidden lines, by the hunk below and their number.
    pub gap: Rc<dyn Fn(usize, Option<u32>) -> Widget>,
}

/// One side of one row.
struct Side1<'a> {
    height: f32,
    tone: Tone,
    number: Option<u32>,
    code: Option<Code<'a>>,
}

struct Code<'a> {
    text: Cow<'a, str>,
    inks: &'a [Piece],
    marks: Option<(Rc<Marked>, Side)>,
    found: &'a [FindPaint],
}

impl FileRows {
    pub fn new(
        file: Rc<ReviewFile>,
        look: Look,
        width: f32,
        lanes: [Lane; 2],
        find: Rc<FileFind>,
        gap: Rc<dyn Fn(usize, Option<u32>) -> Widget>,
    ) -> Self {
        Self {
            rows: file.rows(look.style),
            file,
            look,
            width,
            lanes,
            find,
            gap,
        }
    }

    fn digits(&self) -> u32 {
        let last = self.rows.len().checked_sub(1).and_then(|last| {
            let row = self.rows.row(last)?.kind;
            number(&row, Side::Old).max(number(&row, Side::New))
        });
        let last = last.unwrap_or(0).max(self.file.diff().last_number());
        last.max(1).ilog10() + 1
    }

    fn gutter(&self) -> f32 {
        number_gutter_width(self.digits())
    }

    /// The width of the code and its numbers on one side.
    fn lane_width(&self) -> f32 {
        match (self.look.style, self.look.wrap) {
            (Style::Unified, _) => self.width,
            (Style::Split, true) => self.width / 2.0,
            (Style::Split, false) => (self.width - 1.0) / 2.0,
        }
    }

    /// Cells of code in a row, if lines wrap.
    pub fn wrap(&self) -> Option<usize> {
        self.look.wrap.then(|| {
            let room = self.lane_width() - self.gutter() - code_cell() * 2.0;
            // A hair of room keeps rounding from losing a cell.
            ((room + 0.01) / code_cell()).max(1.0) as usize
        })
    }

    pub fn pages(&self) -> Rc<Pages> {
        self.file.pages(&self.rows, self.wrap())
    }

    /// The top of a row below the file's first.
    pub fn row_top(&self, row: u32) -> u32 {
        let (pages, wrap) = (self.pages(), self.wrap());
        let Some(page) = pages.page(pages.page_of_row(row)) else {
            return 0;
        };
        let above = self.rows.rows(page.rows.start..row);
        page.top
            + above
                .map(|row| self.file.row_height(&row, wrap))
                .sum::<u32>()
    }

    /// The row at some way below the file's first, and where it starts.
    pub fn row_at(&self, top: u32) -> Option<(u32, u32)> {
        let (pages, wrap) = (self.pages(), self.wrap());
        let page = pages.page(pages.page_at(top))?;
        let (mut at, mut found) = (page.top, None);
        for (row, kind) in page.rows.clone().zip(self.rows.rows(page.rows)) {
            if at > top {
                break;
            }
            found = Some((row, at));
            at += self.file.row_height(&kind, wrap);
        }
        found
    }

    /// Every row, for a file that is shown whole.
    #[cfg(test)]
    pub fn all(&self) -> Widget {
        let pages = self.pages();
        Column::new(
            (0..pages.len())
                .filter_map(|page| Some(self.page(pages.page(page)?.rows)))
                .collect::<Vec<_>>(),
        )
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    pub fn page(&self, rows: Range<u32>) -> Widget {
        let palette = DiffPalette::current();
        let inks = self.file.inks.get();
        let above = rows.start.checked_sub(1);
        let mut before = above.and_then(|row| self.rows.row(row)).map(|row| row.kind);
        let mut parts = Vec::new();
        let mut segment: Vec<(RowKind, Option<RowKind>)> = Vec::new();
        let mut first = rows.start;
        for (at, row) in (rows.start..).zip(self.rows.rows(rows)) {
            if let RowKind::Gap {
                before: hunk,
                hidden,
            } = row.kind
            {
                if !segment.is_empty() {
                    parts.push(self.segment(first, &segment, inks.as_deref(), palette));
                    segment.clear();
                }
                parts.push((self.gap)(hunk, hidden));
                first = at + 1;
            } else {
                segment.push((row.kind, before));
            }
            before = Some(row.kind);
        }
        if !segment.is_empty() {
            parts.push(self.segment(first, &segment, inks.as_deref(), palette));
        }
        Column::new(parts)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }

    fn segment(
        &self,
        first: u32,
        rows: &[(RowKind, Option<RowKind>)],
        inks: Option<&Inks>,
        palette: DiffPalette,
    ) -> Widget {
        let wrap = self.wrap();
        let heights: Vec<f32> = rows
            .iter()
            .map(|(row, _)| {
                let lines = wrap.map_or(1, |width| {
                    let hunk = 0;
                    self.file.text_rows(&DiffRow { hunk, kind: *row }, width)
                });
                lines as f32 * LINE_HEIGHT
            })
            .collect();
        let lane = |side: Option<Side>| {
            let cells: Vec<_> = rows
                .iter()
                .zip(&heights)
                .map(|((row, before), height)| self.cell(row, before.as_ref(), side, *height, inks))
                .collect();
            let moved = &self.lanes[usize::from(side == Some(Side::Old))];
            self.lane(&cells, moved.part(first), palette)
        };
        match (self.look.style, self.look.wrap) {
            (Style::Unified, _) => lane(None),
            (Style::Split, true) => Row::new([lane(Some(Side::Old)), lane(Some(Side::New))]).into(),
            (Style::Split, false) => Row::new([
                lane(Some(Side::Old)),
                Container::new()
                    .width(1.0)
                    .height(heights.iter().sum())
                    .color(palette.surface)
                    .into(),
                lane(Some(Side::New)),
            ])
            .into(),
        }
    }

    /// A row on one side of the split view, or in the stacked one.
    fn cell<'a>(
        &'a self,
        row: &RowKind,
        before: Option<&RowKind>,
        side: Option<Side>,
        height: f32,
        inks: Option<&'a Inks>,
    ) -> Side1<'a> {
        let empty = Side1 {
            height,
            tone: Tone::Empty,
            number: None,
            code: None,
        };
        let (shown, tone) = match *row {
            RowKind::Context { .. } | RowKind::Revealed { .. } => {
                (side.unwrap_or(Side::New), Tone::Context)
            }
            RowKind::Pair { .. } => match side {
                Some(Side::Old) => (Side::Old, Tone::Removed),
                _ => (Side::New, Tone::Added),
            },
            RowKind::Removed(_) if side != Some(Side::New) => (Side::Old, Tone::Removed),
            RowKind::Added(_) if side != Some(Side::Old) => (Side::New, Tone::Added),
            RowKind::NoNewline { old, new } => {
                let context = matches!(
                    before,
                    Some(RowKind::Context { .. } | RowKind::Revealed { .. })
                );
                let tone = match side {
                    _ if context => Tone::Context,
                    Some(Side::Old) if old => Tone::Removed,
                    Some(Side::New) if new => Tone::Added,
                    None if old => Tone::Removed,
                    None => Tone::Added,
                    Some(_) => return empty,
                };
                return Side1 {
                    tone,
                    code: Some(Code {
                        text: "No newline at end of file".into(),
                        inks: &[],
                        marks: None,
                        found: &[],
                    }),
                    ..empty
                };
            }
            _ => return empty,
        };
        let number = number(row, shown);
        let changed = match (*row, shown) {
            (RowKind::Pair { old, .. } | RowKind::Removed(old), Side::Old) => Some(old.index),
            (RowKind::Pair { new, .. } | RowKind::Added(new), Side::New) => Some(new.index),
            _ => None,
        };
        let marks = changed.and_then(|index| self.file.words(shown, index));
        let found = number.and_then(|number| self.find.get(&(shown, number)));
        Side1 {
            height,
            tone,
            number,
            code: self.file.text(row, shown).map(|text| Code {
                text,
                inks: self.file.colors(inks, row, shown),
                marks: marks.map(|marks| (marks, shown)),
                found: found.map_or(&[], Vec::as_slice),
            }),
        }
    }

    fn lane(&self, cells: &[Side1<'_>], scroll: ScrollController, palette: DiffPalette) -> Widget {
        let (width, gutter, wrap) = (self.lane_width(), self.gutter(), self.wrap());
        let height: f32 = cells.iter().map(|cell| cell.height).sum();
        let strip = Strip {
            rows: cells.iter().map(|cell| (cell.height, cell.tone)).collect(),
            gutter,
            palette,
        };
        // Spaces put the numbers to the right, which the text's own
        // alignment does not do for lines that it may not wrap.
        let room = self.digits() as usize + 2;
        let mut numbers = Vec::with_capacity(cells.len());
        let mut lines = Vec::with_capacity(cells.len());
        for (place, cell) in cells.iter().enumerate() {
            let (number_color, word) = match cell.tone {
                Tone::Context | Tone::Empty => (palette.gutter_text, palette.surface),
                Tone::Added => (palette.addition.number, palette.addition.word),
                Tone::Removed => (palette.deletion.number, palette.deletion.word),
            };
            let mut number = match cell.number {
                Some(number) => format!("{number:>room$}"),
                None => String::new(),
            };
            if place + 1 < cells.len() {
                let rows = (cell.height / LINE_HEIGHT).round() as usize;
                number.extend(std::iter::repeat_n('\n', rows.max(1)));
            }
            numbers.push(TextSpan::new(number).style(TextStyle::new().color(number_color)));
            let line: Widget = match &cell.code {
                None => SizedBox::shrink().into(),
                Some(code) => {
                    let marks = code
                        .marks
                        .as_ref()
                        .map_or(&[][..], |(marks, side)| match side {
                            Side::Old => &marks.old[..],
                            Side::New => &marks.new[..],
                        });
                    let breaks = wrap.map_or_else(Vec::new, |wrap| wrap_points(&code.text, wrap));
                    paint_code(
                        &code.text, code.inks, marks, code.found, word, &breaks, palette,
                    )
                }
            };
            lines.push(SizedBox::new().height(cell.height).child(line).into());
        }
        let numbers = SizedBox::new()
            .width(gutter - code_cell() - NUMBER_SEAM)
            .height(height)
            .child(
                RichText::new(
                    TextSpan::empty()
                        .style(code(palette.gutter_text))
                        .children(numbers),
                )
                .soft_wrap(false),
            );
        let room = width - gutter;
        let code_lines = |width: f32, lines: Vec<Widget>| {
            Container::new()
                .width(width)
                .height(height)
                .padding(EdgeInsets::symmetric(code_cell(), 0.0))
                .child(Column::new(lines).cross_axis_alignment(CrossAxisAlignment::Start))
        };
        let body: Widget = if self.look.wrap {
            code_lines(room, lines).into()
        } else {
            let widest = (self.file.parsed.widest + 2) as f32 * code_cell();
            SingleChildScrollView::new(code_lines(widest.ceil().max(room), lines))
                .scroll_direction(Axis::Horizontal)
                .controller(scroll)
                .into()
        };
        SizedBox::new()
            .width(width)
            .height(height)
            .child(Stack::new([
                Widget::from(incular::widgets::CustomPaint::from_painter(
                    Size::new(width, height),
                    strip,
                )),
                Widget::from(
                    Positioned::new(Widget::from(numbers).exclude_semantics())
                        .left(0.0)
                        .top(0.0),
                ),
                Positioned::new(body)
                    .left(gutter)
                    .top(0.0)
                    .width(room)
                    .height(height)
                    .into(),
            ]))
            .into()
    }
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

#[derive(Clone, Copy, PartialEq)]
pub struct DiffPalette {
    surface: Color,
    text: Color,
    gutter_text: Color,
    addition: RowTint,
    deletion: RowTint,
}

#[derive(Clone, Copy, PartialEq)]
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

/// A whole patch at some width.
#[cfg(test)]
pub fn whole_patch(patch: &[u8], look: Look, width: f32, find: FileFind) -> Widget {
    let parsed = crate::review_file::Parsed::read(patch.to_vec()).expect("a patch");
    FileRows::new(
        Rc::new(ReviewFile::new(
            parsed,
            crate::review_file::Between::Nothing,
        )),
        look,
        width,
        [Lane::default(), Lane::default()],
        Rc::new(find),
        Rc::new(|_, _| SizedBox::shrink().into()),
    )
    .all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_file::{Between, Parsed};

    // Other systems have code fonts of another width.
    #[cfg(target_os = "linux")]
    #[test]
    fn number_gutter_reserves_the_measured_seam_outside_the_character_cells() {
        assert!((number_gutter_width(1) - 33.2).abs() < 0.001);
        assert!((number_gutter_width(3) - 48.8).abs() < 0.001);
    }

    #[test]
    fn unwrapped_code_tabs_advance_to_two_column_stops() {
        let expanded = |text| expand_tab_piece(text, &mut 0);
        assert_eq!(expanded("\tfirst"), "  first");
        assert_eq!(expanded("x\tfoo\tbar"), "x foo bar");
        assert_eq!(expanded("xy\t\tz"), "xy    z");
    }

    #[test]
    fn a_patch_is_colored_by_the_name_of_its_file() {
        let patch =
            b"diff --git x y\n--- x\n+++ y\n@@ -1,2 +1,2 @@\n fn a() {\n-let b = 1;\n+let b = 2;\n";
        let parsed = Parsed::read(patch.to_vec()).unwrap();
        for (path, colored) in [("src/one.rs", true), ("one", false)] {
            let inks = Inks::of(&parsed.diff, path.as_bytes());
            assert_eq!(inks.is_some(), colored, "{path}");
            if let Some(inks) = inks {
                let painted = |side, line| !inks.line(side, line).is_empty();
                // An unchanged line has its colors once.
                assert!(!painted(Side::Old, 0) && painted(Side::Old, 1));
                assert!(painted(Side::New, 0) && painted(Side::New, 1));
                assert!(!painted(Side::New, 2));
            }
        }
    }

    #[test]
    fn changed_words_are_found_for_both_sides_of_a_pair() {
        let patch = b"diff --git a/x b/x\n@@ -1 +1 @@\n-old word\n+new word\n";
        let file = ReviewFile::new(Parsed::read(patch.to_vec()).unwrap(), Between::Nothing);
        for side in [Side::Old, Side::New] {
            let marks = file.words(side, 0).unwrap();
            assert_eq!((&marks.old[..], &marks.new[..]), (&[0..3][..], &[0..3][..]));
        }
    }

    // Other systems have code fonts of another width.
    #[cfg(target_os = "linux")]
    #[test]
    fn word_backgrounds_are_narrow_and_visible_in_all_four_review_layouts() {
        use incular::rendering::{Brush, PaintCommand};
        use incular::runtime::Application;
        const PATCH: &[u8] = b"diff --git a/sample b/sample\n@@ -1 +1,2 @@\n-Vermilion before review\n+Turquoise after review\n+Unpaired addition alone\n";
        for style in [Style::Unified, Style::Split] {
            for wrap in [true, false] {
                let mut app = Application::new(move |_| {
                    let look = Look { style, wrap };
                    let surface = whole_patch(PATCH, look, 520.0, FileFind::new());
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
                assert_eq!(removed.len(), 1, "{style:?}/{wrap:?}: {removed:?}");
                assert_eq!(added.len(), 1, "{style:?}/{wrap:?}: {added:?}");
                assert!(
                    (122.0..=127.0).contains(&removed[0]),
                    "{style:?}/{wrap:?}: {removed:?}"
                );
                assert!(
                    (114.0..=120.0).contains(&added[0]),
                    "{style:?}/{wrap:?}: {added:?}"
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
        for style in [Style::Unified, Style::Split] {
            for wrap in [true, false] {
                let mut app = Application::new(move |_| {
                    let find = FileFind::from([
                        (
                            (Side::Old, 1),
                            vec![FindPaint {
                                range: 0..5,
                                active: false,
                            }],
                        ),
                        (
                            (Side::New, 1),
                            vec![FindPaint {
                                range: 0..5,
                                active: true,
                            }],
                        ),
                    ]);
                    Directionality::new(
                        TextDirection::Ltr,
                        whole_patch(PATCH, Look { style, wrap }, 520.0, find),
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
                    assert_eq!(widths.len(), 1, "{style:?}/{wrap:?}: {widths:?}");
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
            let look = Look {
                style: Style::Split,
                wrap: true,
            };
            let view = whole_patch(PATCH, look, 520.0, FileFind::new());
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
