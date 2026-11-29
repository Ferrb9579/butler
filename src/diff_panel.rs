//! Committed and working-tree review surface for a saved, registered project thread.
//! Scope changes invalidate in-flight work before making it visible.
use crate::diff_file_tree::{Entry as FileTreeEntry, RevealBridge, TreePanel};
use crate::diff_panel_lookup::{CommitLookup, Load, committed_target};
use crate::diff_panel_view::{self, DiffPalette};
use crate::diff_test_paths::is_test_or_mock;
use crate::empty_workspace::{INK, MUTED, PAGE, WHITE};
use crate::file_resize::{Bounds, Separator};
use crate::settings_icons::icon;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::{
    diff_metadata::DiffFileStat,
    diff_selection::{DiffSelection, DiffSelections},
    profile::Profile,
    review_index::WorktreeSummary,
    review_patch::{DiffLayout, parse_file_patch},
    threads::{Conversation, Workspace},
    workspace_branch::{
        CommitDiff, ReviewCommitList, WorkingReview, WorkingScope, commit_file_patch,
        review_commits, review_range, review_worktree_changes_with_whitespace,
        working_review_patch_with_whitespace,
    },
};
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

#[derive(Clone, Debug, Eq, PartialEq)]
struct PatchFile {
    path: Vec<u8>,
    previous: Option<Vec<u8>>,
    change: Option<butler::diff_metadata::ChangeType>,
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
}

type ReadWorktree =
    dyn Fn(&Path, WorkingScope, Option<&str>, bool) -> Option<WorkingReview> + Send + Sync;
type ReadWorkingPatch =
    dyn Fn(&Path, &str, &str, &[u8], Option<&[u8]>, bool) -> Option<Vec<u8>> + Send + Sync;
type ReadHistory = dyn Fn(&Path, Option<&str>) -> Option<ReviewCommitList> + Send + Sync;

#[derive(Clone)]
pub struct ReviewServices {
    pub worktree: Arc<ReadWorktree>,
    pub working_patch: Arc<ReadWorkingPatch>,
    pub history: Arc<ReadHistory>,
}
impl Default for ReviewServices {
    fn default() -> Self {
        Self {
            worktree: Arc::new(review_worktree_changes_with_whitespace),
            working_patch: Arc::new(working_review_patch_with_whitespace),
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
}

struct Lookup<Key, Value> {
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
                    state.result = Query::Done(result.ok().flatten().map(Rc::new));
                }
                drop(state);
                next.revision.set(next.revision.get().wrapping_add(1));
            });
        }
        state.result.clone()
    }
}

const PATCH_PARALLELISM: usize = 3;
const PATCH_CACHE_BYTES: usize = 16 * 1024 * 1024;
const OPEN_DIFF_ROW_BUDGET: usize = 6_000;

#[derive(Clone)]
struct PatchQueue {
    revision: Signal<u64>,
    state: Rc<RefCell<PatchQueueState>>,
}
#[derive(Default)]
struct PatchQueueState {
    source: Option<PatchSource>,
    tickets: u64,
    reading: usize,
    slots: BTreeMap<Vec<u8>, PatchSlot>,
}
struct PatchSlot {
    file: PatchFile,
    ticket: u64,
    status: PatchStatus,
}
#[derive(Clone)]
enum PatchStatus {
    Waiting,
    Reading,
    Ready(Option<Rc<Vec<u8>>>),
    CacheLimit(usize),
}
impl PatchQueueState {
    fn retained_bytes(&self) -> usize {
        self.slots
            .values()
            .filter_map(|slot| match &slot.status {
                PatchStatus::Ready(Some(bytes)) => Some(bytes.len()),
                _ => None,
            })
            .sum()
    }

