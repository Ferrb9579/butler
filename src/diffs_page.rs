//! Any diff on GitHub, however large, by its link. Files show while the rest
//! still comes in.
//!
//! What it does follows Pierre's DiffsHub; how it looks follows the Changes
//! panel.
use crate::{
    code_colors::LARGEST_PATCH,
    diff_file_tree::{Entry as TreeEntry, TreePanel},
    diff_find::Find,
    diff_panel::{counted_separator, layout_controls},
    diff_panel_view::{self, FileFind, FindPaint, Look, PathCopy},
    empty_workspace::{ink_color, muted_color, page_color, rule_color},
    file_resize::{Bounds, Separator},
    preferences::Preferences,
    pull_requests_page::{field, ghost, notice, say, small},
    review_file::{Between, Inks, Parsed, ReviewFile, style},
    review_list::{Body, ListFile, ReviewList, message},
    settings_icons::{diff_file_icon, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    diff_fetch::{News, Source, fetch},
    diff_metadata::{ChangeType, DiffFileStat},
    review_search::{Hit, InvalidQuery, Query},
};
use butler_diffs::{
    FileChange,
    hub::{Arrived, BadLink, Collection, Stats, Target},
};
use incular::{
    prelude::*,
    runtime::{BuildContext, RuntimeSpawner},
    widgets::{HitTestBehavior, Listener, StackFit, internal::ExplicitSemantics},
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    ops::Range,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

/// Files whose colors are read at once.
const COLORING: usize = 3;
/// Colors kept of files that are far from the screen.
const COLOR_BYTES: usize = 64 * 1024 * 1024;
const MOST_HITS: usize = 100_000;
const RECENT: usize = 6;

/// What happened to a file, as the tree's filter tells them apart.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    Added,
    Modified,
    Renamed,
    Deleted,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Added, Self::Modified, Self::Renamed, Self::Deleted];

    fn of(change: FileChange) -> Self {
        match change {
            FileChange::New => Self::Added,
            FileChange::Change => Self::Modified,
            FileChange::RenamePure | FileChange::RenameChanged => Self::Renamed,
            FileChange::Deleted => Self::Deleted,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Renamed => "renamed",
            Self::Deleted => "deleted",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Added => "review-added",
            Self::Modified => "review-modified",
            Self::Renamed => "review-moved",
            Self::Deleted => "review-deleted",
        }
    }
}

