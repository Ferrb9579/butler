//! Local Archive settings, following T3 Code's ArchivedThreadsPanel and SettingsRow.
use crate::{
    settings_icons::icon,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant, destructive_color},
};
use butler::{
    git_actions::Runner,
    projects::{LocalProject, LocalProjects},
    threads::{ArchivedThread, ThreadStore, Workspace},
    worktrees,
};
use incular::{
    animation::scheduler::{FrameDeadlineHandle, schedule_frame_deadline},
    core::time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    image::ImageHandle,
    prelude::*,
    rendering::{ColorFilter, ImageFilter},
    runtime::BuildContext,
    widgets::{
        BackdropFilter, BlockSemantics, DecoratedBox, DecorationPosition, GestureDetector,
        HitTestBehavior, MenuController, RawMenuAnchor, RawTooltip, StackFit, TapRegion,
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    rc::Rc,
};

fn ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
fn muted_color() -> Color {
    crate::theme::rgba(113, 113, 123, 255)
}
fn border_color() -> Color {
    crate::theme::rgba(228, 228, 231, 153)
}
fn divider_color() -> Color {
    crate::theme::rgba(228, 228, 231, 128)
}
fn red_color() -> Color {
    crate::theme::rgba(231, 0, 11, 255)
}

#[derive(Clone, Eq, PartialEq)]
struct Group {
    workspace: Workspace,
    title: String,
    rows: Vec<ArchivedThread>,
}

#[derive(Clone, Default)]
struct Snapshot {
    projects: Vec<LocalProject>,
    groups: Vec<Group>,
    marks: BTreeMap<PathBuf, ImageHandle>,
}

impl Snapshot {
    fn remove_exact_row(&mut self, completed: &ArchivedThread) {
        for group in &mut self.groups {
            if group.workspace == completed.thread.workspace {
                group.rows.retain(|row| row != completed);
            }
        }
        self.groups.retain(|group| !group.rows.is_empty());
    }

    fn matching_groups<'a>(
        &'a self,
        project: Option<&'a std::path::Path>,
    ) -> impl Iterator<Item = &'a Group> {
        self.groups
            .iter()
            .filter(move |group| match (project, &group.workspace) {
                (None, _) => true,
                (Some(project), Workspace::Local(root)) => project == root,
                (Some(_), Workspace::Scratch) => false,
            })
    }

    fn scoped_groups(&self, project: Option<&std::path::Path>) -> Vec<Group> {
        self.matching_groups(project).cloned().collect()
    }
}

#[derive(Default)]
struct ViewState {
    snapshot: Snapshot,
    error: Option<String>,
    settled: Option<u64>,
    busy: Option<u64>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Disposition {
    Unarchive,
    Delete,
}

#[derive(Clone, Eq, PartialEq)]
struct Mutation {
    row: ArchivedThread,
    disposition: Disposition,
}

type Cleanup = Rc<dyn Fn(&std::path::Path) -> Option<Runner>>;

#[derive(Clone)]
pub struct Archive {
    store: Option<ThreadStore>,
    projects: Option<LocalProjects>,
    /// Git for a project whose unused worktrees go with their threads.
    cleanup: Rc<RefCell<Option<Cleanup>>>,
    state: Rc<RefCell<ViewState>>,
    clock: Rc<RefCell<Option<(u64, FrameDeadlineHandle)>>>,
    clock_revision: Signal<u64>,
    request: Signal<u64>,
    changed: Signal<u64>,
    action_error: Signal<Option<String>>,
    project: Signal<Option<PathBuf>>,
    keybinding_scope_request: Signal<u64>,
    keybinding_scope_started: Rc<Cell<Option<u64>>>,
    keybinding_scope_projects: Signal<Vec<LocalProject>>,
    local_only: Signal<bool>,
    project_menu: MenuSession,
    environment_menu: MenuSession,
    pending_delete: Signal<Option<ArchivedThread>>,
    delete_triggers: Rc<RefCell<BTreeMap<uuid::Uuid, FocusNode>>>,
    delete_return: Rc<RefCell<Option<ArchivedThread>>>,
    cancel_focus: Signal<FocusNode>,
    confirm_focus: Signal<FocusNode>,
    mutations: Signal<BTreeMap<uuid::Uuid, Mutation>>,
    workers: Rc<RefCell<BTreeSet<uuid::Uuid>>>,
}

impl Archive {
    pub fn clean_with(&self, cleanup: Cleanup) {
        *self.cleanup.borrow_mut() = Some(cleanup);
    }

    pub fn new(store: Option<ThreadStore>, projects: Option<LocalProjects>) -> Self {
        Self {
            store,
            projects,
            cleanup: Rc::default(),
            state: Rc::default(),
            clock: Rc::default(),
            clock_revision: Signal::new(0),
            request: Signal::new(0),
            changed: Signal::new(0),
            action_error: Signal::new(None),
            project: Signal::new(None),
            keybinding_scope_request: Signal::new(0),
            keybinding_scope_started: Rc::default(),
            keybinding_scope_projects: Signal::new(Vec::new()),
            local_only: Signal::new(false),
            project_menu: MenuSession::new(),
            environment_menu: MenuSession::new(),
            pending_delete: Signal::new(None),
            delete_triggers: Rc::default(),
            delete_return: Rc::default(),
            cancel_focus: Signal::new(FocusNode::new()),
            confirm_focus: Signal::new(FocusNode::new()),
            mutations: Signal::new(BTreeMap::new()),
            workers: Rc::default(),
        }
    }

    fn snapshot_groups(store: &ThreadStore, local: &[LocalProject]) -> io::Result<Vec<Group>> {
        let mut groups = local
            .iter()
            .map(|project| Group {
                title: project.title(),
                workspace: Workspace::Local(project.root.clone()),
                rows: Vec::new(),
            })
            .collect::<Vec<_>>();
        groups.push(Group {
            workspace: Workspace::Scratch,
            title: "No project".into(),
            rows: Vec::new(),
        });
        let allowed = groups
            .iter()
            .map(|group| group.workspace.clone())
            .collect::<Vec<_>>();
        for row in store.archived(&allowed)? {
            if let Some(group) = groups
                .iter_mut()
                .find(|group| group.workspace == row.thread.workspace)
            {
                group.rows.push(row);
            }
        }
        groups.retain(|group| !group.rows.is_empty());
        Ok(groups)
    }

    fn snapshot_with_marks(
        store: Option<ThreadStore>,
        projects: Option<LocalProjects>,
    ) -> io::Result<Snapshot> {
        let projects = projects
            .as_ref()
            .map(LocalProjects::list)
            .transpose()?
            .unwrap_or_default();
        let groups = store
            .as_ref()
            .map(|store| Self::snapshot_groups(store, &projects))
            .transpose()?
            .unwrap_or_default();
        let marks = groups
            .iter()
            .filter_map(|group| match &group.workspace {
                Workspace::Local(root) => {
                    crate::project_favicon::bitmap(root).map(|mark| (root.clone(), mark))
                }
                Workspace::Scratch => None,
            })
            .collect();
        Ok(Snapshot {
            projects,
            groups,
            marks,
        })
    }

    pub fn refresh(&self) {
        self.action_error.set(None);
        self.request.set(self.request.get().wrapping_add(1));
    }

    /// Keybindings uses the same Settings scope axes as Archive. Its
    /// project selector needs only the registry, not archived conversations.
    pub(crate) fn refresh_keybinding_scope(&self) {
        self.keybinding_scope_request
            .set(self.keybinding_scope_request.get().wrapping_add(1));
    }

    pub(crate) fn poll_keybinding_scope(&self, cx: &BuildContext) {
        let request = self.keybinding_scope_request.get();
        if self.keybinding_scope_started.replace(Some(request)) == Some(request) {
            return;
        }
        let registry = self.projects.clone();
        let owned = self.clone();
        cx.spawn_blocking(
            move || {
                registry
                    .as_ref()
                    .map(LocalProjects::list)
                    .transpose()
                    .map(Option::unwrap_or_default)
            },
            move |result, _| {
                if owned.keybinding_scope_request.get_untracked() == request
                    && let Ok(Ok(projects)) = result
                {
                    owned.keybinding_scope_projects.set(projects);
                }
            },
        );
    }

    pub(crate) fn keybinding_scope_header(&self, device: String, compact: bool) -> Widget {
        let source = self.clone();
        Builder::new(move |_| {
            let projects = source.keybinding_scope_projects.get();
            let selected = source.project.get();
            scope_header(
                &source,
                &projects,
                &BTreeMap::new(),
                selected.as_ref(),
                source.local_only.get(),
                &device,
                compact,
                if compact { 12.0 } else { 16.0 },
            )
        })
        .into()
    }

    pub fn pause_clock(&self) {
        self.clock.borrow_mut().take();
    }

    fn schedule_clock_at(&self, wall_ms: u64, raw_now: Instant) {
        self.clock_revision.get();
        let project = self.project.get();
        let state = self.state.borrow();
        let wake = state
            .snapshot
            .matching_groups(project.as_deref())
            .flat_map(|group| &group.rows)
            .flat_map(|row| [Some(row.archived_at_millis), row.created_at_millis])
            .flatten()
            .map(|time| next_relative_update(wall_ms, time))
            .min();
        drop(state);
        let mut clock = self.clock.borrow_mut();
        if clock.as_ref().map(|(target, _)| *target) == wake {
            return;
        }
        if let Some(target) = wake {
            let owner = Rc::downgrade(&self.clock);
            let revision = self.clock_revision.clone();
            let delay = Duration::from_millis(target.saturating_sub(wall_ms).max(1));
            *clock = Some((
                target,
                schedule_frame_deadline(raw_now + delay, move |_| {
                    if let Some(owner) = owner.upgrade() {
                        owner.borrow_mut().take();
                        revision.set(revision.get().wrapping_add(1));
                    }
                }),
            ));
        } else {
            clock.take();
        }
    }

    pub fn poll(&self, cx: &BuildContext) {
        self.changed.get();
        self.schedule_clock_at(wall_millis(), Instant::now());
        let request = self.request.get();
        let mut state = self.state.borrow_mut();
        let settled = state.settled == Some(request);
        // The owning app runtime outlives settings pages. Keep one worker
        // active and publish only if it still matches the current request.
        if !settled && state.busy.is_none() {
            let store = self.store.clone();
            let projects = self.projects.clone();
            let owned = self.clone();
            state.busy = Some(request);
            let _ = cx.spawn_blocking(
                move || Self::snapshot_with_marks(store, projects),
                move |result, _| {
                    let mut state = owned.state.borrow_mut();
                    if state.busy == Some(request) {
                        state.busy = None;
                    }
                    if owned.request.get() == request {
                        let result = result
                            .map_err(|_| "Could not read local archive.".into())
                            .and_then(|result| result.map_err(|error| error.to_string()));
                        match result {
                            Ok(snapshot) => {
                                state.snapshot = snapshot;
                                state.error = None;
                            }
                            Err(error) => {
                                state.snapshot = Snapshot::default();
                                state.error = Some(error);
                            }
                        }
                        state.settled = Some(request);
                    }
                    drop(state);
                    owned.changed.set(owned.changed.get().wrapping_add(1));
                },
            );
        }
    }

