//! Read-only source pages on Incular's virtual list. No editable buffer is
//! installed for a large file, and page reads run off the UI thread.
use crate::empty_workspace::{INK, MUTED, label};
use butler::large_text::{PAGE_ROWS, PageIndex};
use incular::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
    sync::Arc,
};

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

#[derive(Clone)]
pub(crate) struct Pane(Rc<State>);

struct State {
    source: Source,
    pages: RefCell<Cache>,
    pending: RefCell<BTreeSet<usize>>,
    scroll: ScrollController,
    wake: Signal<u64>,
    tick: Cell<usize>,
    revision: Rc<Cell<u64>>,
}

impl Pane {
    pub fn new(source: Source, scroll: ScrollController) -> Self {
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
            wake: Signal::new(0),
            tick: Cell::new(0),
            revision: Default::default(),
        }))
    }

    pub fn view(&self, target: Option<usize>) -> Widget {
        let pane = self.clone();
        let list = ListView::builder(self.0.source.index.rows(), move |row| {
            let page = row / PAGE_ROWS;
            let pane = pane.clone();
            let number = row + 1;
            Widget::stateful_builder(pane.0.revision.clone(), move |_| {
                match pane.page(page).as_deref() {
                    Some(Ok(lines)) => numbered_row(
                        number,
                        lines.get(row % PAGE_ROWS).map_or("", String::as_str),
                        target == Some(number),
                    ),
                    Some(Err(reason)) if row % PAGE_ROWS == 0 => {
                        numbered_row(number, reason, false)
                    }
                    _ => numbered_row(number, "", false),
                }
            })
        })
        .item_extent(20.0)
        .controller(self.0.scroll.clone());
        Column::new([
            Widget::from(
                Container::new()
                    .height(32.0)
                    .alignment(Alignment::CENTER_LEFT)
                    .padding(EdgeInsets::symmetric(12.0, 0.0))
                    .child(label("Full file", 12.0, FontWeight::W400, MUTED)),
            ),
            Expanded::new(list).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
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

    pub fn poll(&self, cx: &incular::runtime::BuildContext) {
        const MAX_PENDING: usize = 4;
        self.0.wake.get();
        let offset = self.0.scroll.offset().max(0.0);
        let viewport = self.0.scroll.viewport_extent();
        let rows = self.0.source.index.rows();
        if viewport <= 0.0 || rows == 0 {
            return;
        }
        let top = (offset / 20.0) as usize / PAGE_ROWS;
        let bottom = ((offset + viewport) / 20.0).ceil() as usize / PAGE_ROWS;
        let last = (rows - 1) / PAGE_ROWS;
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

pub(crate) fn numbered_row(number: usize, text: &str, highlighted: bool) -> Widget {
    Container::new()
        .height(20.0)
        .color(if highlighted {
            Color::rgba(254, 249, 195, 255)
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
                                    .font_family("Liberation Mono")
                                    .font_size(12.0)
                                    .color(MUTED),
                            ),
                        ),
                ),
                Expanded::new(
                    Text::new(text)
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis)
                        .style(
                            TextStyle::new()
                                .font_family("Liberation Mono")
                                .font_size(13.0)
                                .line_height_absolute(20.0)
                                .color(INK),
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
    fn rich_reference_formats_do_not_take_the_plain_large_source_route() {
        for name in ["README.MDX", "diagram.mmd", "index.HTML", "paper.pdf"] {
            assert!(!supports_plain_source(Path::new(name)), "{name}");
        }
        for name in ["src/main.rs", "scratch.txt", "LICENSE"] {
            assert!(supports_plain_source(Path::new(name)), "{name}");
        }
    }
}