fn change_type(change: FileChange) -> ChangeType {
    match change {
        FileChange::Change => ChangeType::Change,
        FileChange::New => ChangeType::New,
        FileChange::Deleted => ChangeType::Deleted,
        FileChange::RenamePure => ChangeType::RenamePure,
        FileChange::RenameChanged => ChangeType::RenameChanged,
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
enum Phase {
    /// No link yet.
    #[default]
    Idle,
    Fetching,
    Streaming,
    Ready,
    Failed(String),
}

/// One link's diff, as far as it came.
#[derive(Default)]
struct Load {
    target: Option<Target>,
    phase: Phase,
    files: Collection,
    /// Beside the collection's entries.
    reviews: Vec<Rc<ReviewFile>>,
    news: Option<Receiver<News>>,
    /// Tells the wait for news that nobody wants it any more.
    stop: Arc<AtomicBool>,
}

impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Load {
    /// A name for the list. A file that came again has an older one, which
    /// needs a name of its own.
    fn name(&self, place: usize) -> Vec<u8> {
        let entry = &self.files.entries()[place];
        if entry.replaced {
            let mut name = entry.path.clone();
            name.push(0);
            name.extend_from_slice(place.to_string().as_bytes());
            name
        } else {
            entry.path.clone()
        }
    }

    fn take(&mut self, arrived: Arrived) {
        self.files.take(arrived);
        for entry in &self.files.entries()[self.reviews.len()..] {
            let parsed = Parsed::measured(entry.diff.clone(), entry.widest);
            self.reviews
                .push(Rc::new(ReviewFile::new(parsed, Between::Count)));
        }
    }
}

/// The path of a name from `Load::name`.
fn path_of(name: &[u8]) -> &[u8] {
    name.split(|byte| *byte == 0).next().unwrap_or(name)
}

/// What came in one go.
struct Batch {
    news: Option<Receiver<News>>,
    arrived: Vec<Arrived>,
    done: Option<Result<(), String>>,
}

/// Wait for something, then a little longer for what comes with it.
fn next_batch(news: Receiver<News>, stop: &AtomicBool, patience: Duration) -> Batch {
    let (mut arrived, mut since) = (Vec::new(), None::<Instant>);
    loop {
        let wait = match since {
            None => Duration::from_millis(100),
            Some(since) => patience.saturating_sub(since.elapsed()),
        };
        match news.recv_timeout(wait) {
            Ok(News::Files(files)) => {
                arrived.push(files);
                since.get_or_insert_with(Instant::now);
            }
            Ok(News::Done(done)) => {
                return Batch {
                    news: None,
                    arrived,
                    done: Some(done.map_err(|error| error.to_string())),
                };
            }
            Err(RecvTimeoutError::Timeout) if since.is_none() && !stop.load(Ordering::Relaxed) => {}
            Err(RecvTimeoutError::Timeout) => {
                return Batch {
                    news: Some(news),
                    arrived,
                    done: None,
                };
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Batch {
                    news: None,
                    arrived,
                    done: Some(Err("Reading the diff stopped.".into())),
                };
            }
        }
    }
}

/// Which files have the colors of their code.
#[derive(Default)]
struct Colors {
    /// Files that have them or are about to, the oldest first.
    kept: VecDeque<usize>,
    wanted: BTreeSet<usize>,
    reading: usize,
}

/// The parts of the page for the files that are there.
struct Shown {
    toolbar: Widget,
    list: Widget,
    filters: Widget,
    entries: Rc<[TreeEntry]>,
    found: usize,
    unsupported: bool,
}

/// The tree's files for one state of the page.
type Listed = (usize, String, BTreeSet<Kind>, Rc<[TreeEntry]>);

#[derive(Clone)]
pub struct DiffsPage(Rc<Inner>);

struct Inner {
    source: Arc<dyn Source>,
    preferences: Preferences,
    copies: PathCopy,
    link: TextEditingController,
    bad_link: Signal<Option<BadLink>>,
    revision: Signal<u64>,
    spawner: RefCell<Option<RuntimeSpawner>>,
    load: RefCell<Load>,
    recent: RefCell<Vec<Target>>,
    colors: RefCell<Colors>,
    /// Files whose lines were wrapped, which takes time for each.
    wrapped: RefCell<BTreeSet<usize>>,
    wraps: Cell<bool>,
    list: ReviewList,
    watch: RefCell<Option<incular::core::ChangeNotifierSubscription>>,
    /// Closed files.
    closed: Signal<BTreeSet<Vec<u8>>>,
    wrap: Signal<Option<bool>>,
    tree: TreePanel,
    tree_width: Signal<Option<f32>>,
    tree_resize: Separator<()>,
    search: TextEditingController,
    typed: Signal<String>,
    only: Signal<BTreeSet<Kind>>,
    listed: RefCell<Option<Listed>>,
    find: Find,
}

/// Gives back what a file's colors took, if nobody waits for them any more.
struct Coloring {
    page: Weak<Inner>,
    place: usize,
    stop: Arc<AtomicBool>,
    done: bool,
}

impl Drop for Coloring {
    fn drop(&mut self) {
        let Some(page) = self.page.upgrade() else {
            return;
        };
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        let mut colors = page.colors.borrow_mut();
        colors.reading = colors.reading.saturating_sub(1);
        if !self.done {
            colors.wanted.remove(&self.place);
        }
    }
}

fn bump(revision: &Signal<u64>) {
    revision.update(|revision| *revision = revision.wrapping_add(1));
}

fn tool(label: &str, glyph: &str, on: Option<bool>, press: impl Fn() + 'static) -> Widget {
    let button = Button::with_child(label, icon(glyph, 14.0, muted_color()))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(28.0, 28.0))
                .padding(EdgeInsets::ZERO)
                .background(if on == Some(true) {
                    crate::theme::rgba(244, 244, 245, 255)
                } else {
                    Color::TRANSPARENT
                }),
        )
        .on_click(press);
    Widget::from(button).semantics(
        ExplicitSemantics::new(SemanticRole::Button)
            .label(label)
            .state(SemanticState {
                toggled: on,
                ..SemanticState::default()
            }),
    )
}

