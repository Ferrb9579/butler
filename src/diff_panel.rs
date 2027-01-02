//! Committed and working-tree review surface for a saved, registered project thread.
//! Scope changes invalidate in-flight work before making it visible.
use crate::diff_base_refs::BaseMenu;
use crate::diff_file_tree::{Entry as FileTreeEntry, TreePanel};
use crate::diff_find::{Find, Progress};
use crate::diff_panel_lookup::{CommitLookup, Load, committed_target};
use crate::diff_panel_view::{self, FileFind, FindPaint, Look};
use crate::diff_test_paths::is_test_or_mock;
use crate::empty_workspace::{ink_color, muted_color, page_color, white_color};
use crate::file_resize::{Bounds, Separator};
use crate::preferences::Preferences;
use crate::review_file::{Around, Between, Inks, Parsed, ReviewFile, style};
use crate::review_list::{Body, ListFile, MakeGap, ReviewList, message};
use crate::settings_icons::icon;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::settings::DiffFiles;
use butler::{
    diff_metadata::{ChangeType, DiffFileStat},
    diff_selection::{DiffSelection, DiffSelections},
    git_action_state::ChangesTotals,
    git_actions::PullRequest,
    profile::Profile,
    review_index::WorktreeSummary,
    review_patch::DiffLayout,
    review_search::{Hit, InvalidQuery, Query as ReviewQuery},
    threads::Conversation,
    workspace_branch::{
        CommitDiff, ComparisonRefs, GitActionFacts, ReviewCommitList, WorkingReview, WorkingScope,
        commit_file_patch, commit_file_patch_with_context, comparison_refs, git_action_facts,
        review_commits, review_range, review_worktree_changes_with_whitespace,
        working_review_patch_with_context, working_review_patch_with_whitespace,
    },
};
use butler_diffs::{Reveal, RevealFrom};
use incular::{
    prelude::*,
    runtime::BuildContext,
    widgets::{MenuController, RawMenuAnchor, RawMenuOverlayInfo, internal::ExplicitSemantics},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Owner {
    thread: Uuid,
    root: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct HistoryKey {
    owner: Owner,
    base: Option<String>,
    request: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct WorktreeKey {
    owner: Owner,
    scope: WorkingScope,
    base: Option<String>,
    request: u64,
    workspace_revision: u64,
    ignore_whitespace: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PatchSource {
    Commit {
        owner: Owner,
        diff: CommitDiff,
        request: u64,
        ignore_whitespace: bool,
    },
    Working {
        owner: Owner,
        head: String,
        baseline: String,
        request: u64,
        workspace_revision: u64,
        ignore_whitespace: bool,
    },
}

/// One changed file, as the list of changes has it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PatchFile {
    path: Vec<u8>,
    previous: Option<Vec<u8>>,
    change: Option<ChangeType>,
    additions: u64,
    deletions: u64,
    binary: bool,
}

impl PatchFile {
    fn between(&self) -> Between {
        match self.change {
            Some(ChangeType::Change | ChangeType::RenameChanged) => Between::Lines,
            _ => Between::Nothing,
        }
    }

    fn lines(&self) -> u32 {
        u32::try_from(self.additions + self.deletions).unwrap_or(u32::MAX)
    }
}

impl PatchSource {
    fn read(&self, file: &PatchFile, services: &ReviewServices) -> Option<Vec<u8>> {
        match self {
            Self::Commit {
                owner,
                diff,
                ignore_whitespace,
                ..
            } => commit_file_patch(&owner.root, diff, &file.path, *ignore_whitespace),
            Self::Working {
                owner,
                head,
                baseline,
                ignore_whitespace,
                ..
            } => (services.working_patch)(
                &owner.root,
                head,
                baseline,
                &file.path,
                file.previous.as_deref(),
                *ignore_whitespace,
            ),
        }
    }

    fn read_context(&self, file: &PatchFile, services: &ReviewServices) -> Option<Vec<u8>> {
        match self {
            Self::Commit {
                owner,
                diff,
                ignore_whitespace,
                ..
            } => commit_file_patch_with_context(
                &owner.root,
                diff,
                &file.path,
                *ignore_whitespace,
                true,
            ),
            Self::Working {
                owner,
                head,
                baseline,
                ignore_whitespace,
                ..
            } => (services.working_context)(
                &owner.root,
                head,
                baseline,
                &file.path,
                file.previous.as_deref(),
                *ignore_whitespace,
            ),
        }
    }
}

type ReadWorktree =
    dyn Fn(&Path, WorkingScope, Option<&str>, bool) -> Option<WorkingReview> + Send + Sync;
type ReadWorkingPatch =
    dyn Fn(&Path, &str, &str, &[u8], Option<&[u8]>, bool) -> Option<Vec<u8>> + Send + Sync;
type ReadHistory = dyn Fn(&Path, Option<&str>) -> Option<ReviewCommitList> + Send + Sync;
type ReadComparisonRefs = dyn Fn(&Path) -> Option<ComparisonRefs> + Send + Sync;

#[derive(Clone)]
pub struct ReviewServices {
    pub worktree: Arc<ReadWorktree>,
    pub working_patch: Arc<ReadWorkingPatch>,
    pub working_context: Arc<ReadWorkingPatch>,
    pub history: Arc<ReadHistory>,
    pub comparison_refs: Arc<ReadComparisonRefs>,
    pub action_facts: Arc<dyn Fn(&Path) -> Option<GitActionFacts> + Send + Sync>,
}
impl Default for ReviewServices {
    fn default() -> Self {
        Self {
            worktree: Arc::new(review_worktree_changes_with_whitespace),
            working_patch: Arc::new(working_review_patch_with_whitespace),
            working_context: Arc::new(|root, head, baseline, path, previous, whitespace| {
                working_review_patch_with_context(
                    root, head, baseline, path, previous, whitespace, true,
                )
            }),
            comparison_refs: Arc::new(comparison_refs),
            action_facts: Arc::new(git_action_facts),
            history: Arc::new(|root, base| {
                let range = review_range(root, base)?;
                review_commits(root, &range.merge_base, &range.head)
            }),
        }
    }
}

enum Query<Value> {
    Hidden,
    Loading,
    Done(Option<Rc<Value>>),
}

impl<Value> Clone for Query<Value> {
    fn clone(&self) -> Self {
        match self {
            Self::Hidden => Self::Hidden,
            Self::Loading => Self::Loading,
            Self::Done(value) => Self::Done(value.clone()),
        }
    }
}

struct State<Key, Value> {
    generation: u64,
    key: Option<Key>,
    busy: bool,
    result: Query<Value>,
    /// The last answer, kept while the next one is read.
    last: Option<Rc<Value>>,
}

/// One background read at a time for what is on screen.
pub struct Lookup<Key, Value> {
    revision: Signal<u64>,
    state: Rc<RefCell<State<Key, Value>>>,
}

impl<Key, Value> Clone for Lookup<Key, Value> {
    fn clone(&self) -> Self {
        Self {
            revision: self.revision.clone(),
            state: self.state.clone(),
        }
    }
}
impl<Key, Value> Default for Lookup<Key, Value> {
    fn default() -> Self {
        Self {
            revision: Signal::new(0),
            state: Rc::new(RefCell::new(State {
                generation: 0,
                key: None,
                busy: false,
                result: Query::Hidden,
                last: None,
            })),
        }
    }
}
impl<Key: Clone + Eq + 'static, Value: Send + 'static> Lookup<Key, Value> {
    fn poll(
        &self,
        cx: &BuildContext,
        key: Option<Key>,
        read: impl FnOnce() -> Option<Value> + Send + 'static,
    ) -> Query<Value> {
        self.revision.get();
        let mut state = self.state.borrow_mut();
        if state.key != key {
            state.key = key;
            state.generation = state.generation.wrapping_add(1);
            state.result = if state.key.is_some() {
                Query::Loading
            } else {
                Query::Hidden
            };
        }
        if !state.busy && matches!(state.result, Query::Loading) {
            state.busy = true;
            let generation = state.generation;
            let next = self.clone();
            let _ = cx.spawn_blocking(read, move |result, _| {
                let mut state = next.state.borrow_mut();
                state.busy = false;
                if state.generation == generation {
                    let value = result.ok().flatten().map(Rc::new);
                    state.last = value.clone();
                    state.result = Query::Done(value);
                }
                drop(state);
                next.revision.set(next.revision.get().wrapping_add(1));
            });
        }
        state.result.clone()
    }
}

impl<Part: Clone + Eq + 'static, Value: Send + 'static> Lookup<(Part, u64), Value> {
    /// The newest answer for this place, even while a later revision is read.
    pub fn latest(
        &self,
        cx: &BuildContext,
        key: Option<(Part, u64)>,
        read: impl FnOnce() -> Option<Value> + Send + 'static,
    ) -> Option<Rc<Value>> {
        {
            let mut state = self.state.borrow_mut();
            let same = state.key.as_ref().map(|(part, _)| part) == key.as_ref().map(|(p, _)| p);
            if !same {
                state.last = None;
            }
        }
        match self.poll(cx, key, read) {
            Query::Done(value) => value,
            Query::Loading => self.state.borrow().last.clone(),
            Query::Hidden => None,
        }
    }
}

const PATCH_PARALLELISM: usize = 3;
/// What stays in memory of files that are no longer near the screen.
const PATCH_CACHE_BYTES: usize = 64 * 1024 * 1024;
/// A search reads every open file, up to this much.
const SEARCHED_BYTES: usize = 256 * 1024 * 1024;

const HEADER_INSET: f32 = 8.0;
const HEADER_GROUP_GAP: f32 = 8.0;
const HEADER_REF_GAP: f32 = 12.0;
const HEADER_BUTTON: f32 = 28.0;
const HEADER_SEGMENT: f32 = 32.0;
const HEADER_SEGMENTS: f32 = HEADER_SEGMENT * 2.0 + 6.0;

// The reference makes actions shrink-0 and gives diff refs the remainder.
// Button gaps are zero for commits and 4px for other scopes.
fn header_budget(
    width: f32,
    commit: bool,
    files: bool,
    tests: bool,
    counts: f32,
) -> (f32, f32, f32) {
    let gap = if commit { 0.0 } else { 4.0 };
    let action_count = 4 + 2 * usize::from(files) + usize::from(tests);
    let actions = HEADER_SEGMENTS
        + HEADER_BUTTON * (action_count - 1) as f32
        + gap * (action_count - 1) as f32;
    let content = (width - HEADER_INSET * 2.0 - HEADER_GROUP_GAP).max(0.0);
    let stat = if counts > 0.0 {
        counts.min((content - actions - gap - 28.0).max(0.0))
    } else {
        0.0
    };
    let available = (content - actions - if stat > 0.0 { stat + gap } else { 0.0 }).max(0.0);
    // The flex pass may deliver a fractional leftover: do not ask the
    // left group's fixed children to sum to more than its actual constraint.
    (available.floor(), stat, gap)
}

fn review_toolbar(left: Vec<Widget>, controls: Vec<Widget>, right_gap: f32) -> Widget {
    Container::new()
        .height(28.0)
        .color(page_color())
        .padding(EdgeInsets::symmetric(HEADER_INSET, 0.0))
        .child(
            Row::new([
                Widget::from(Expanded::new(
                    Row::new(left)
                        .spacing(HEADER_REF_GAP)
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                )),
                Row::new(controls)
                    .spacing(right_gap)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
            ])
            .spacing(HEADER_GROUP_GAP)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

fn toolbar_style(size: f32, color: Color) -> TextStyle {
    TextStyle::new()
        .font_family(crate::typography::code_family())
        .fallback_family(FontFamily::Monospace)
        .font_size(size)
        .line_height_absolute(16.0)
        .font_features(r#""tnum" 1"#)
        .color(color)
}

fn measured_text(text: &str, style: TextStyle) -> f32 {
    incular::text::TextPainter::compute_max_intrinsic_width(
        TextSpan::new(text).style(style),
        TextDirection::Ltr,
        0.0,
        f32::INFINITY,
    )
    .unwrap_or_default()
    .ceil()
}

fn scope_style() -> TextStyle {
    crate::typography::interface()
        .font_size(12.0)
        .font_weight(FontWeight::W500)
        .line_height_absolute(16.0)
        .color(crate::theme::rgba(39, 39, 42, 255))
}

fn scope_width(title: &str) -> f32 {
    // 7px/5px padding, 1px border, a 14px chevron and 2px visible gap.
    (measured_text(title, scope_style()) + 31.0).max(52.0)
}

#[derive(Clone)]
struct PatchQueue {
    revision: Signal<u64>,
    state: Rc<RefCell<PatchQueueState>>,
}
#[derive(Default)]
struct PatchQueueState {
    source: Option<PatchSource>,
    files: Rc<[PatchFile]>,
    tickets: u64,
    reading: usize,
    slots: BTreeMap<Vec<u8>, PatchSlot>,
}
struct PatchSlot {
    file: PatchFile,
    ticket: u64,
    status: PatchStatus,
    /// Nothing more to do for the colors of the code.
    colored: bool,
    context: ContextStatus,
    pending_context: Option<(usize, ContextIntent)>,
}

#[derive(Clone, Copy)]
enum ContextIntent {
    FromStart,
    FromEnd,
    All,
}

impl ContextIntent {
    fn widen(self, reveal: &mut Reveal, hidden: usize) {
        match self {
            Self::FromStart => reveal.more(hidden, RevealFrom::Start),
            Self::FromEnd => reveal.more(hidden, RevealFrom::End),
            Self::All => reveal.from_start = hidden,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ContextStatus {
    #[default]
    Idle,
    Waiting,
    Reading,
    Ready,
    Unavailable,
}

#[derive(Clone)]
enum PatchStatus {
    Waiting,
    Reading,
    Ready(Rc<ReviewFile>),
    /// There is nothing to show for this file.
    Empty,
    Unreadable,
}

enum PatchRead {
    Patch(Option<Vec<u8>>, Option<Parsed>),
    Around(Option<Around>),
    Colors(Option<Inks>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Job {
    Patch,
    Around,
    Colors,
}

impl PatchSlot {
    fn bytes(&self) -> usize {
        match &self.status {
            PatchStatus::Ready(file) => file.bytes(),
            _ => 0,
        }
    }

    /// What this file waits for most.
    fn job(&self) -> Option<Job> {
        match &self.status {
            PatchStatus::Waiting => Some(Job::Patch),
            PatchStatus::Ready(_) if self.context == ContextStatus::Waiting => Some(Job::Around),
            PatchStatus::Ready(_) if !self.colored => Some(Job::Colors),
            _ => None,
        }
    }
}

/// The files of a window, which may come from a longer list.
fn near<'a>(files: &'a [PatchFile], window: &std::ops::Range<usize>) -> &'a [PatchFile] {
    let end = window.end.min(files.len());
    &files[window.start.min(end)..end]
}

impl PatchQueueState {
    fn retained_bytes(&self) -> usize {
        self.slots.values().map(PatchSlot::bytes).sum()
    }

    fn finish(&mut self, path: &[u8], ticket: u64, read: PatchRead) {
        self.reading = self.reading.saturating_sub(1);
        let Some(slot) = self
            .slots
            .get_mut(path)
            .filter(|slot| slot.ticket == ticket)
        else {
            return;
        };
        match read {
            PatchRead::Patch(bytes, parsed) => {
                slot.status = match (bytes, parsed) {
                    (Some(bytes), _) if bytes.is_empty() => PatchStatus::Empty,
                    (_, Some(parsed)) => {
                        let between = slot.file.between();
                        PatchStatus::Ready(Rc::new(ReviewFile::new(parsed, between)))
                    }
                    _ => PatchStatus::Unreadable,
                };
            }
            PatchRead::Around(around) => {
                let PatchStatus::Ready(file) = &slot.status else {
                    return;
                };
                let shown = around.is_some_and(|around| file.surround(around));
                slot.context = if shown {
                    ContextStatus::Ready
                } else {
                    ContextStatus::Unavailable
                };
                if let Some((gap, intent)) = slot.pending_context.take().filter(|_| shown) {
                    file.reveal(gap, |reveal, hidden| intent.widen(reveal, hidden));
                }
            }
            PatchRead::Colors(inks) => {
                if let (PatchStatus::Ready(file), Some(inks)) = (&slot.status, inks) {
                    file.inks.set(Some(Rc::new(inks)));
                }
            }
        }
    }

    /// The next things to read: the files near the screen from top to
    /// bottom, then the rest if a search needs them, and colors last.
    fn next_jobs(
        &mut self,
        window: &std::ops::Range<usize>,
        all: bool,
    ) -> Vec<(u64, PatchFile, Job, Option<Arc<Parsed>>)> {
        let room = PATCH_PARALLELISM.saturating_sub(self.reading);
        let mut jobs = Vec::new();
        let files = self.files.clone();
        let near = near(&files, window);
        let far = if all && self.retained_bytes() < SEARCHED_BYTES {
            &files[..]
        } else {
            &[]
        };
        for (files, wanted) in [
            (near, [Some(Job::Patch), Some(Job::Around)]),
            (far, [Some(Job::Patch), None]),
            (near, [Some(Job::Colors), None]),
        ] {
            for file in files {
                if jobs.len() == room {
                    return jobs;
                }
                let Some(slot) = self.slots.get_mut(&file.path) else {
                    continue;
                };
                let Some(job) = slot.job().filter(|job| wanted.contains(&Some(*job))) else {
                    continue;
                };
                let parsed = match &slot.status {
                    PatchStatus::Ready(file) => Some(file.parsed.clone()),
                    _ => None,
                };
                match job {
                    Job::Patch => slot.status = PatchStatus::Reading,
                    Job::Around => slot.context = ContextStatus::Reading,
                    Job::Colors => slot.colored = true,
                }
                jobs.push((slot.ticket, file.clone(), job, parsed));
            }
        }
        jobs
    }

    /// Forget files far from the screen when there are too many.
    fn shed(&mut self, window: &std::ops::Range<usize>) {
        let mut kept = self.retained_bytes();
        let files = self.files.clone();
        let far = |place: usize| {
            if place < window.start {
                window.start - place
            } else {
                place.saturating_sub(window.end.saturating_sub(1))
            }
        };
        let mut places: Vec<_> = (0..files.len()).filter(|place| far(*place) > 0).collect();
        places.sort_unstable_by_key(|place| std::cmp::Reverse(far(*place)));
        for place in places {
            if kept <= PATCH_CACHE_BYTES {
                break;
            }
            if let Some(slot) = self.slots.get_mut(&files[place].path)
                && matches!(slot.status, PatchStatus::Ready(_))
                && slot.context == ContextStatus::Idle
            {
                kept -= slot.bytes();
                slot.status = PatchStatus::Waiting;
                slot.colored = false;
            }
        }
    }
}

impl Default for PatchQueue {
    fn default() -> Self {
        Self {
            revision: Signal::new(0),
            state: Default::default(),
        }
    }
}
impl PatchQueue {
    fn wake(&self) {
        self.revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    /// Read on if the list came to files that are not there yet.
    fn look_at(&self, window: std::ops::Range<usize>) {
        let wants = {
            let state = self.state.borrow();
            let near = near(&state.files, &window);
            state.reading < PATCH_PARALLELISM
                && near
                    .iter()
                    .filter_map(|file| state.slots.get(&file.path))
                    .any(|slot| slot.job().is_some())
        };
        if wants {
            self.wake();
        }
    }

    fn request_context(&self, path: &[u8], ticket: u64, gap: usize, intent: ContextIntent) {
        let mut state = self.state.borrow_mut();
        let Some(slot) = state
            .slots
            .get_mut(path)
            .filter(|slot| slot.ticket == ticket)
        else {
            return;
        };
        let PatchStatus::Ready(file) = &slot.status else {
            return;
        };
        match slot.context {
            ContextStatus::Idle | ContextStatus::Unavailable => {
                slot.context = ContextStatus::Waiting;
                slot.pending_context = Some((gap, intent));
            }
            ContextStatus::Ready => file.reveal(gap, |reveal, hidden| intent.widen(reveal, hidden)),
            ContextStatus::Waiting | ContextStatus::Reading => return,
        }
        drop(state);
        self.wake();
    }

    fn poll(
        &self,
        cx: &BuildContext,
        source: Option<PatchSource>,
        files: &Rc<[PatchFile]>,
        expanded: &BTreeSet<Vec<u8>>,
        near: (std::ops::Range<usize>, bool),
        services: &ReviewServices,
    ) {
        self.revision.get();
        let (window, all) = near;
        let mut state = self.state.borrow_mut();
        if state.source != source {
            state.slots.clear();
            state.source = source.clone();
        }
        state.files = files.clone();
        let Some(source) = source else {
            return;
        };
        let wanted: BTreeMap<&[u8], &PatchFile> = files
            .iter()
            .filter(|file| expanded.contains(&file.path))
            .map(|file| (file.path.as_slice(), file))
            .collect();
        state.slots.retain(|path, slot| {
            wanted
                .get(path.as_slice())
                .is_some_and(|file| **file == slot.file)
        });
        for (path, file) in wanted {
            if !state.slots.contains_key(path) {
                state.tickets = state.tickets.wrapping_add(1);
                let ticket = state.tickets;
                state.slots.insert(
                    file.path.clone(),
                    PatchSlot {
                        file: file.clone(),
                        ticket,
                        status: PatchStatus::Waiting,
                        colored: false,
                        context: ContextStatus::Idle,
                        pending_context: None,
                    },
                );
            }
        }
        if !all {
            state.shed(&window);
        }
        let jobs = state.next_jobs(&window, all);
        state.reading += jobs.len();
        drop(state);
        for (ticket, file, job, parsed) in jobs {
            let path = file.path.clone();
            let input = source.clone();
            let queue = self.clone();
            let services = services.clone();
            let _ = cx.spawn_blocking(
                move || match job {
                    Job::Patch => {
                        let bytes = input.read(&file, &services);
                        let parsed = bytes
                            .clone()
                            .filter(|bytes| !bytes.is_empty())
                            .and_then(Parsed::read);
                        PatchRead::Patch(bytes, parsed)
                    }
                    Job::Around => PatchRead::Around(
                        input
                            .read_context(&file, &services)
                            .and_then(Parsed::read)
                            .map(|parsed| Around {
                                inks: Inks::of(&parsed.diff, &file.path),
                                parsed,
                            }),
                    ),
                    Job::Colors => PatchRead::Colors(
                        parsed.and_then(|parsed| Inks::of(&parsed.diff, &file.path)),
                    ),
                },
                move |result, _| {
                    let read = result.unwrap_or(match job {
                        Job::Patch => PatchRead::Patch(None, None),
                        Job::Around => PatchRead::Around(None),
                        Job::Colors => PatchRead::Colors(None),
                    });
                    let more = {
                        let mut state = queue.state.borrow_mut();
                        state.finish(&path, ticket, read);
                        job != Job::Colors || state.slots.values().any(|slot| slot.job().is_some())
                    };
                    if more {
                        queue.wake();
                    }
                },
            );
        }
    }

    /// Whether open files are still on their way.
    fn is_reading(&self) -> bool {
        let state = self.state.borrow();
        let coming =
            |slot: &PatchSlot| matches!(slot.status, PatchStatus::Waiting | PatchStatus::Reading);
        state.reading > 0 && state.slots.values().any(coming)
    }

    /// The matches of every file that is open and read, in order.
    fn find(
        &self,
        files: &[PatchFile],
        query: &ReviewQuery,
        style: butler_diffs::Style,
    ) -> Vec<(Vec<u8>, Rc<Vec<Hit>>)> {
        const MOST: usize = 100_000;
        let state = self.state.borrow();
        let mut found = 0;
        let mut all = Vec::new();
        for file in files {
            if let Some(slot) = state.slots.get(&file.path)
                && let PatchStatus::Ready(review) = &slot.status
                && found < MOST
            {
                let hits = review.find(query, &review.rows(style), MOST - found);
                found += hits.len();
                if !hits.is_empty() {
                    all.push((file.path.clone(), hits));
                }
            }
        }
        all
    }

    /// What the list shows under a file's name.
    fn body(&self, file: &PatchFile, find: FileFind) -> Body {
        let state = self.state.borrow();
        let Some(slot) = state.slots.get(&file.path) else {
            return Body::Closed;
        };
        let review = match &slot.status {
            PatchStatus::Waiting | PatchStatus::Reading => {
                return Body::Waiting(file.lines().saturating_add(6));
            }
            PatchStatus::Empty => {
                return Body::Note("No patch available for this selection.".into());
            }
            PatchStatus::Unreadable => return Body::Note("Could not read this patch.".into()),
            PatchStatus::Ready(review) => review,
        };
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
        let (queue, path, ticket) = (self.clone(), file.path.clone(), slot.ticket);
        let (status, last) = (slot.context, diff.hunks.len());
        let gap: MakeGap = Rc::new(move |gap, hidden| {
            let (queue, path) = (queue.clone(), path.clone());
            context_separator(
                gap == 0,
                gap == last,
                hidden.map(u64::from),
                status,
                move |intent| queue.request_context(&path, ticket, gap, intent),
            )
        });
        Body::Rows {
            notes,
            find: Rc::new(find),
            file: review.clone(),
            gap,
        }
    }
}

#[derive(Clone)]
pub struct Pane {
    profile: Option<Profile>,
    preferences: Preferences,
    owner: Signal<Option<Owner>>,
    mixed_tabs: Signal<BTreeMap<crate::right_panel_layout::Scope, (bool, usize)>>,
    mounted_owner: Rc<RefCell<Option<Owner>>>,
    panel_layout: Option<crate::right_panel_layout::Layout>,
    selection: Signal<DiffSelections>,
    /// What the toolbar chose since the window opened, over the settings.
    wrap: Signal<Option<bool>>,
    ignore_whitespace: Signal<Option<bool>>,
    hide_test_files: Signal<bool>,
    select_commit: Signal<bool>,
    /// Files that are not as the default says: open ones where files start
    /// closed, and closed ones where they start open.
    flipped: Signal<BTreeSet<Vec<u8>>>,
    request: Signal<u64>,
    history: Lookup<HistoryKey, ReviewCommitList>,
    metadata: CommitLookup,
    patches: PatchQueue,
    worktree: Lookup<WorktreeKey, WorkingReview>,
    summary: Lookup<WorktreeKey, ChangesTotals>,
    action_status: Lookup<(crate::git_commit_session::Target, u64), GitActionFacts>,
    last_facts: Rc<RefCell<Option<((Uuid, PathBuf), Rc<GitActionFacts>)>>>,
    pull_request: Lookup<(PathBuf, String, String), PullRequest>,
    scopes: MenuController,
    commit_scopes: MenuController,
    base_menu: BaseMenu,
    refs: Lookup<(Owner, u64), ComparisonRefs>,
    copies: diff_panel_view::PathCopy,
    services: ReviewServices,
    file_tree: TreePanel,
    list: ReviewList,
    _watch: Rc<incular::core::ChangeNotifierSubscription>,
    tree_width: Signal<Option<f32>>,
    tree_resize: Separator<()>,
    find: Find,
}

impl Pane {
    pub fn new(
        profile: Option<Profile>,
        preferences: Preferences,
        clipboard: crate::thread_details::ClipboardWriter,
    ) -> Self {
        let selection = profile
            .as_ref()
            .and_then(|p| p.diff_selections().ok())
            .unwrap_or_default();
        let tree_width = profile
            .as_ref()
            .and_then(|p| p.diff_file_tree_width().ok().flatten());
        let tree_shown = profile
            .as_ref()
            .and_then(|p| p.diff_file_tree_open().ok())
            .unwrap_or(false);
        let hide_test_files = profile
            .as_ref()
            .and_then(|p| p.diff_hide_test_files().ok())
            .unwrap_or(false);
        let (list, patches) = (ReviewList::new(), PatchQueue::default());
        let file_tree = TreePanel::new(tree_shown);
        let watch = {
            // The list keeps what watches it, which must not keep the list.
            let (list, patches, tree) = (list.weak(), patches.clone(), file_tree.clone());
            move || {
                if let Some(list) = list.upgrade() {
                    patches.look_at(list.window());
                    if let Some(path) = list.current() {
                        tree.mark(&path);
                    }
                }
            }
        };
        Self {
            _watch: Rc::new(list.on_scroll(watch)),
            list,
            profile,
            preferences,
            selection: Signal::new(selection),
            wrap: Signal::new(None),
            ignore_whitespace: Signal::new(None),
            hide_test_files: Signal::new(hide_test_files),
            owner: Signal::new(None),
            mixed_tabs: Signal::new(BTreeMap::new()),
            mounted_owner: Default::default(),
            panel_layout: None,
            select_commit: Signal::new(false),
            flipped: Signal::new(BTreeSet::new()),
            request: Signal::new(0),
            history: Lookup::default(),
            metadata: CommitLookup::default(),
            patches,
            worktree: Lookup::default(),
            summary: Lookup::default(),
            action_status: Lookup::default(),
            last_facts: Rc::default(),
            pull_request: Lookup::default(),
            scopes: MenuController::new(),
            commit_scopes: MenuController::new(),
            base_menu: BaseMenu::new(),
            refs: Lookup::default(),
            copies: diff_panel_view::PathCopy::new(clipboard),
            services: ReviewServices::default(),
            file_tree,
            tree_width: Signal::new(tree_width),
            tree_resize: Separator::new(),
            find: Find::new(),
        }
    }

    #[cfg(test)]
    pub fn with_test_services(mut self, services: ReviewServices) -> Self {
        self.services = services;
        self
    }

    #[cfg(test)]
    pub fn show_file_tree(&self) {
        self.file_tree.shown.set(true);
    }

    /// Another list of files comes.
    fn start_over(&self) {
        self.file_tree.reset_selection();
        self.list.reset();
    }

    fn layout(&self) -> DiffLayout {
        self.preferences.get().diff_layout
    }

    fn wraps(&self) -> bool {
        self.wrap
            .get()
            .unwrap_or_else(|| self.preferences.get().word_wrap)
    }

    fn hides_whitespace(&self) -> bool {
        self.ignore_whitespace
            .get()
            .unwrap_or_else(|| self.preferences.get().hide_whitespace_changes)
    }

    fn starts_open(&self) -> bool {
        self.preferences.get().diff_files == DiffFiles::Expanded
    }

    /// Open or close these files, whatever they were.
    fn set_open(&self, files: &BTreeSet<Vec<u8>>, open: bool) {
        let flip = open != self.starts_open();
        self.flipped.update(|flipped| {
            if flip {
                flipped.extend(files.iter().cloned());
            } else {
                flipped.retain(|path| !files.contains(path));
            }
        });
    }

    fn select_working_scope(&self, thread: Uuid, scope: WorkingScope) {
        self.base_menu.close();
        self.copies.reset();
        self.start_over();
        let mut selection = self.selection.get();
        match scope {
            WorkingScope::Changes => selection.select_changes(thread),
            WorkingScope::Uncommitted => selection.select_uncommitted(thread),
        }
        if let Some(profile) = &self.profile
            && let Err(error) = profile.save_diff_selections(&selection)
        {
            eprintln!("Could not save diff selection: {error}");
        }
        self.selection.set(selection);
        self.flipped.set(BTreeSet::new());
        self.select_commit.set(false);
        self.request.set(self.request.get().wrapping_add(1));
    }

    fn scope_switcher(
        &self,
        thread: Uuid,
        title: &str,
        selected: &DiffSelection,
        history: Query<ReviewCommitList>,
        width: f32,
    ) -> Widget {
        let menu = self.scopes.clone();
        let base_menu = self.base_menu.clone();
        let label = format!("Diff scope: {title}");
        let text_style = scope_style();
        let narrow = width < 29.0;
        let control = Button::with_child(
            label,
            Row::new([
                Expanded::new(
                    Text::new(if narrow { "" } else { title })
                        .style(text_style)
                        .soft_wrap(false)
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis),
                )
                .into(),
                icon(
                    "chevron-down",
                    14.0,
                    crate::theme::rgba(
                        muted_color().red,
                        muted_color().green,
                        muted_color().blue,
                        179,
                    ),
                ),
            ])
            .spacing(2.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(width, 24.0))
                .background(crate::theme::rgba(250, 250, 250, 255))
                .padding(if narrow {
                    EdgeInsets::ZERO
                } else {
                    EdgeInsets::only(7.0, 0.0, 5.0, 0.0)
                })
                .border_radius(8.0)
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || {
            base_menu.close();
            if menu.is_open() {
                menu.close();
            } else {
                menu.open(None);
            }
        });
        let pane = self.clone();
        let scope = selected.clone();
        let closed = self.clone();
        RawMenuAnchor::new(self.scopes.clone(), move |_, bounds| {
            let mut rows = Vec::new();
            for (choice, title, selected) in [
                (
                    WorkingScope::Changes,
                    "Changes",
                    matches!(scope, DiffSelection::Changes { .. }),
                ),
                (
                    WorkingScope::Uncommitted,
                    "Uncommitted",
                    matches!(scope, DiffSelection::Uncommitted),
                ),
            ] {
                let panel = pane.clone();
                let hover = pane.commit_scopes.clone();
                let item = scope_menu_choice(title, selected, move || {
                    panel.scopes.close();
                    panel.select_working_scope(thread, choice);
                });
                rows.push(
                    MouseRegion::new(item)
                        .opaque(false)
                        .on_enter(move |_| hover.close())
                        .into(),
                );
            }
            for (text, has_arrow) in [("Latest turn", false), ("Turn", true)] {
                let hover = pane.commit_scopes.clone();
                rows.push(
                    MouseRegion::new(scope_menu_unavailable(text, has_arrow))
                        .opaque(false)
                        .on_enter(move |_| hover.close())
                        .into(),
                );
            }
            rows.push(pane.commits_submenu(thread, &scope, history.clone()));
            let popup_width = 160.0_f32.min((bounds.overlay_size.width - 16.0).max(0.0));
            let x = bounds.anchor_rect.origin.x.clamp(
                8.0,
                (bounds.overlay_size.width - popup_width - 8.0).max(8.0),
            );
            let y = (bounds.anchor_rect.origin.y + bounds.anchor_rect.size.height + 4.0)
                .clamp(8.0, (bounds.overlay_size.height - 148.0 - 8.0).max(8.0));
            menu_overlay(scope_menu_popup(rows, None), bounds, x, y, popup_width)
        })
        .on_close(move || {
            closed.select_commit.set(false);
        })
        .child(control)
        .into()
    }

    fn commits_submenu(
        &self,
        thread: Uuid,
        scope: &DiffSelection,
        history: Query<ReviewCommitList>,
    ) -> Widget {
        let open = self.commit_scopes.clone();
        let pointer = open.clone();
        let keyboard = open.clone();
        let trigger_fill = if self.select_commit.get() {
            crate::theme::rgba(244, 244, 245, 255)
        } else {
            Color::TRANSPARENT
        };
        let child = Button::with_child(
            "Commits",
            Row::new([
                Expanded::new(scope_menu_text("Commits")).into(),
                icon("chevron-right", 16.0, muted_color()),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(scope_menu_style(false).background(trigger_fill))
        .on_click(move || {
            if !open.is_open() {
                open.open(None);
            }
        });
        let child = Focus::new(child)
            .include_semantics(false)
            .can_request_focus(false)
            .on_key_event(move |_, event| {
                if event.state.is_down() && event.code == Code::ArrowRight {
                    if !keyboard.is_open() {
                        keyboard.open(None);
                    }
                    KeyEventResult::Handled
                } else {
                    KeyEventResult::Ignored
                }
            });
        let child = MouseRegion::new(child).opaque(false).on_enter(move |_| {
            if !pointer.is_open() {
                pointer.open(None);
            }
        });
        let pane = self.clone();
        let opened = self.select_commit.clone();
        let closed = self.select_commit.clone();
        let selected = match scope {
            DiffSelection::Commit { sha, .. } => Some(sha.clone()),
            _ => None,
        };
        RawMenuAnchor::new(self.commit_scopes.clone(), move |_, bounds| {
            let mut items = Vec::new();
            match &history {
                Query::Done(Some(list)) => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                        .and_then(|value| i64::try_from(value.as_secs()).ok())
                        .unwrap_or_default();
                    for commit in &list.commits {
                        let sha = commit.sha.clone();
                        let target = pane.clone();
                        let label = format!("{} {}", commit.subject, &sha[..7]);
                        let choice = Button::with_child(
                            label.clone(),
                            Row::new([
                                Widget::from(Expanded::new(scope_menu_text(&commit.subject))),
                                Text::new(relative_commit_label(
                                    commit.committed_unix_seconds,
                                    now,
                                ))
                                .style(
                                    crate::typography::interface()
                                        .font_size(12.0)
                                        .color(muted_color()),
                                )
                                .into(),
                                Text::new(&sha[..7])
                                    .style(
                                        TextStyle::new()
                                            .font_family(crate::typography::code_family())
                                            .fallback_family(FontFamily::Monospace)
                                            .font_size(12.0)
                                            .color(muted_color()),
                                    )
                                    .into(),
                            ])
                            .spacing(12.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center)
                            .into(),
                        )
                        .style(scope_menu_style(selected.as_deref() == Some(sha.as_str())))
                        .on_click(move || target.select_commit_scope(thread, &sha));
                        items.push(
                            Widget::from(choice).semantics(
                                ExplicitSemantics::new(SemanticRole::MenuItemRadio)
                                    .label(label)
                                    .state(SemanticState {
                                        selected: selected.as_deref() == Some(commit.sha.as_str()),
                                        has_selected_state: true,
                                        checked: Some(
                                            (selected.as_deref() == Some(commit.sha.as_str()))
                                                .into(),
                                        ),
                                        ..SemanticState::default()
                                    }),
                            ),
                        );
                    }
                    if items.is_empty() {
                        items.push(scope_menu_unavailable("No commits on this branch.", false));
                    } else if list.truncated {
                        items.push(scope_menu_unavailable(
                            &format!("Showing latest {} commits", list.commits.len()),
                            false,
                        ));
                    }
                }
                Query::Done(None) => items.push(scope_menu_unavailable(
                    "Could not read branch commits.",
                    false,
                )),
                _ => items.push(scope_menu_unavailable("Loading commits...", false)),
            }
            let width = 350.0_f32.min((bounds.overlay_size.width - 16.0).max(0.0));
            let anchor = bounds.anchor_rect;
            let right = anchor.origin.x + anchor.size.width;
            let x = if right + width <= bounds.overlay_size.width - 8.0 {
                right
            } else {
                (anchor.origin.x - width).max(8.0)
            };
            let visible_height = (items.len() as f32 * 28.0 + 8.0)
                .min(320.0)
                .min((bounds.overlay_size.height - 16.0).max(0.0));
            let y = (anchor.origin.y - 5.0).clamp(
                8.0,
                (bounds.overlay_size.height - visible_height - 8.0).max(8.0),
            );
            menu_overlay(
                scope_menu_popup(items, Some(visible_height)),
                bounds,
                x,
                y,
                width,
            )
        })
        .on_open(move || {
            opened.set(true);
        })
        .on_close(move || {
            closed.set(false);
        })
        .child(child)
        .into()
    }

    fn select_commit_scope(&self, thread: Uuid, sha: &str) {
        self.base_menu.close();
        self.scopes.close();
        self.start_over();
        let mut scope = self.selection.get();
        scope.select_commit(thread, sha.to_owned());
        if let Some(profile) = &self.profile
            && let Err(error) = profile.save_diff_selections(&scope)
        {
            eprintln!("Could not save diff selection: {error}");
        }
        self.copies.reset();
        self.selection.set(scope);
        self.flipped.set(BTreeSet::new());
    }

    pub fn with_panel_layout(mut self, layout: crate::right_panel_layout::Layout) -> Self {
        self.panel_layout = Some(layout);
        self
    }

    pub(crate) fn mixed_tab_in(&self, thread: Uuid, root: &Path) -> Option<bool> {
        self.mixed_tab_position(thread, root)
            .map(|(active, _)| active)
    }

    pub(crate) fn mixed_tab_position(&self, thread: Uuid, root: &Path) -> Option<(bool, usize)> {
        self.mixed_tabs
            .get()
            .get(&Self::scope(thread, root))
            .copied()
    }

    fn scope(thread: Uuid, root: &Path) -> crate::right_panel_layout::Scope {
        crate::right_panel_layout::Scope {
            thread,
            root: root.to_owned(),
        }
    }

    fn set_mixed_tab(&self, thread: Uuid, root: &Path, state: (bool, usize)) {
        let mut tabs = self.mixed_tabs.get();
        if tabs.insert(Self::scope(thread, root), state) != Some(state) {
            self.mixed_tabs.set(tabs);
        }
    }

    pub(crate) fn saved_tab(
        &self,
        thread: Uuid,
        root: &Path,
        file_count: usize,
    ) -> Option<(bool, usize)> {
        self.mixed_tab_position(thread, root).or_else(|| {
            self.owns_standalone(thread, root)
                .then_some((true, file_count))
        })
    }

    pub(crate) fn restore_tab(&self, thread: Uuid, root: &Path, active: bool, index: usize) {
        // Restoration is not Add Diff: retain its scope and comparison base,
        // and leave keyboard focus and deferred reveals alone.
        self.set_mixed_tab(thread, root, (active, index));
    }

    pub(crate) fn switch_mixed_tab(&self, thread: Uuid, root: &Path, review: bool) {
        if let Some((_, position)) = self.mixed_tab_position(thread, root) {
            self.set_mixed_tab(thread, root, (review, position));
        }
    }

    pub(crate) fn removed_file_tab(&self, thread: Uuid, root: &Path, index: usize) {
        if let Some((active, position)) = self.mixed_tab_position(thread, root)
            && index < position
        {
            self.set_mixed_tab(thread, root, (active, position - 1));
        }
    }

    pub(crate) fn reposition_mixed_tab(&self, thread: Uuid, root: &Path, position: usize) {
        if let Some((active, _)) = self.mixed_tab_position(thread, root) {
            self.set_mixed_tab(thread, root, (active, position));
        }
    }

    pub(crate) fn inserted_file_tab(
        &self,
        thread: Uuid,
        root: &Path,
        index: usize,
        retain_left_slot: bool,
    ) {
        if let Some((active, position)) = self.mixed_tab_position(thread, root)
            && (index < position || retain_left_slot && index == position)
        {
            self.set_mixed_tab(thread, root, (active, position + 1));
        }
    }

    pub(crate) fn open_from_file_tabs(&self, thread: Uuid, root: PathBuf, initial_index: usize) {
        let mut options = self.selection.get();
        options.select_changes(thread);
        if let Some(profile) = &self.profile
            && let Err(error) = profile.save_diff_selections(&options)
        {
            eprintln!("Could not save diff selection: {error}");
        }
        self.selection.set(options);
        let existing = self.mixed_tab_position(thread, &root);
        if existing.is_none() {
            self.drop_standalone_for(thread, &root);
            self.reset_transients();
            self.request.set(self.request.get().wrapping_add(1));
        }
        if let Some(layout) = &self.panel_layout {
            layout.show(&Self::scope(thread, &root));
        }
        self.set_mixed_tab(
            thread,
            &root,
            (true, existing.map_or(initial_index, |(_, index)| index)),
        );
    }

    fn owns_standalone(&self, thread: Uuid, root: &Path) -> bool {
        self.owner
            .get()
            .is_some_and(|owner| owner.thread == thread && owner.root == root)
    }

    fn drop_standalone_for(&self, thread: Uuid, root: &Path) -> bool {
        if self.owns_standalone(thread, root) {
            self.owner.set(None);
            true
        } else {
            false
        }
    }

    fn owns_visible_diff(&self, thread: Uuid, root: &Path) -> bool {
        self.mixed_tab_in(thread, root)
            .unwrap_or_else(|| self.owns_standalone(thread, root))
    }

    pub fn active_in(&self, scope: &crate::right_panel_layout::Scope) -> bool {
        self.owns_visible_diff(scope.thread, &scope.root)
            && !self
                .panel_layout
                .as_ref()
                .is_some_and(|layout| layout.hidden(scope))
    }

    pub fn open(&self, thread: Uuid, root: PathBuf) {
        if let Some(layout) = &self.panel_layout {
            layout.show(&Self::scope(thread, &root));
        }
        if self.mixed_tab_in(thread, &root).is_some() {
            self.switch_mixed_tab(thread, &root, true);
            return;
        }
        self.reset_transients();
        self.owner.set(Some(Owner { thread, root }));
        self.request.set(self.request.get().wrapping_add(1));
    }

    pub fn close_for(&self, thread: Uuid, root: &Path) -> bool {
        let mut tabs = self.mixed_tabs.get();
        let removed = tabs.remove(&Self::scope(thread, root)).is_some();
        if removed {
            self.mixed_tabs.set(tabs);
        }
        let was_mounted = self
            .mounted_owner
            .borrow()
            .as_ref()
            .is_some_and(|owner| owner.thread == thread && owner.root == root);
        let standalone = self.drop_standalone_for(thread, root);
        if standalone || removed && was_mounted {
            self.reset_transients();
        }
        removed || standalone
    }

    pub fn toggle(&self, thread: Uuid, root: &Path) {
        let scope = Self::scope(thread, root);
        if self
            .panel_layout
            .as_ref()
            .is_some_and(|layout| layout.hidden(&scope))
            && (self.mixed_tab_in(thread, root).is_some() || self.owns_standalone(thread, root))
        {
            if let Some(layout) = &self.panel_layout {
                layout.show(&scope);
            }
        } else if !self.close_for(thread, root) {
            self.open(thread, root.to_owned());
        }
    }

    fn reset_transients(&self) {
        self.find.reset();
        self.base_menu.close();
        self.tree_resize.cancel();
        self.copies.reset();
        self.start_over();
        self.scopes.close();
        self.select_commit.set(false);
        self.flipped.set(BTreeSet::new());
    }

    pub fn find_shortcut(&self, code: Code, shift: bool) -> bool {
        if self.mounted_owner.borrow().is_none() {
            return false;
        }
        match (code, shift) {
            (Code::KeyF, false) => self.find.activate(),
            (Code::Escape, false) => self.find.escape(),
            (Code::KeyG, previous) => self.find.step(previous),
            _ => false,
        }
    }

    /// Match the separate branch-range source in the T3 Details row.
    /// This does not follow the current patch scope or borrow its open-file state.
    pub fn details_totals(
        &self,
        cx: &BuildContext,
        target: Option<(Uuid, &Path)>,
        workspace_revision: u64,
    ) -> Option<Rc<ChangesTotals>> {
        let key = target.map(|(thread, root)| WorktreeKey {
            owner: Owner {
                thread,
                root: root.to_path_buf(),
            },
            scope: WorkingScope::Changes,
            base: self.selection.get().base_ref(thread).map(str::to_owned),
            request: self.request.get(),
            workspace_revision,
            ignore_whitespace: self.hides_whitespace(),
        });
        let captured = key.clone();
        let services = self.services.clone();
        match self.summary.poll(cx, key, move || {
            let key = captured?;
            let review = |scope, base| {
                (services.worktree)(&key.owner.root, scope, base, key.ignore_whitespace)
            };
            if let Some(branch) = review(WorkingScope::Changes, key.base.as_deref()) {
                let resolved_base = review_range(&key.owner.root, key.base.as_deref())
                    .filter(|range| {
                        range.head == branch.head && range.merge_base == branch.baseline
                    })
                    .and_then(|range| range.base_label);
                if let Some(base) = resolved_base
                    && let Some(total) = ChangesTotals::from_review(&branch, Some(base))
                {
                    return Some(total);
                }
            }
            ChangesTotals::from_review(&review(WorkingScope::Uncommitted, None)?, None)
        }) {
            Query::Done(total) => total,
            Query::Hidden | Query::Loading => None,
        }
    }

    /// What Git says about the thread's checkout, read again after each
    /// change to its files and each finished action.
    pub fn action_facts(
        &self,
        cx: &BuildContext,
        owner: Option<(crate::git_commit_session::Target, u64)>,
    ) -> Option<Rc<GitActionFacts>> {
        let place = owner
            .as_ref()
            .map(|(target, _)| (target.thread, target.root.clone()));
        let root = place.as_ref().map(|(_, root)| root.clone());
        let reader = self.services.action_facts.clone();
        match self.action_status.poll(cx, owner, move || reader(&root?)) {
            Query::Done(Some(facts)) => {
                *self.last_facts.borrow_mut() = place.map(|place| (place, facts.clone()));
                Some(facts)
            }
            // Keep what was known while the same checkout is read again.
            Query::Loading => self
                .last_facts
                .borrow()
                .as_ref()
                .filter(|(known, _)| Some(known) == place.as_ref())
                .map(|(_, facts)| facts.clone()),
            _ => None,
        }
    }

    /// The branch's open pull request, looked up once for each commit on it.
    pub fn pull_request(
        &self,
        cx: &BuildContext,
        key: Option<(PathBuf, String, String)>,
        read: impl FnOnce() -> Option<PullRequest> + Send + 'static,
    ) -> Option<Rc<PullRequest>> {
        match self.pull_request.poll(cx, key, read) {
            Query::Done(found) => found,
            _ => None,
        }
    }

    pub fn widget(
        &self,
        cx: &BuildContext,
        thread: Option<&Conversation>,
        root: Option<&Path>,
        width: f32,
        workspace_revision: u64,
        open_path: Rc<dyn Fn(&[u8])>,
        presentation: Option<&crate::right_panel_layout::Control>,
    ) -> Option<Widget> {
        self.widget_with_tabs(
            cx,
            thread,
            root,
            width,
            workspace_revision,
            open_path,
            presentation,
            None,
        )
    }

    pub(crate) fn widget_with_tabs(
        &self,
        cx: &BuildContext,
        thread: Option<&Conversation>,
        root: Option<&Path>,
        width: f32,
        workspace_revision: u64,
        open_path: Rc<dyn Fn(&[u8])>,
        presentation: Option<&crate::right_panel_layout::Control>,
        mixed_title: Option<Widget>,
    ) -> Option<Widget> {
        let owner = root.zip(thread).and_then(|(root, thread)| {
            (thread.checkout() == Some(root) && self.owns_visible_diff(thread.id, root)).then(
                || Owner {
                    thread: thread.id,
                    root: root.to_owned(),
                },
            )
        });
        self.mounted_owner.replace(owner.clone());
        let options = self.selection.get();
        let request = self.request.get();
        let ignore_whitespace = self.hides_whitespace();
        let hide_test_files = self.hide_test_files.get();
        let scope = owner
            .as_ref()
            .map(|owner| options.selected(owner.thread))
            .unwrap_or_default();
        let refs_key = owner
            .as_ref()
            .filter(|_| matches!(scope, DiffSelection::Changes { .. }))
            .map(|owner| (owner.clone(), request));
        let refs_input = refs_key.clone();
        let load_refs = self.services.comparison_refs.clone();
        let refs = self.refs.poll(cx, refs_key, move || {
            let (owner, _) = refs_input?;
            load_refs(&owner.root)
        });
        let picking = self.select_commit.get();
        let history_key = owner.as_ref().filter(|_| picking).map(|owner| HistoryKey {
            owner: owner.clone(),
            base: options.base_ref(owner.thread).map(str::to_owned),
            request,
        });
        let history_input = history_key.clone();
        let services = self.services.clone();
        let history = self.history.poll(cx, history_key, move || {
            let key = history_input?;
            (services.history)(&key.owner.root, key.base.as_deref())
        });
        let meta = self.metadata.poll(
            cx,
            committed_target(
                owner.is_some(),
                thread,
                root,
                &scope,
                ignore_whitespace,
                request,
            ),
        );
        let worktree_key = owner.as_ref().and_then(|owner| {
            let kind = match scope {
                DiffSelection::Changes { .. } => WorkingScope::Changes,
                DiffSelection::Uncommitted => WorkingScope::Uncommitted,
                _ => return None,
            };
            Some(WorktreeKey {
                owner: owner.clone(),
                scope: kind,
                base: options.base_ref(owner.thread).map(str::to_owned),
                request,
                workspace_revision,
                ignore_whitespace,
            })
        });
        let input = worktree_key.clone();
        let services = self.services.clone();
        let worktree = self.worktree.poll(cx, worktree_key, move || {
            let key = input?;
            (services.worktree)(
                &key.owner.root,
                key.scope,
                key.base.as_deref(),
                key.ignore_whitespace,
            )
        });
        let (source, patch_files): (_, Rc<[PatchFile]>) = match (&owner, &meta, &worktree) {
            (Some(owner), Load::Ready(commit), _) => (
                Some(PatchSource::Commit {
                    owner: owner.clone(),
                    request,
                    diff: (**commit).clone(),
                    ignore_whitespace,
                }),
                commit
                    .files()
                    .unwrap_or_default()
                    .iter()
                    .map(|file| PatchFile {
                        path: file.path.to_vec(),
                        previous: file.previous_path.map(<[u8]>::to_vec),
                        change: file.change,
                        additions: file.additions,
                        deletions: file.deletions,
                        binary: file.binary,
                    })
                    .collect(),
            ),
            (Some(owner), _, Query::Done(Some(review))) => (
                Some(PatchSource::Working {
                    owner: owner.clone(),
                    request,
                    head: review.head.clone(),
                    baseline: review.baseline.clone(),
                    workspace_revision,
                    ignore_whitespace,
                }),
                review
                    .files
                    .iter()
                    .map(|file| {
                        let (additions, deletions) = match file.summary {
                            WorktreeSummary::Text { added, removed } => {
                                (added as u64, removed as u64)
                            }
                            _ => (0, 0),
                        };
                        PatchFile {
                            path: file.path.clone(),
                            previous: file.previous_path.clone(),
                            change: Some(file.change),
                            additions,
                            deletions,
                            binary: file.summary == WorktreeSummary::Binary,
                        }
                    })
                    .collect(),
            ),
            _ => (None, Rc::new([])),
        };
        let expanded = {
            let flipped = self.flipped.get();
            let open = self.starts_open();
            patch_files
                .iter()
                .map(|file| &file.path)
                .filter(|path| flipped.contains(*path) != open)
                .cloned()
                .collect::<BTreeSet<_>>()
        };
        let searching = self.find.state.get().visible;
        // The queue goes by the files as the list shows them.
        let listed: Rc<[PatchFile]> = patch_files
            .iter()
            .filter(|file| !hide_test_files || !is_test_or_mock(&file.path))
            .cloned()
            .collect();
        self.patches.poll(
            cx,
            source,
            &listed,
            &expanded,
            (self.list.window(), searching),
            &self.services,
        );
        let owner = owner?;
        let test_paths: BTreeSet<_> = patch_files
            .iter()
            .filter(|file| is_test_or_mock(&file.path))
            .map(|file| file.path.as_slice())
            .collect();
        let hidden = |path: &[u8]| hide_test_files && test_paths.contains(path);
        self.copies.observe(cx);
        let close = self.clone();
        let close_button = Button::with_child("Close diff", icon("x", 14.0, muted_color()))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click({
                let owner = owner.clone();
                move || {
                    close.close_for(owner.thread, &owner.root);
                }
            });
        let title = match &meta {
            Load::Ready(diff) if !diff.subject.is_empty() => diff.subject.as_str(),
            _ if matches!(scope, DiffSelection::Commit { .. }) => "Commit",
            _ if matches!(scope, DiffSelection::Uncommitted) => "Uncommitted",
            _ => "Changes",
        };
        // The reference right pane keeps the surface tab in the 40px
        // title row and the review actions in a separate 28px subheader.
        let tab = Container::new()
            .height(26.0)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(244, 244, 245, 255))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(
                Row::new([
                    icon("file-diff", 14.0, ink_color()),
                    crate::empty_workspace::label("Diff", 12.0, FontWeight::W500, ink_color()),
                ])
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let mixed = mixed_title.is_some();
        let mut title_controls = if let Some(title) = mixed_title {
            vec![Widget::from(Expanded::new(title))]
        } else {
            vec![Widget::from(tab), Expanded::new(SizedBox::shrink()).into()]
        };
        if let Some(presentation) = presentation {
            title_controls.push(presentation.widget());
        }
        if !mixed {
            title_controls.push(close_button.into());
        }
        let tabs = Container::new()
            .height(40.0)
            .color(page_color())
            .padding(EdgeInsets::only(8.0, 0.0, 8.0, 0.0))
            .child(Row::new(title_controls).cross_axis_alignment(CrossAxisAlignment::Center));
        let short_sha = match &scope {
            DiffSelection::Commit { sha, .. } => sha.get(..7),
            _ => None,
        };
        let totals = match &meta {
            Load::Ready(diff) => diff.files().ok().map(|files| {
                files.iter().fold((0u64, 0u64), |(a, d), file| {
                    (
                        a.saturating_add(file.additions),
                        d.saturating_add(file.deletions),
                    )
                })
            }),
            _ => match &worktree {
                Query::Done(Some(review)) if review.omitted == 0 => Some(review.files.iter().fold(
                    (0u64, 0u64),
                    |(adds, removes), row| {
                        if let WorktreeSummary::Text { added, removed } = row.summary {
                            (
                                adds.saturating_add(added as u64),
                                removes.saturating_add(removed as u64),
                            )
                        } else {
                            (adds, removes)
                        }
                    },
                )),
                _ => None,
            },
        };
        let counts = totals.filter(|_| !patch_files.is_empty()).map(|(a, d)| {
            (
                a,
                d,
                format!("+{}", butler::git_action_state::format_compact_count(a)),
                format!("-{}", butler::git_action_state::format_compact_count(d)),
            )
        });
        let row_text = |value: &str, size, color| {
            Text::new(value)
                .style(toolbar_style(size, color))
                .soft_wrap(false)
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis)
        };
        let stat_width = counts.as_ref().map_or(0.0, |(_, _, a, d)| {
            measured_text(a, toolbar_style(11.0, muted_color()))
                + measured_text(d, toolbar_style(11.0, muted_color()))
                + 8.0
        });
        let (left_width, stat_budget, right_gap) = header_budget(
            width,
            short_sha.is_some(),
            !patch_files.is_empty(),
            !test_paths.is_empty(),
            stat_width,
        );
        let sha_width = short_sha.map_or(0.0, |sha| {
            measured_text(sha, toolbar_style(12.0, muted_color()))
                .min((left_width - HEADER_REF_GAP - 20.0).max(0.0))
        });
        let chosen_title_width = scope_width(title).min(
            (left_width
                - if sha_width > 0.0 {
                    sha_width + HEADER_REF_GAP
                } else {
                    0.0
                })
            .max(0.0),
        );
        let mut left =
            vec![self.scope_switcher(owner.thread, title, &scope, history, chosen_title_width)];
        if let Some(sha) = short_sha
            && sha_width > 0.0
        {
            left.push(
                SizedBox::new()
                    .width(sha_width)
                    .child(row_text(sha, 12.0, muted_color()))
                    .into(),
            );
        }
        let ref_available = (left_width - chosen_title_width - HEADER_REF_GAP).max(0.0);
        // T3 scopes the ref picker to Changes. Its 20rem container cutoff
        // depends on the left group, not the full pane width.
        if matches!(scope, DiffSelection::Changes { .. })
            && ref_available >= 56.0
            && let Query::Done(Some(refs)) = refs
        {
            let pane = self.clone();
            let expected = owner.clone();
            let selected = options.base_ref(owner.thread);
            let base = selected
                .or(refs.automatic.as_deref())
                .unwrap_or("Automatic");
            let shown = base
                .strip_prefix("refs/heads/")
                .or_else(|| base.strip_prefix("refs/remotes/"))
                .unwrap_or(base);
            let wide = left_width > 320.0;
            let prefix = if wide {
                format!("{} →", refs.head)
            } else {
                "vs".to_owned()
            };
            let prefix_style = crate::typography::interface()
                .font_size(12.0)
                .line_height_absolute(16.0)
                .color(muted_color());
            let prefix_width =
                measured_text(&prefix, prefix_style.clone()).min((ref_available - 44.0).max(0.0));
            let label = SizedBox::new().width(prefix_width).child(
                Text::new(prefix)
                    .style(prefix_style)
                    .soft_wrap(false)
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis),
            );
            let choose = Rc::new(move |chosen: Option<String>| {
                if pane.mounted_owner.borrow().as_ref() != Some(&expected) {
                    return;
                }
                let mut scope = pane.selection.get();
                if scope.base_ref(expected.thread) == chosen.as_deref() {
                    return;
                }
                scope.select_base_ref(expected.thread, chosen.as_deref());
                if let Some(profile) = &pane.profile
                    && let Err(error) = profile.save_diff_selections(&scope)
                {
                    eprintln!("Could not save comparison base: {error}");
                }
                pane.start_over();
                pane.copies.reset();
                pane.flipped.set(BTreeSet::new());
                pane.selection.set(scope);
            });
            left.push(
                Row::new([
                    Widget::from(
                        crate::tooltip::tip(format!("{} → {shown}", refs.head), label)
                            .prefer_below(false)
                            .vertical_offset(4.0),
                    ),
                    self.base_menu.view(
                        &refs,
                        selected,
                        (ref_available - prefix_width - 8.0).clamp(36.0, 192.0),
                        choose,
                    ),
                ])
                .spacing(8.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
            );
        }
        let mut controls = Vec::new();
        if let Some((added, removed, add_text, remove_text)) = counts
            && stat_budget >= 12.0
        {
            let stat_text = stat_budget - 8.0;
            let positive_expected = measured_text(&add_text, toolbar_style(11.0, muted_color()));
            let negative_expected = measured_text(&remove_text, toolbar_style(11.0, muted_color()));
            let total_expected = (positive_expected + negative_expected).max(1.0);
            let positive = (stat_text * positive_expected / total_expected).min(positive_expected);
            let negative = stat_text - positive;
            controls.push(
                Widget::from(Padding::new(
                    EdgeInsets::only(0.0, 0.0, 4.0, 0.0),
                    Row::new([
                        Widget::from(SizedBox::new().width(positive).child(row_text(
                            &add_text,
                            11.0,
                            crate::theme::added(Color::rgba(4, 120, 87, 255)),
                        ))),
                        SizedBox::new()
                            .width(negative)
                            .child(row_text(
                                &remove_text,
                                11.0,
                                crate::theme::removed(Color::rgba(185, 28, 28, 255)),
                            ))
                            .into(),
                    ])
                    .spacing(4.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                ))
                .semantics(
                    ExplicitSemantics::new(SemanticRole::GenericContainer)
                        .label(format!("{added} additions, {removed} deletions")),
                ),
            );
        }
        let refresh = self.clone();
        controls.push(
            Button::with_child("Refresh diff", icon("refresh-cw", 14.0, muted_color()))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(HEADER_BUTTON, HEADER_BUTTON))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || {
                    refresh.request.set(refresh.request.get().wrapping_add(1));
                })
                .into(),
        );
        if !patch_files.is_empty() {
            let pane = self.clone();
            let candidates: BTreeSet<Vec<u8>> = patch_files
                .iter()
                .filter(|file| !hidden(&file.path))
                .map(|file| file.path.clone())
                .collect();
            let closed = candidates.iter().all(|path| !expanded.contains(path));
            let (label, glyph) = if closed {
                ("Expand all files", "chevrons-up-down")
            } else {
                ("Collapse all files", "chevrons-down-up")
            };
            controls.push(
                Button::with_child(label, icon(glyph, 14.0, muted_color()))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(28.0, 28.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .on_click(move || {
                        pane.set_open(&candidates, closed);
                    })
                    .into(),
            );
        }
        controls.push(layout_controls(&self.preferences));
        let wrapped = self.wraps();
        let wrap = self.wrap.clone();
        let wrap_label = if wrapped {
            "Disable diff line wrapping"
        } else {
            "Enable diff line wrapping"
        };
        let wrap_control = Button::with_child(wrap_label, icon("text-wrap", 14.0, muted_color()))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if wrapped {
                        crate::theme::rgba(244, 244, 245, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                wrap.set(Some(!wrapped));
            });
        controls.push(
            Widget::from(wrap_control).semantics(
                ExplicitSemantics::new(SemanticRole::Button)
                    .label(wrap_label)
                    .state(SemanticState {
                        toggled: Some(wrapped),
                        ..SemanticState::default()
                    }),
            ),
        );
        let whitespace = self.ignore_whitespace.clone();
        let whitespace_label = if ignore_whitespace {
            "Show whitespace changes"
        } else {
            "Hide whitespace changes"
        };
        let whitespace_control =
            Button::with_child(whitespace_label, icon("pilcrow", 14.0, muted_color()))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 28.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if ignore_whitespace {
                            crate::theme::rgba(244, 244, 245, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                )
                .on_click(move || {
                    whitespace.set(Some(!ignore_whitespace));
                });
        controls.push(
            Widget::from(whitespace_control).semantics(
                ExplicitSemantics::new(SemanticRole::Button)
                    .label(whitespace_label)
                    .state(SemanticState {
                        toggled: Some(ignore_whitespace),
                        ..SemanticState::default()
                    }),
            ),
        );
        if !test_paths.is_empty() {
            let label = if hide_test_files {
                if test_paths.len() == 1 {
                    "Show 1 hidden test file".to_owned()
                } else {
                    format!("Show {} hidden test files", test_paths.len())
                }
            } else {
                "Hide test files".to_owned()
            };
            let state = self.hide_test_files.clone();
            let profile = self.profile.clone();
            let filter = Button::with_child(
                "Hide test files",
                icon("flask-conical-off", 14.0, muted_color()),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if hide_test_files {
                        crate::theme::rgba(244, 244, 245, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                let hide = !state.get();
                state.set(hide);
                if let Some(profile) = &profile
                    && let Err(error) = profile.save_diff_hide_test_files(hide)
                {
                    eprintln!("Could not save test files display preference: {error}");
                }
            });
            let filter = Widget::from(filter).semantics(
                ExplicitSemantics::new(SemanticRole::Button)
                    .label("Hide test files")
                    .state(SemanticState {
                        tooltip: Some(label.clone()),
                        toggled: Some(hide_test_files),
                        ..SemanticState::default()
                    }),
            );
            controls.push(
                crate::tooltip::tip(label, filter)
                    .prefer_below(false)
                    .exclude_from_semantics(true)
                    .into(),
            );
        }
        let file_tree_shown = self.file_tree.shown.get();
        if !patch_files.is_empty() {
            let tree_visibility = self.file_tree.shown.clone();
            let tree_resize = self.tree_resize.clone();
            let stored_profile = self.profile.clone();
            let tree_label = if file_tree_shown {
                "Hide file tree"
            } else {
                "Show file tree"
            };
            let action = Button::with_child(tree_label, icon("folder-tree", 14.0, muted_color()))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 28.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if file_tree_shown {
                            crate::theme::rgba(244, 244, 245, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                )
                .on_click(move || {
                    tree_resize.cancel();
                    let open = !tree_visibility.get();
                    tree_visibility.set(open);
                    if let Some(profile) = &stored_profile
                        && let Err(error) = profile.save_diff_file_tree_open(open)
                    {
                        eprintln!("Could not save Changes Files visibility: {error}");
                    }
                });
            controls.push(
                Widget::from(action).semantics(
                    ExplicitSemantics::new(SemanticRole::Button)
                        .label(tree_label)
                        .state(SemanticState {
                            toggled: Some(file_tree_shown),
                            ..SemanticState::default()
                        }),
                ),
            );
        }
        let header = review_toolbar(left, controls, right_gap);
        let find_state = self.find.state.get();
        let mut find_by_file = BTreeMap::<Vec<u8>, FileFind>::new();
        let mut found = 0;
        let mut progress = Progress::Done;
        if find_state.visible {
            let query = ReviewQuery::new(&find_state.text, find_state.options);
            if matches!(query, Err(InvalidQuery::UnsupportedRegex)) {
                progress = Progress::Unsupported;
            } else if self.patches.is_reading() {
                progress = Progress::Reading;
            }
            if let Ok(query) = query {
                let hits = self.patches.find(&listed, &query, style(self.layout()));
                found = hits.iter().map(|(_, hits)| hits.len()).sum();
                let current = self.find.current(found);
                let mut position = 0;
                for (path, hits) in &hits {
                    let lines = find_by_file.entry(path.clone()).or_default();
                    for hit in hits.iter() {
                        let active = Some(position) == current;
                        if active && self.find.moved_to(path, hit) {
                            self.list.aim_at_line(path, hit.side, hit.line);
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
            }
        }
        self.find.record_total(found);
        let content = match meta {
            Load::Hidden => match worktree {
                Query::Loading => message("Loading changes…"),
                Query::Done(Some(review)) => {
                    let omitted = (review.omitted != 0).then(|| {
                        message(&format!(
                            "{} paths could not be reviewed. The changes shown are incomplete.",
                            review.omitted
                        ))
                    });
                    match omitted {
                        None if listed.is_empty() => message("No net changes in this selection."),
                        None => self.files(&listed, &expanded, &open_path, find_by_file),
                        Some(omitted) => Column::new([
                            omitted,
                            Expanded::new(self.files(&listed, &expanded, &open_path, find_by_file))
                                .into(),
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .into(),
                    }
                }
                Query::Done(None) => message("Could not read this working tree."),
                Query::Hidden => message("This diff scope is not available yet."),
            },
            Load::Waiting => message("Loading commit…"),
            Load::Unavailable => message("Could not read this commit."),
            Load::Ready(diff) if diff.files().is_err() => {
                message("Could not read complete diff statistics.")
            }
            Load::Ready(_) if listed.is_empty() => message("No net changes in this selection."),
            Load::Ready(_) => self.files(&listed, &expanded, &open_path, find_by_file),
        };
        let focus = self.find.surface_focus.clone();
        let content: Widget = incular::widgets::Listener::new(content)
            .behavior(incular::widgets::HitTestBehavior::Translucent)
            .on_pointer_down(move |press| {
                if press.button == Some(incular::core::PRIMARY_POINTER_BUTTON)
                    && !focus.has_primary_focus()
                {
                    focus.request_focus();
                }
            })
            .into();
        let content = if find_state.visible {
            let lane_width = if file_tree_shown {
                width - Bounds::changes_explorer(width).choose(self.tree_width.get())
            } else {
                width
            };
            self.find.overlay(content, found, lane_width, progress)
        } else {
            content
        };
        let content = if file_tree_shown && !patch_files.is_empty() {
            let entries: Rc<[_]> = listed
                .iter()
                .map(|file| FileTreeEntry {
                    path: file.path.clone(),
                    change: file.change,
                })
                .collect();
            let pane = self.clone();
            let bounds = Bounds::changes_explorer(width);
            let ordinary = bounds.choose(self.tree_width.get());
            let tree_width = self.tree_resize.width(&(), ordinary, bounds);
            let saved_width = self.tree_width.clone();
            let profile = self.profile.clone();
            let handle = self.tree_resize.widget(
                (),
                "Resize Changes files",
                tree_width,
                bounds,
                move |(), chosen| {
                    saved_width.set(Some(chosen));
                    if let Some(profile) = &profile
                        && let Err(error) = profile.save_diff_file_tree_width(chosen)
                    {
                        eprintln!("Could not save Changes Files width: {error}");
                    }
                },
            );
            let panel = self.file_tree.view(
                &entries,
                tree_width - 1.0,
                Rc::new(move |path| {
                    pane.set_open(&BTreeSet::from([path.to_vec()]), true);
                    pane.list.show_file(path);
                }),
            );
            let columns = Row::new([
                Widget::from(Expanded::new(content)),
                Container::new()
                    .width(1.0)
                    .color(crate::theme::rgba(228, 228, 231, 255))
                    .into(),
                panel,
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
            .fit(incular::widgets::StackFit::Expand)
            .into()
        } else {
            content
        };
        Some(
            Focus::new(
                Container::new().width(width).color(page_color()).child(
                    Column::new(vec![
                        Widget::from(tabs),
                        header,
                        Container::new().height(12.0).color(page_color()).into(),
                        Expanded::new(content).into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                ),
            )
            .node(self.find.surface_focus.clone())
            .skip_traversal(true)
            .include_semantics(false)
            .into(),
        )
    }

    fn files(
        &self,
        listed: &Rc<[PatchFile]>,
        expanded: &BTreeSet<Vec<u8>>,
        open: &Rc<dyn Fn(&[u8])>,
        mut find: BTreeMap<Vec<u8>, FileFind>,
    ) -> Widget {
        let files = listed.iter().enumerate().map(|(place, file)| {
            let is_open = expanded.contains(&file.path);
            let (pane, open, files) = (self.clone(), open.clone(), listed.clone());
            let header = Rc::new(move || {
                let file = &files[place];
                let (toggle, pressed) = (pane.flipped.clone(), file.path.clone());
                let (open, opened) = (open.clone(), file.path.clone());
                diff_panel_view::file_header(
                    &DiffFileStat {
                        path: &file.path,
                        previous_path: file.previous.as_deref(),
                        change: file.change,
                        additions: file.additions,
                        deletions: file.deletions,
                        binary: file.binary,
                    },
                    is_open,
                    move || {
                        toggle.update(|paths| {
                            if !paths.remove(&pressed) {
                                paths.insert(pressed.clone());
                            }
                        });
                    },
                    move || open(&opened),
                    Some(&pane.copies),
                )
            });
            let hits = find.remove(&file.path).unwrap_or_default();
            ListFile::new(&file.path, header, self.patches.body(file, hits))
        });
        let look = Look {
            style: style(self.layout()),
            wrap: self.wraps(),
        };
        self.list.view(files.collect(), look)
    }
}

/// Chooses between one and two columns, everywhere at once.
pub(crate) fn layout_controls(preferences: &Preferences) -> Widget {
    let selected = preferences.get().diff_layout;
    let choice = |next, name, glyph| {
        let preferences = preferences.clone();
        let active = selected == next;
        Widget::from(
            Button::with_child(
                name,
                icon(
                    glyph,
                    14.0,
                    if active { ink_color() } else { muted_color() },
                ),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(HEADER_SEGMENT, 24.0))
                    .padding(EdgeInsets::ZERO)
                    .border_radius(6.0)
                    .background(if active {
                        white_color()
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                preferences.update(|settings| settings.diff_layout = next);
            }),
        )
        .semantics(
            ExplicitSemantics::new(SemanticRole::Button)
                .label(name)
                .state(SemanticState {
                    toggled: Some(active),
                    ..SemanticState::default()
                }),
        )
    };
    Container::new()
        .padding(EdgeInsets::all(2.0))
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(212, 212, 216, 102))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(
            Row::new([
                choice(DiffLayout::Stacked, "Stacked diff view", "rows-3"),
                choice(DiffLayout::Split, "Split diff view", "columns-2"),
            ])
            .spacing(2.0),
        )
        .into()
}

fn context_separator(
    first: bool,
    last: bool,
    count: Option<u64>,
    state: ContextStatus,
    request: impl Fn(ContextIntent) + 'static,
) -> Widget {
    use crate::settings_icons::diff_file_icon;
    let ink = crate::theme::rgba(138, 138, 140, 255);
    let caption = match state {
        ContextStatus::Waiting | ContextStatus::Reading => "Loading unchanged lines…".into(),
        ContextStatus::Unavailable => "Could not load unchanged context".into(),
        _ => match count {
            Some(1) => "1 unmodified line".into(),
            Some(n) => format!("{n} unmodified lines"),
            None => "More unchanged context may be available".into(),
        },
    };
    let active = !matches!(state, ContextStatus::Waiting | ContextStatus::Reading);
    let large = count.is_some_and(|n| n > 100);
    let request = Rc::new(request);
    let icon_btn = |intent, title, both, rotate| {
        let art = diff_file_icon(
            if both {
                "review-expand-all"
            } else {
                "review-expand"
            },
            16.0,
            ink,
        );
        let art = if rotate {
            Transform::rotation(std::f32::consts::PI, art).into()
        } else {
            art
        };
        let click = request.clone();
        Widget::from(
            Button::with_child(title, art)
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(32.0, 24.0))
                        .padding(EdgeInsets::ZERO)
                        .background(Color::TRANSPARENT)
                        .border_radius(4.0),
                )
                .enabled(active)
                .on_click(move || click(intent)),
        )
    };
    let mut children = Vec::new();
    if !large {
        children.push(if first {
            icon_btn(
                ContextIntent::FromEnd,
                "Expand earlier context",
                false,
                true,
            )
        } else if last {
            icon_btn(
                ContextIntent::FromStart,
                "Expand later context",
                false,
                false,
            )
        } else {
            icon_btn(ContextIntent::All, "Expand unchanged context", true, false)
        });
    } else {
        if !first {
            children.push(icon_btn(
                ContextIntent::FromStart,
                "Expand next 100 unchanged lines",
                false,
                false,
            ));
        }
        if !last {
            children.push(icon_btn(
                ContextIntent::FromEnd,
                "Expand previous 100 unchanged lines",
                false,
                true,
            ));
        }
    }
    let text = Text::new(caption)
        .style(crate::typography::interface().font_size(11.0).color(ink))
        .soft_wrap(false)
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis);
    children.push(Expanded::new(text).into());
    if large {
        children.push(
            Button::new("Expand all")
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .height(24.0)
                        .background(Color::TRANSPARENT)
                        .padding(EdgeInsets::symmetric(6.0, 0.0)),
                )
                .enabled(active)
                .on_click(move || request(ContextIntent::All))
                .into(),
        );
    }
    gap_bar(children)
}

/// What stands for unchanged lines that nobody can read from here.
pub(crate) fn counted_separator(hidden: Option<u32>) -> Widget {
    let caption = match hidden {
        Some(1) => "1 unmodified line".to_owned(),
        Some(lines) => format!("{lines} unmodified lines"),
        None => "Unmodified lines".to_owned(),
    };
    let text = Text::new(caption)
        .style(
            crate::typography::interface()
                .font_size(11.0)
                .color(crate::theme::rgba(138, 138, 140, 255)),
        )
        .soft_wrap(false)
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis);
    gap_bar(vec![SizedBox::new().width(4.0).into(), text.into()])
}

fn gap_bar(children: Vec<Widget>) -> Widget {
    Container::new()
        .height(24.0)
        .padding(EdgeInsets::symmetric(8.0, 0.0))
        .child(
            Container::new()
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(245, 245, 246, 255))
                        .border_radius(BorderRadius::circular(5.0)),
                )
                .child(
                    Row::new(children)
                        .spacing(8.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
        )
        .into()
}

fn relative_commit_label(committed: i64, now: i64) -> String {
    let elapsed = now.saturating_sub(committed).max(0);
    match elapsed {
        ..60 => "just now".into(),
        60..3600 => format!("{}m ago", elapsed / 60),
        3600..86400 => format!("{}h ago", elapsed / 3600),
        _ => format!("{}d ago", elapsed / 86_400),
    }
}

fn scope_menu_text(text: &str) -> Widget {
    Text::new(text)
        .style(
            crate::typography::interface()
                .font_size(14.0)
                .color(ink_color()),
        )
        .soft_wrap(false)
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

fn scope_menu_style(selected: bool) -> ButtonStyle {
    ButtonStyle::new()
        .variant(ButtonVariant::Ghost)
        .height(28.0)
        .alignment(Alignment::CENTER_LEFT)
        .padding(EdgeInsets::symmetric(8.0, 0.0))
        .border_radius(4.0)
        .background(if selected {
            crate::theme::rgba(24, 24, 27, 20)
        } else {
            Color::TRANSPARENT
        })
}

fn scope_menu_choice(text: &str, selected: bool, choose: impl Fn() + 'static) -> Widget {
    Widget::from(
        Button::with_child(text, scope_menu_text(text))
            .style(scope_menu_style(selected))
            .on_click(choose),
    )
    .semantics(
        ExplicitSemantics::new(SemanticRole::MenuItemRadio)
            .label(text)
            .state(SemanticState {
                selected,
                has_selected_state: true,
                checked: Some(selected.into()),
                ..SemanticState::default()
            }),
    )
}

fn scope_menu_unavailable(text: &str, show_arrow: bool) -> Widget {
    let item = if show_arrow {
        Row::new([
            Expanded::new(scope_menu_text(text)).into(),
            icon("chevron-right", 16.0, muted_color()),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into()
    } else {
        scope_menu_text(text)
    };
    Button::with_child(text, item)
        .style(scope_menu_style(false))
        .enabled(false)
        .into()
}

fn scope_menu_popup(rows: Vec<Widget>, visible_height: Option<f32>) -> Widget {
    let column = Column::new(rows)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut popup = Container::new().padding(EdgeInsets::all(4.0)).decoration(
        BoxDecoration::new()
            .color(white_color())
            .border(Border::new(1.0, crate::theme::rgba(24, 24, 27, 26)))
            .border_radius(BorderRadius::circular(8.0)),
    );
    if let Some(height) = visible_height {
        popup = popup
            .height(height)
            .child(SingleChildScrollView::new(column));
    } else {
        popup = popup.child(column);
    }
    popup.into()
}

fn menu_overlay(child: Widget, bounds: &RawMenuOverlayInfo, x: f32, y: f32, width: f32) -> Widget {
    let popup = TapRegion::new(child).group_id(bounds.tap_region_group_id.clone());
    Stack::new([Positioned::new(popup).left(x).top(y).width(width)]).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_and_closing_files_works_from_either_default() {
        let preferences = Preferences::new(None);
        let pane = Pane::new(None, preferences.clone(), Default::default());
        let files = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.as_bytes().to_vec())
                .collect::<BTreeSet<_>>()
        };
        for by_default in [DiffFiles::Collapsed, DiffFiles::Expanded] {
            preferences.update(|settings| settings.diff_files = by_default);
            pane.flipped.set(BTreeSet::new());
            let open =
                |name: &str| pane.flipped.get().contains(name.as_bytes()) != pane.starts_open();
            pane.set_open(&files(&["a", "b"]), true);
            assert!(open("a") && open("b"));
            pane.set_open(&files(&["a"]), false);
            assert!(!open("a") && open("b"));
        }
        // The toolbar wins over the setting once it is used.
        assert!(pane.hides_whitespace());
        pane.ignore_whitespace.set(Some(false));
        assert!(!pane.hides_whitespace());
    }

    #[test]
    fn mounted_header_keeps_the_final_button_inside_the_pane_without_stripes() {
        use incular::runtime::Application;
        for width in [360.0, 420.0, 537.6, 560.0] {
            let title =
                "An unusually long selected commit title that should yield to every review action";
            let scope = DiffSelection::Commit {
                sha: "1".repeat(40),
                base_ref: None,
            };
            let pane = Pane::new(
                None,
                Preferences::new(None),
                crate::thread_details::ClipboardWriter::default(),
            );
            let mut app = Application::new(move |_| {
                let (left, stats, gap) = header_budget(width, true, true, true, 52.0);
                let reference = 48.0_f32.min((left - HEADER_REF_GAP - 20.0).max(0.0));
                let scope_width = scope_width(title).min(left - HEADER_REF_GAP - reference);
                let refs = vec![
                    pane.scope_switcher(Uuid::nil(), title, &scope, Query::Hidden, scope_width),
                    SizedBox::new().width(reference).into(),
                ];
                let mut actions = vec![Widget::from(SizedBox::new().width(stats))];
                for name in ["Refresh", "Collapse files"] {
                    actions.push(test_toolbar_button(name));
                }
                actions.push(layout_controls(&pane.preferences));
                for name in ["Wrap", "Whitespace", "Hide test files", "File tree"] {
                    actions.push(test_toolbar_button(name));
                }
                Directionality::new(TextDirection::Ltr, review_toolbar(refs, actions, gap)).into()
            })
            .unwrap();
            app.run_window_frame_at(
                app.primary_window(),
                Constraints::tight(Size::new(width, 60.0)),
                std::time::Instant::now(),
            )
            .unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            app.dispatch(move |runtime| {
                let tree = runtime.tree().semantics();
                let mut pending = tree.roots().to_vec();
                let mut end = None;
                while let Some(id) = pending.pop() {
                    if let Some(node) = tree.node(id) {
                        if node.label.as_deref() == Some("File tree") {
                            end = Some(node.bounds.origin.x + node.bounds.size.width);
                        }
                        pending.extend(node.children.iter().copied());
                    }
                }
                let overflow = runtime.tree_mut().take_flex_overflow_diagnostics();
                send.send((end, overflow)).unwrap();
            });
            app.process_runtime_work();
            let (end, overflow) = receive.try_recv().unwrap();
            assert!(overflow.is_empty(), "{width}: {overflow:?}");
            assert!(
                end.is_some_and(
                    |x| x <= width - HEADER_INSET + 0.1 && x >= width - HEADER_INSET - 1.0
                ),
                "{width}: {end:?}"
            );
        }
    }

    fn test_toolbar_button(name: &str) -> Widget {
        Button::new(name)
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .padding(EdgeInsets::ZERO)
                    .fixed_size(Size::new(HEADER_BUTTON, HEADER_BUTTON)),
            )
            .on_click(|| {})
            .into()
    }

    #[test]
    fn review_toolbar_reserves_actions_without_sacrificing_the_scope_trigger() {
        for width in [360.0, 420.0, 537.6, 560.0] {
            for commit in [false, true] {
                let expected_gap = if commit { 0.0 } else { 4.0 };
                for files in [false, true] {
                    for tests in [false, true] {
                        for incoming in [0.0, 36.0, 225.0] {
                            let (left, stats, gap) =
                                header_budget(width, commit, files, tests, incoming);
                            assert_eq!(gap, expected_gap);
                            assert!(
                                left >= 28.0,
                                "{width}/{commit}/{files}/{tests}/{incoming}: {left}"
                            );
                            let buttons = 4 + 2 * usize::from(files) + usize::from(tests);
                            let cluster = HEADER_SEGMENTS
                                + HEADER_BUTTON * (buttons - 1) as f32
                                + gap * (buttons - 1) as f32;
                            let used = HEADER_INSET * 2.0
                                + HEADER_GROUP_GAP
                                + left
                                + cluster
                                + if stats > 0.0 { stats + gap } else { 0.0 };
                            assert!(
                                used <= width + 0.01 && used >= width - 1.01,
                                "{used} vs {width}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn commit_time_labels_floor_at_the_reference_boundaries() {
        let now = 90_000;
        for (elapsed, label) in [
            (-30, "just now"),
            (59, "just now"),
            (60, "1m ago"),
            (3599, "59m ago"),
            (3600, "1h ago"),
            (86399, "23h ago"),
            (86400, "1d ago"),
        ] {
            assert_eq!(relative_commit_label(now - elapsed, now), label);
        }
    }

    fn queue(ticket: u64, status: PatchStatus, context: ContextStatus) -> PatchQueueState {
        let file = PatchFile {
            path: b"x".to_vec(),
            previous: None,
            change: Some(ChangeType::Change),
            additions: 1,
            deletions: 1,
            binary: false,
        };
        PatchQueueState {
            reading: 2,
            files: Rc::new([file.clone()]),
            slots: BTreeMap::from([(
                file.path.clone(),
                PatchSlot {
                    file,
                    ticket,
                    status,
                    colored: false,
                    context,
                    pending_context: Some((1, ContextIntent::FromStart)),
                },
            )]),
            ..Default::default()
        }
    }

    fn read(hunks: &str) -> Option<Parsed> {
        Parsed::read(format!("diff --git a/x b/x\n--- a/x\n+++ b/x\n{hunks}").into_bytes())
    }

    #[test]
    fn a_stale_context_ticket_cannot_reveal_a_newer_patch_for_the_same_path() {
        let review = Rc::new(ReviewFile::new(
            read("@@ -1 +1 @@\n-old\n+new\n").unwrap(),
            Between::Lines,
        ));
        let around = || {
            let parsed = read("@@ -1,2 +1,2 @@\n-old\n+new\n after\n")?;
            Some(Around { parsed, inks: None })
        };
        let mut state = queue(
            9,
            PatchStatus::Ready(review.clone()),
            ContextStatus::Reading,
        );
        let rows = || review.rows(butler_diffs::Style::Unified).len();
        state.finish(b"x", 8, PatchRead::Around(around()));
        assert_eq!(state.reading, 1);
        assert_eq!(state.slots[&b"x"[..]].context, ContextStatus::Reading);
        // The last one says that there may be more.
        assert_eq!((review.is_surrounded(), rows()), (false, 3));
        state.finish(b"x", 9, PatchRead::Around(around()));
        assert_eq!(state.reading, 0);
        assert_eq!(state.slots[&b"x"[..]].context, ContextStatus::Ready);
        assert_eq!((review.is_surrounded(), rows()), (true, 3));
    }

    #[test]
    fn old_completion_cannot_replace_a_reopened_file() {
        let mut state = queue(2, PatchStatus::Reading, ContextStatus::Idle);
        let patch = || read("@@ -1 +1 @@\n-old\n+new\n");
        state.finish(b"x", 1, PatchRead::Patch(Some(vec![1]), patch()));
        assert_eq!(state.reading, 1);
        assert!(matches!(
            state.slots[&b"x"[..]].status,
            PatchStatus::Reading
        ));
        state.finish(b"x", 2, PatchRead::Patch(Some(vec![1]), patch()));
        assert!(matches!(
            state.slots[&b"x"[..]].status,
            PatchStatus::Ready(_)
        ));
        assert!(state.retained_bytes() > 0);
    }

    #[test]
    fn files_near_the_screen_are_read_first_and_far_ones_forgotten() {
        let mut state = queue(1, PatchStatus::Waiting, ContextStatus::Idle);
        let one = state.slots.pop_first().unwrap().1;
        let large = format!("@@ -1 +1 @@\n-old\n+{}\n", "x".repeat(1 << 20));
        let named = |place: usize| PatchFile {
            path: format!("{place}").into_bytes(),
            ..one.file.clone()
        };
        state.files = (0..100).map(named).collect();
        for place in 0..100 {
            let review = Rc::new(ReviewFile::new(read(&large).unwrap(), Between::Lines));
            let slot = PatchSlot {
                file: named(place),
                ticket: 1,
                status: match place {
                    50..60 => PatchStatus::Waiting,
                    _ => PatchStatus::Ready(review),
                },
                colored: true,
                context: ContextStatus::Idle,
                pending_context: None,
            };
            state.slots.insert(named(place).path, slot);
        }
        state.reading = 0;
        state.shed(&(40..60));
        assert!(state.retained_bytes() <= PATCH_CACHE_BYTES);
        let ready = |state: &PatchQueueState, place: usize| {
            matches!(
                state.slots[&named(place).path].status,
                PatchStatus::Ready(_)
            )
        };
        assert!(ready(&state, 45) && ready(&state, 65) && !ready(&state, 0));
        let jobs = state.next_jobs(&(40..60), false);
        let paths: Vec<_> = jobs.iter().map(|(_, file, ..)| file.path.clone()).collect();
        assert_eq!(paths, [named(50).path, named(51).path, named(52).path]);
        // A search goes on with the rest, and never more than three at once.
        for place in 50..60 {
            let slot = state.slots.get_mut(&named(place).path).unwrap();
            slot.status = PatchStatus::Empty;
        }
        assert!(state.next_jobs(&(40..60), false).is_empty());
        assert_eq!(state.next_jobs(&(40..60), true).len(), 3);
    }
}
