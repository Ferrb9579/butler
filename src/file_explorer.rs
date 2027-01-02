//! File explorer state for T3 v0.1.11 FileBrowserPanel and FileExplorerPane.
//! Listings are lazy: opening a folder reads only its direct children.
use crate::{
    empty_workspace::{ink_color, label, muted_color, page_color},
    explorer_tree::ExplorerTree,
    settings_icons::{file_tree_chevron, file_tree_file, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::project_file_views::{
    ExplorerChildren, Index, expand_explorer_tree, explorer_children, index_local, matching_files,
};
use icu_segmenter::GraphemeClusterSegmenter;
use incular::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
};

/// Pierre uses an extension-first split (max ten UTF-16 units), otherwise
/// a center split outside whitespace. The end is prioritized on overflow.
fn tree_label_split(name: &str) -> (&str, &str) {
    let length = name.encode_utf16().count();
    if length < 5 {
        return ("", name);
    }
    if let Some((prefix, suffix)) = name.rsplit_once('.')
        && suffix.encode_utf16().count() <= 10
    {
        return name.split_at(prefix.len() + 1);
    }
    let points: Vec<_> = GraphemeClusterSegmenter::new().segment_str(name).collect();
    let midpoint = length.div_ceil(2);
    let center = points.partition_point(|&p| name[..p].encode_utf16().count() < midpoint);
    let valid = |index| {
        if let Some(&p) = points.get(index) {
            p > 0
                && p < name.len()
                && !name[..p].ends_with(char::is_whitespace)
                && !name[p..].starts_with(char::is_whitespace)
        } else {
            false
        }
    };
    let selected = (0..points.len())
        .flat_map(|d| [center.checked_sub(d), center.checked_add(d)])
        .flatten()
        .find(|&index| valid(index))
        .unwrap_or(center);
    name.split_at(points[selected])
}

fn fit_tree_label(name: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    const MARKER: &str = "…";
    if !width.is_finite() || measure(name) <= width {
        return name.to_owned();
    }
    if measure(MARKER) > width {
        return String::new();
    }
    let (start, end) = tree_label_split(name);
    let mut candidate = format!("{MARKER}{end}");
    if measure(&candidate) > width {
        let points: Vec<_> = GraphemeClusterSegmenter::new().segment_str(end).collect();
        let first_fit =
            points.partition_point(|&i| measure(&format!("{MARKER}{}", &end[i..])) > width);
        return format!("{MARKER}{}", &end[points[first_fit]..]);
    }
    let points: Vec<_> = GraphemeClusterSegmenter::new().segment_str(start).collect();
    let first_wide =
        points.partition_point(|&i| measure(&format!("{}{MARKER}{end}", &start[..i])) <= width);
    if let Some(&i) = first_wide.checked_sub(1).and_then(|at| points.get(at)) {
        candidate = format!("{}{MARKER}{end}", &start[..i]);
    }
    candidate
}

fn tree_label_style() -> TextStyle {
    crate::typography::interface()
        .font_size(12.0)
        .line_height_absolute(20.0)
        .color(crate::theme::rgba(24, 24, 27, 255))
}

fn tree_label_width(text: &str, style: &TextStyle) -> f32 {
    incular::text::TextPainter::compute_max_intrinsic_width(
        TextSpan::new(text).style(style.clone()),
        TextDirection::Ltr,
        0.0,
        f32::INFINITY,
    )
    .unwrap_or(f32::INFINITY)
}

fn tree_label(name: String) -> Widget {
    LayoutBuilder::new(move |_, constraints| {
        let style = tree_label_style();
        let measured = fit_tree_label(&name, constraints.max_width(), |s| {
            tree_label_width(s, &style)
        });
        Text::new(measured)
            .max_lines(Some(1))
            .overflow(TextOverflow::Clip)
            .style(style)
            .into()
    })
    .into()
}

#[derive(Clone)]
pub(crate) enum Listing {
    Pending,
    Ready(Rc<ExplorerChildren>),
    Failed(String),
}

struct Request {
    folder: Option<PathBuf>,
    generation: u64,
}

#[derive(Clone)]
enum SearchIndex {
    Empty,
    Pending,
    Ready(Rc<Index>),
    Failed(String),
}

type Listings = BTreeMap<Option<PathBuf>, (u64, Listing)>;

/// What a search found, for as long as it is the same search.
struct Found {
    query: String,
    index: Rc<Index>,
    tree: Rc<RefCell<ExplorerTree>>,
}

#[derive(Clone)]
pub struct Explorer {
    root: PathBuf,
    profile: Option<butler::profile::Profile>,
    expanded: Signal<BTreeSet<PathBuf>>,
    revision: Signal<u64>,
    listing_ids: Rc<Cell<u64>>,
    listings: Rc<RefCell<Listings>>,
    requested: Rc<RefCell<Vec<Request>>>,
    scroll: ScrollController,
    query: Signal<String>,
    query_field: TextEditingController,
    query_focus: FocusNode,
    query_focused: Signal<bool>,
    tree: Rc<RefCell<ExplorerTree>>,
    found: Rc<RefCell<Option<Found>>>,
    index: Rc<RefCell<SearchIndex>>,
    index_generation: Rc<Cell<u64>>,
    index_requested: Rc<Cell<bool>>,
    bulk: Signal<bool>,
    bulk_generation: Rc<Cell<u64>>,
    bulk_requested: Rc<Cell<Option<u64>>>,
    bulk_status: Signal<Option<String>>,
}

impl Explorer {
    pub fn new(root: PathBuf, profile: Option<butler::profile::Profile>) -> Self {
        let expanded = profile
            .as_ref()
            .and_then(|p| p.expanded_file_tree_folders(&root).ok())
            .unwrap_or_default();
        let state = Self {
            root,
            profile,
            expanded: Signal::new(expanded.iter().cloned().collect()),
            revision: Signal::new(0),
            listing_ids: Default::default(),
            listings: Default::default(),
            requested: Default::default(),
            scroll: ScrollController::new(),
            query: Signal::new(String::new()),
            query_field: TextEditingController::new(),
            query_focus: FocusNode::new(),
            query_focused: Signal::new(false),
            tree: Rc::default(),
            found: Rc::default(),
            index: Rc::new(RefCell::new(SearchIndex::Empty)),
            index_generation: Default::default(),
            index_requested: Default::default(),
            bulk: Signal::new(false),
            bulk_generation: Default::default(),
            bulk_requested: Default::default(),
            bulk_status: Signal::new(None),
        };
        state.load(None);
        for folder in expanded {
            state.load(Some(folder));
        }
        state
    }

    pub fn load(&self, folder: Option<PathBuf>) {
        let generation = self.listing_ids.get().wrapping_add(1);
        self.listing_ids.set(generation);
        self.listings
            .borrow_mut()
            .insert(folder.clone(), (generation, Listing::Pending));
        let mut requested = self.requested.borrow_mut();
        requested.retain(|request| request.folder != folder);
        requested.push(Request { folder, generation });
        self.bump();
    }

    fn bump(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    pub(crate) fn request_breadcrumb_listing(&self, folder: &Path, refresh: bool) {
        let key = (!folder.as_os_str().is_empty()).then(|| folder.to_path_buf());
        if refresh || !self.listings.borrow().contains_key(&key) {
            self.load(key);
        }
    }

    pub(crate) fn breadcrumb_listing(&self, folder: &Path) -> Listing {
        self.revision.get();
        let key = (!folder.as_os_str().is_empty()).then(|| folder.to_path_buf());
        self.listings
            .borrow()
            .get(&key)
            .map(|(_, status)| status.clone())
            .unwrap_or(Listing::Pending)
    }

    pub fn poll(&self, cx: &incular::runtime::BuildContext) {
        self.revision.get();
        if let Some(generation) = self.bulk_requested.take() {
            let state = self.clone();
            let root = self.root.clone();
            cx.spawn_blocking(
                move || expand_explorer_tree(&root),
                move |result, _| {
                    if state.bulk_generation.get() != generation {
                        return;
                    }
                    match result {
                        Ok(Ok(tree)) => {
                            let mut lists = state.listings.borrow_mut();
                            let mut open = state.expanded.get();
                            for (folder, children) in tree.folders {
                                let nonce = state.listing_ids.get().wrapping_add(1);
                                state.listing_ids.set(nonce);
                                lists.insert(
                                    Some(folder.clone()),
                                    (nonce, Listing::Ready(Rc::new(children))),
                                );
                                open.insert(folder);
                            }
                            drop(lists);
                            state.set_expanded(open);
                            state.bulk_status.set(tree.truncated.then(|| {
                                "More files are available. Search to narrow the list.".into()
                            }));
                        }
                        Ok(Err(error)) => {
                            state.bulk.set(false);
                            state
                                .bulk_status
                                .set(Some(format!("Could not expand folders: {error}")));
                        }
                        Err(_) => {
                            state.bulk.set(false);
                            state
                                .bulk_status
                                .set(Some("Could not expand folders.".into()));
                        }
                    }
                    state.bump();
                },
            );
        }
        if self.index_requested.replace(false) {
            let state = self.clone();
            let root = self.root.clone();
            let generation = self.index_generation.get();
            cx.spawn_blocking(
                move || index_local(&root),
                move |result, _| {
                    if state.index_generation.get() != generation {
                        return;
                    }
                    *state.index.borrow_mut() = match result {
                        Ok(Ok(index)) => SearchIndex::Ready(Rc::new(index)),
                        Ok(Err(error)) => {
                            SearchIndex::Failed(format!("Could not search files: {error}"))
                        }
                        Err(_) => SearchIndex::Failed("Could not search files.".into()),
                    };
                    state.bump();
                },
            );
        }
        // A restored tree or a refresh can enqueue multiple actual folders.
        // Keep at most one small batch per build; completions wake the next.
        let pending = {
            let mut queued = self.requested.borrow_mut();
            let len = queued.len().min(16);
            queued.drain(..len).collect::<Vec<_>>()
        };
        for Request { folder, generation } in pending {
            let root = self.root.clone();
            let dir = folder.clone();
            let state = self.clone();
            cx.spawn_blocking(
                move || explorer_children(&root, dir.as_deref()),
                move |result, _| {
                    let mut listings = state.listings.borrow_mut();
                    let Some((current, value)) = listings.get_mut(&folder) else {
                        return;
                    };
                    if *current != generation {
                        return;
                    }
                    *value = match result {
                        Ok(Ok(children)) => Listing::Ready(Rc::new(children)),
                        Ok(Err(error)) => Listing::Failed(format!("Could not list files: {error}")),
                        Err(_) => Listing::Failed("Could not list files.".into()),
                    };
                    state.bump();
                },
            );
        }
    }

    pub fn reveal(&self, path: &Path) {
        let mut expanded = self.expanded.get();
        for parent in path
            .ancestors()
            .skip(1)
            .filter(|path| !path.as_os_str().is_empty())
        {
            let folder = parent.to_owned();
            expanded.insert(folder.clone());
            if !self.listings.borrow().contains_key(&Some(folder.clone())) {
                self.load(Some(folder));
            }
        }
        self.set_expanded(expanded);
    }

    pub fn reveal_folder(&self, folder: &Path) {
        self.clear_query();
        self.reveal(folder);
        if folder.as_os_str().is_empty() {
            return;
        }
        let mut expanded = self.expanded.get();
        expanded.insert(folder.to_owned());
        if !self
            .listings
            .borrow()
            .contains_key(&Some(folder.to_owned()))
        {
            self.load(Some(folder.to_owned()));
        }
        self.set_expanded(expanded);
    }

    pub fn toggle(&self, folder: PathBuf) {
        self.stop_bulk();
        let mut expanded = self.expanded.get();
        if !expanded.remove(&folder) {
            expanded.insert(folder.clone());
            if !self.listings.borrow().contains_key(&Some(folder.clone())) {
                self.load(Some(folder));
            }
        }
        self.set_expanded(expanded);
    }

    fn set_expanded(&self, expanded: BTreeSet<PathBuf>) {
        if self.expanded.get() == expanded {
            return;
        }
        if let Some(profile) = &self.profile
            && let Err(error) = profile
                .save_expanded_file_tree_folders(&self.root, expanded.iter().cloned().collect())
        {
            eprintln!("Could not save file tree expansion: {error}");
        }
        self.expanded.set(expanded);
    }

    fn stop_bulk(&self) {
        self.bulk_generation
            .set(self.bulk_generation.get().wrapping_add(1));
        self.bulk_requested.set(None);
        self.bulk.set(false);
        self.bulk_status.set(None);
    }

    fn toggle_all(&self, collapse: bool) {
        self.stop_bulk();
        if collapse {
            self.set_expanded(BTreeSet::new());
        } else {
            let id = self.bulk_generation.get();
            self.bulk_requested.set(Some(id));
            self.bulk.set(true);
            self.bulk_status.set(Some("Expanding folders…".into()));
        }
        self.bump();
    }

    pub fn refresh(&self) {
        self.stop_bulk();
        self.load(None);
        // Only refresh directories the user actually opened.
        for folder in self.expanded.get() {
            self.load(Some(folder));
        }
        self.index_generation
            .set(self.index_generation.get().wrapping_add(1));
        *self.index.borrow_mut() = SearchIndex::Empty;
        self.index_requested.set(false);
        if !self.query.get().trim().is_empty() {
            self.request_index();
        }
        self.bump();
    }

    fn request_index(&self) {
        if matches!(
            *self.index.borrow(),
            SearchIndex::Empty | SearchIndex::Failed(_)
        ) {
            self.index_generation
                .set(self.index_generation.get().wrapping_add(1));
            *self.index.borrow_mut() = SearchIndex::Pending;
            self.index_requested.set(true);
            self.bump();
        }
    }

    fn set_query(&self, text: &str) {
        self.query.set(text.chars().take(256).collect());
        self.scroll.jump_to(0.0);
        if !text.trim().is_empty() {
            self.request_index();
        }
    }

    fn search(&self, index: &Rc<Index>, query: &str) -> Rc<RefCell<ExplorerTree>> {
        let mut found = self.found.borrow_mut();
        if let Some(found) = &*found
            && found.query == query
            && Rc::ptr_eq(&found.index, index)
        {
            return found.tree.clone();
        }
        let tree = ExplorerTree::found(&matching_files(index, query));
        let tree = Rc::new(RefCell::new(tree));
        *found = Some(Found {
            query: query.to_owned(),
            index: index.clone(),
            tree: tree.clone(),
        });
        tree
    }

    fn clear_query(&self) {
        self.query_field.clear();
        self.set_query("");
    }

    pub fn view(
        &self,
        project: &str,
        selected: &Path,
        actions: crate::file_mentions::Actions,
        open: impl Fn(PathBuf) + 'static,
    ) -> Widget {
        self.revision.get();
        let q = self.query.get();
        let searching = !q.trim().is_empty();
        let expanded = self.expanded.get();
        let mut rows = None;
        let mut message = None;
        if searching {
            match &*self.index.borrow() {
                SearchIndex::Empty | SearchIndex::Pending => {
                    message = Some("Loading files…".into())
                }
                SearchIndex::Ready(index) => {
                    let tree = self.search(index, &q);
                    if tree.borrow().len() == 0 {
                        message = Some("No matching files.".into());
                    }
                    rows = Some(tree);
                }
                SearchIndex::Failed(error) => message = Some(error.clone()),
            }
        } else {
            let listings = self.listings.borrow();
            match listings.get(&None).map(|(_, listing)| listing) {
                Some(Listing::Ready(children)) => {
                    let mut tree = self.tree.borrow_mut();
                    tree.expand(&expanded);
                    tree.list(listings.iter().filter_map(
                        |(folder, (id, listing))| match listing {
                            Listing::Ready(children) => Some((folder, *id, Some(&**children))),
                            Listing::Failed(_) => Some((folder, *id, None)),
                            Listing::Pending => None,
                        },
                    ));
                    rows = Some(self.tree.clone());
                    if children.truncated {
                        message =
                            Some("More files are available. Search to narrow the list.".into());
                    }
                }
                Some(Listing::Failed(error)) => message = Some(error.clone()),
                // While the list is read again, the one before stays.
                _ if self.tree.borrow().len() > 0 => rows = Some(self.tree.clone()),
                _ => message = Some("Loading files…".into()),
            }
        }

        let (count, has_folders, any_collapsed) = rows.as_ref().map_or((0, false, false), |rows| {
            let rows = rows.borrow();
            (rows.len(), rows.has_folders(), rows.any_collapsed())
        });
        let all_open = self.bulk.get() || has_folders && !any_collapsed;
        if !searching && let Some(status) = self.bulk_status.get() {
            message = Some(status);
        }
        let all = self.clone();
        let bulk_toggle: Widget = if has_folders || self.bulk.get() {
            Button::with_child(
                if all_open {
                    "Collapse all folders"
                } else {
                    "Expand all folders"
                },
                icon(
                    if all_open {
                        "chevrons-down-up"
                    } else {
                        "chevrons-up-down"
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
            .enabled(!searching)
            .on_click(move || all.toggle_all(all_open))
            .into()
        } else {
            SizedBox::shrink().into()
        };
        let refresh = self.clone();
        let editor = self.clone();
        let escape = self.clone();
        let search = KeyboardListener::new(
            Widget::from(
                EditableText::new(self.query_field.clone())
                    .center_single_line_vertically(true)
                    .focus_node(self.query_focus.clone())
                    .placeholder("Search files")
                    .placeholder_color(muted_color())
                    .style(
                        crate::typography::interface()
                            .font_size(14.0)
                            .line_height_absolute(20.0)
                            .color(ink_color()),
                    )
                    .on_changed(move |text| editor.set_query(text)),
            )
            .accessibility_label(format!("Search {project} files")),
        )
        .include_semantics(false)
        .on_key(move |event| {
            if event.state.is_down() && event.code == Code::Escape && !event.is_composing {
                escape.clear_query();
                escape.query_focus.unfocus();
                true
            } else {
                false
            }
        });
        // T3's ghost InputGroup is visually transparent until its input
        // takes focus, then paints a blue 1px border and an inset 3px ring.
        let query_focused = self.query_focused.clone();
        let decoration_state = query_focused.clone();
        let search = Builder::new(move |_| {
            let focused = decoration_state.get();
            let stroke = crate::theme::rgba(27, 78, 216, 255);
            let ring = crate::theme::rgba(27, 78, 216, 61);
            DecoratedBox::new(
                Container::new().padding(EdgeInsets::all(1.0)).child(
                    DecoratedBox::new(
                        Container::new()
                            .padding(EdgeInsets::symmetric(8.0, 0.0))
                            .alignment(Alignment::CENTER_LEFT)
                            .child(search.clone()),
                    )
                    .decoration(
                        BoxDecoration::new()
                            .border(Border::new(
                                3.0,
                                if focused { ring } else { Color::TRANSPARENT },
                            ))
                            .border_radius(BorderRadius::circular(7.0)),
                    ),
                ),
            )
            .decoration(
                BoxDecoration::new()
                    .color(if focused {
                        page_color()
                    } else {
                        Color::TRANSPARENT
                    })
                    .border(Border::new(
                        1.0,
                        if focused { stroke } else { Color::TRANSPARENT },
                    ))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .into()
        });
        let search = Focus::new(SizedBox::new().height(28.0).child(search))
            .include_semantics(false)
            .can_request_focus(false)
            .on_focus_change(move |focused| {
                query_focused.set(focused);
            });
        let header = Container::new()
            .height(36.0)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .child(
                Row::new(Vec::<Widget>::from([
                    Button::with_child(
                        "Refresh workspace files",
                        icon("refresh-cw", 14.0, muted_color()),
                    )
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(24.0, 24.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .on_click(move || refresh.refresh())
                    .into(),
                    Expanded::new(search).into(),
                    bulk_toggle,
                ]))
                .spacing(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );

        let state = self.clone();
        let selected = selected.to_owned();
        let on_open = Rc::new(open);
        // Pinned Pierre compact preset: 24 px rows, density factor 0.8,
        // and the independent SVG lane width. T3 does not override them.
        const TREE_ROW_HEIGHT: f32 = 24.0;
        const TREE_ICON_WIDTH: f32 = 16.0;
        const TREE_ROW_GAP: f32 = 6.0 * 0.8;
        const TREE_GUTTER: f32 = 16.0;
        const TREE_ROW_PADDING: f32 = 8.0 * 0.8;
        // Spacing lane: icon half-width minus its rule center, plus the
        // package's compact level gap and the lane-to-icon row gap.
        const TREE_LEVEL_INDENT: f32 = TREE_ICON_WIDTH / 2.0 - 0.5 + 8.0 * 0.8 + TREE_ROW_GAP;
        let list = ListView::builder(count, move |n| {
            let Some(shown) = rows.as_ref().and_then(|rows| rows.borrow().row(n)) else {
                return SizedBox::shrink().into();
            };
            let (entry, depth, is_expanded) = (shown.entry, shown.depth, shown.expanded);
            let is_selected = entry.path == selected;
            let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
            let graphic = if entry.directory {
                file_tree_chevron(is_expanded, TREE_ICON_WIDTH, muted_color())
            } else {
                file_tree_file(&entry.path, TREE_ICON_WIDTH, muted_color())
            };
            let row = Row::new(vec![
                graphic,
                Expanded::new(tree_label(name.into_owned())).into(),
            ])
            .spacing(TREE_ROW_GAP)
            .cross_axis_alignment(CrossAxisAlignment::Center);
            let search_select = state.clone();
            let open = on_open.clone();
            let path = entry.path.clone();
            let directory = entry.directory;
            let action = if directory {
                if is_expanded {
                    "Collapse folder"
                } else {
                    "Expand folder"
                }
            } else {
                "Open workspace file"
            };
            let row = Widget::from(
                Container::new()
                    .padding(EdgeInsets::symmetric(TREE_GUTTER, 0.0))
                    .child(
                        Button::with_child(
                            format!("{action}: {}", path.display()),
                            Container::new()
                                .padding(EdgeInsets::only(
                                    TREE_LEVEL_INDENT * depth as f32,
                                    0.0,
                                    0.0,
                                    0.0,
                                ))
                                .child(row)
                                .into(),
                        )
                        .style(
                            ButtonStyle::new()
                                .variant(ButtonVariant::Ghost)
                                .height(TREE_ROW_HEIGHT)
                                .padding(EdgeInsets::symmetric(TREE_ROW_PADDING - 1.0, 0.0))
                                .alignment(Alignment::CENTER_LEFT)
                                .background(if is_selected {
                                    crate::theme::rgba(224, 224, 224, 255)
                                } else {
                                    Color::TRANSPARENT
                                }),
                        )
                        .on_click(move || {
                            if directory {
                                if searching {
                                    search_select.clear_query();
                                    search_select.reveal(&path);
                                }
                                search_select.toggle(path.clone());
                            } else {
                                open(path.clone());
                            }
                        }),
                    ),
            );
            actions.row(row, &entry.path)
        })
        .item_extent(TREE_ROW_HEIGHT)
        .controller(self.scroll.clone());
        let mut body = vec![Widget::from(header), SizedBox::new().height(4.0).into()];
        if let Some(message) = message {
            body.push(
                Container::new()
                    .padding(EdgeInsets::symmetric(12.0, 4.0))
                    .child(label(&message, 12.0, FontWeight::W400, muted_color()))
                    .into(),
            );
        }
        body.push(Expanded::new(list).into());
        Container::new()
            .color(page_color())
            .child(Column::new(body).cross_axis_alignment(CrossAxisAlignment::Stretch))
            .into()
    }
}

#[cfg(test)]
mod tree_label_tests {
    use super::*;

    #[test]
    fn file_tree_labels_keep_the_extension_and_prefer_the_suffix() {
        let measure = |s: &str| {
            GraphemeClusterSegmenter::new()
                .segment_str(s)
                .count()
                .saturating_sub(1) as f32
        };
        assert_eq!(
            tree_label_split("a-big-file.tar.gz"),
            ("a-big-file.tar.", "gz")
        );
        assert_eq!(tree_label_split("prefix suffix"), ("prefix s", "uffix"));
        assert_eq!(
            fit_tree_label("a-big-file.tar.gz", 40.0, measure),
            "a-big-file.tar.gz"
        );
        assert_eq!(
            fit_tree_label("a-big-file.tar.gz", 9.0, measure),
            "a-big-…gz"
        );
        assert_eq!(fit_tree_label("file.txt", 3.0, measure), "…xt");
        assert_eq!(fit_tree_label("a.rs", 3.0, measure), "…rs");
        assert_eq!(fit_tree_label("camera👩‍💻.png", 4.0, measure), "…png");
    }
    #[test]
    fn mounted_tree_label_reflows_from_suffix_truncation_back_to_full_name() {
        use incular::{rendering::PaintCommand, widgets::internal::WidgetTree};
        let name = "Wide ancestor breadcrumb path with distinct folder suffix";
        let mount = |widget: Widget| {
            let mut tree = WidgetTree::new();
            tree.mount(Directionality::new(TextDirection::Ltr, widget).into())
                .unwrap();
            tree
        };
        let snapshot = |tree: &mut WidgetTree, width| {
            tree.layout(Constraints::tight(Size::new(width, 24.0)))
                .unwrap();
            let mut glyphs = Vec::new();
            for command in tree.paint().expanded().commands() {
                if let PaintCommand::GlyphRun { run, .. } = command {
                    glyphs.extend(run.glyphs.iter().map(|glyph| glyph.id));
                }
            }
            assert!(!glyphs.is_empty());
            glyphs
        };
        let style = tree_label_style();
        // Measure the test lane against its actual font. Different
        // desktop runners can choose different fallback faces.
        let (_, tail) = tree_label_split(name);
        let narrow_width = tree_label_width(&format!("Wide…{tail}"), &style).ceil() + 1.0;
        let narrow = fit_tree_label(name, narrow_width, |s| tree_label_width(s, &style));
        assert!(
            narrow.starts_with("Wide") && narrow.contains('…'),
            "{narrow}"
        );
        assert!(narrow.ends_with("folder suffix"), "{narrow}");
        assert!(tree_label_width(&narrow, &style) <= narrow_width);
        let expected = |s: &str| mount(Text::new(s).style(style.clone()).max_lines(Some(1)).into());
        let mut tree = mount(tree_label(name.into()));
        let tiny = snapshot(&mut expected(&narrow), narrow_width);
        assert_eq!(snapshot(&mut tree, narrow_width), tiny);
        assert_eq!(
            snapshot(&mut tree, 480.0),
            snapshot(&mut expected(name), 480.0)
        );
        assert_eq!(snapshot(&mut tree, narrow_width), tiny);
    }
}