fn plural(count: usize) -> String {
    format!("{count} {}", if count == 1 { "file" } else { "files" })
}

impl DiffsPage {
    pub fn new(
        source: Arc<dyn Source>,
        preferences: Preferences,
        clipboard: crate::thread_details::ClipboardWriter,
    ) -> Self {
        let page = Self(Rc::new(Inner {
            source,
            preferences,
            copies: PathCopy::new(clipboard),
            link: TextEditingController::new(),
            bad_link: Signal::new(None),
            revision: Signal::new(0),
            spawner: RefCell::default(),
            load: RefCell::default(),
            recent: RefCell::default(),
            colors: RefCell::default(),
            wrapped: RefCell::default(),
            wraps: Cell::new(false),
            list: ReviewList::new(),
            watch: RefCell::default(),
            closed: Signal::new(BTreeSet::new()),
            wrap: Signal::new(None),
            tree: TreePanel::new(true),
            tree_width: Signal::new(None),
            tree_resize: Separator::new(),
            search: TextEditingController::new(),
            typed: Signal::new(String::new()),
            only: Signal::new(BTreeSet::new()),
            listed: RefCell::default(),
            find: Find::new(),
        }));
        let inner = Rc::downgrade(&page.0);
        let watch = page.0.list.on_scroll(move || {
            if let Some(inner) = inner.upgrade() {
                Self(inner).scrolled();
            }
        });
        page.0.watch.replace(Some(watch));
        page
    }

    /// Show the diff behind a link, in place of the one before.
    pub fn open(&self, link: &str) {
        match Target::parse(link) {
            Ok(target) => {
                self.0.link.set_text(target.page());
                self.show(target);
            }
            Err(error) => {
                self.0.bad_link.set(Some(error));
            }
        }
    }

    fn show(&self, target: Target) {
        let page = &self.0;
        page.bad_link.set(None);
        {
            let mut recent = page.recent.borrow_mut();
            recent.retain(|known| *known != target);
            recent.insert(0, target.clone());
            recent.truncate(RECENT);
        }
        let mut load = Load::default();
        load.news = Some(fetch(page.source.clone(), target.clone()));
        load.target = Some(target);
        load.phase = Phase::Fetching;
        page.load.replace(load);
        page.colors.take();
        page.wrapped.take();
        page.listed.take();
        page.list.reset();
        page.tree.reset_selection();
        page.find.reset();
        page.copies.reset();
        page.closed.set(BTreeSet::new());
        page.only.set(BTreeSet::new());
        page.search.clear();
        page.typed.set(String::new());
        bump(&page.revision);
    }

    fn retry(&self) {
        let target = self.0.load.borrow().target.clone();
        if let Some(target) = target {
            self.show(target);
        }
    }

    pub fn find_shortcut(&self, code: Code, shift: bool) -> bool {
        match (code, shift) {
            // The whole page is about the diff, so the keyboard may be
            // anywhere.
            (Code::KeyF, false) => {
                let some = !self.0.load.borrow().files.is_empty();
                if some {
                    self.0.find.open();
                }
                some
            }
            (Code::Escape, false) => self.0.find.escape(),
            (Code::KeyG, previous) => self.0.find.step(previous),
            _ => false,
        }
    }

    fn scrolled(&self) {
        let page = &self.0;
        if let Some(name) = page.list.current() {
            page.tree.mark(path_of(&name));
        }
        let window = self.window();
        let unwrapped = {
            let wrapped = page.wrapped.borrow();
            page.wraps.get() && window.into_iter().any(|place| !wrapped.contains(&place))
        };
        if unwrapped {
            bump(&page.revision);
        } else {
            self.color();
        }
    }

    fn window(&self) -> Range<usize> {
        let window = self.0.list.window();
        let end = window.end.min(self.0.load.borrow().reviews.len());
        window.start.min(end)..end
    }