    pub fn dismiss_delete(&self) {
        self.delete_return.borrow_mut().take();
        if self.pending_delete.get().is_some() {
            self.pending_delete.set(None);
        }
    }

    /// Delete a thread that was just archived, with its unused worktree.
    pub fn delete(&self, id: uuid::Uuid, workspace: &Workspace) -> io::Result<()> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| io::Error::other("No local profile."))?;
        let row = store
            .archived(std::slice::from_ref(workspace))?
            .into_iter()
            .find(|row| row.thread.summary.id == id)
            .ok_or_else(|| io::Error::other("Thread is no longer available."))?;
        self.enqueue(row, Disposition::Delete);
        Ok(())
    }

    fn cancel_delete(&self) {
        let Some(row) = self.pending_delete.get() else {
            return;
        };
        self.delete_return.replace(Some(row));
        self.pending_delete.set(None);
    }

    fn ask_delete(&self, thread: ArchivedThread) {
        if self.pending_delete.get().is_none() && !self.row_pending(thread.thread.summary.id) {
            self.delete_return.borrow_mut().take();
            self.action_error.set(None);
            let cancel = FocusNode::new();
            cancel.set_debug_label(Some("archive-cancel".into()));
            // Initial focus belongs to Cancel even when a pointer invocation
            // leaves the previously active surface without a focus owner.
            cancel.request_focus();
            let confirm = FocusNode::new();
            confirm.set_debug_label(Some("archive-confirm".into()));
            self.cancel_focus.set(cancel);
            self.confirm_focus.set(confirm);
            self.pending_delete.set(Some(thread));
        }
    }

    fn confirm_delete(&self, expected: &ArchivedThread) {
        if self.pending_delete.get().as_ref() != Some(expected) {
            return;
        }
        self.dismiss_delete();
        self.enqueue(expected.clone(), Disposition::Delete);
    }

    fn row_pending(&self, id: uuid::Uuid) -> bool {
        self.mutations.get().contains_key(&id)
            || self
                .pending_delete
                .get()
                .is_some_and(|row| row.thread.summary.id == id)
    }

    fn enqueue(&self, row: ArchivedThread, disposition: Disposition) {
        let id = row.thread.summary.id;
        if self
            .pending_delete
            .get()
            .is_some_and(|row| row.thread.summary.id == id)
        {
            return;
        }
        let mut mutations = self.mutations.get();
        if let std::collections::btree_map::Entry::Vacant(entry) = mutations.entry(id) {
            self.action_error.set(None);
            entry.insert(Mutation { row, disposition });
            self.mutations.set(mutations);
        }
    }

    pub(crate) fn poll_mutations(
        &self,
        cx: &BuildContext,
        refresh_active_history: impl Fn(uuid::Uuid, &Workspace) + Clone + 'static,
    ) {
        for (id, mutation) in self.mutations.get() {
            if !self.workers.borrow_mut().insert(id) {
                continue;
            }
            let store = self.store.clone();
            let archive = self.clone();
            let refresh_history = refresh_active_history.clone();
            let workspace = mutation.row.thread.workspace.clone();
            let completed = mutation.row.clone();
            let git = match &workspace {
                Workspace::Local(root) if mutation.disposition == Disposition::Delete => self
                    .cleanup
                    .borrow()
                    .as_ref()
                    .and_then(|cleanup| cleanup(root)),
                _ => None,
            };
            let _ = cx.spawn_blocking(
                move || {
                    let store = store.ok_or_else(|| io::Error::other("No local profile."))?;
                    match mutation.disposition {
                        Disposition::Unarchive => store.restore_archived_snapshot(&mutation.row),
                        Disposition::Delete => {
                            let saved = store.load(mutation.row.thread.summary.id)?;
                            store.delete_archived_snapshot(&mutation.row)?;
                            if let Some((git, saved)) = git.zip(saved)
                                && let Some(path) = worktrees::unused(&store, &saved)?
                                // Git keeps a folder that has changes.
                                && let Err(error) = git.remove_worktree(&path, false)
                            {
                                eprintln!("Butler: kept the worktree: {error}");
                            }
                            Ok(())
                        }
                    }
                },
                move |reply, _| {
                    archive.workers.borrow_mut().remove(&id);
                    let verb = match mutation.disposition {
                        Disposition::Unarchive => "unarchive",
                        Disposition::Delete => "delete",
                    };
                    let result = reply
                        .map_err(|_| format!("Could not {verb} the archived thread."))
                        .and_then(|result| result.map_err(|error| error.to_string()));
                    if result.is_ok() {
                        archive
                            .state
                            .borrow_mut()
                            .snapshot
                            .remove_exact_row(&completed);
                    }
                    let mut pending = archive.mutations.get();
                    pending.remove(&id);
                    archive.mutations.set(pending);
                    archive.refresh();
                    match result {
                        Ok(()) if mutation.disposition == Disposition::Unarchive => {
                            refresh_history(id, &workspace)
                        }
                        Ok(()) => {}
                        Err(error) => {
                            archive
                                .action_error
                                .set(Some(format!("Failed to {verb} thread: {error}")));
                        }
                    }
                },
            );
        }
    }

    pub fn confirmation_overlay(&self, underneath: Widget) -> Widget {
        let Some(row) = self.pending_delete.get() else {
            return underneath;
        };
        let title = format!("Delete thread \"{}\"?", row.thread.summary.title);
        let dismiss = self.clone();
        let confirm = self.clone();
        destructive_confirmation_overlay(
            underneath,
            title,
            "This permanently clears conversation history for this thread.".into(),
            self.cancel_focus.get(),
            self.confirm_focus.get(),
            Rc::new(move || dismiss.cancel_delete()),
            Rc::new(move || confirm.confirm_delete(&row)),
        )
    }

    fn loaded(&self) -> (Snapshot, Option<String>, bool) {
        self.changed.get();
        let request = self.request.get();
        let state = self.state.borrow();
        if state.settled == Some(request) {
            (
                state.snapshot.clone(),
                state.error.clone().or_else(|| self.action_error.get()),
                false,
            )
        } else {
            (state.snapshot.clone(), None, true)
        }
    }

    fn delete_trigger(
        &self,
        row: &ArchivedThread,
        title: &str,
        enabled: bool,
        restore: bool,
        compact: bool,
    ) -> Widget {
        let id = row.thread.summary.id;
        let focus = self
            .delete_triggers
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| {
                let focus = FocusNode::new();
                focus.set_debug_label(Some(format!("archive-delete-{id}").into()));
                focus
            })
            .clone();
        if restore {
            // Wait for the actual row to reattach after the modal's focus
            // boundary is removed. A missing or replaced row has no target.
            let target = focus.clone();
            incular::animation::add_post_frame_callback(move |_| {
                if target.can_request_focus() {
                    target.request_focus();
                }
            });
        }
        let label = format!("Delete {title}");
        let (source, target) = (self.clone(), row.clone());
        let action = Rc::new(move || source.ask_delete(target.clone()));
        let click = action.clone();
        let child = Widget::from(
            Button::with_child(
                label.clone(),
                // destructive-outline uses light-mode --destructive-foreground,
                // which is Tailwind red-700, and an input-colored idle border.
                icon("trash-2", 14.0, crate::theme::rgba(193, 0, 7, 255)),
            )
            .enabled(enabled)
            .style(action_style(compact).variant(ButtonVariant::DestructiveOutline))
            .on_click(move || click()),
        )
        .exclude_semantics();
        let keyboard = action.clone();
        let control = Focus::new(child)
            .node(focus.clone())
            .can_request_focus(enabled)
            .descendants_are_focusable(false)
            .include_semantics(false)
            .on_key_event(move |node, event| {
                use incular::gestures::KeyEventResult;
                if node.has_primary_focus()
                    && event.state.is_down()
                    && !event.is_composing
                    && !event.repeat
                    && event.modifiers.is_empty()
                    && matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
                {
                    keyboard();
                    KeyEventResult::Handled
                } else {
                    KeyEventResult::Ignored
                }
            });
        let mut semantics = Semantics::new(control)
            .container(true)
            .button(true)
            .label(label)
            .enabled(enabled)
            .focusable(enabled);
        if enabled {
            semantics = semantics
                .on_tap(move || action())
                .on_focus(move || focus.request_focus());
        }
        semantics.into()
    }

    pub fn view(&self, device: String, compact: bool) -> Widget {
        let (snapshot, error, loading) = self.loaded();
        let project = self.project.get();
        let local_only = self.local_only.get();
        let mut pending = self.mutations.get().into_keys().collect::<BTreeSet<_>>();
        if let Some(row) = self.pending_delete.get() {
            pending.insert(row.thread.summary.id);
        }
        // The reference keeps snapshots it already has while an updated
        // result is waiting. Local successful writes remove only that version
        // before the follow-up read, not every visible row.
        let groups = snapshot.scoped_groups(project.as_deref());
        let ids = snapshot
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .map(|row| row.thread.summary.id)
            .collect::<BTreeSet<_>>();
        self.delete_triggers
            .borrow_mut()
            .retain(|id, _| ids.contains(id));
        let marks = snapshot.marks;
        let projects = snapshot.projects;
        self.clock_revision.get();
        let now = wall_millis();
        LayoutBuilder::new({
            let source = self.clone();
            move |_, constraints| {
                let width = constraints.max_width();
                // SettingsRow switches from a stacked group at 32rem of
                // available row content. Section headings share its inset.
                let pad = if width >= 600.0 { 16.0 } else { 12.0 };
                let header = scope_header(
                    &source,
                    &projects,
                    &marks,
                    project.as_ref(),
                    local_only,
                    &device,
                    compact,
                    if compact { 12.0 } else { 16.0 },
                );
                let mut sections = vec![header];
                if groups.is_empty() {
                    let title = if loading {
                        "Loading archived threads"
                    } else if error.is_some() {
                        "Could not load archived threads"
                    } else {
                        "No archived threads"
                    };
                    let default = if loading {
                        "Checking connected environments."
                    } else {
                        "Archived threads will appear here."
                    };
                    let description = error.as_deref().unwrap_or(default);
                    let glyph = if loading {
                        icon("loader-circle", 14.0, muted_color())
                            .animate()
                            .ms(1000)
                            .rotate(0.0, 1.0)
                            .repeat(AnimateRepeat::Loop)
                            .into()
                    } else {
                        icon("archive", 14.0, muted_color())
                    };
                    let heading = Row::new([
                        glyph,
                        text(title, 14.0, 20.0, FontWeight::W500, ink_color()),
                    ])
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center);
                    sections.push(section(
                        "Archived threads",
                        None,
                        vec![row(heading.into(), description, None, width, pad)],
                        pad,
                    ));
                }
                if !groups.is_empty()
                    && let Some(error) = error.as_deref()
                {
                    sections.push(text(error, 13.0, 18.0, FontWeight::W400, red_color()));
                }
                let return_to = source.delete_return.borrow_mut().take();
                for group in &groups {
                    let mut rows = Vec::new();
                    for (index, thread) in group.rows.iter().enumerate() {
                        if index != 0 {
                            rows.push(Container::new().height(1.0).color(divider_color()).into());
                        }
                        let title = &thread.thread.summary.title;
                        let mut description =
                            format!("Archived {}", elapsed(now, thread.archived_at_millis));
                        if let Some(created) = thread.created_at_millis {
                            description.push_str(&format!(" · Created {}", elapsed(now, created)));
                        }
                        let restore_label = format!("Unarchive {title}");
                        let archived = thread.clone();
                        let archive = source.clone();
                        let enabled = !pending.contains(&thread.thread.summary.id);
                        let restore =
                            Button::with_child(restore_label, icon("archive-x", 14.0, ink_color()))
                                .enabled(enabled)
                                .style(action_style(compact))
                                .on_click(move || {
                                    archive.enqueue(archived.clone(), Disposition::Unarchive)
                                });
                        let delete = source.delete_trigger(
                            thread,
                            title,
                            enabled,
                            return_to.as_ref() == Some(thread),
                            compact,
                        );
                        let controls = Row::new([
                            Widget::from(RawTooltip::new("Unarchive", restore)),
                            RawTooltip::new("Delete", delete).into(),
                        ])
                        .spacing(8.0)
                        .main_axis_size(MainAxisSize::Min);
                        rows.push(row(
                            text(title, 14.0, 20.0, FontWeight::W500, ink_color()),
                            &description,
                            Some(controls.into()),
                            width,
                            pad,
                        ));
                    }
                    let mark = match &group.workspace {
                        Workspace::Local(root) => crate::project_icon_view::project_mark(
                            &group.title,
                            marks.get(root),
                            16.0,
                        ),
                        Workspace::Scratch => icon("folder", 16.0, muted_color()),
                    };
                    sections.push(section(&group.title, Some(mark), rows, pad));
                }
                Column::new(sections)
                    .spacing(32.0)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .main_axis_size(MainAxisSize::Min)
                    .into()
            }
        })
        .into()
    }
}

