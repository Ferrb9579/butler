//! Read-only source pages on Incular's virtual list. No editable buffer is
//! installed for a large file, and page reads run off the UI thread.
use crate::{
    empty_workspace::{ink_color, label, muted_color, page_color, rule_color},
    settings_icons::icon,
    thread_details::ClipboardWriter,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    large_scroll::SourceTrack,
    large_text::{FIRST_SCREEN_BYTES, PAGE_ROWS, PageIndex},
};
use incular::{
    prelude::*,
    widgets::{ClipRect, IgnorePointer},
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
    sync::{Arc, mpsc::Receiver},
    time::Duration,
};

// Pinned VirtualTablePreview.tsx plain-source row and gutter dimensions.
const SOURCE_ROW_HEIGHT: f32 = 29.0;
const SOURCE_GUTTER_WIDTH: f32 = 56.0;

pub(crate) fn reveal_offset(line: Option<usize>) -> f32 {
    line.unwrap_or(1).saturating_sub(1) as f32 * SOURCE_ROW_HEIGHT
}

// FilePreviewPanel uses its dedicated rich/browser routes for these
// types rather than WorkspaceLargeTextPreview.
pub(crate) fn supports_plain_source(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    !matches!(
        extension.as_deref(),
        Some(
            "md" | "mdx"
                | "markdown"
                | "mdown"
                | "mkd"
                | "mmd"
                | "mermaid"
                | "html"
                | "htm"
                | "pdf"
        )
    )
}

#[derive(Clone)]
pub(crate) struct Source {
    index: Arc<PageIndex>,
    initial: Arc<BTreeMap<usize, Arc<Vec<String>>>>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.index, &other.index)
    }
}

impl Source {
    pub fn open(root: &Path, path: &Path, target: Option<usize>) -> std::io::Result<Self> {
        let index = Arc::new(PageIndex::open(root, path)?);
        let mut initial = BTreeMap::new();
        let max = index.rows().saturating_sub(1);
        let row = target.unwrap_or(1).saturating_sub(1).min(max);
        let first = (row.saturating_sub(2)) / PAGE_ROWS;
        let last = row / PAGE_ROWS;
        for page in first..=last {
            initial.insert(page, Arc::new(index.page(page)?));
        }
        Ok(Self {
            index,
            initial: Arc::new(initial),
        })
    }
}

type Page = Rc<Result<Arc<Vec<String>>, String>>;
type Cache = BTreeMap<usize, (usize, Page)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Copy {
    Idle,
    Reading,
    AwaitingClipboard,
    Done,
    Failed,
}

#[derive(Clone)]
pub(crate) struct Pane(Rc<State>);

struct State {
    source: Source,
    pages: RefCell<Cache>,
    pending: RefCell<BTreeSet<usize>>,
    scroll: ScrollController,
    horizontal: ScrollController,
    scroll_initialized: Cell<bool>,
    first_height: Cell<f32>,
    input_epoch: Cell<u64>,
    requested_end: Cell<Option<u64>>,
    wake: Signal<u64>,
    copy: Signal<Copy>,
    copy_requested: Cell<bool>,
    copy_generation: Cell<u64>,
    copy_reset_pending: Cell<bool>,
    copy_receipt: RefCell<Option<Receiver<bool>>>,
    clipboard: ClipboardWriter,
    tick: Cell<usize>,
    revision: Rc<Cell<u64>>,
}

impl Pane {
    pub fn new(source: Source, scroll: ScrollController, clipboard: ClipboardWriter) -> Self {
        let pages = source
            .initial
            .iter()
            .map(|(&index, lines)| (index, (0, Rc::new(Ok(lines.clone())))))
            .collect();
        Self(Rc::new(State {
            source,
            pages: RefCell::new(pages),
            pending: RefCell::new(BTreeSet::new()),
            scroll,
            horizontal: ScrollController::new(),
            scroll_initialized: Cell::new(false),
            first_height: Cell::new(SOURCE_ROW_HEIGHT),
            input_epoch: Cell::new(0),
            requested_end: Cell::new(None),
            wake: Signal::new(0),
            copy: Signal::new(Copy::Idle),
            copy_requested: Cell::new(false),
            copy_generation: Cell::new(0),
            copy_reset_pending: Cell::new(false),
            copy_receipt: Default::default(),
            clipboard,
            tick: Cell::new(0),
            revision: Default::default(),
        }))
    }