    /// Wait for more files, away from the window's thread.
    fn listen(&self) {
        let Some(spawner) = self.0.spawner.borrow().clone() else {
            return;
        };
        let mut load = self.0.load.borrow_mut();
        let Some(news) = load.news.take() else {
            return;
        };
        let (stop, waiting) = (load.stop.clone(), load.stop.clone());
        // Each batch makes the page again, so a long list gets fewer.
        let patience = Duration::from_millis((50 + load.reviews.len() as u64 / 20).min(1_000));
        drop(load);
        let page = self.clone();
        let _ = spawner.spawn_blocking(
            move || next_batch(news, &waiting, patience),
            move |batch, _| {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let batch = batch.unwrap_or_else(|_| Batch {
                    news: None,
                    arrived: Vec::new(),
                    done: Some(Err("Reading the diff stopped.".into())),
                });
                let mut load = page.0.load.borrow_mut();
                for arrived in batch.arrived {
                    load.take(arrived);
                }
                load.news = batch.news;
                load.phase = match batch.done {
                    Some(Ok(())) => Phase::Ready,
                    Some(Err(problem)) => Phase::Failed(problem),
                    None if load.reviews.is_empty() => Phase::Fetching,
                    None => Phase::Streaming,
                };
                drop(load);
                bump(&page.0.revision);
            },
        );
    }

    /// Read the colors of files near the screen, which are shown without
    /// them until then.
    fn color(&self) {
        let Some(spawner) = self.0.spawner.borrow().clone() else {
            return;
        };
        let window = self.window();
        let load = self.0.load.borrow();
        let mut colors = self.0.colors.borrow_mut();
        // The oldest go when there are many, but not what is on screen.
        let bytes = |place: &usize| {
            let inks = load.reviews.get(*place).map(|file| &file.inks);
            inks.and_then(|inks| inks.get_untracked())
                .map_or(0, |inks| inks.bytes())
        };
        let mut kept: usize = colors.kept.iter().map(bytes).sum();
        while kept > COLOR_BYTES
            && let Some(oldest) = colors.kept.front().copied()
            && !window.contains(&oldest)
        {
            colors.kept.pop_front();
            colors.wanted.remove(&oldest);
            kept -= bytes(&oldest);
            load.reviews[oldest].inks.set(None);
        }
        for place in window {
            if colors.reading >= COLORING {
                break;
            }
            if !colors.wanted.insert(place) {
                continue;
            }
            let diff = load.files.entries()[place].diff.clone();
            if diff.text_bytes() > LARGEST_PATCH || diff.binary {
                continue;
            }
            colors.reading += 1;
            let mut coloring = Coloring {
                page: Rc::downgrade(&self.0),
                place,
                stop: load.stop.clone(),
                done: false,
            };
            let (page, review) = (self.clone(), load.reviews[place].clone());
            let _ = spawner.spawn_blocking(
                move || Inks::of(&diff, &diff.path),
                move |inks, _| {
                    if let Ok(Some(inks)) = inks {
                        review.inks.set(Some(Rc::new(inks)));
                        page.0.colors.borrow_mut().kept.push_back(place);
                    }
                    coloring.done = true;
                    drop(coloring);
                    page.color();
                },
            );
        }
    }