#[derive(Clone)]
struct MenuSession {
    controller: MenuController,
    trigger_focus: FocusNode,
    input: TextEditingController,
    query: Signal<String>,
    active: Signal<usize>,
    scroll: ScrollController,
    short_focus: Rc<RefCell<Option<ScopeMenuFocus>>>,
    popup_visible: Signal<bool>,
}

impl MenuSession {
    fn new() -> Self {
        Self {
            controller: MenuController::new(),
            trigger_focus: FocusNode::new(),
            input: TextEditingController::new(),
            query: Signal::new(String::new()),
            active: Signal::new(0),
            scroll: ScrollController::new(),
            short_focus: Rc::default(),
            popup_visible: Signal::new(false),
        }
    }

    fn short_menu_focus(
        &self,
        options: &[ScopeOption],
        searchable: bool,
    ) -> Option<ScopeMenuFocus> {
        let mut slot = self.short_focus.borrow_mut();
        if searchable {
            *slot = None;
            return None;
        }
        if !slot
            .as_ref()
            .is_some_and(|focus| focus.same_options(options))
        {
            *slot = Some(ScopeMenuFocus::new(options));
        }
        slot.clone()
    }

    fn clear_query(&self) {
        self.input.set_text("");
        self.query.set(String::new());
        self.active.set(0);
        self.scroll.jump_to(0.0);
    }
}

#[derive(Clone)]
struct ScopeOption {
    title: String,
    secondary: Option<String>,
    search_key: String,
    icon: Option<Widget>,
}

