//! Committed review surface for a saved, registered project thread.
//! Scope changes invalidate in-flight work before making it visible.
use crate::diff_panel_lookup::{CommitLookup, Load, committed_target};
use crate::diff_panel_view::{self, DiffPalette};
use crate::empty_workspace::{INK, MUTED, PAGE, WHITE};
use crate::settings_icons::icon;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::{
    diff_selection::{DiffSelection, DiffSelections},
    profile::Profile,
    review_patch::{DiffLayout, parse_file_patch},
    threads::{Conversation, Workspace},
    workspace_branch::{
        CommitDiff, ReviewCommitList, commit_file_patch, review_commits, review_range,
    },
};
use incular::{prelude::*, runtime::BuildContext, widgets::internal::ExplicitSemantics};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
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
struct PatchKey {
    owner: Owner,
    sha: String,
    path: Vec<u8>,
    request: u64,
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

#[derive(Clone)]
pub struct Pane {
    profile: Option<Profile>,
    owner: Signal<Option<Owner>>,
    selection: Signal<DiffSelections>,
    layout: Signal<DiffLayout>,
    select_commit: Signal<bool>,
    expanded: Signal<Option<(String, Vec<u8>)>>,
    request: Signal<u64>,
    history: Lookup<HistoryKey, ReviewCommitList>,
    metadata: CommitLookup,
    patch: Lookup<PatchKey, Vec<u8>>,
}

impl Pane {
    pub fn new(profile: Option<Profile>) -> Self {
        let selection = profile
            .as_ref()
            .and_then(|p| p.diff_selections().ok())
            .unwrap_or_default();
        let layout = profile
            .as_ref()
            .and_then(|p| p.diff_layout().ok())
            .unwrap_or_default();
        Self {
            profile,
            selection: Signal::new(selection),
            layout: Signal::new(layout),
            owner: Signal::new(None),
            select_commit: Signal::new(false),
            expanded: Signal::new(None),
            request: Signal::new(0),
            history: Lookup::default(),
            metadata: CommitLookup::default(),
            patch: Lookup::default(),
        }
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

    pub fn open(&self, thread: Uuid, root: PathBuf) {
        self.select_commit.set(false);
        self.expanded.set(None);
        self.owner.set(Some(Owner { thread, root }));
        self.request.set(self.request.get().wrapping_add(1));
    }

    pub fn close(&self) {
        self.owner.set(None);
        self.select_commit.set(false);
        self.expanded.set(None);
    }

    pub fn widget(
        &self,
        cx: &BuildContext,
        thread: Option<&Conversation>,
        root: Option<&Path>,
        width: f32,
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
        let history = self.history.poll(cx, history_key, move || {
            let key = history_input?;
            let range = review_range(&key.owner.root, key.base.as_deref())?;
            review_commits(&key.owner.root, &range.merge_base, &range.head)
        });
        let meta = self.metadata.poll(
            cx,
            committed_target(owner.is_some(), thread, root, &scope, false, request),
        );
        let expanded = self.expanded.get();
        let (patch_key, commit) = match (&owner, &meta, &expanded) {
            (Some(owner), Load::Ready(commit), Some((sha, path))) if commit.head() == sha => (
                Some(PatchKey {
                    owner: owner.clone(),
                    sha: sha.clone(),
                    path: path.clone(),
                    request,
                }),
                Some(commit.clone()),
            ),
            _ => (None, None),
        };
        let patch_input = patch_key.clone();
        // Pure immutable bytes cross the worker, not the Rc or a widget.
        let commit = commit.map(|diff| (*diff).clone());
        let patch = self.patch.poll(cx, patch_key, move || {
            let key = patch_input?;
            commit_file_patch(&key.owner.root, &commit?, &key.path, false)
        });

        let owner = owner?;
        let close = self.clone();
        let picker = self.clone();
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
        let title = Text::new(title)
            .max_lines(Some(1))
            .overflow(TextOverflow::Ellipsis)
            .style(
                crate::typography::interface()
                    .font_size(12.0)
                    .font_weight(FontWeight::W500)
                    .color(INK),
            );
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
        let scope_title = Container::new()
            .height(24.0)
            .padding(EdgeInsets::symmetric(6.0, 0.0))
            .alignment(Alignment::CENTER_LEFT)
            .child(title);
        let totals = match &meta {
            Load::Ready(diff) => diff.files().ok().map(|files| {
                files.iter().fold((0u64, 0u64), |(a, d), file| {
                    (
                        a.saturating_add(file.additions),
                        d.saturating_add(file.deletions),
                    )
                })
            }),
            _ => None,
        };
        let mut controls = Vec::<Widget>::from([Expanded::new(scope_title).into()]);
        if let Some(sha) = short_sha {
            controls.push(mono(sha, MUTED));
        }
        if let Some((added, removed)) = totals {
            controls.push(mono(&format!("+{added}"), Color::rgba(4, 120, 87, 255)));
            controls.push(mono(&format!("-{removed}"), Color::rgba(185, 28, 28, 255)));
        }
        controls.push(
            Button::new("Commits")
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .height(28.0),
                )
                .on_click(move || {
                    picker.select_commit.set(!picker.select_commit.get());
                })
                .into(),
        );
        controls.push(self.layout_controls());
        let header = Container::new()
            .height(28.0)
            .color(PAGE)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .child(
                Row::new(controls)
                    .spacing(8.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let content = if picking {
            match history {
                Query::Loading => message("Loading commits…"),
                Query::Done(Some(list)) if list.commits.is_empty() => {
                    message("No commits on this branch.")
                }
                Query::Done(Some(list)) => {
                    let rows = list
                        .commits
                        .iter()
                        .map(|commit| {
                            let sha = commit.sha.clone();
                            let pane = self.clone();
                            let thread = owner.thread;
                            let label = format!("{}  {}", commit.subject, &commit.sha[..7]);
                            Button::new(label)
                                .style(
                                    ButtonStyle::new()
                                        .variant(ButtonVariant::Ghost)
                                        .height(28.0)
                                        .alignment(Alignment::CENTER_LEFT),
                                )
                                .on_click(move || {
                                    let mut selection = pane.selection.get();
                                    selection.select_commit(thread, sha.clone());
                                    if let Some(profile) = &pane.profile
                                        && let Err(error) = profile.save_diff_selections(&selection)
                                    {
                                        eprintln!("Could not save diff selection: {error}");
                                    }
                                    pane.selection.set(selection);
                                    pane.expanded.set(None);
                                    pane.select_commit.set(false);
                                })
                                .into()
                        })
                        .collect::<Vec<Widget>>();
                    Column::new(rows)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .into()
                }
                _ => message("Could not read branch commit metadata."),
            }
        } else {
            match meta {
                Load::Hidden => message(
                    "Working-tree review is not available yet. Select a commit to inspect its changes.",
                ),
                Load::Waiting => message("Loading commit…"),
                Load::Unavailable => message("Could not read this commit."),
                Load::Ready(diff) => {
                    self.committed_files(&diff, expanded.as_ref(), patch, open_path)
                }
            }
        };
        Some(
            Container::new()
                .width(width)
                .color(WHITE)
                .child(
                    Column::new(vec![
                        Widget::from(tabs),
                        Widget::from(header),
                        Container::new().height(12.0).color(PAGE).into(),
                        Expanded::new(SingleChildScrollView::new(content)).into(),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into(),
        )
    }

    fn committed_files(
        &self,
        diff: &CommitDiff,
        expanded: Option<&(String, Vec<u8>)>,
        patch: Query<Vec<u8>>,
        open: Rc<dyn Fn(&[u8])>,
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
        let mut rows = Vec::new();
        for file in files {
            let is_expanded =
                expanded.is_some_and(|(sha, path)| sha == diff.head() && path == file.path);
            let path = file.path.to_vec();
            let toggle = self.expanded.clone();
            let id = (diff.head().to_owned(), path.clone());
            let on_open = open.clone();
            rows.push(diff_panel_view::file_header(
                &file,
                is_expanded,
                move || {
                    toggle.set((!is_expanded).then_some(id.clone()));
                },
                move || on_open(&path),
            ));
            if is_expanded {
                match &patch {
                    Query::Done(Some(bytes)) => match parse_file_patch(bytes) {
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
                            if let Some(mode) = patch.mode_change {
                                rows.push(message(&format!("{:06o} → {:06o}", mode.old, mode.new)));
                            }
                            let max_line = patch
                                .hunks
                                .iter()
                                .map(|h| {
                                    h.old_start
                                        .saturating_add(h.old_count.saturating_sub(1))
                                        .max(
                                            h.new_start
                                                .saturating_add(h.new_count.saturating_sub(1)),
                                        )
                                })
                                .max()
                                .unwrap_or(1);
                            for hunk in &patch.hunks {
                                let draw = match layout {
                                    DiffLayout::Stacked => diff_panel_view::stacked_hunk,
                                    DiffLayout::Split => diff_panel_view::split_hunk,
                                };
                                rows.push(draw(
                                    hunk,
                                    max_line.max(1).ilog10() + 1,
                                    true,
                                    DiffPalette {
                                        surface: WHITE,
                                        text: INK,
                                        gutter_text: MUTED,
                                        addition: Color::rgba(0, 188, 125, 255),
                                        deletion: Color::rgba(251, 44, 54, 255),
                                    },
                                ));
                            }
                        }
                        Err(_) => rows.push(message("Could not read this patch.")),
                    },
                    Query::Done(None) => rows.push(message("Could not read this patch.")),
                    _ => rows.push(message("Loading diff…")),
                }
            }
        }
        Column::new(rows)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }
}

fn message(text: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::symmetric(12.0, 8.0))
        .child(Text::new(text).style(crate::typography::interface().font_size(12.0).color(MUTED)))
        .into()
}