    pub fn view(&self, cx: &BuildContext, inset: f32) -> Widget {
        self.0.revision.get();
        self.0.copies.observe(cx);
        if self.0.spawner.borrow().is_none() {
            // Work goes on when the page is left, so the window owns it.
            let page = self.clone();
            let _ = cx.spawn_blocking(
                || (),
                move |_, runtime| {
                    page.0.spawner.replace(Some(runtime.spawner()));
                    page.listen();
                    page.color();
                },
            );
        }
        self.listen();
        self.color();
        // More of the files may be on screen once they are laid out.
        let page = self.clone();
        add_post_frame_callback(move |_| page.scrolled());
        let shown = self.shown();
        let page = self.clone();
        let body = LayoutBuilder::new(move |_, room| match &shown {
            Some(shown) => page.review(shown, room.max_width()),
            None => page.words(),
        });
        Column::new([
            self.bar(inset),
            Expanded::new(Container::new().color(page_color()).child(body)).into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    /// The link and what to do with it.
    fn bar(&self, inset: f32) -> Widget {
        let open = self.clone();
        let go = self.clone();
        let input = field(
            &self.0.link,
            "Link to a diff",
            "github.com/owner/repo/pull/123",
            28.0,
            None,
        );
        let input = KeyboardListener::new(input)
            .include_semantics(false)
            .on_key(move |event| {
                let enter = event.state.is_down()
                    && !event.is_composing
                    && matches!(event.code, Code::Enter | Code::NumpadEnter);
                if enter {
                    open.open(&open.0.link.text());
                }
                enter
            });
        let mut parts = vec![
            say("Diffs", 14.0, FontWeight::W500, ink_color()),
            Expanded::new(input).into(),
            Button::new("Open")
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Outline)
                        .height(28.0)
                        .padding(EdgeInsets::symmetric(10.0, 0.0)),
                )
                .on_click(move || go.open(&go.0.link.text()))
                .into(),
        ];
        if let Some(target) = &self.0.load.borrow().target {
            let address = target.page();
            parts.push(ghost("Open on GitHub", "external-link", move || {
                if let Err(error) = open::that_detached(&address) {
                    eprintln!("Butler: could not open the browser: {error}");
                }
            }));
        }
        let mut lines: Vec<Widget> = vec![
            Container::new()
                .height(40.0)
                .padding(EdgeInsets::only(inset, 0.0, 8.0, 0.0))
                .child(
                    Row::new(parts)
                        .spacing(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into(),
        ];
        if let Some(problem) = self.0.bad_link.get() {
            lines.push(
                Container::new()
                    .padding(EdgeInsets::only(inset, 0.0, 8.0, 8.0))
                    .child(
                        Widget::from(
                            Text::new(problem.to_string()).style(
                                crate::typography::interface()
                                    .font_size(12.0)
                                    .color(crate::ui::destructive_color()),
                            ),
                        )
                        .semantics(
                            ExplicitSemantics::new(SemanticRole::Text)
                                .label(problem.to_string())
                                .state(SemanticState {
                                    live_region: true,
                                    ..SemanticState::default()
                                }),
                        ),
                    )
                    .into(),
            );
        }
        Column::new(lines)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }

    /// The page while there are no files.
    fn words(&self) -> Widget {
        let load = self.0.load.borrow();
        let named = load.target.as_ref().map(Target::to_string);
        let named = named.unwrap_or_default();
        let words = match &load.phase {
            Phase::Idle => return self.start(),
            Phase::Fetching | Phase::Streaming => notice("Fetching diff…", &named),
            Phase::Ready => notice("No changes", &format!("{named} changes no files.")),
            Phase::Failed(problem) => {
                let page = self.clone();
                Column::new([
                    notice("Couldn't load the diff", problem),
                    Button::new("Try again")
                        .style(ButtonStyle::new().variant(ButtonVariant::Outline))
                        .on_click(move || page.retry())
                        .into(),
                ])
                .main_axis_size(MainAxisSize::Min)
                .into()
            }
        };
        Align::new(Alignment::TOP_CENTER, words).into()
    }

    /// The page before the first link.
    fn start(&self) -> Widget {
        Align::new(
            Alignment::TOP_CENTER,
            notice(
                "Read any diff on GitHub",
                "Paste a link to a pull request, a commit or a comparison. \
                 Files show up while the rest still loads.",
            ),
        )
        .into()
    }

    fn look(&self) -> Look {
        let settings = self.0.preferences.get();
        Look {
            style: style(settings.diff_layout),
            wrap: self.0.wrap.get().unwrap_or(settings.word_wrap),
        }
    }

    fn toolbar(&self, load: &Load, look: Look) -> Widget {
        let Stats {
            files,
            added,
            removed,
        } = load.files.stats();
        let named = load.target.as_ref().map(Target::to_string);
        let mut left = vec![
            Flexible::new(say(
                &named.unwrap_or_default(),
                13.0,
                FontWeight::W500,
                ink_color(),
            ))
            .into(),
            small(&plural(files)),
            crate::pull_requests_page::counts(added, removed),
        ];
        match &load.phase {
            Phase::Streaming | Phase::Fetching => left.push(small("Loading more…")),
            Phase::Failed(problem) => {
                let page = self.clone();
                left.push(
                    Flexible::new(say(
                        &format!("Incomplete. {problem}"),
                        12.0,
                        FontWeight::W400,
                        crate::ui::destructive_color(),
                    ))
                    .into(),
                );
                left.push(ghost("Load again", "refresh-cw", move || page.retry()));
            }
            Phase::Idle | Phase::Ready => {}
        }
        let all_closed = self.0.closed.get().len() >= files;
        let page = self.clone();
        let (label, glyph) = if all_closed {
            ("Expand all files", "chevrons-up-down")
        } else {
            ("Collapse all files", "chevrons-down-up")
        };
        let fold = tool(label, glyph, None, move || {
            let load = page.0.load.borrow();
            page.0.closed.set(if all_closed {
                BTreeSet::new()
            } else {
                (0..load.reviews.len()).map(|at| load.name(at)).collect()
            });
        });
        let wrap = self.0.wrap.clone();
        let label = if look.wrap {
            "Disable diff line wrapping"
        } else {
            "Enable diff line wrapping"
        };
        let wrap = tool(label, "text-wrap", Some(look.wrap), move || {
            wrap.set(Some(!look.wrap));
        });
        let (shown, resize) = (self.0.tree.shown.clone(), self.0.tree_resize.clone());
        let open = shown.get();
        let label = if open {
            "Hide file tree"
        } else {
            "Show file tree"
        };
        let tree = tool(label, "folder-tree", Some(open), move || {
            resize.cancel();
            shown.set(!open);
        });
        let bar = Container::new()
            .height(36.0)
            .padding(EdgeInsets::only(16.0, 0.0, 8.0, 0.0))
            .child(
                Row::new([
                    Expanded::new(
                        Row::new(left)
                            .spacing(10.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center),
                    )
                    .into(),
                    fold,
                    layout_controls(&self.0.preferences),
                    wrap,
                    tree,
                ])
                .spacing(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let rule = || Widget::from(Container::new().height(1.0).color(rule_color()));
        Column::new([rule(), bar.into(), rule()])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }

    /// The matches of every open file, by its place.
    fn hits(&self, load: &Load, look: Look) -> (Vec<(usize, Rc<Vec<Hit>>)>, bool) {
        let state = self.0.find.state.get();
        if !state.visible {
            return (Vec::new(), false);
        }
        let query = match Query::new(&state.text, state.options) {
            Ok(query) => query,
            Err(error) => return (Vec::new(), error == InvalidQuery::UnsupportedRegex),
        };
        let closed = self.0.closed.get();
        let (mut all, mut found) = (Vec::new(), 0);
        for (place, review) in load.reviews.iter().enumerate() {
            if found >= MOST_HITS {
                break;
            }
            if closed.contains(&load.name(place)) {
                continue;
            }
            let hits = review.find(&query, &review.rows(look.style), MOST_HITS - found);
            found += hits.len();
            if !hits.is_empty() {
                all.push((place, hits));
            }
        }
        (all, false)
    }

    /// Everything that does not depend on the room there is.
    fn shown(&self) -> Option<Shown> {
        let load = &*self.0.load.borrow();
        if load.files.is_empty() {
            return None;
        }
        let look = self.look();
        let (hits, unsupported) = self.hits(load, look);
        let found = hits.iter().map(|(_, hits)| hits.len()).sum();
        let current = self.0.find.current(found);
        let mut paints = HashMap::<usize, FileFind>::new();
        let mut position = 0;
        for (place, hits) in &hits {
            let lines = paints.entry(*place).or_default();
            for hit in hits.iter() {
                let active = Some(position) == current;
                let name = active.then(|| load.name(*place));
                if let Some(name) = name
                    && self.0.find.moved_to(&name, hit)
                {
                    self.0.list.aim_at_line(&name, hit.side, hit.line);
                }
                lines
                    .entry((hit.side, hit.line))
                    .or_default()
                    .push(FindPaint {
                        range: hit.range.clone(),
                        active,
                    });
                position += 1;
            }
        }
        self.0.find.record_total(found);
        let list = self.files(load, look, paints);
        let focus = self.0.find.surface_focus.clone();
        let list: Widget = Listener::new(list)
            .behavior(HitTestBehavior::Translucent)
            .on_pointer_down(move |press| {
                if press.button == Some(incular::core::PRIMARY_POINTER_BUTTON)
                    && !focus.has_primary_focus()
                {
                    focus.request_focus();
                }
            })
            .into();
        let entries = self.listed(load);
        self.0.tree.take(&entries);
        Some(Shown {
            list,
            toolbar: self.toolbar(load, look),
            filters: self.filters(load),
            entries,
            found,
            unsupported,
        })
    }

    fn review(&self, shown: &Shown, width: f32) -> Widget {
        let (list, found) = (shown.list.clone(), shown.found);
        let bounds = Bounds::changes_explorer(width);
        let open = self.0.tree.shown.get();
        let ordinary = bounds.choose(self.0.tree_width.get());
        let tree_width = self.0.tree_resize.width(&(), ordinary, bounds);
        let list = if self.0.find.state.get().visible {
            let lane = if open { width - tree_width } else { width };
            self.0.find.overlay(list, found, lane, shown.unsupported)
        } else {
            list
        };
        let content = if open {
            let saved = self.0.tree_width.clone();
            let handle = self.0.tree_resize.widget(
                (),
                "Resize file tree",
                tree_width,
                bounds,
                move |(), chosen| {
                    saved.set(Some(chosen));
                },
            );
            let columns = Row::new([
                Widget::from(Expanded::new(list)),
                Container::new()
                    .width(1.0)
                    .color(crate::theme::rgba(228, 228, 231, 255))
                    .into(),
                self.sidebar(shown, tree_width - 1.0),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Stretch);
            Stack::new([
                Widget::from(columns),
                Positioned::new(handle)
                    .right(tree_width - 4.0)
                    .top(0.0)
                    .bottom(0.0)
                    .into(),
            ])
            .fit(StackFit::Expand)
            .into()
        } else {
            list
        };
        Focus::new(
            Column::new([shown.toolbar.clone(), Expanded::new(content).into()])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .node(self.0.find.surface_focus.clone())
        .skip_traversal(true)
        .include_semantics(false)
        .into()
    }

    fn files(&self, load: &Load, look: Look, mut paints: HashMap<usize, FileFind>) -> Widget {
        let closed = self.0.closed.get();
        self.0.wraps.set(look.wrap);
        let mut wrapped = self.0.wrapped.borrow_mut();
        let end = load.reviews.len();
        let window = self.0.list.window();
        wrapped.extend(window.start.min(end)..window.end.min(end));
        // The line that a search goes to has to be there.
        wrapped.extend(paints.keys());
        let files = load
            .files
            .entries()
            .iter()
            .enumerate()
            .map(|(place, entry)| {
                let name = load.name(place);
                let is_open = !closed.contains(&name);
                let review = &load.reviews[place];
                let diff = entry.diff.clone();
                let body = if !is_open {
                    Body::Closed
                } else if look.wrap && !wrapped.contains(&place) {
                    Body::Waiting(review.rows(look.style).len())
                } else {
                    body_of(review, paints.remove(&place).unwrap_or_default())
                };
                let (page, pressed) = (self.clone(), name.clone());
                let (path, change) = (entry.path.clone(), change_type(diff.change));
                let header = Rc::new(move || {
                    let toggle = || {
                        let (closed, name) = (page.0.closed.clone(), pressed.clone());
                        move || {
                            closed.update(|closed| {
                                if !closed.remove(&name) {
                                    closed.insert(name.clone());
                                }
                            });
                        }
                    };
                    diff_panel_view::file_header(
                        &DiffFileStat {
                            path: &path,
                            previous_path: diff.previous.as_deref(),
                            change: Some(change),
                            additions: diff.added.into(),
                            deletions: diff.removed.into(),
                            binary: diff.binary,
                        },
                        is_open,
                        toggle(),
                        toggle(),
                        Some(&page.0.copies),
                    )
                });
                ListFile::new(&name, header, body)
            });
        self.0.list.view(files.collect(), look)
    }

    /// The files that the tree shows, kept while nothing changed.
    fn listed(&self, load: &Load) -> Rc<[TreeEntry]> {
        let (typed, only) = (self.0.typed.get(), self.0.only.get());
        let count = load.reviews.len();
        let mut kept = self.0.listed.borrow_mut();
        if let Some((known, words, kinds, entries)) = &*kept
            && (*known, words, kinds) == (count, &typed, &only)
        {
            return entries.clone();
        }
        let words = typed.trim().to_lowercase();
        let entries: Rc<[TreeEntry]> = load
            .files
            .entries()
            .iter()
            .filter(|entry| !entry.replaced)
            .filter(|entry| only.is_empty() || only.contains(&Kind::of(entry.change)))
            .filter(|entry| {
                words.is_empty()
                    || String::from_utf8_lossy(&entry.path)
                        .to_lowercase()
                        .contains(&words)
            })
            .map(|entry| TreeEntry {
                path: entry.path.clone(),
                change: Some(change_type(entry.change)),
            })
            .collect();
        *kept = Some((count, typed, only, entries.clone()));
        entries
    }

    fn filters(&self, load: &Load) -> Widget {
        let mut counts = BTreeMap::<Kind, usize>::new();
        for entry in load.files.entries().iter().filter(|entry| !entry.replaced) {
            *counts.entry(Kind::of(entry.change)).or_default() += 1;
        }
        let only = self.0.only.get();
        let filters = Kind::ALL.into_iter().filter_map(|kind| {
            let count = counts.get(&kind)?;
            let on = only.contains(&kind);
            let (label, chosen) = (
                format!("Show only {} files ({count})", kind.label()),
                self.0.only.clone(),
            );
            let button = Button::with_child(
                label.clone(),
                Row::new([
                    diff_file_icon(kind.glyph(), 14.0, muted_color()),
                    small(&count.to_string()),
                ])
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(24.0)
                    .padding(EdgeInsets::symmetric(6.0, 0.0))
                    .background(if on {
                        crate::theme::rgba(228, 228, 231, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                chosen.update(|chosen| {
                    if !chosen.remove(&kind) {
                        chosen.insert(kind);
                    }
                });
            });
            Some(
                Widget::from(button).semantics(
                    ExplicitSemantics::new(SemanticRole::Button)
                        .label(label)
                        .state(SemanticState {
                            toggled: Some(on),
                            ..SemanticState::default()
                        }),
                ),
            )
        });
        Row::new(filters.collect::<Vec<_>>()).spacing(2.0).into()
    }

    fn sidebar(&self, shown: &Shown, width: f32) -> Widget {
        let entries = &shown.entries;
        let page = self.clone();
        let tree = if entries.is_empty() {
            message("No files match.")
        } else {
            self.0.tree.view(
                entries,
                width,
                Rc::new(move |path| {
                    page.0.closed.update(|closed| {
                        closed.remove(path);
                    });
                    page.0.list.show_file(path);
                }),
            )
        };
        Container::new()
            .width(width)
            .color(page_color())
            .child(
                Column::new([
                    Widget::from(
                        Container::new()
                            .padding(EdgeInsets::only(8.0, 8.0, 8.0, 4.0))
                            .child(field(
                                &self.0.search,
                                "Search files",
                                "Search files",
                                28.0,
                                Some(self.0.typed.clone()),
                            )),
                    ),
                    Container::new()
                        .padding(EdgeInsets::only(6.0, 0.0, 6.0, 4.0))
                        .child(
                            SingleChildScrollView::new(shown.filters.clone())
                                .scroll_direction(Axis::Horizontal),
                        )
                        .into(),
                    Expanded::new(tree).into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    }
}

fn body_of(review: &Rc<ReviewFile>, find: FileFind) -> Body {
    let diff = review.diff();
    let mut notes = Vec::new();
    if diff.binary {
        notes.push("Binary file changed.".to_owned());
    }
    if let (Some(old), Some(new)) = (diff.old_mode, diff.new_mode)
        && old != new
    {
        notes.push(format!("{old:06o} → {new:06o}"));
    }
    if diff.hunks.is_empty() && notes.is_empty() {
        return Body::Note(
            match diff.change {
                FileChange::RenamePure => "Renamed without other changes.",
                _ => "This file is empty.",
            }
            .into(),
        );
    }
    Body::Rows {
        notes,
        file: review.clone(),
        find: Rc::new(find),
        gap: Rc::new(|_, hidden| counted_separator(hidden)),
    }
}

#[cfg(test)]
#[path = "diffs_page_test.rs"]
mod tests;