pub(crate) fn destructive_confirmation_overlay(
    underneath: Widget,
    copy: String,
    description: String,
    cancel_focus: FocusNode,
    confirm_focus: FocusNode,
    cancel: Rc<dyn Fn()>,
    confirm: Rc<dyn Fn()>,
) -> Widget {
    let cancel_ring = Signal::new(false);
    let confirm_ring = Signal::new(false);
    let dismiss = cancel.clone();
    let dialog = LayoutBuilder::new(move |_, viewport| {
        let narrow = viewport.max_width() < 640.0;
        let width = if narrow {
            viewport.max_width()
        } else {
            (viewport.max_width() - 32.0).clamp(0.0, 512.0)
        };
        let radius = if narrow { 0.0 } else { 16.0 };
        let button_size = if narrow { 16.0 } else { 14.0 };
        let button_line = if narrow { 24.0 } else { 20.0 };
        let button_height = if narrow { 36.0 } else { 32.0 };
        let heading_alignment = if narrow {
            TextAlign::Center
        } else {
            TextAlign::Start
        };
        let cancel_action = cancel.clone();
        let safe_key = cancel.clone();
        let confirm_action = confirm.clone();
        let confirm_by_key = confirm.clone();
        let cancel = Button::with_child(
            "Cancel",
            text(
                "Cancel",
                button_size,
                button_line,
                FontWeight::W500,
                ink_color(),
            ),
        )
        .style(
            ButtonStyle::new()
                .height(button_height)
                .padding(EdgeInsets::symmetric(11.0, 0.0)),
        )
        .on_click(move || cancel_action());
        // The reference gives initial focus to Cancel.
        let cancel_ring_state = cancel_ring.clone();
        let cancel = Focus::new(confirmation_focus_ring(
            cancel,
            cancel_ring.clone(),
            "cancel",
        ))
        .node(cancel_focus.clone())
        .on_focus_change(move |focused| {
            if cancel_ring_state.set(focused) {
                archive_focus_probe("focus", "cancel", focused);
            }
        })
        .autofocus(true)
        .descendants_are_focusable(false)
        .include_semantics(false)
        .on_key_event(move |node, event| {
            use incular::gestures::KeyEventResult;
            if node.has_primary_focus()
                && event.state.is_down()
                && !event.is_composing
                && !event.repeat
                && event.modifiers.is_empty()
                && matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
            {
                safe_key();
                KeyEventResult::Handled
            } else {
                KeyEventResult::Ignored
            }
        });
        let confirm = Button::with_child(
            "Confirm",
            text(
                "Confirm",
                button_size,
                button_line,
                FontWeight::W500,
                Color::WHITE,
            ),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Destructive)
                // Light mode --destructive maps to Tailwind red-500.
                .background(destructive_color())
                .height(button_height)
                .padding(EdgeInsets::symmetric(11.0, 0.0)),
        )
        .on_click(move || confirm_action());
        let confirm_ring_state = confirm_ring.clone();
        let confirm = Focus::new(confirmation_focus_ring(
            confirm,
            confirm_ring.clone(),
            "confirm",
        ))
        .node(confirm_focus.clone())
        .on_focus_change(move |focused| {
            if confirm_ring_state.set(focused) {
                archive_focus_probe("focus", "confirm", focused);
            }
        })
        .descendants_are_focusable(false)
        .include_semantics(false)
        .on_key_event(move |node, event| {
            use incular::gestures::KeyEventResult;
            if node.has_primary_focus()
                && event.state.is_down()
                && !event.is_composing
                && !event.repeat
                && event.modifiers.is_empty()
                && matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
            {
                confirm_by_key();
                KeyEventResult::Handled
            } else {
                KeyEventResult::Ignored
            }
        });
        let buttons: Widget = if narrow {
            Stack::new([
                Positioned::new(cancel)
                    .left(0.0)
                    .right(0.0)
                    .bottom(0.0)
                    .height(button_height),
                Positioned::new(confirm)
                    .left(0.0)
                    .right(0.0)
                    .top(0.0)
                    .height(button_height),
            ])
            .into()
        } else {
            Row::new([
                Spacer::new().into(),
                Widget::from(cancel),
                Widget::from(confirm),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into()
        };
        let footer_body = Container::new()
            .height(if narrow { 112.0 } else { 64.0 })
            .padding(EdgeInsets::symmetric(24.0, 16.0))
            .child(buttons);
        let footer = Container::new()
            .color(crate::theme::rgba(250, 250, 250, 184))
            .child(
                Column::new([
                    // AlertDialogFooter uses the full light --border, not
                    // the lower-contrast Archive group divider.
                    Widget::from(
                        SizedBox::new().height(1.0).child(
                            ColoredBox::empty(crate::theme::rgba(228, 228, 231, 255))
                                .is_anti_alias(false),
                        ),
                    ),
                    Widget::from(footer_body),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .main_axis_size(MainAxisSize::Min),
            );
        let header = Container::new()
            .padding(EdgeInsets::from_ltrb(
                24.0,
                24.0,
                24.0,
                if narrow { 16.0 } else { 24.0 },
            ))
            .child(
                Column::new([
                    styled_text(&copy, 20.0, 27.5, FontWeight::W600, ink_color())
                        .align(heading_alignment),
                    styled_text(&description, 14.0, 20.0, FontWeight::W400, muted_color())
                        .align(heading_alignment),
                ])
                .spacing(8.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            );
        // CSS dialog-glass fills its entire border box, including the
        // translucent pixels under the edge. The insets are inside the fill.
        let border_insets = if narrow {
            EdgeInsets::from_ltrb(0.0, 1.0, 0.0, 0.0)
        } else {
            EdgeInsets::all(1.0)
        };
        let glass = BackdropFilter::image_filter(
            ImageFilter::compose(
                ImageFilter::color(ColorFilter::saturation(1.14)),
                ImageFilter::blur(12.0, 12.0),
            ),
            Container::new()
                .color(crate::theme::rgba(252, 252, 252, 204))
                .padding(border_insets)
                .child(
                    Column::new([Widget::from(header), Widget::from(footer)])
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                ),
        )
        .expect("supported reference dialog effects");
        let edge = BorderSide::solid(crate::theme::rgba(24, 24, 27, 26), 1.0);
        let border = if narrow {
            // DIALOG_MOBILE_SHEET_CLASS drops the lateral and bottom borders.
            Border::only(edge, BorderSide::NONE, BorderSide::NONE, BorderSide::NONE)
        } else {
            Border::all(edge)
        };
        let content = Container::new().width(width).child(
            DecoratedBox::new(ClipRRect::new(radius, glass))
                .position(DecorationPosition::Foreground)
                .decoration(
                    BoxDecoration::new()
                        .border_radius(BorderRadius::circular(radius))
                        .border(border),
                ),
        );
        let surface: Widget = if narrow {
            content.into()
        } else {
            let shadow = Container::new().decoration(
                BoxDecoration::new()
                    .border_radius(BorderRadius::circular(radius))
                    .box_shadow([BoxShadow::new(
                        Color::rgba(0, 0, 0, 166),
                        Offset::new(0.0, 24.0),
                        css_shadow_blur_radius(64.0),
                        -24.0,
                    )]),
            );
            let shadow = ClipPath::new(Path::builder().build(), shadow)
                .custom_clipper(crate::ui::OutsideDialog);
            Stack::new([
                Widget::from(Positioned::fill(IgnorePointer::new(shadow))),
                Widget::from(content),
            ])
            .clip_behavior(incular::config::Clip::None)
            .into()
        };
        let focus =
            FocusScope::new(GestureDetector::new(surface).behavior(HitTestBehavior::Opaque))
                .widget_order()
                .include_semantics(false);
        let labelled = incular::widgets::Semantics::new(focus)
            .container(true)
            .explicit_child_nodes(true)
            .role(SemanticRole::AlertDialog)
            .label(copy.clone())
            .hint(description.clone());
        let scrim =
            GestureDetector::new(Container::new().color(crate::theme::rgba(252, 252, 252, 153)))
                .behavior(HitTestBehavior::Opaque);
        Stack::new([
            Widget::from(
                Focus::new(underneath.clone())
                    .can_request_focus(false)
                    .descendants_are_focusable(false)
                    .include_semantics(false),
            ),
            Widget::from(BackdropFilter::blur(4.0, scrim)),
            BlockSemantics::new(
                Container::new()
                    .alignment(if narrow {
                        Alignment::BOTTOM_CENTER
                    } else {
                        Alignment::CENTER
                    })
                    .child(labelled),
            )
            .into(),
        ])
        .fit(StackFit::Expand)
        .into()
    });
    KeyboardListener::new(dialog)
        .include_semantics(false)
        .on_key(move |event| {
            if event.state.is_down() && event.code == Code::Escape && !event.is_composing {
                dismiss();
                true
            } else {
                false
            }
        })
        .into()
}

fn archive_focus_probe(event: &str, action: &str, value: bool) {
    // CI's disposable Archive profile enables this trace. No titles,
    // IDs, paths, keyboard content or user data are recorded.
    if std::env::var_os("BUTLER_ARCHIVE_FOCUS_TRACE").as_deref() == Some("1".as_ref()) {
        eprintln!("archive-focus-probe {event} {action}={value}");
    }
}

/// The alert owns focus on the outer Focus nodes so its action order is fixed.
/// Paint the pinned button's ring without giving its inner action a second tab stop.
fn confirmation_focus_ring(button: Button, focused: Signal<bool>, action: &'static str) -> Widget {
    let overlay = Builder::new(move |_| {
        let visible = focused.get();
        archive_focus_probe("ring-build", action, visible);
        if !visible {
            return Container::new().into();
        }
        // button.tsx: 1px ring offset then a 2px inset ring, both inside the
        // existing 1px button border. No dimensions or text positions change.
        let stroke = |inset, radius, width, color| -> Widget {
            Positioned::fill(Padding::new(
                EdgeInsets::all(inset),
                Container::new().decoration(
                    BoxDecoration::new()
                        .border_radius(BorderRadius::circular(radius))
                        .border(Border::new(width, color)),
                ),
            ))
            .into()
        };
        Stack::new([
            stroke(1.0, 7.0, 1.0, crate::theme::rgba(252, 252, 252, 255)),
            stroke(2.0, 6.0, 2.0, crate::theme::rgba(27, 78, 216, 255)),
        ])
        .fit(StackFit::Expand)
        .into()
    });
    Stack::new([
        Widget::from(button),
        Positioned::fill(IgnorePointer::new(overlay)).into(),
    ])
    .fit(StackFit::Passthrough)
    .into()
}

fn scope_row(prefix: &str, trigger: Widget) -> Widget {
    Row::new([
        text(prefix, 14.0, 20.0, FontWeight::W400, muted_color()),
        trigger,
    ])
    .main_axis_size(MainAxisSize::Min)
    .spacing(6.0)
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}

#[allow(clippy::too_many_arguments)]
fn scope_header(
    archive: &Archive,
    projects: &[LocalProject],
    marks: &BTreeMap<PathBuf, ImageHandle>,
    selected_project: Option<&PathBuf>,
    local_only: bool,
    device: &str,
    compact: bool,
    inset: f32,
) -> Widget {
    let mut project_paths = vec![None];
    let mut projects_menu = vec![ScopeOption {
        title: "All projects".into(),
        secondary: None,
        search_key: String::new(),
        icon: None,
    }];
    let mut selected = selected_project.is_none().then_some(0);
    for project in projects {
        let title = project.title();
        let secondary = projects
            .iter()
            .any(|other| other.root != project.root && other.title() == title)
            .then(|| format!("{device} · {}", project.root.display()));
        if selected_project == Some(&project.root) {
            selected = Some(projects_menu.len());
        }
        project_paths.push(Some(project.root.clone()));
        projects_menu.push(ScopeOption {
            icon: Some(crate::project_icon_view::project_mark(
                &title,
                marks.get(&project.root),
                14.0,
            )),
            title,
            secondary,
            search_key: project.root.display().to_string(),
        });
    }
    let project_signal = archive.project.clone();
    let project_menu = scope_menu(
        archive.project_menu.clone(),
        "Project scope",
        "Unavailable project",
        "Search projects",
        projects_menu,
        selected,
        compact,
        Some(archive.environment_menu.trigger_focus.clone()),
        move |index| {
            if let Some(path) = project_paths.get(index) {
                project_signal.set(path.clone());
            }
        },
    );
    let env_signal = archive.local_only.clone();
    let env_menu = scope_menu(
        archive.environment_menu.clone(),
        "Environment scope",
        "Unavailable environment",
        "Search environments",
        vec![
            ScopeOption {
                title: "All environments".into(),
                secondary: None,
                search_key: String::new(),
                icon: Some(icon("layers", 14.0, muted_color())),
            },
            ScopeOption {
                title: device.into(),
                secondary: None,
                search_key: String::new(),
                icon: Some(icon("monitor", 14.0, muted_color())),
            },
        ],
        Some(usize::from(local_only)),
        compact,
        None,
        move |index| {
            env_signal.set(index == 1);
        },
    );
    // T3 SettingsScopeSentence: independent inline groups, gap-x-1.5, gap-y-1.
    Container::new()
        .padding(EdgeInsets::symmetric(inset, 0.0))
        .child(
            Wrap::new([
                scope_row("Applying settings for", project_menu),
                scope_row(if local_only { "on" } else { "across" }, env_menu),
            ])
            .spacing(6.0)
            .run_spacing(4.0),
        )
        .into()
}

/// Base UI 1.9.0 MenuRoot uses a 500ms prefix window. Track it separately
/// from the checked scope and from the searchable selector's text field.
#[derive(Default)]
struct ScopeTypeahead {
    buffer: String,
    origin: Option<usize>,
    matched: Option<usize>,
    expires: Option<Instant>,
}

impl ScopeTypeahead {
    fn typing_at(&self, now: Instant) -> bool {
        !self.buffer.is_empty() && self.expires.is_some_and(|expires| now < expires)
    }

    fn offer(
        &mut self,
        options: &[String],
        active: Option<usize>,
        character: char,
        now: Instant,
    ) -> Option<usize> {
        if options.is_empty() {
            return None;
        }
        if !self.typing_at(now) {
            self.buffer.clear();
        }
        if self.buffer.is_empty() {
            self.origin = active;
        }
        // Base UI cycles a repeated initial unless any label begins with
        // two equal letters (in that case the two letters form a prefix).
        if self.buffer.chars().eq([character])
            && !options.iter().any(|label| {
                let mut letters = label.chars();
                matches!(
                    (letters.next(), letters.next()),
                    (Some(first), Some(second))
                        if first.to_lowercase().eq(second.to_lowercase())
                )
            })
        {
            self.buffer.clear();
            self.origin = self.matched;
        }
        self.buffer.push(character);
        self.expires = Some(now + Duration::from_millis(500));
        let prefix = self.buffer.to_lowercase();
        let start = self.origin.map_or(0, |index| (index + 1) % options.len());
        let found = (0..options.len())
            .map(|offset| (start + offset) % options.len())
            .find(|&index| options[index].to_lowercase().starts_with(&prefix));
        if found.is_some() {
            self.matched = found;
        } else if character != ' ' {
            self.buffer.clear();
        }
        found
    }
}

/// The short SettingsScopeSentence uses Base UI Menu, not Combobox. Keep
/// its actual focus on the menu (pointer) or the highlighted item (keyboard).
#[derive(Clone)]
struct ScopeMenuFocus {
    popup: FocusNode,
    rows: Rc<Vec<FocusNode>>,
    active: Signal<Option<usize>>,
    pointer: Rc<Cell<bool>>,
    labels: Rc<Vec<String>>,
    option_keys: Rc<Vec<String>>,
    typing: Rc<RefCell<ScopeTypeahead>>,
}

impl ScopeMenuFocus {
    fn new(options: &[ScopeOption]) -> Self {
        let named = |name: String| {
            let node = FocusNode::new();
            node.set_debug_label(Some(name.into()));
            node
        };
        Self {
            popup: named("scope-menu".into()),
            rows: Rc::new(
                (0..options.len())
                    .map(|index| named(format!("scope-menu-item-{index}")))
                    .collect(),
            ),
            active: Signal::new(None),
            pointer: Rc::new(Cell::new(false)),
            labels: Rc::new(options.iter().map(|option| option.title.clone()).collect()),
            option_keys: Rc::new(
                options
                    .iter()
                    .map(|option| option.search_key.clone())
                    .collect(),
            ),
            typing: Rc::default(),
        }
    }

    fn same_options(&self, options: &[ScopeOption]) -> bool {
        self.labels.len() == options.len()
            && self
                .labels
                .iter()
                .zip(self.option_keys.iter())
                .zip(options)
                .all(|((title, key), option)| title == &option.title && key == &option.search_key)
    }

    fn reset_typing(&self) {
        *self.typing.borrow_mut() = ScopeTypeahead::default();
    }

    fn type_character(&self, character: char, now: Instant) {
        let candidate =
            self.typing
                .borrow_mut()
                .offer(&self.labels, self.active.get(), character, now);
        if let Some(index) = candidate {
            self.pointer.set(false);
            self.request(Some(index));
        }
    }

    fn signal_pointer(&self, index: usize) {
        self.pointer.set(true);
        if self.active.get() != Some(index) {
            self.request(Some(index));
        }
    }

    fn release_pointer(&self, index: usize) {
        if self.pointer.get() && self.active.get() == Some(index) {
            self.request(None);
        }
    }

    fn request(&self, index: Option<usize>) {
        self.active.set(index);
        if let Some(row) = index.and_then(|index| self.rows.get(index)) {
            row.request_focus();
        } else {
            self.popup.request_focus();
        }
    }

    fn activation_index(&self, key: Code) -> Option<usize> {
        let last = self.rows.len().checked_sub(1)?;
        let active = self.active.get();
        match key {
            Code::ArrowDown => Some(active.filter(|i| *i < last).map_or(0, |i| i + 1)),
            Code::ArrowUp => Some(active.filter(|i| *i > 0).map_or(last, |i| i - 1)),
            Code::Home => Some(0),
            Code::End => Some(last),
            _ => None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scope_menu(
    session: MenuSession,
    axis: &'static str,
    unavailable: &'static str,
    search_label: &'static str,
    options: Vec<ScopeOption>,
    selected: Option<usize>,
    compact: bool,
    next_trigger: Option<FocusNode>,
    on_select: impl Fn(usize) + 'static,
) -> Widget {
    let current = selected.and_then(|index| options.get(index));
    let caption = current.map_or(unavailable, |option| option.title.as_str());
    let leading = current
        .filter(|_| selected != Some(0))
        .and_then(|option| option.icon.clone());
    let has_leading = leading.is_some();
    let mut items = Vec::new();
    items.extend(leading);
    items.push(text(
        caption,
        if compact { 16.0 } else { 14.0 },
        20.0,
        FontWeight::W500,
        ink_color(),
    ));
    items.push(icon(
        "chevron-down",
        14.0,
        crate::theme::rgba(113, 113, 123, 179),
    ));
    let searchable = options.len().saturating_sub(1) > 6;
    // Archive's relative time and refresh can rebuild the scope header
    // while a popup is open. Do not replace its focus state on such builds.
    let short = session.short_menu_focus(&options, searchable);
    let menu_id = format!("archive-scope:{axis}");
    let popup_id = menu_id.clone();
    let label = format!("{axis}: {caption}");
    let pointer_open = short.clone();
    let keyboard_open = short.clone();
    let accessible_open = short.clone();
    let reflect_open = session.popup_visible.clone();
    let reflect_close = session.popup_visible.clone();
    let opened = short.clone();
    let closed = short.clone();
    let toggle = session.controller.clone();
    let trigger_keys = session.controller.clone();
    let trigger_focus = session.trigger_focus.clone();
    let trigger = Button::with_child(
        label.clone(),
        // Button size sm has a 6 px gap, with a -2 px margin on each
        // side of descendant SVGs. Preserve the full 14 px source icon.
        Row::new(items)
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
    )
    .style(
        ButtonStyle::new()
            .height(if compact { 32.0 } else { 28.0 })
            .padding(EdgeInsets::from_ltrb(
                if has_leading { 7.0 } else { 9.0 },
                0.0,
                7.0,
                0.0,
            )),
    )
    .on_click(move || {
        if toggle.is_open() {
            toggle.close();
        } else {
            if let Some(short) = pointer_open.as_ref() {
                short.pointer.set(true);
                short.active.set(None);
            }
            toggle.open(None);
        }
    });
    let trigger = Focus::new(trigger)
        .node(trigger_focus.clone())
        .skip_traversal(true)
        .include_semantics(false)
        .on_key_event(move |_, event| {
            use incular::gestures::KeyEventResult;
            let Some(short) = keyboard_open.as_ref() else {
                return KeyEventResult::Ignored;
            };
            if trigger_keys.is_open()
                || !event.state.is_down()
                || event.repeat
                || event.is_composing
                || !event.modifiers.is_empty()
            {
                return KeyEventResult::Ignored;
            }
            let index = match event.code {
                Code::ArrowDown | Code::Enter | Code::NumpadEnter | Code::Space => Some(0),
                Code::ArrowUp => short.rows.len().checked_sub(1),
                _ => return KeyEventResult::Ignored,
            };
            short.pointer.set(false);
            short.active.set(index);
            trigger_keys.open(None);
            KeyEventResult::Handled
        });
    let trigger: Widget = trigger.into();
    let trigger = if let Some(short) = accessible_open {
        let expanded = session.popup_visible.clone();
        let controlled = session.controller.clone();
        let focus = trigger_focus.clone();
        Builder::new(move |_| {
            let activate = controlled.clone();
            let short = short.clone();
            let focus = focus.clone();
            Semantics::new(trigger.clone())
                .role(SemanticRole::Button)
                .container(true)
                .exclude_semantics(true)
                .focusable(true)
                .label(label.clone())
                .expanded(expanded.get())
                .controls_nodes([menu_id.clone()])
                .on_focus(move || focus.request_focus())
                .on_tap(move || {
                    if activate.is_open() {
                        activate.close();
                    } else {
                        // Base UI treats assistive activation as a virtual
                        // click and focuses the first item.
                        short.pointer.set(false);
                        short.active.set(Some(0));
                        activate.open(None);
                    }
                })
                .into()
        })
        .into()
    } else {
        trigger
    };
    let choose = Rc::new(on_select);
    let close = session.controller.clone();
    let reset = session.clone();
    let return_to_trigger = trigger_focus.clone();
    RawMenuAnchor::new(session.controller.clone(), move |_, layout| {
        // ComboboxSearchInput and ComboboxPopup in the pinned T3 source.
        const SEARCH_HEADER: f32 = 43.0;
        const SEARCH_INPUT: f32 = 26.0;
        const SEARCH_MAX_HEIGHT: f32 = 368.0;
        // The short popup wraps a 288px content box in 4px padding
        // and a 1px border per side; the searchable span is border-box w-80.
        let ideal_width = if searchable { 320.0_f32 } else { 298.0_f32 };
        let width = ideal_width.min((layout.overlay_size.width - 32.0).max(0.0));
        let height_per_row = if compact { 32.0 } else { 28.0 };
        let mut rows = Vec::new();
        let mut total_height = if searchable { 8.0 } else { 10.0 };
        let query = if searchable {
            session.query.get().trim().to_lowercase()
        } else {
            String::new()
        };
        let active = if searchable {
            Some(session.active.get())
        } else {
            short.as_ref().and_then(|short| short.active.get())
        };
        let mut matching = Vec::new();
        for (index, option) in options.iter().enumerate() {
            let haystack = format!(
                "{} {} {}",
                option.title,
                option.secondary.as_deref().unwrap_or_default(),
                option.search_key
            );
            if !query.is_empty() && !haystack.to_lowercase().contains(&query) {
                continue;
            }
            let row_height = if option.secondary.is_some() {
                height_per_row + 16.0
            } else {
                height_per_row
            };
            let highlighted = active == Some(matching.len());
            matching.push((index, total_height - 8.0, row_height));
            let close = close.clone();
            let choose = choose.clone();
            let mut label = vec![text(
                &option.title,
                if compact { 16.0 } else { 14.0 },
                20.0,
                FontWeight::W400,
                ink_color(),
            )];
            if let Some(secondary) = &option.secondary {
                label.push(text(secondary, 12.0, 16.0, FontWeight::W400, muted_color()));
            }
            let mut items = Vec::new();
            items.extend(option.icon.clone());
            items.push(
                Expanded::new(
                    Column::new(label)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Start),
                )
                .into(),
            );
            if selected == Some(index) {
                items.push(icon("check", 14.0, ink_color()));
            }
            let accessible = option.secondary.as_ref().map_or_else(
                || option.title.clone(),
                |detail| format!("{}, {detail}", option.title),
            );
            let selected_item = selected == Some(index);
            let button = Button::with_child(
                accessible.clone(),
                Row::new(items)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .spacing(8.0)
                    .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(if highlighted {
                        if searchable {
                            crate::theme::rgba(24, 24, 27, 23)
                        } else {
                            crate::theme::rgba(244, 244, 245, 255)
                        }
                    } else if selected_item {
                        // MenuRadioItem uses 8% ink; ComboboxItem uses 6%.
                        crate::theme::rgba(24, 24, 27, if searchable { 15 } else { 20 })
                    } else {
                        Color::TRANSPARENT
                    })
                    .height(row_height)
                    .border_radius(4.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0)),
            );
            let activate = Rc::new(move || {
                close.close();
                choose(index);
            });
            let pointer = activate.clone();
            let button = button.on_click(move || pointer());
            let row: Widget = if let Some(short) = short.as_ref() {
                let node = short.rows[index].clone();
                let pointer_focus = short.clone();
                let pointer_move = short.clone();
                let pointer_leave = short.clone();
                let keyboard_confirm = activate.clone();
                let keyboard_typing = short.clone();
                let popup_item = Focus::new(
                    MouseRegion::new(button)
                        .on_enter(move |event| {
                            if event.kind != incular::core::PointerDeviceKind::Touch {
                                pointer_focus.signal_pointer(index);
                            }
                        })
                        .on_hover(move |event| {
                            if event.kind != incular::core::PointerDeviceKind::Touch {
                                pointer_move.signal_pointer(index);
                            }
                        })
                        .on_exit(move |_| pointer_leave.release_pointer(index)),
                )
                .node(node.clone())
                .skip_traversal(true)
                .descendants_are_focusable(false)
                .include_semantics(false)
                .on_key_event(move |_, event| {
                    use incular::gestures::KeyEventResult;
                    if event.state.is_down()
                        && !event.repeat
                        && !event.is_composing
                        && event.modifiers.is_empty()
                        && matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
                        && (event.code != Code::Space
                            || !keyboard_typing.typing.borrow().typing_at(Instant::now()))
                    {
                        keyboard_confirm();
                        KeyEventResult::Handled
                    } else {
                        KeyEventResult::Ignored
                    }
                });
                let semantic_focus = short.clone();
                Semantics::new(popup_item)
                    .container(true)
                    .exclude_semantics(true)
                    .role(SemanticRole::MenuItemRadio)
                    .checked(selected_item)
                    .label(accessible)
                    .focusable(true)
                    .focused(highlighted)
                    .on_focus(move || {
                        semantic_focus.pointer.set(false);
                        semantic_focus.request(Some(index));
                    })
                    .on_tap(move || activate())
                    .into()
            } else {
                button.into()
            };
            rows.push(row);
            total_height += row_height;
            if !searchable && index == 0 && options.len() > 1 {
                // MenuSeparator: mx-2, my-1, h-px.
                rows.push(
                    Container::new()
                        .height(9.0)
                        .padding(EdgeInsets::symmetric(8.0, 4.0))
                        .child(
                            Container::new()
                                .height(1.0)
                                .color(crate::theme::rgba(228, 228, 231, 255)),
                        )
                        .into(),
                );
                total_height += 9.0;
            }
        }
        if rows.is_empty() {
            rows.push(
                Container::new()
                    .height(36.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0))
                    .alignment(Alignment::CENTER)
                    .child(text(
                        "No matches found.",
                        if compact { 16.0 } else { 14.0 },
                        20.0,
                        FontWeight::W400,
                        muted_color(),
                    ))
                    .into(),
            );
            total_height += 36.0;
        }
        if searchable {
            total_height = (total_height + SEARCH_HEADER).min(SEARCH_MAX_HEIGHT);
        }
        let anchor = layout.anchor_rect;
        let available = layout.overlay_size;
        let below = anchor.origin.y + anchor.size.height + 4.0;
        let space_below = (available.height - below - 8.0).max(0.0);
        let space_above = (anchor.origin.y - 12.0).max(0.0);
        let place_below = total_height <= space_below || space_below >= space_above;
        let height = total_height.min(if place_below {
            space_below
        } else {
            space_above
        });
        let y = if place_below {
            below
        } else {
            anchor.origin.y - height - 4.0
        };
        let x = anchor
            .origin
            .x
            .clamp(16.0, (available.width - width - 16.0).max(16.0));
        let list = SingleChildScrollView::new(
            Column::new(rows)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .main_axis_size(MainAxisSize::Min),
        )
        .controller(session.scroll.clone());
        let plate_body: Widget = if searchable {
            let changed = session.clone();
            let search = EditableText::new(session.input.clone())
                .center_single_line_vertically(true)
                .size(Size::new((width - 24.0).max(0.0), SEARCH_INPUT))
                .style(
                    typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(SEARCH_INPUT)
                        .color(ink_color()),
                )
                .content_padding(EdgeInsets::from_ltrb(20.0, 0.0, 0.0, 0.0))
                .placeholder(search_label)
                .placeholder_color(muted_color())
                .autofocus(true)
                .on_changed(move |value| {
                    changed.query.set(value.to_owned());
                    changed.active.set(0);
                    changed.scroll.jump_to(0.0);
                });
            let keys = session.clone();
            let choose = choose.clone();
            let search: Widget =
                KeyboardListener::new(Widget::from(search).accessibility_label(search_label))
                    .include_semantics(false)
                    .on_key(move |event| {
                        if !event.state.is_down()
                            || event.is_composing
                            || keys.input.composing().is_some()
                            || event.modifiers.ctrl()
                            || event.modifiers.meta()
                            || event.modifiers.alt()
                            || event.modifiers.shift()
                        {
                            return false;
                        }
                        let current = keys.active.get().min(matching.len().saturating_sub(1));
                        let next = match event.code {
                            Code::Escape => {
                                keys.controller.close();
                                return true;
                            }
                            Code::Enter => {
                                if let Some(&(index, _, _)) = matching.get(current) {
                                    keys.controller.close();
                                    choose(index);
                                }
                                return true;
                            }
                            Code::ArrowDown if !matching.is_empty() => {
                                (current + 1).min(matching.len() - 1)
                            }
                            Code::ArrowUp if !matching.is_empty() => current.saturating_sub(1),
                            _ => return false,
                        };
                        keys.active.set(next);
                        let (_, top, extent) = matching[next];
                        let offset = keys.scroll.offset();
                        let view = keys.scroll.viewport_extent();
                        if top < offset {
                            keys.scroll.jump_to(top);
                        } else if top + extent > offset + view {
                            keys.scroll.jump_to(top + extent - view);
                        }
                        true
                    })
                    .into();
            let search = Container::new()
                .height(SEARCH_HEADER)
                .padding(EdgeInsets::from_ltrb(8.0, 9.0, 8.0, 1.0))
                .child(Stack::new([
                    Positioned::new(icon("search", 16.0, crate::theme::rgba(113, 113, 123, 140)))
                        .left(0.0)
                        .top(6.0),
                    Positioned::new(search)
                        .left(0.0)
                        .right(0.0)
                        .top(0.0)
                        .height(SEARCH_INPUT),
                    Positioned::new(
                        Container::new()
                            .height(1.0)
                            .color(crate::theme::rgba(228, 228, 231, 179)),
                    )
                    .left(0.0)
                    .right(0.0)
                    .bottom(0.0),
                ]));
            Column::new([Widget::from(search), Expanded::new(list).into()])
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
        } else {
            list.into()
        };
        let plate = Container::new()
            .height(height)
            .width(width)
            .padding(EdgeInsets::all(4.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(255, 255, 255, 213))
                    .border(Border::new(1.0, crate::theme::rgba(24, 24, 27, 26)))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(plate_body);
        let plate = ClipRRect::new(
            8.0,
            BackdropFilter::image_filter(
                ImageFilter::compose(
                    ImageFilter::color(ColorFilter::saturation(1.14)),
                    ImageFilter::blur(12.0, 12.0),
                ),
                plate,
            )
            .expect("supported reference popup effects"),
        );
        // Both MenuPopup and ComboboxPopup share this exterior shadow.
        let shadow = Container::new().decoration(
            BoxDecoration::new()
                .border_radius(BorderRadius::circular(8.0))
                .box_shadow([BoxShadow::new(
                    Color::rgba(0, 0, 0, 140),
                    Offset::new(0.0, 16.0),
                    css_shadow_blur_radius(40.0),
                    -18.0,
                )]),
        );
        let shadow =
            ClipPath::new(Path::builder().build(), shadow).custom_clipper(crate::ui::OutsideMenu);
        let plate = Stack::new([
            Widget::from(Positioned::fill(IgnorePointer::new(shadow))),
            Widget::from(plate),
        ])
        .clip_behavior(incular::config::Clip::None);
        let plate: Widget = if let Some(short) = short.as_ref() {
            let navigation = short.clone();
            let dismiss_with_tab = close.clone();
            let next_trigger = next_trigger.clone();
            let popup = Focus::new(plate)
                .node(short.popup.clone())
                .skip_traversal(true)
                .include_semantics(false)
                .on_key_event(move |_, event| {
                    use incular::gestures::KeyEventResult;
                    if !event.state.is_down() || event.is_composing {
                        return KeyEventResult::Ignored;
                    }
                    if event.code == Code::Tab
                        && !event.modifiers.alt()
                        && !event.modifiers.ctrl()
                        && !event.modifiers.meta()
                    {
                        dismiss_with_tab.close();
                        // Like the reference's portal focus guards, forward
                        // Tab leaves the Project popup at the next scope trigger.
                        if event.modifiers.shift() {
                            return KeyEventResult::Handled;
                        }
                        if let Some(next) = next_trigger.as_ref() {
                            next.request_focus();
                            return KeyEventResult::Handled;
                        }
                        return KeyEventResult::Ignored;
                    }
                    if event.modifiers.ctrl() || event.modifiers.alt() || event.modifiers.meta() {
                        return KeyEventResult::Ignored;
                    }
                    let now = Instant::now();
                    let character = match &event.key {
                        incular::core::KeyboardKey::Character(text) => {
                            let mut chars = text.chars();
                            chars.next().filter(|_| chars.next().is_none())
                        }
                        _ if event.code == Code::Space => Some(' '),
                        _ => None,
                    };
                    if let Some(character) = character.filter(|c| !c.is_control()) {
                        if character != ' ' || navigation.typing.borrow().typing_at(now) {
                            navigation.type_character(character, now);
                            return KeyEventResult::Handled;
                        }
                    }
                    if !event.modifiers.is_empty() {
                        return KeyEventResult::Ignored;
                    }
                    if let Some(index) = navigation.activation_index(event.code) {
                        navigation.pointer.set(false);
                        navigation.request(Some(index));
                        KeyEventResult::Handled
                    } else {
                        KeyEventResult::Ignored
                    }
                });
            Semantics::new(popup)
                .container(true)
                .explicit_child_nodes(true)
                .role(SemanticRole::Menu)
                .identifier(popup_id.clone())
                .label(axis)
                .into()
        } else {
            plate.into()
        };
        let dismiss = close.clone();
        let grouped = TapRegion::new(plate)
            .group_id(layout.tap_region_group_id.clone())
            .on_tap_outside(move |_| dismiss.close());
        Stack::new([Positioned::new(grouped).left(x).top(y).width(width)]).into()
    })
    .use_root_overlay(true)
    .on_open(move || {
        reflect_open.set(true);
        if let Some(short) = opened.as_ref() {
            short.request(short.active.get());
        }
    })
    .on_close(move || {
        reflect_close.set(false);
        reset.clear_query();
        if let Some(short) = closed.as_ref() {
            short.reset_typing();
            return_to_trigger.request_focus();
        }
    })
    .child_focus_node(trigger_focus)
    .child(trigger)
    .into()
}

// CSS box-shadow's Gaussian sigma is half its declared blur radius;
// Flutter's (and Incular's) BoxShadow expects a radius that it then maps
// to sigma by radius * 0.57735 + 0.5. Translate the CSS length, not its
// numeric spelling, while keeping the source color, spread, and offset.
fn css_shadow_blur_radius(blur_px: f32) -> f32 {
    ((blur_px * 0.5 - 0.5) / 0.57735).max(0.0)
}

fn action_style(compact: bool) -> ButtonStyle {
    // T3's icon-sm buttons use 32px below sm and 28px above it.
    let size = if compact { 32.0 } else { 28.0 };
    ButtonStyle::new()
        .variant(ButtonVariant::Outline)
        .fixed_size(Size::new(size, size))
        .border_radius(8.0)
        .padding(EdgeInsets::ZERO)
}

fn section(title: &str, mark: Option<Widget>, rows: Vec<Widget>, pad: f32) -> Widget {
    let mut heading = Vec::new();
    heading.extend(mark);
    heading.push(text(title, 16.0, 24.0, FontWeight::W600, ink_color()));
    let rows: [Widget; 2] = [
        Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(pad, 0.0))
            .child(
                Row::new(heading)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            )
            .into(),
        Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::rgba(255, 255, 255, 102))
                    .border(Border::new(1.0, border_color()))
                    .border_radius(BorderRadius::circular(12.0)),
            )
            .child(
                Column::new(rows)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .main_axis_size(MainAxisSize::Min),
            )
            .into(),
    ];
    Column::new(rows)
        .spacing(10.0)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .main_axis_size(MainAxisSize::Min)
        .into()
}

fn row(title: Widget, description: &str, controls: Option<Widget>, width: f32, pad: f32) -> Widget {
    let description = text(description, 14.0, 20.0, FontWeight::W400, muted_color());
    let body = Column::new([title, description])
        .spacing(4.0)
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .main_axis_size(MainAxisSize::Min);
    let content: Widget = match controls {
        None => body.into(),
        Some(controls) if width - (pad * 2.0) >= 512.0 => {
            Row::new([Expanded::new(body).into(), controls])
                .spacing(32.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into()
        }
        Some(controls) => Column::new([body.into(), controls])
            .spacing(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Start)
            .main_axis_size(MainAxisSize::Min)
            .into(),
    };
    Container::new()
        .padding(EdgeInsets::symmetric(pad, 12.0))
        .child(content)
        .into()
}

fn text(value: &str, size: f32, line: f32, weight: FontWeight, paint: Color) -> Widget {
    styled_text(value, size, line, weight, paint).into()
}

fn styled_text(value: &str, size: f32, line: f32, weight: FontWeight, paint: Color) -> Text {
    Text::new(value).style(
        typography::interface()
            .font_size(size)
            .line_height_absolute(line)
            .font_weight(weight)
            .color(paint),
    )
}

fn wall_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_millis()).ok())
        .unwrap_or_default()
}