    fn finish(&mut self, path: &[u8], ticket: u64, bytes: Option<Vec<u8>>) {
        self.reading = self.reading.saturating_sub(1);
        let occupied = self.retained_bytes();
        if let Some(slot) = self.slots.get_mut(path)
            && slot.ticket == ticket
        {
            slot.status = if bytes
                .as_ref()
                .is_some_and(|value| occupied.saturating_add(value.len()) > PATCH_CACHE_BYTES)
            {
                PatchStatus::CacheLimit(bytes.as_ref().map_or(0, Vec::len))
            } else {
                PatchStatus::Ready(bytes.map(Rc::new))
            };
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
    fn poll(
        &self,
        cx: &BuildContext,
        source: Option<PatchSource>,
        files: &[PatchFile],
        expanded: &BTreeSet<Vec<u8>>,
        services: &ReviewServices,
    ) -> BTreeMap<Vec<u8>, PatchStatus> {
        self.revision.get();
        let mut state = self.state.borrow_mut();
        if state.source != source {
            state.slots.clear();
            state.source = source.clone();
        }
        let Some(source) = source else {
            return BTreeMap::new();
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
        for file in files
            .iter()
            .filter(|file| wanted.contains_key(file.path.as_slice()))
        {
            if !state.slots.contains_key(&file.path) {
                state.tickets = state.tickets.wrapping_add(1);
                let ticket = state.tickets;
                state.slots.insert(
                    file.path.clone(),
                    PatchSlot {
                        file: file.clone(),
                        ticket,
                        status: PatchStatus::Waiting,
                    },
                );
            }
        }
        let occupied = state.retained_bytes();
        for slot in state.slots.values_mut() {
            if let PatchStatus::CacheLimit(size) = slot.status
                && occupied.saturating_add(size) <= PATCH_CACHE_BYTES
            {
                slot.status = PatchStatus::Waiting;
            }
        }
        let room = PATCH_PARALLELISM.saturating_sub(state.reading);
        let mut jobs = Vec::new();
        for file in files {
            if jobs.len() == room {
                break;
            }
            if let Some(slot) = state.slots.get_mut(&file.path)
                && matches!(slot.status, PatchStatus::Waiting)
            {
                slot.status = PatchStatus::Reading;
                jobs.push((slot.ticket, file.clone()));
            }
        }
        state.reading += jobs.len();
        let visible = state
            .slots
            .iter()
            .map(|(path, slot)| (path.clone(), slot.status.clone()))
            .collect();
        drop(state);
        for (ticket, file) in jobs {
            let path = file.path.clone();
            let input = source.clone();
            let queue = self.clone();
            let services = services.clone();
            let _ = cx.spawn_blocking(
                move || input.read(&file, &services),
                move |result, _| {
                    queue
                        .state
                        .borrow_mut()
                        .finish(&path, ticket, result.ok().flatten());
                    queue
                        .revision
                        .update(|revision| *revision = revision.wrapping_add(1));
                },
            );
        }
        visible
    }
}

#[derive(Clone)]
pub struct Pane {
    profile: Option<Profile>,
    owner: Signal<Option<Owner>>,
    selection: Signal<DiffSelections>,
    layout: Signal<DiffLayout>,
    wrap: Signal<bool>,
    ignore_whitespace: Signal<bool>,
    hide_test_files: Signal<bool>,
    select_commit: Signal<bool>,
    expanded: Signal<BTreeSet<Vec<u8>>>,
    request: Signal<u64>,
    history: Lookup<HistoryKey, ReviewCommitList>,
    metadata: CommitLookup,
    patches: PatchQueue,
    worktree: Lookup<WorktreeKey, WorkingReview>,
    scopes: MenuController,
    commit_scopes: MenuController,
    copies: diff_panel_view::PathCopy,
    services: ReviewServices,
    file_tree: TreePanel,
    tree_width: Signal<Option<f32>>,
    tree_resize: Separator<()>,
}

impl Pane {
    pub fn new(
        profile: Option<Profile>,
        clipboard: crate::thread_details::ClipboardWriter,
    ) -> Self {
        let selection = profile
            .as_ref()
            .and_then(|p| p.diff_selections().ok())
            .unwrap_or_default();
        let layout = profile
            .as_ref()
            .and_then(|p| p.diff_layout().ok())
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
        Self {
            profile,
            selection: Signal::new(selection),
            layout: Signal::new(layout),
            wrap: Signal::new(true),
            ignore_whitespace: Signal::new(false),
            hide_test_files: Signal::new(hide_test_files),
            owner: Signal::new(None),
            select_commit: Signal::new(false),
            expanded: Signal::new(BTreeSet::new()),
            request: Signal::new(0),
            history: Lookup::default(),
            metadata: CommitLookup::default(),
            patches: PatchQueue::default(),
            worktree: Lookup::default(),
            scopes: MenuController::new(),
            commit_scopes: MenuController::new(),
            copies: diff_panel_view::PathCopy::new(clipboard),
            services: ReviewServices::default(),
            file_tree: TreePanel::new(tree_shown),
            tree_width: Signal::new(tree_width),
            tree_resize: Separator::new(),
        }
    }

    #[cfg(test)]
    pub fn with_test_services(mut self, services: ReviewServices) -> Self {
        self.services = services;
        self
    }

    fn layout_controls(&self) -> Widget {
        let selected = self.layout.get();
        let choice = |next, name, glyph| {
            let pane = self.clone();
            let active = selected == next;
            Widget::from(
                Button::with_child(name, icon(glyph, 14.0, if active { INK } else { MUTED }))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(36.0, 24.0))
                            .padding(EdgeInsets::ZERO)
                            .border_radius(6.0)
                            .background(if active { WHITE } else { Color::TRANSPARENT }),
                    )
                    .on_click(move || {
                        if let Some(profile) = &pane.profile
                            && let Err(error) = profile.save_diff_layout(next)
                        {
                            eprintln!("Could not save diff layout: {error}");
                        }
                        pane.layout.set(next);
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
                    .color(Color::rgba(212, 212, 216, 102))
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

    fn select_working_scope(&self, thread: Uuid, scope: WorkingScope) {
        self.copies.reset();
        self.file_tree.reset_selection();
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
        self.expanded.set(BTreeSet::new());
        self.select_commit.set(false);
        self.request.set(self.request.get().wrapping_add(1));
    }

    fn scope_switcher(
        &self,
        thread: Uuid,
        title: &str,
        selected: &DiffSelection,
        history: Query<ReviewCommitList>,
        pane_width: f32,
    ) -> Widget {
        let menu = self.scopes.clone();
        let label = format!("Diff scope: {title}");
        let text_style = crate::typography::interface()
            .font_size(12.0)
            .font_weight(FontWeight::W500)
            .line_height_absolute(16.0)
            .color(Color::rgba(39, 39, 42, 255));
        let text_width = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(title).style(text_style.clone()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or_default()
        .ceil();
        // T3's 7px padding, 1px border and 4px gap include the icon's
        // -2px margins on both sides. Reserve the resulting 30px plus
        // one device-scale unit for intrinsic glyph rounding.
        let width = (text_width + 31.0).clamp(52.0, (pane_width - 265.0).clamp(72.0, 238.0));
        let control = Button::with_child(
            label,
            Row::new([
                Expanded::new(
                    Text::new(title)
                        .style(text_style)
                        .soft_wrap(false)
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis),
                )
                .into(),
                icon(
                    "chevron-down",
                    14.0,
                    Color::rgba(MUTED.red, MUTED.green, MUTED.blue, 179),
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
                .background(Color::rgba(250, 250, 250, 255))
                .padding(EdgeInsets::only(7.0, 0.0, 5.0, 0.0))
                .border_radius(8.0)
                .alignment(Alignment::CENTER_LEFT),
        )
        .on_click(move || {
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
            Color::rgba(244, 244, 245, 255)
        } else {
            Color::TRANSPARENT
        };
        let child = Button::with_child(
            "Commits",
            Row::new([
                Expanded::new(scope_menu_text("Commits")).into(),
                icon("chevron-right", 16.0, MUTED),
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
                                .style(crate::typography::interface().font_size(12.0).color(MUTED))
                                .into(),
                                Text::new(&sha[..7])
                                    .style(
                                        TextStyle::new()
                                            .font_family("Liberation Mono")
                                            .fallback_family(FontFamily::Monospace)
                                            .font_size(12.0)
                                            .color(MUTED),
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
        self.scopes.close();
        self.file_tree.reset_selection();
        let mut scope = self.selection.get();
        scope.select_commit(thread, sha.to_owned());
        if let Some(profile) = &self.profile
            && let Err(error) = profile.save_diff_selections(&scope)
        {
            eprintln!("Could not save diff selection: {error}");
        }
        self.copies.reset();
        self.selection.set(scope);
        self.expanded.set(BTreeSet::new());
    }

    pub fn open(&self, thread: Uuid, root: PathBuf) {
        self.copies.reset();
        self.file_tree.reset_selection();
        self.select_commit.set(false);
        self.expanded.set(BTreeSet::new());
        self.owner.set(Some(Owner { thread, root }));
        self.request.set(self.request.get().wrapping_add(1));
    }

    pub fn close(&self) {
        self.tree_resize.cancel();
        self.copies.reset();
        self.file_tree.reset_selection();
        self.scopes.close();
        self.owner.set(None);
        self.select_commit.set(false);
        self.expanded.set(BTreeSet::new());
    }

    pub fn tree_bridge(&self) -> RevealBridge {
        self.file_tree.bridge()
    }

    pub fn widget(
        &self,
        cx: &BuildContext,
        thread: Option<&Conversation>,
        root: Option<&Path>,
        width: f32,
        workspace_revision: u64,
        open_path: Rc<dyn Fn(&[u8])>,
    ) -> Option<Widget> {
        let owner = self.owner.get().filter(|owner| {
            root == Some(owner.root.as_path())
                && thread.is_some_and(|scope| {
                    scope.id == owner.thread
                        && scope.workspace == Workspace::Local(owner.root.clone())
                })
        });
        let options = self.selection.get();
        let request = self.request.get();
        let ignore_whitespace = self.ignore_whitespace.get();
        let hide_test_files = self.hide_test_files.get();
        let scope = owner
            .as_ref()
            .map(|owner| options.selected(owner.thread))
            .unwrap_or_default();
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
        let expanded = self.expanded.get();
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
        let (source, patch_files) = match (&owner, &meta, &worktree) {
            (Some(owner), Load::Ready(commit), _) => (
                Some(PatchSource::Commit {
                    owner: owner.clone(),
                    request,
                    diff: (**commit).clone(),
                    ignore_whitespace,
                }),
                commit
                    .files()
                    .ok()
                    .filter(|items| items.len() <= 2_500)
                    .unwrap_or_default()
                    .iter()
                    .map(|file| PatchFile {
                        path: file.path.to_vec(),
                        previous: None,
                        change: file.change,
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
                    .map(|file| PatchFile {
                        path: file.path.clone(),
                        previous: file.previous_path.clone(),
                        change: Some(file.change),
                    })
                    .collect(),
            ),
            _ => (None, Vec::new()),
        };
        let patches = self
            .patches
            .poll(cx, source, &patch_files, &expanded, &self.services);
        let owner = owner?;
        let test_paths: BTreeSet<_> = patch_files
            .iter()
            .filter(|file| is_test_or_mock(&file.path))
            .map(|file| file.path.as_slice())
            .collect();
        let hidden = |path: &[u8]| hide_test_files && test_paths.contains(path);
        self.copies.observe(cx);
        let close = self.clone();
        let close_button = Button::with_child("Close diff", icon("x", 14.0, MUTED))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || close.close());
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
                    .color(Color::rgba(244, 244, 245, 255))
                    .border_radius(BorderRadius::circular(6.0)),
            )
            .child(
                Row::new([
                    icon("file-diff", 14.0, INK),
                    crate::empty_workspace::label("Diff", 12.0, FontWeight::W500, INK),
                ])
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let tabs = Container::new()
            .height(40.0)
            .color(PAGE)
            .padding(EdgeInsets::only(8.0, 0.0, 8.0, 0.0))
            .child(
                Row::new([
                    Widget::from(tab),
                    Expanded::new(SizedBox::shrink()).into(),
                    close_button.into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let short_sha = match &meta {
            Load::Ready(diff) => diff.head().get(..7),
            _ => None,
        };
        let mono = |value: &str, color| {
            Widget::from(
                Text::new(value).max_lines(Some(1)).style(
                    TextStyle::new()
                        .font_family("Liberation Mono")
                        .fallback_family(FontFamily::Monospace)
                        .font_size(11.0)
                        .color(color),
                ),
            )
        };
        let scope_title = self.scope_switcher(owner.thread, title, &scope, history, width);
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
        let mut controls = vec![scope_title];
        if let Some(sha) = short_sha {
            controls.push(mono(sha, MUTED));
        }
        controls.push(Expanded::new(SizedBox::shrink()).into());
        if let Some((added, removed)) = totals {
            controls.push(mono(&format!("+{added}"), Color::rgba(4, 120, 87, 255)));
            controls.push(mono(&format!("-{removed}"), Color::rgba(185, 28, 28, 255)));
        }
        let refresh = self.clone();
        controls.push(
            Button::with_child("Refresh diff", icon("refresh-cw", 14.0, MUTED))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(26.0, 26.0))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || {
                    refresh.request.set(refresh.request.get().wrapping_add(1));
                })
                .into(),
        );
        if !patch_files.is_empty() {
            let expansion = self.expanded.clone();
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
                Button::with_child(label, icon(glyph, 14.0, MUTED))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(28.0, 28.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .on_click(move || {
                        expansion.update(|paths| {
                            if candidates.iter().all(|path| !paths.contains(path)) {
                                paths.extend(candidates.iter().cloned());
                            } else {
                                paths.retain(|path| !candidates.contains(path));
                            }
                        });
                    })
                    .into(),
            );
        }
        controls.push(self.layout_controls());
        let wrapped = self.wrap.get();
        let wrap = self.wrap.clone();
        let wrap_label = if wrapped {
            "Disable diff line wrapping"
        } else {
            "Enable diff line wrapping"
        };
        let wrap_control = Button::with_child(wrap_label, icon("text-wrap", 14.0, MUTED))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if wrapped {
                        Color::rgba(244, 244, 245, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                wrap.set(!wrap.get());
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
        let whitespace_control = Button::with_child(whitespace_label, icon("pilcrow", 14.0, MUTED))
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .fixed_size(Size::new(28.0, 28.0))
                    .padding(EdgeInsets::ZERO)
                    .background(if ignore_whitespace {
                        Color::rgba(244, 244, 245, 255)
                    } else {
                        Color::TRANSPARENT
                    }),
            )
            .on_click(move || {
                whitespace.set(!whitespace.get());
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
            let filter =
                Button::with_child("Hide test files", icon("flask-conical-off", 14.0, MUTED))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(28.0, 28.0))
                            .padding(EdgeInsets::ZERO)
                            .background(if hide_test_files {
                                Color::rgba(244, 244, 245, 255)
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
                incular::widgets::RawTooltip::new(label, filter)
                    .prefer_below(false)
                    .vertical_offset(4.0)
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
            let action = Button::with_child(tree_label, icon("folder-tree", 14.0, MUTED))
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(28.0, 28.0))
                        .padding(EdgeInsets::ZERO)
                        .background(if file_tree_shown {
                            Color::rgba(244, 244, 245, 255)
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
        let header = Container::new()
            .height(28.0)
            .color(PAGE)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .child(
                Row::new(controls)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let content = match meta {
            Load::Hidden => match worktree {
                Query::Loading => message("Loading changes…"),
                Query::Done(Some(review)) => {
                    self.working_files(&review, &expanded, &patches, open_path, &hidden)
                }
                Query::Done(None) => message("Could not read this working tree."),
                Query::Hidden => message("This diff scope is not available yet."),
            },
            Load::Waiting => message("Loading commit…"),
            Load::Unavailable => message("Could not read this commit."),
            Load::Ready(diff) => {
                self.committed_files(&diff, &expanded, &patches, open_path, &hidden)
            }
        };
        let content: Widget = SingleChildScrollView::new(content).into();
        let content = if file_tree_shown && !patch_files.is_empty() {
            let entries: Vec<_> = patch_files
                .iter()
                .filter(|file| !hidden(&file.path))
                .map(|file| FileTreeEntry {
                    path: file.path.clone(),
                    change: file.change,
                })
                .collect();
            let expanded = self.expanded.clone();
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
                    expanded.update(|paths| {
                        paths.insert(path.to_vec());
                    });
                }),
            );
            let columns = Row::new([
                Widget::from(Expanded::new(content)),
                Container::new()
                    .width(1.0)
                    .color(Color::rgba(228, 228, 231, 255))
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
            Container::new()
                .width(width)
                .color(PAGE)
                .child(
                    Column::new(vec![
                        Widget::from(tabs),
                        Widget::from(header),
                        Container::new().height(12.0).color(PAGE).into(),
                        Expanded::new(content).into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into(),
        )
    }

    fn committed_files(
        &self,
        diff: &CommitDiff,
        expanded: &BTreeSet<Vec<u8>>,
        patches: &BTreeMap<Vec<u8>, PatchStatus>,
        open: Rc<dyn Fn(&[u8])>,
        hidden: &impl Fn(&[u8]) -> bool,
    ) -> Widget {
        let Ok(files) = diff.files() else {
            return message("Could not read complete diff statistics.");
        };
        if files.is_empty() {
            return message("No net changes in this selection.");
        }
        // The initial pane paints one bounded patch at a time. Keep the
        // totals truthful when a file list is too large to mount.
        if files.len() > 2_500 {
            return message(&format!(
                "{} files changed. This preview exceeds the file display limit.",
                files.len()
            ));
        }
        let layout = self.layout.get();
        let wrap = self.wrap.get();
        let mut budget = OPEN_DIFF_ROW_BUDGET;
        let mut rows = Vec::new();
        for file in files.into_iter().filter(|file| !hidden(file.path)) {
            let is_expanded = expanded.contains(file.path);
            let path = file.path.to_vec();
            let toggle = self.expanded.clone();
            let selected = path.clone();
            let on_open = open.clone();
            rows.push(
                diff_panel_view::file_header(
                    &file,
                    is_expanded,
                    move || {
                        toggle.update(|paths| {
                            if !paths.remove(&selected) {
                                paths.insert(selected.clone());
                            }
                        });
                    },
                    move || on_open(&path),
                    Some(&self.copies),
                )
                .with_key(self.file_tree.key_for(file.path)),
            );
            if is_expanded {
                Self::render_patch_status(
                    patches.get(file.path),
                    layout,
                    wrap,
                    &mut budget,
                    &mut rows,
                );
            }
        }
        Column::new(rows)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }

    fn working_files(
        &self,
        review: &WorkingReview,
        expanded: &BTreeSet<Vec<u8>>,
        patches: &BTreeMap<Vec<u8>, PatchStatus>,
        open: Rc<dyn Fn(&[u8])>,
        hidden: &impl Fn(&[u8]) -> bool,
    ) -> Widget {
        let mut rows = Vec::new();
        if review.omitted != 0 {
            rows.push(message(&format!(
                "{} paths could not be reviewed. The changes shown are incomplete.",
                review.omitted
            )));
        }
        if review.files.is_empty() && rows.is_empty() {
            return message("No net changes in this selection.");
        }
        let layout = self.layout.get();
        let wrap = self.wrap.get();
        let mut budget = OPEN_DIFF_ROW_BUDGET;
        for row in review.files.iter().filter(|row| !hidden(&row.path)) {
            let path = row.path.clone();
            let (additions, deletions) = match row.summary {
                WorktreeSummary::Text { added, removed } => (added as u64, removed as u64),
                _ => (0, 0),
            };
            let file = DiffFileStat {
                path: &row.path,
                previous_path: row.previous_path.as_deref(),
                change: Some(row.change),
                additions,
                deletions,
                binary: row.summary == WorktreeSummary::Binary,
            };
            let is_open = expanded.contains(&row.path);
            let selected = path.clone();
            let expand = self.expanded.clone();
            let open = open.clone();
            rows.push(
                diff_panel_view::file_header(
                    &file,
                    is_open,
                    move || {
                        expand.update(|paths| {
                            if !paths.remove(&selected) {
                                paths.insert(selected.clone());
                            }
                        });
                    },
                    move || open(&path),
                    Some(&self.copies),
                )
                .with_key(self.file_tree.key_for(file.path)),
            );
            if is_open {
                Self::render_patch_status(
                    patches.get(file.path),
                    layout,
                    wrap,
                    &mut budget,
                    &mut rows,
                );
            }
        }
        Column::new(rows)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }

    fn render_patch_status(
        status: Option<&PatchStatus>,
        layout: DiffLayout,
        wrap: bool,
        budget: &mut usize,
        rows: &mut Vec<Widget>,
    ) {
        match status {
            Some(PatchStatus::Ready(patch)) => Self::render_patch(
                patch.as_deref().map(Vec::as_slice),
                layout,
                wrap,
                budget,
                rows,
            ),
            Some(PatchStatus::CacheLimit(_)) => {
                rows.push(message("This patch exceeds the open-diff memory limit."))
            }
            _ => rows.push(message("Loading diff…")),
        }
    }

    fn render_patch(
        patch: Option<&[u8]>,
        layout: DiffLayout,
        wrap: bool,
        budget: &mut usize,
        rows: &mut Vec<Widget>,
    ) {
        match patch {
            Some([]) => rows.push(message("No patch available for this selection.")),
            Some(bytes) => match parse_file_patch(bytes) {
                Ok(patch) if patch.binary => rows.push(message("Binary file changed.")),
                Ok(patch)
                    if patch
                        .hunks
                        .iter()
                        .map(|hunk| hunk.lines.len())
                        .sum::<usize>()
                        > 2_500 =>
                {
                    rows.push(message("This patch exceeds the line display limit."));
                }
                Ok(patch) => {
                    let lines: usize = patch
                        .hunks
                        .iter()
                        .flat_map(|hunk| &hunk.lines)
                        .map(|line| 1 + usize::from(line.no_newline_at_end))
                        .sum();
                    if lines > *budget {
                        rows.push(message(
                            "Collapse another file to show this many diff lines.",
                        ));
                        return;
                    }
                    *budget -= lines;
                    if let Some(mode) = patch.mode_change {
                        rows.push(message(&format!("{:06o} → {:06o}", mode.old, mode.new)));
                    }
                    let max_line = patch
                        .hunks
                        .iter()
                        .map(|h| {
                            h.old_start
                                .saturating_add(h.old_count.saturating_sub(1))
                                .max(h.new_start.saturating_add(h.new_count.saturating_sub(1)))
                        })
                        .max()
                        .unwrap_or(1);
                    if !wrap && !patch.hunks.is_empty() {
                        rows.push(diff_panel_view::unwrapped_patch(
                            &patch.hunks,
                            layout,
                            max_line.max(1).ilog10() + 1,
                            DiffPalette::LIGHT,
                        ));
                        return;
                    }
                    for hunk in &patch.hunks {
                        let draw = match layout {
                            DiffLayout::Stacked => diff_panel_view::stacked_hunk,
                            DiffLayout::Split => diff_panel_view::split_hunk,
                        };
                        rows.push(draw(
                            hunk,
                            max_line.max(1).ilog10() + 1,
                            true,
                            DiffPalette::LIGHT,
                        ));
                    }
                }
                Err(_) => rows.push(message("Could not read this patch.")),
            },
            None => rows.push(message("Could not read this patch.")),
        }
    }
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
        .style(crate::typography::interface().font_size(14.0).color(INK))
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
            Color::rgba(24, 24, 27, 20)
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
            icon("chevron-right", 16.0, MUTED),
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
            .color(WHITE)
            .border(Border::new(1.0, Color::rgba(24, 24, 27, 26)))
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

fn message(text: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::symmetric(12.0, 8.0))
        .child(Text::new(text).style(crate::typography::interface().font_size(12.0).color(MUTED)))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn old_completion_cannot_replace_a_reopened_file_or_exceed_the_cache() {
        let path = b"same path".to_vec();
        let mut state = PatchQueueState {
            reading: 2,
            ..Default::default()
        };
        state.slots.insert(
            path.clone(),
            PatchSlot {
                file: PatchFile {
                    path: path.clone(),
                    previous: None,
                    change: None,
                },
                ticket: 2,
                status: PatchStatus::Reading,
            },
        );
        state.finish(&path, 1, Some(b"stale bytes".to_vec()));
        assert_eq!(state.reading, 1);
        assert!(matches!(state.slots[&path].status, PatchStatus::Reading));
        state.finish(&path, 2, Some(vec![0; PATCH_CACHE_BYTES + 1]));
        assert_eq!(state.reading, 0);
        assert_eq!(state.retained_bytes(), 0);
        assert!(matches!(
            state.slots[&path].status,
            PatchStatus::CacheLimit(_)
        ));
    }
}