    pub fn view(&self, target: Option<usize>, wrap: bool) -> Widget {
        let list = self.scaled_view(target, wrap);
        let status = self.0.copy.get();
        let pane = self.clone();
        let busy = matches!(status, Copy::Reading | Copy::AwaitingClipboard);
        let button: Widget = Button::with_child(
            match status {
                Copy::Reading | Copy::AwaitingClipboard => "Copying contents",
                Copy::Done => "Copied",
                _ => "Copy contents",
            },
            icon(
                if status == Copy::Done {
                    "check"
                } else {
                    "copy"
                },
                14.0,
                muted_color(),
            ),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(24.0, 24.0))
                .padding(EdgeInsets::ZERO),
        )
        .enabled(!busy)
        .on_click(move || {
            pane.0
                .copy_generation
                .set(pane.0.copy_generation.get().wrapping_add(1));
            pane.0.copy_requested.set(true);
            pane.0.copy.set(Copy::Reading);
        })
        .into();
        Column::new([
            Widget::from(
                Container::new()
                    .height(32.0)
                    .padding(EdgeInsets::symmetric(12.0, 0.0))
                    .child(
                        Row::new([
                            Expanded::new(label(
                                if status == Copy::Failed {
                                    "Could not copy file contents."
                                } else {
                                    "Full file"
                                },
                                12.0,
                                FontWeight::W400,
                                muted_color(),
                            ))
                            .into(),
                            button,
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                    ),
            ),
            source_status(
                self.0.source.index.rows(),
                Some(self.0.source.index.len_bytes()),
            ),
            Expanded::new(list).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    fn scaled_view(&self, target: Option<usize>, wrap: bool) -> Widget {
        let pane = self.clone();
        LayoutBuilder::new(move |_, bounds| {
            pane.0.wake.get();
            let count = pane.0.source.index.rows();
            let view = SourceTrack::new(count, f64::from(bounds.max_height()));
            let mut offset = f64::from(pane.0.scroll.offset());
            if !pane.0.scroll_initialized.replace(true)
                && let Some(line) = target
            {
                offset = view.reveal(line);
                let _ = pane
                    .0
                    .scroll
                    .clone()
                    .with_initial_scroll_offset(offset as f32);
            }
            let (first, fraction) = view.first(offset);
            let width = bounds.max_width().max(1.0);
            let text_width = (width - SOURCE_GUTTER_WIDTH - 24.0).max(1.0);
            let visible = (bounds.max_height() / SOURCE_ROW_HEIGHT).ceil() as usize + 2;
            let last = first.saturating_add(visible).min(count);
            let mut heights = Vec::new();
            let mut rows = Vec::new();
            let mut number_rows = Vec::new();
            let mut content_width = width;
            for row in first..last {
                let cached = pane.page(row / PAGE_ROWS);
                let text = cached
                    .as_deref()
                    .and_then(|page| page.as_ref().ok())
                    .and_then(|page| page.get(row % PAGE_ROWS))
                    .map_or("", String::as_str);
                let height = if wrap {
                    wrapped_row_height(text, text_width)
                } else {
                    SOURCE_ROW_HEIGHT
                };
                heights.push(height);
                if !wrap {
                    content_width =
                        content_width.max(source_width(text) + SOURCE_GUTTER_WIDTH + 24.0);
                    number_rows.push(number_gutter(row + 1, height));
                }
                rows.push(source_row_with_height(
                    row + 1,
                    text,
                    target == Some(row + 1),
                    height,
                    wrap,
                ));
            }
            let tail = first == view.max_first;
            let first_height = heights.first().copied().unwrap_or(SOURCE_ROW_HEIGHT);
            pane.0.first_height.set(first_height);
            let landing = if tail {
                (view.height - view.viewport).max(0.0)
            } else {
                (offset - fraction * f64::from(first_height)).max(0.0)
            };
            let occupied = f64::from(heights.iter().sum::<f32>());
            let scroll_height = view.height.max(if tail { landing + occupied } else { 0.0 });
            let children: Vec<Widget> = vec![
                SizedBox::new()
                    .width(content_width)
                    .height(scroll_height as f32)
                    .into(),
                Positioned::new(
                    Column::new(rows).cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .top(landing as f32)
                .left(0.0)
                .right(0.0)
                .into(),
            ];
            let vertical =
                SingleChildScrollView::new(Stack::new(children)).controller(pane.0.scroll.clone());
            if wrap {
                vertical.into()
            } else {
                let exposed = SingleChildScrollView::new(
                    SizedBox::new()
                        .width(content_width)
                        .height(bounds.max_height())
                        .child(vertical),
                )
                .scroll_direction(Axis::Horizontal)
                .controller(pane.0.horizontal.clone());
                let sticky = IgnorePointer::new(
                    Column::new(number_rows).cross_axis_alignment(CrossAxisAlignment::Stretch),
                );
                ClipRect::new(Stack::new([
                    Widget::from(exposed),
                    Positioned::new(Widget::from(sticky).exclude_semantics())
                        .left(0.0)
                        .top((landing - offset) as f32)
                        .width(SOURCE_GUTTER_WIDTH)
                        .into(),
                ]))
                .into()
            }
        })
        .into()
    }

    fn page(&self, page: usize) -> Option<Page> {
        let tick = self.0.tick.get().wrapping_add(1);
        self.0.tick.set(tick);
        self.0
            .pages
            .borrow_mut()
            .get_mut(&page)
            .map(|(last, cached)| {
                *last = tick;
                cached.clone()
            })
    }

    fn poll_copy(&self, cx: &incular::runtime::BuildContext) {
        self.0.copy.get();
        if self.0.copy_requested.replace(false) {
            let index = self.0.source.index.clone();
            let pane = self.clone();
            cx.spawn_blocking(
                move || index.decoded_source(),
                move |value, _| {
                    if let Ok(Ok(text)) = value {
                        *pane.0.copy_receipt.borrow_mut() =
                            Some(pane.0.clipboard.write_with_receipt(text));
                        pane.0.copy.set(Copy::AwaitingClipboard);
                    } else {
                        pane.0.copy.set(Copy::Failed);
                    }
                },
            );
        }
        if let Some(receipt) = self.0.copy_receipt.borrow_mut().take() {
            let pane = self.clone();
            cx.spawn_blocking(
                move || {
                    receipt
                        .recv_timeout(Duration::from_secs(2))
                        .unwrap_or(false)
                },
                move |value, _| {
                    let copied = value.unwrap_or(false);
                    pane.0.copy_reset_pending.set(copied);
                    pane.0
                        .copy
                        .set(if copied { Copy::Done } else { Copy::Failed });
                },
            );
        }
        if self.0.copy_reset_pending.replace(false) {
            let generation = self.0.copy_generation.get();
            let pane = self.clone();
            cx.spawn_into(
                incular::runtime::sleep(Duration::from_secs(2)),
                move |value, _| {
                    if value.is_ok()
                        && pane.0.copy_generation.get() == generation
                        && pane.0.copy.get() == Copy::Done
                    {
                        pane.0.copy.set(Copy::Idle);
                    }
                },
            );
        }
    }

    pub fn cancel_deferred_end(&self) {
        self.0
            .input_epoch
            .set(self.0.input_epoch.get().wrapping_add(1));
        self.0.requested_end.set(None);
    }

    pub fn keyboard_scroll(&self, event: KeyboardEvent) -> bool {
        if !event.state.is_down() || event.is_composing {
            return false;
        }
        let scroll = &self.0.scroll;
        let viewport = scroll.viewport_extent();
        if viewport <= 0.0 {
            return false;
        }
        let raw = match event.code {
            Code::ArrowDown => SOURCE_ROW_HEIGHT,
            Code::ArrowUp => -SOURCE_ROW_HEIGHT,
            Code::PageDown => viewport,
            Code::PageUp => -viewport,
            Code::Home | Code::End => 0.0,
            _ => return false,
        };
        let epoch = self.0.input_epoch.get().wrapping_add(1);
        self.0.input_epoch.set(epoch);
        self.0
            .requested_end
            .set((event.code == Code::End).then_some(epoch));
        let current = scroll.offset();
        let maximum = scroll.max_offset();
        let next = match event.code {
            Code::Home => 0.0,
            Code::End => maximum,
            _ => {
                let track = SourceTrack::new(self.0.source.index.rows(), f64::from(viewport));
                let tail = track.first(f64::from(current)).0 == track.max_first;
                (current + track.scroll_delta(raw, self.0.first_height.get(), tail))
                    .clamp(0.0, maximum)
            }
        };
        scroll.jump_to(next);
        true
    }

    fn complete_end_after_last_page(&self, cx: &incular::runtime::BuildContext, last: usize) {
        let Some(request) = self.0.requested_end.get() else {
            return;
        };
        if !self
            .0
            .pages
            .borrow()
            .get(&last)
            .is_some_and(|(_, hit)| hit.is_ok())
        {
            return;
        }
        self.0.requested_end.set(None);
        let pane = self.clone();
        cx.spawn_into(
            incular::runtime::sleep(Duration::from_millis(16)),
            move |value, _| {
                if value.is_ok() && pane.0.input_epoch.get() == request {
                    let scroll = &pane.0.scroll;
                    scroll.jump_to(scroll.max_offset());
                }
            },
        );
    }

    pub fn poll(&self, cx: &incular::runtime::BuildContext) {
        const MAX_PENDING: usize = 4;
        self.poll_copy(cx);
        self.0.wake.get();
        let offset = self.0.scroll.offset().max(0.0);
        let viewport = self.0.scroll.viewport_extent();
        let rows = self.0.source.index.rows();
        if viewport <= 0.0 || rows == 0 {
            return;
        }
        let track = SourceTrack::new(rows, f64::from(viewport));
        let first = track.first(f64::from(offset)).0;
        let end = first.saturating_add((viewport / SOURCE_ROW_HEIGHT).ceil() as usize + 2);
        let top = first / PAGE_ROWS;
        let bottom = end / PAGE_ROWS;
        let last = (rows - 1) / PAGE_ROWS;
        self.complete_end_after_last_page(cx, last);
        let first_needed = top.saturating_sub(1).min(last);
        let last_needed = bottom.saturating_add(1).min(last);
        let max_cached = 8.max(last_needed.saturating_sub(first_needed).saturating_add(3));

        for page in first_needed..=last_needed {
            if self.0.pending.borrow().len() >= MAX_PENDING {
                break;
            }
            if self.0.pages.borrow().contains_key(&page)
                || !self.0.pending.borrow_mut().insert(page)
            {
                continue;
            }
            let index = self.0.source.index.clone();
            let pane = self.clone();
            cx.spawn_blocking(
                move || index.page(page),
                move |value, _| {
                    pane.0.pending.borrow_mut().remove(&page);
                    let data = match value {
                        Ok(Ok(lines)) => Ok(Arc::new(lines)),
                        Ok(Err(error)) => Err(error.to_string()),
                        Err(_) => Err("Could not load this page.".to_owned()),
                    };
                    let mut pages = pane.0.pages.borrow_mut();
                    pages.insert(page, (pane.0.tick.get(), Rc::new(data)));
                    if pages.len() > max_cached
                        && let Some(lru) = pages
                            .iter()
                            .filter(|(other, _)| **other != page)
                            .min_by_key(|(_, (tick, _))| *tick)
                            .map(|(&key, _)| key)
                    {
                        pages.remove(&lru);
                    }
                    drop(pages);
                    pane.0.revision.set(pane.0.revision.get().wrapping_add(1));
                    pane.0.wake.set(pane.0.wake.get().wrapping_add(1));
                },
            );
        }
    }
}

/// The browser first paints at most 64 complete rows from a 16 KiB
/// prefix while its full text worker builds the sparse row metadata.
pub(crate) fn first_screen(text: &str) -> Vec<String> {
    let mut limit = text.len().min(FIRST_SCREEN_BYTES);
    while !text.is_char_boundary(limit) {
        limit -= 1;
    }
    let prefix = &text[..limit];
    let prefix = prefix
        .strip_suffix("\r\n")
        .or_else(|| prefix.strip_suffix(['\r', '\n']))
        .unwrap_or(prefix);
    let mut lines = Vec::new();
    let mut position = 0;
    while lines.len() <= PAGE_ROWS * 2 {
        let remaining = &prefix[position..];
        let Some(end) = remaining.find(['\r', '\n']) else {
            lines.push(remaining.to_owned());
            break;
        };
        lines.push(remaining[..end].to_owned());
        let separator = remaining.as_bytes()[end];
        position += end + 1;
        if separator == b'\r' && prefix.as_bytes().get(position) == Some(&b'\n') {
            position += 1;
        }
    }
    // The final prefix row may be truncated inside a long line.
    lines.pop();
    lines.truncate(PAGE_ROWS * 2);
    lines
}

pub(crate) fn first_screen_view(lines: Vec<String>, scroll: ScrollController) -> Widget {
    let provisional_rows = lines.len();
    let list = ListView::builder(lines.len(), move |row| {
        source_row(row + 1, &lines[row], false)
    })
    .item_extent(SOURCE_ROW_HEIGHT)
    .controller(scroll);
    Column::new([
        Widget::from(
            Container::new()
                .height(32.0)
                .alignment(Alignment::CENTER_LEFT)
                .padding(EdgeInsets::symmetric(12.0, 0.0))
                .child(label("Full file", 12.0, FontWeight::W400, muted_color())),
        ),
        source_status(provisional_rows, None),
        Expanded::new(list).into(),
    ])
    .cross_axis_alignment(CrossAxisAlignment::Stretch)
    .into()
}

fn source_status(rows: usize, bytes: Option<u64>) -> Widget {
    Container::new()
        .height(40.0)
        .alignment(Alignment::CENTER_LEFT)
        .padding(EdgeInsets::symmetric(12.0, 0.0))
        .decoration(BoxDecoration::new().border(Border {
            bottom: BorderSide::solid(crate::theme::rgba(228, 228, 231, 153), 1.0),
            ..Border::default()
        }))
        .child(label(
            &source_status_text(rows, bytes),
            12.0,
            FontWeight::W400,
            muted_color(),
        ))
        .into()
}

fn source_status_text(rows: usize, bytes: Option<u64>) -> String {
    let digits = rows.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    let suffix = match bytes {
        None => "Indexing…".into(),
        Some(0) => "0 bytes".into(),
        Some(bytes) if bytes.div_ceil(1024) >= 1024 => {
            let tenths = (bytes * 10 + 524_288) / 1_048_576;
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
        Some(bytes) => format!("{} KB", bytes.div_ceil(1024)),
    };
    format!(
        "{formatted} {} · {suffix}",
        if rows == 1 { "line" } else { "lines" }
    )
}

fn wrapped_row_height(text: &str, width: f32) -> f32 {
    use incular::text::TextPainter;
    let mut painter = TextPainter::with_span(
        TextSpan::new(text).style(source_style(ink_color())),
        TextDirection::Ltr,
    );
    if painter.layout(0.0, width).is_ok()
        && let Ok(lines) = painter.line_metrics()
    {
        return (lines.len() as f32 * 16.0 + 8.0).max(SOURCE_ROW_HEIGHT);
    }
    SOURCE_ROW_HEIGHT
}

fn source_row(number: usize, text: &str, highlighted: bool) -> Widget {
    source_row_with_height(number, text, highlighted, SOURCE_ROW_HEIGHT, false)
}

fn source_row_with_height(
    number: usize,
    text: &str,
    highlighted: bool,
    height: f32,
    wrap: bool,
) -> Widget {
    // The reference gives plain source rows min-h-[29px], a fixed 56px
    // number lane with its own background and right border, and a px-3 py-1
    // content cell. The single number gutter stays sticky in wide rows.
    Container::new()
        .height(height)
        // Resolved bg-primary/10 on the pinned light source viewport.
        .color(if highlighted {
            crate::theme::rgba(229, 234, 248, 255)
        } else {
            Color::TRANSPARENT
        })
        .child(
            Row::new([
                number_gutter(number, height),
                Expanded::new(
                    Container::new()
                        .alignment(Alignment::TOP_LEFT)
                        .padding(EdgeInsets::only(12.0, 4.0, 12.0, 0.0))
                        .child(
                            Text::new(text)
                                .soft_wrap(wrap)
                                .max_lines(if wrap { None } else { Some(1) })
                                .overflow(TextOverflow::Clip)
                                .style(source_style(ink_color())),
                        ),
                )
                .into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn source_width(text: &str) -> f32 {
    incular::text::TextPainter::compute_max_intrinsic_width(
        TextSpan::new(text).style(source_style(ink_color())),
        TextDirection::Ltr,
        0.0,
        f32::INFINITY,
    )
    .map_or(0.0, |width| width.ceil())
}

fn number_gutter(number: usize, height: f32) -> Widget {
    Container::new()
        .width(SOURCE_GUTTER_WIDTH)
        .height(height)
        .alignment(Alignment::TOP_RIGHT)
        .padding(EdgeInsets::only(8.0, 6.0, 8.0, 0.0))
        .decoration(BoxDecoration::new().color(page_color()).border(Border {
            right: BorderSide::solid(rule_color(), 1.0),
            ..Border::default()
        }))
        .child(Text::new(number.to_string()).style(source_style(muted_color())))
        .into()
}

fn source_style(color: Color) -> TextStyle {
    TextStyle::new()
        .font_family(crate::typography::code_family())
        .font_size(12.0)
        .line_height_absolute(16.0)
        .color(color)
}

pub(crate) fn numbered_row(number: usize, text: &str, highlighted: bool) -> Widget {
    Container::new()
        .height(20.0)
        .color(if highlighted {
            crate::theme::rgba(254, 249, 195, 255)
        } else {
            Color::TRANSPARENT
        })
        .child(
            Row::new(vec![
                Widget::from(
                    Container::new()
                        .width(54.0)
                        .alignment(Alignment::CENTER_RIGHT)
                        .padding(EdgeInsets::from_ltrb(0.0, 0.0, 12.0, 0.0))
                        .child(
                            Text::new(number.to_string()).style(
                                TextStyle::new()
                                    .font_family(crate::typography::code_family())
                                    .font_size(12.0)
                                    .color(muted_color()),
                            ),
                        ),
                ),
                Expanded::new(
                    Text::new(text)
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis)
                        .style(
                            TextStyle::new()
                                .font_family(crate::typography::code_family())
                                .font_size(13.0)
                                .line_height_absolute(20.0)
                                .color(ink_color()),
                        ),
                )
                .into(),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_matches_source_units_and_counts_for_the_default_english_fixture() {
        assert_eq!(
            source_status_text(8_257, Some(1_050_111)),
            "8,257 lines · 1.0 MB"
        );
        assert_eq!(source_status_text(1, Some(1)), "1 line · 1 KB");
        assert_eq!(source_status_text(64, None), "64 lines · Indexing…");
        assert_eq!(source_status_text(1, Some(1_310_720)), "1 line · 1.3 MB");
    }

    #[test]
    fn first_screen_caps_complete_rows_and_leaves_a_split_scalar_unpublished() {
        let input = format!(
            "First row\r\nSecond row\r{}🙂not complete",
            "x".repeat(16_362)
        );
        assert_eq!(first_screen(&input), ["First row", "Second row"]);
        let mut many = (1..=80).map(|n| format!("Row {n}\n")).collect::<String>();
        many.push_str(&"q".repeat(16_384));
        let first = first_screen(&many);
        assert_eq!(first.len(), 64);
        assert_eq!(first.last().unwrap(), "Row 64");
    }

    #[test]
    fn rich_reference_formats_do_not_take_the_plain_large_source_route() {
        for name in ["README.MDX", "diagram.mmd", "index.HTML", "paper.pdf"] {
            assert!(!supports_plain_source(Path::new(name)), "{name}");
        }
        for name in ["src/main.rs", "scratch.txt", "LICENSE"] {
            assert!(supports_plain_source(Path::new(name)), "{name}");
        }
    }
}