// RelativeTime in the pinned reference updates only when its next displayed
// minute, hour, or day starts. Very-future dates cap a single wait to one day.
fn next_relative_update(now: u64, date: u64) -> u64 {
    let elapsed = now.saturating_sub(date);
    let unit = if elapsed < 3_600_000 {
        60_000
    } else if elapsed < 86_400_000 {
        3_600_000
    } else {
        86_400_000
    };
    date.saturating_add((elapsed / unit + 1).saturating_mul(unit))
        .min(now.saturating_add(86_400_000))
}

pub(crate) fn elapsed(now: u64, date: u64) -> String {
    let elapsed = now.saturating_sub(date) / 1_000;
    match elapsed {
        ..60 => "just now".into(),
        60..3600 => format!("{}m ago", elapsed / 60),
        3600..86400 => format!("{}h ago", elapsed / 3600),
        _ => format!("{}d ago", elapsed / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler::RealPath;
    use butler::threads::Conversation;
    use std::fs;
    use uuid::Uuid;

    #[test]
    fn realtime_archive_labels_schedule_only_the_next_visible_relative_boundary() {
        use incular::animation::scheduler::next_scheduled_frame_deadline;

        let second = 1_000;
        let minute = 60 * second;
        let hour = 60 * minute;
        let day = 24 * hour;
        let archived_at = 1_700_000_000_000;
        assert_eq!(
            next_relative_update(archived_at + minute - 1, archived_at),
            archived_at + minute
        );
        assert_eq!(
            next_relative_update(archived_at + hour - 1, archived_at),
            archived_at + hour
        );
        assert_eq!(
            next_relative_update(archived_at + hour, archived_at),
            archived_at + 2 * hour
        );
        assert_eq!(
            next_relative_update(archived_at + day - 1, archived_at),
            archived_at + day
        );
        assert_eq!(
            next_relative_update(archived_at + day, archived_at),
            archived_at + 2 * day
        );
        assert_eq!(
            next_relative_update(archived_at, archived_at + 10 * day),
            archived_at + day
        );
        assert_eq!(elapsed(archived_at + minute - 1, archived_at), "just now");
        assert_eq!(elapsed(archived_at + minute, archived_at), "1m ago");

        let path = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-archive-clock-{}", Uuid::new_v4()));
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Temp(path);
        let folder = temp.0.join("Project");
        fs::create_dir_all(&folder).unwrap();
        let store = ThreadStore::new(temp.0.join("Profile"));
        let record = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Local(folder),
            prompt: "Clock fixture".into(),
            reply: "Original content".into(),
            follow_ups: vec![],
            worktree: None,
        };
        store.save(&record).unwrap();
        store
            .archive_with_undo(record.id, &record.workspace)
            .unwrap()
            .unwrap();
        let mut row = store
            .archived(std::slice::from_ref(&record.workspace))
            .unwrap()
            .pop()
            .unwrap();
        row.archived_at_millis = archived_at;
        row.created_at_millis = Some(archived_at - 20 * second);

        let archive = Archive::new(None, None);
        archive.state.borrow_mut().snapshot.groups.push(Group {
            workspace: row.thread.workspace.clone(),
            title: "Clock fixture".into(),
            rows: vec![row],
        });
        let raw = Instant::now();
        archive.schedule_clock_at(archived_at, raw);
        // Created reaches the minute boundary before Archived does.
        let due = raw + Duration::from_millis(40 * second);
        assert_eq!(next_scheduled_frame_deadline(), Some(due));
        archive.schedule_clock_at(archived_at + 10 * second, raw + Duration::from_secs(10));
        assert_eq!(next_scheduled_frame_deadline(), Some(due));

        let watched = archive.clock_revision.clone();
        let mut app = incular::runtime::Application::new(move |_| {
            Directionality::new(TextDirection::Ltr, Text::new(watched.get().to_string())).into()
        })
        .unwrap();
        let window = app.primary_window();
        let bounds = Constraints::tight(Size::new(560.0, 720.0));
        app.run_window_frame_at(window, bounds, due - Duration::from_millis(1))
            .unwrap();
        assert_eq!(archive.clock_revision.get(), 0);
        app.run_window_frame_at(window, bounds, due).unwrap();
        assert_eq!(archive.clock_revision.get(), 1);
        assert!(archive.clock.borrow().is_none());

        archive.schedule_clock_at(archived_at + 40 * second, due);
        let after = raw + Duration::from_secs(60);
        assert_eq!(next_scheduled_frame_deadline(), Some(after));
        archive.project.set(Some(temp.0.join("Empty scope")));
        archive.schedule_clock_at(archived_at + 40 * second, due);
        assert!(next_scheduled_frame_deadline().is_none());
        archive.project.set(None);
        archive.schedule_clock_at(archived_at + 40 * second, due);
        assert_eq!(next_scheduled_frame_deadline(), Some(after));
        archive.pause_clock();
        assert!(next_scheduled_frame_deadline().is_none());
        app.run_window_frame_at(window, bounds, after).unwrap();
        assert_eq!(archive.clock_revision.get(), 1);
        assert_eq!(store.load(record.id).unwrap(), Some(record));
    }

    #[test]
    fn in_flight_archive_refresh_preserves_other_rows_and_newer_receipts() {
        let path = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-archive-retention-{}", Uuid::new_v4()));
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Temp(path);
        let project_path = temp.0.join("Local project");
        fs::create_dir_all(&project_path).unwrap();
        let profile = temp.0.join("profile");
        let projects = LocalProjects::new(&profile);
        let project = projects.open(&project_path).unwrap();
        let store = ThreadStore::new(&profile);
        let first = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Local(project.root),
            prompt: "First archived".into(),
            reply: "Original transcript".into(),
            follow_ups: vec![],
            worktree: None,
        };
        let other = Conversation {
            id: Uuid::new_v4(),
            prompt: "Other archived".into(),
            ..first.clone()
        };
        for row in [&first, &other] {
            store.save(row).unwrap();
            store
                .archive_with_undo(row.id, &row.workspace)
                .unwrap()
                .unwrap();
        }
        let archive = Archive::new(Some(store.clone()), Some(projects.clone()));
        let previous =
            Archive::snapshot_with_marks(Some(store.clone()), Some(projects.clone())).unwrap();
        let archived_first = previous.groups[0]
            .rows
            .iter()
            .find(|row| row.thread.summary.id == first.id)
            .unwrap()
            .clone();
        archive.state.borrow_mut().snapshot = previous;
        archive.refresh();
        let (waiting, _, in_flight) = archive.loaded();
        assert!(in_flight);
        assert_eq!(waiting.scoped_groups(None)[0].rows.len(), 2);
        let mounted_rows = |source: Archive| {
            // Keep the snapshot fetch pending deliberately. This tests the
            // actual waiting view independently of filesystem timing.
            let mut app = incular::runtime::Application::new(move |_| {
                Directionality::new(
                    TextDirection::Ltr,
                    source.view("Archive fixture device".into(), false),
                )
                .into()
            })
            .unwrap();
            app.run_window_frame_at(
                app.primary_window(),
                Constraints::tight(Size::new(910.0, 650.0)),
                std::time::Instant::now(),
            )
            .unwrap();
            let runtime = app.into_runtime();
            let tree = runtime.tree().semantics();
            let mut nodes = tree.roots().to_vec();
            let mut labels = BTreeSet::new();
            while let Some(id) = nodes.pop() {
                if let Some(item) = tree.node(id) {
                    if item.role == SemanticRole::Button
                        && let Some(label) = item.label.as_deref()
                        && label.starts_with("Unarchive ")
                    {
                        labels.insert(label.to_owned());
                    }
                    nodes.extend(item.children.iter().copied());
                }
            }
            labels
        };
        assert_eq!(
            mounted_rows(archive.clone()),
            BTreeSet::from([
                "Unarchive First archived".to_owned(),
                "Unarchive Other archived".to_owned(),
            ])
        );
        archive
            .state
            .borrow_mut()
            .snapshot
            .remove_exact_row(&archived_first);
        let (waiting, _, _) = archive.loaded();
        let untouched = &waiting.scoped_groups(None)[0].rows;
        assert_eq!(untouched.len(), 1);
        assert_eq!(untouched[0].thread.summary.id, other.id);
        assert_eq!(
            mounted_rows(archive),
            BTreeSet::from(["Unarchive Other archived".to_owned()])
        );

        store.restore_archived_snapshot(&archived_first).unwrap();
        store
            .archive_with_undo(first.id, &first.workspace)
            .unwrap()
            .unwrap();
        let mut replacement = Archive::snapshot_with_marks(Some(store), Some(projects)).unwrap();
        replacement.remove_exact_row(&archived_first);
        assert_eq!(replacement.scoped_groups(None)[0].rows.len(), 2);
    }

    #[test]
    fn short_scope_menu_focus_is_stable_for_an_unchanged_snapshot() {
        let session = MenuSession::new();
        let mut options = [ScopeOption {
            title: "App".into(),
            secondary: None,
            search_key: "/example/one".into(),
            icon: None,
        }];
        let initial = session.short_menu_focus(&options, false).unwrap();
        initial.active.set(Some(0));
        let refreshed = session.short_menu_focus(&options, false).unwrap();
        assert!(Rc::ptr_eq(&initial.rows, &refreshed.rows));
        assert_eq!(refreshed.active.get(), Some(0));
        options[0].search_key = "/example/two".into();
        let replacement = session.short_menu_focus(&options, false).unwrap();
        assert!(!Rc::ptr_eq(&initial.rows, &replacement.rows));
        assert_eq!(replacement.active.get(), None);
    }

    #[test]
    fn scope_menu_typeahead_resets_and_cycles_prefixes() {
        let options = ["All projects", "Alpha Build", "Alpine Archive", "Blue"].map(str::to_string);
        let now = Instant::now();
        let tick = |ms| now + Duration::from_millis(ms);
        let mut typing = ScopeTypeahead::default();
        assert_eq!(typing.offer(&options, Some(0), 'A', tick(0)), Some(1));
        assert_eq!(typing.offer(&options, Some(1), 'A', tick(30)), Some(2));
        assert_eq!(typing.offer(&options, Some(2), 'l', tick(50)), Some(2));
        assert_eq!(typing.offer(&options, Some(2), 'p', tick(70)), Some(2));
        assert_eq!(typing.offer(&options, Some(2), 'h', tick(90)), Some(1));
        assert_eq!(typing.offer(&options, Some(1), 'a', tick(110)), Some(1));
        assert_eq!(typing.offer(&options, Some(1), ' ', tick(125)), Some(1));
        assert_eq!(typing.offer(&options, Some(1), 'b', tick(130)), Some(1));
        assert!(typing.typing_at(tick(629)));
        assert!(!typing.typing_at(tick(630)));
        assert_eq!(typing.offer(&options, Some(1), 'b', tick(650)), Some(3));

        // A doubled first letter is a prefix, not a request to cycle.
        let doubled = ["Aaron", "Alpine"].map(str::to_string);
        let mut typing = ScopeTypeahead::default();
        assert_eq!(typing.offer(&doubled, None, 'a', tick(0)), Some(0));
        assert_eq!(typing.offer(&doubled, Some(0), 'a', tick(20)), Some(0));
    }

    #[test]
    fn compact_archive_confirmation_is_a_full_width_sheet_with_reverse_visual_buttons() {
        let path = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-archive-sheet-{}", Uuid::new_v4()));
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Temp(path);
        let project = temp.0.join("Project");
        fs::create_dir_all(&project).unwrap();
        let store = ThreadStore::new(temp.0.join("Profile"));
        let record = Conversation {
            id: Uuid::new_v4(),
            workspace: Workspace::Local(project),
            prompt: "Compact archive fixture".into(),
            reply: "Keep this conversation".into(),
            follow_ups: vec![],
            worktree: None,
        };
        store.save(&record).unwrap();
        store
            .archive_with_undo(record.id, &record.workspace)
            .unwrap()
            .unwrap();
        let row = store
            .archived(std::slice::from_ref(&record.workspace))
            .unwrap()
            .pop()
            .unwrap();
        let archive = Archive::new(Some(store.clone()), None);
        let viewport = Size::new(560.0, 720.0);
        let mut app = incular::runtime::Application::new(move |_| {
            let activate = archive.clone();
            let target = row.clone();
            let opener = Button::new("Open Archive confirmation")
                .on_click(move || activate.ask_delete(target.clone()));
            Directionality::new(
                TextDirection::Ltr,
                archive.confirmation_overlay(Align::new(Alignment::CENTER, opener).into()),
            )
            .into()
        })
        .unwrap();
        let window = app.primary_window();
        let desktop = Constraints::tight(Size::new(1280.0, 800.0));
        app.run_window_frame_at(window, desktop, Instant::now())
            .unwrap()
            .unwrap();
        use incular::core::{
            InputEvent, PRIMARY_POINTER_BUTTON, PointerDeviceKind, PointerPhase,
            PointerSampleMetadata,
        };
        use incular::platform::{PlatformEvent, WindowEvent};
        for (phase, buttons) in [
            (PointerPhase::Down, PRIMARY_POINTER_BUTTON),
            (PointerPhase::Up, 0),
        ] {
            app.handle_window_event(WindowEvent::platform(
                window,
                PlatformEvent::Input(InputEvent::PointerWithMetadata {
                    pointer: 1,
                    device: 0,
                    kind: PointerDeviceKind::Mouse,
                    buttons,
                    button: Some(PRIMARY_POINTER_BUTTON),
                    sample: PointerSampleMetadata::default(),
                    phase,
                    position: Offset::new(640.0, 400.0),
                }),
            ));
        }
        // Unlike the simulation, a desktop does not paint unsolicited frames.
        // Make sure the first ring can arrive solely on requested frames.
        let mut scheduled_focus_ring = false;
        for _ in 0..8 {
            if !app.frame_requested(window) {
                break;
            }
            let (paint, _) = app
                .run_window_frame_at(window, desktop, Instant::now())
                .unwrap()
                .unwrap();
            scheduled_focus_ring |= incular::rendering::expand_pictures(paint.commands()).any(|command| {
                matches!(
                    command,
                    incular::rendering::PaintCommand::Border { border, .. }
                        if border.width == 2.0 && border.color == crate::theme::rgba(27, 78, 216, 255)
                )
            });
            if scheduled_focus_ring {
                break;
            }
        }
        assert!(
            scheduled_focus_ring,
            "the first mouse-open ring needs a requested paint"
        );
        let (desktop_paint, _) = app
            .run_window_frame_at(
                app.primary_window(),
                Constraints::tight(Size::new(1280.0, 800.0)),
                std::time::Instant::now(),
            )
            .unwrap()
            .unwrap();
        use incular::rendering::PaintCommand;
        let footer_line = incular::rendering::expand_pictures(desktop_paint.commands())
            .position(|command| {
                matches!(
                    command,
                    PaintCommand::HardEdgeRect { rect, color }
                        if rect.size == Size::new(510.0, 1.0)
                            && *color == crate::theme::rgba(228, 228, 231, 255)
                )
            })
            .expect("the opaque 1px footer rule must not spread antialiasing to both rows");
        assert!(
            incular::rendering::expand_pictures(desktop_paint.commands()).any(|command| matches!(
                command,
                PaintCommand::PushBlur { blur, .. }
                    if (blur.sigma_x - 32.0).abs() < 0.0001
                        && (blur.sigma_y - 32.0).abs() < 0.0001
            )),
            "the 64px CSS modal shadow uses sigma 32 in both axes"
        );
        let glass_fill = incular::rendering::expand_pictures(desktop_paint.commands())
            .position(|command| match command {
                PaintCommand::Rect { rect, color } | PaintCommand::HardEdgeRect { rect, color } => {
                    rect.size.width == 512.0 && *color == crate::theme::rgba(252, 252, 252, 204)
                }
                PaintCommand::RRect {
                    rrect,
                    brush: incular::rendering::Brush::Solid(color),
                } => {
                    rrect.rect.size.width == 512.0
                        && *color == crate::theme::rgba(252, 252, 252, 204)
                }
                _ => false,
            })
            .expect("the glass must extend across the whole 512px border box");
        assert!(
            glass_fill < footer_line,
            "the fill must paint before the contents"
        );
        let popup_edge = incular::rendering::expand_pictures(desktop_paint.commands())
            .position(|command| {
                matches!(command, PaintCommand::Border { rrect, border }
                    if rrect.rect.size.width == 512.0
                        && border.width == 1.0
                        && border.color == crate::theme::rgba(24, 24, 27, 26))
            })
            .expect("the source popup border must paint on the 512px box");
        assert!(
            footer_line < popup_edge,
            "the border must paint above the popup content"
        );
        app.run_window_frame_at(
            app.primary_window(),
            Constraints::tight(viewport),
            std::time::Instant::now(),
        )
        .unwrap();
        let runtime = app.into_runtime();
        let tree = runtime.tree().semantics();
        let mut pending = tree.roots().to_vec();
        let (mut sheet, mut confirm, mut cancel) = (None, None, None);
        while let Some(id) = pending.pop() {
            let Some(node) = tree.node(id) else {
                continue;
            };
            match (node.role, node.label.as_deref()) {
                (SemanticRole::AlertDialog, _) => sheet = Some(node.bounds),
                (SemanticRole::Button, Some("Confirm")) => confirm = Some(node.bounds),
                (SemanticRole::Button, Some("Cancel")) => cancel = Some(node.bounds),
                _ => {}
            }
            pending.extend(node.children.iter().copied());
        }
        let (Some(sheet), Some(confirm), Some(cancel)) = (sheet, confirm, cancel) else {
            panic!("The alert dialog and both actions must stay accessible");
        };
        let near = |actual: f32, expected: f32| {
            assert!(
                (actual - expected).abs() < 0.5,
                "{actual} != {expected}; {sheet:?}; {confirm:?}; {cancel:?}"
            )
        };
        near(sheet.origin.x, 0.0);
        near(sheet.size.width, viewport.width);
        near(sheet.origin.y + sheet.size.height, viewport.height);
        for button in [confirm, cancel] {
            near(button.origin.x, 24.0);
            near(button.size.width, viewport.width - 48.0);
            near(button.size.height, 36.0);
        }
        near(
            cancel.origin.y - (confirm.origin.y + confirm.size.height),
            8.0,
        );
        near(cancel.origin.y + cancel.size.height, viewport.height - 16.0);
        assert_eq!(store.load(record.id).unwrap(), Some(record));
    }

    #[test]
    fn snapshot_decodes_only_the_registered_archived_group_favicon() {
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-archive-marks-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temporary = Temp(root);
        let visible = temporary.0.join("Shown");
        let active_only = temporary.0.join("Not in archive");
        let foreign = temporary.0.join("Not registered");
        let state = temporary.0.join("profile");
        let projects = LocalProjects::new(&state);
        let threads = ThreadStore::new(&state);
        let pixels = [24, 108, 159, 255, 223, 122, 119, 255];
        let mut image = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut image, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&pixels).unwrap();
        }
        for folder in [&visible, &active_only, &foreign] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("favicon.png"), &image).unwrap();
        }
        projects
            .open_named(&visible, "Named archive group")
            .unwrap();
        projects.open(&active_only).unwrap();
        for folder in [&visible, &active_only, &foreign] {
            let turn = Conversation {
                id: Uuid::new_v4(),
                workspace: Workspace::Local(folder.clone()),
                prompt: "Synthetic fixture".into(),
                reply: "Never changed".into(),
                follow_ups: vec![],
                worktree: None,
            };
            threads.save(&turn).unwrap();
            if folder != &active_only {
                threads
                    .archive_with_undo(turn.id, &turn.workspace)
                    .unwrap()
                    .unwrap();
            }
        }
        let snapshot = Archive::snapshot_with_marks(Some(threads), Some(projects)).unwrap();
        assert_eq!(
            snapshot.projects.len(),
            2,
            "scope includes a registered project without archived threads"
        );
        assert_eq!(snapshot.scoped_groups(Some(&active_only)).len(), 0);
        assert_eq!(snapshot.scoped_groups(Some(&foreign)).len(), 0);
        assert_eq!(snapshot.scoped_groups(Some(&visible)).len(), 1);
        let Snapshot { groups, marks, .. } = snapshot;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].title, "Named archive group");
        assert_eq!(groups[0].workspace, Workspace::Local(visible.clone()));
        assert_eq!(marks.len(), 1);
        let icon = marks.get(&visible).unwrap().decoded();
        assert_eq!((icon.width(), icon.height()), (2, 1));
        assert_eq!(icon.pixels().as_ref(), pixels);
    }
}
