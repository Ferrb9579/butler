//! The Pull requests page: every project's pull requests in one list, and the
//! chosen one beside it. Pinned T3 PullRequestsPage.tsx, PullRequestsColumn.tsx
//! and PullRequestDetailPanel.tsx.

use crate::{
    archive_settings::destructive_confirmation_overlay,
    chat_markdown_view,
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color, rule_color, white_color},
    git_controls::{GitControls, primary_footer_style},
    issues_page::StartThread,
    popover,
    preferences::Preferences,
    review_file::ReviewFile,
    saved_view_menu::SavedViewMenu,
    settings_icons::icon,
    thread_details::ClipboardWriter,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant, destructive_color},
};
use butler::{
    git_actions::Runner,
    places::{age, now_millis},
    projects::LocalProjects,
    pull_request_query,
    pull_requests::{
        self, Act, Changes, Check, CheckState, Choices, Decision, Detail, Entry, Group, Listing,
        Method, Reply, Shown, Sort, State, Summary, Thread, overall,
    },
    saved_views::{PullRequestFilters, SavedView},
    stacks::Stack,
};
use incular::{prelude::*, runtime::BuildContext, widgets::MenuController};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    rc::Rc,
};

mod code;
use code::{Code, Writing};

type Chosen = (PathBuf, u64);
type Read = Result<Detail, String>;

pub(crate) const HEADER: f32 = 40.0;
const DETAIL: f32 = 0.5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tab {
    Summary,
    Code,
}

type ReviewKey = (Chosen, String, usize, u64);

/// Why the buttons rest, or what one of them asks first.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    act: Act,
    title: String,
    consequence: String,
}

/// Opens the page that shows the diff behind a link.
pub type ReadDiff = Rc<dyn Fn(&str)>;

#[derive(Clone)]
pub struct PullRequests(Rc<Inner>);

struct Inner {
    views: SavedViewMenu<PullRequestFilters>,
    git: GitControls,
    projects: Option<LocalProjects>,
    merged: Rc<dyn Fn()>,
    search: TextEditingController,
    typed: Signal<String>,
    shown: Signal<Shown>,
    state_menu: MenuController,
    merge_menu: MenuController,
    method: Signal<Method>,
    chosen: Signal<Option<Chosen>>,
    /// The address of the last one that was shown.
    url: RefCell<Option<(Chosen, String)>>,
    /// Changes when the list or the open one should be read again.
    revision: Signal<u64>,
    listing: Lookup<(&'static str, u64), Listing>,
    detail: Lookup<(Chosen, u64), Read>,
    /// The changed files that show their lines.
    opened: Signal<BTreeSet<String>>,
    changes: Lookup<(Chosen, u64), Result<Changes, String>>,
    threads: Lookup<(Chosen, u64), Result<Vec<Thread>, String>>,
    /// Labels and people, once one of their menus was opened.
    choices: Lookup<(PathBuf, u64), Result<Choices, String>>,
    choosing: Signal<bool>,
    stack: Lookup<(Chosen, u64), Stack>,
    stack_menu: MenuController,
    label_menu: MenuController,
    people_menu: MenuController,
    sort: Signal<Sort>,
    sort_menu: MenuController,
    tab: Signal<Tab>,
    writing: Signal<Option<Writing>>,
    note: TextEditingController,
    /// Resolved conversations that are shown all the same.
    unfolded: Signal<BTreeSet<usize>>,
    reviews: RefCell<HashMap<ReviewKey, Option<Rc<ReviewFile>>>>,
    comment: TextEditingController,
    asked: Signal<Option<Asked>>,
    focus: (FocusNode, FocusNode),
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
    waiting: RefCell<Option<(Chosen, Act)>>,
}

pub(crate) fn say(text: &str, size: f32, weight: FontWeight, color: Color) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(size)
                .line_height_absolute(size + 6.0)
                .font_weight(weight)
                .color(color),
        )
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
}

pub(crate) fn small(text: &str) -> Widget {
    say(text, 12.0, FontWeight::W400, muted_color())
}

pub(crate) fn prose(text: &str) -> Widget {
    Text::new(text)
        .style(
            typography::interface()
                .font_size(13.0)
                .line_height_absolute(19.0)
                .color(muted_color()),
        )
        .into()
}

pub(crate) fn green() -> Color {
    crate::theme::rgba(5, 150, 105, 255)
}

fn amber() -> Color {
    crate::theme::rgba(217, 119, 6, 255)
}

fn state_mark(state: State, is_draft: bool) -> (&'static str, Color, &'static str) {
    match state {
        State::Open if is_draft => ("git-pull-request-draft", muted_color(), "Draft"),
        State::Open => ("git-pull-request-arrow", green(), "Open"),
        State::Closed => ("git-pull-request-closed", destructive_color(), "Closed"),
        State::Merged => ("git-merge", crate::theme::rgba(124, 58, 237, 255), "Merged"),
    }
}

fn check_mark(state: CheckState) -> (&'static str, Color, &'static str) {
    match state {
        CheckState::Passing => ("circle-check", green(), "Passed"),
        CheckState::Pending => ("circle-dashed", amber(), "Running"),
        CheckState::Failing => ("x", destructive_color(), "Failed"),
    }
}

fn decision_words(decision: Decision) -> (&'static str, Color) {
    match decision {
        Decision::Approved => ("Approved", green()),
        Decision::ChangesRequested => ("Changes requested", destructive_color()),
        Decision::ReviewRequired => ("Review required", amber()),
    }
}

/// "3h" for a time that GitHub wrote.
pub(crate) fn since(at: &str) -> Option<String> {
    let at = at.parse::<jiff::Timestamp>().ok()?.as_millisecond();
    Some(age(u64::try_from(at).ok()?, now_millis()))
}

pub(crate) fn counts(additions: u64, deletions: u64) -> Widget {
    let count = |text: String, color| {
        Widget::from(Text::new(text).style(typography::monospace().font_size(12.0).color(color)))
    };
    Row::new([
        count(format!("+{additions}"), crate::theme::added(green())),
        count(
            format!("-{deletions}"),
            crate::theme::removed(destructive_color()),
        ),
    ])
    .spacing(4.0)
    .main_axis_size(MainAxisSize::Min)
    .into()
}

pub(crate) fn field(
    input: &TextEditingController,
    label: &str,
    placeholder: &str,
    height: f32,
    changed: Option<Signal<String>>,
) -> Widget {
    let several = height > 40.0;
    let mut editor = EditableText::new(input.clone())
        .center_single_line_vertically(true)
        .placeholder(placeholder)
        .placeholder_color(muted_color())
        .size(Size::new(0.0, height))
        .content_padding(EdgeInsets::symmetric(10.0, if several { 8.0 } else { 0.0 }))
        .style(typography::interface().font_size(14.0).color(ink_color()));
    if several {
        editor = editor
            .input_type(TextInputTypeHint::Multiline)
            .input_action(TextInputActionHint::Newline)
            .max_lines(None);
    }
    if let Some(changed) = changed {
        editor = editor.on_changed(move |text| {
            changed.set(text.to_owned());
        });
    }
    Container::new()
        .height(height)
        .decoration(
            BoxDecoration::new()
                .color(white_color())
                .border(Border::new(1.0, rule_color()))
                .border_radius(BorderRadius::circular(8.0)),
        )
        .child(Widget::from(editor).accessibility_label(label))
        .into()
}

pub(crate) fn square(label: &str, glyph: &str, press: impl Fn() + 'static) -> Widget {
    Button::with_child(label, icon(glyph, 16.0, muted_color()))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Outline)
                .fixed_size(Size::new(32.0, 32.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(press)
        .into()
}

pub(crate) fn choice_menu<T: Copy + PartialEq + 'static>(
    menu: &MenuController,
    width: f32,
    trigger: Widget,
    options: Vec<(T, &'static str)>,
    current: Signal<T>,
) -> Widget {
    let close = menu.clone();
    #[expect(clippy::cast_precision_loss, reason = "a menu has few rows")]
    let height = 32.0 * options.len() as f32 + 10.0;
    popover::panel(menu, Size::new(width, height), trigger, move || {
        let rows = options.iter().map(|&(option, label)| {
            let (close, current) = (close.clone(), current.clone());
            let mut line = vec![Widget::from(Expanded::new(say(
                label,
                14.0,
                FontWeight::W400,
                ink_color(),
            )))];
            if current.get() == option {
                line.push(icon("check", 14.0, ink_color()));
            }
            Button::with_child(
                label,
                Row::new(line)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into(),
            )
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(32.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0)),
            )
            .on_click(move || {
                close.close();
                current.set(option);
            })
            .into()
        });
        Container::new()
            .padding(EdgeInsets::all(4.0))
            .child(
                Column::new(rows.collect::<Vec<Widget>>())
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    })
}

pub(crate) fn notice(title: &str, detail: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::symmetric(24.0, 72.0))
        .child(
            Column::new([
                say(title, 16.0, FontWeight::W500, ink_color()),
                Text::new(detail)
                    .style(
                        typography::interface()
                            .font_size(14.0)
                            .line_height_absolute(20.0)
                            .color(muted_color()),
                    )
                    .align(TextAlign::Center)
                    .into(),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

pub(crate) fn problem_line(problem: &str) -> Widget {
    Text::new(problem)
        .style(
            typography::interface()
                .font_size(12.0)
                .line_height_absolute(18.0)
                .color(destructive_color()),
        )
        .into()
}

pub(crate) fn heading(text: &str) -> Widget {
    Container::new()
        .padding(EdgeInsets::from_ltrb(0.0, 16.0, 0.0, 8.0))
        .child(say(text, 12.0, FontWeight::W500, muted_color()))
        .into()
}

/// What the open pull request's panel is drawn from.
struct Parts<'a> {
    changes: Option<&'a Result<Changes, String>>,
    threads: Option<&'a Result<Vec<Thread>, String>>,
    choices: Option<&'a Result<Choices, String>>,
    stack: Option<&'a Rc<Stack>>,
    clipboard: &'a ClipboardWriter,
    start: &'a StartThread,
    read: &'a ReadDiff,
}

impl PullRequests {
    fn runner(&self, root: &std::path::Path) -> Result<Runner, String> {
        self.0.git.runner(root).map_err(|error| error.to_string())
    }

    /// `merged` is told after each merge made here.
    pub fn new(
        git: GitControls,
        projects: Option<LocalProjects>,
        preferences: Preferences,
        merged: Rc<dyn Fn()>,
    ) -> Self {
        Self(Rc::new(Inner {
            views: SavedViewMenu::new(
                preferences,
                "Saved pull request views:",
                |settings| &settings.pull_request_views,
                |settings| &mut settings.pull_request_views,
            ),
            git,
            projects,
            merged,
            search: TextEditingController::new(),
            typed: Signal::new(String::new()),
            shown: Signal::new(Shown::Open),
            state_menu: MenuController::new(),
            merge_menu: MenuController::new(),
            method: Signal::new(Method::Squash),
            chosen: Signal::new(None),
            url: RefCell::default(),
            revision: Signal::new(0),
            listing: Lookup::default(),
            detail: Lookup::default(),
            opened: Signal::new(BTreeSet::new()),
            changes: Lookup::default(),
            threads: Lookup::default(),
            choices: Lookup::default(),
            stack: Lookup::default(),
            stack_menu: MenuController::new(),
            choosing: Signal::new(false),
            label_menu: MenuController::new(),
            people_menu: MenuController::new(),
            sort: Signal::new(Sort::default()),
            sort_menu: MenuController::new(),
            tab: Signal::new(Tab::Summary),
            writing: Signal::new(None),
            note: TextEditingController::new(),
            unfolded: Signal::new(BTreeSet::new()),
            reviews: RefCell::default(),
            comment: TextEditingController::new(),
            asked: Signal::new(None),
            focus: (FocusNode::new(), FocusNode::new()),
            busy: Signal::new(false),
            problem: Signal::new(None),
            waiting: RefCell::default(),
        }))
    }

    /// The address, or only the number, of the one that is open.
    pub fn reference(&self, number: bool) -> Option<String> {
        let chosen = self.0.chosen.get()?;
        if number {
            return Some(chosen.1.to_string());
        }
        self.0
            .url
            .borrow()
            .clone()
            .filter(|(of, _)| *of == chosen)
            .map(|(_, url)| url)
    }

    pub fn refresh(&self) {
        self.0
            .revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    fn choose(&self, chosen: Option<Chosen>) {
        self.0.comment.clear();
        self.0.problem.set(None);
        self.0.asked.set(None);
        self.0.opened.set(BTreeSet::new());
        self.0.unfolded.set(BTreeSet::new());
        self.0.tab.set(Tab::Summary);
        self.write(None);
        self.0.chosen.set(chosen);
    }

    /// Start one action. The next build carries it to the background.
    fn act(&self, chosen: &Chosen, act: Act) {
        if self.0.busy.get() {
            return;
        }
        self.0.waiting.replace(Some((chosen.clone(), act)));
        self.0.problem.set(None);
        self.0.busy.set(true);
    }

    fn ask(&self, asked: Asked) {
        self.0.asked.set(Some(asked));
    }

    /// Runs while the page builds.
    fn carry_out(&self, cx: &BuildContext) {
        self.0.busy.get();
        let Some((chosen, act)) = self.0.waiting.take() else {
            return;
        };
        let runner = self
            .0
            .git
            .runner(&chosen.0)
            .map_err(|error| error.to_string());
        let spoken = matches!(
            act,
            Act::Comment(_) | Act::Approve(_) | Act::RequestChanges(_)
        );
        let noted = matches!(act, Act::Note { .. } | Act::Answer { .. });
        let merge = matches!(act, Act::Merge(_) | Act::MergeStack(..));
        let page = self.clone();
        let _ = cx.spawn_blocking(
            move || {
                runner.and_then(|runner| {
                    runner
                        .act_on_pull_request(chosen.1, &act)
                        .map_err(|error| error.to_string())
                })
            },
            move |done, _| {
                page.0.busy.set(false);
                match done.unwrap_or_else(|_| Err("The action stopped early.".into())) {
                    Ok(()) => {
                        if spoken {
                            page.0.comment.clear();
                        }
                        if merge {
                            (page.0.merged)();
                        }
                        if noted {
                            page.write(None);
                        }
                        page.refresh();
                    }
                    Err(problem) => {
                        page.0.problem.set(Some(problem));
                    }
                }
            },
        );
    }

    /// The whole page. `inset` leaves room for the sidebar's button.
    pub fn view(
        &self,
        cx: &BuildContext,
        inset: f32,
        clipboard: &ClipboardWriter,
        start: &StartThread,
        read_diff: &ReadDiff,
    ) -> Widget {
        self.carry_out(cx);
        let shown = self.0.shown.get();
        let revision = self.0.revision.get();
        let projects = self
            .0
            .projects
            .as_ref()
            .and_then(|store| store.list().ok())
            .unwrap_or_default();
        let sources = projects
            .iter()
            .filter_map(|project| {
                let runner = self.0.git.runner(&project.root).ok()?;
                Some((project.root.clone(), project.title(), runner))
            })
            .collect::<Vec<_>>();
        let listing = self
            .0
            .listing
            .latest(cx, Some((shown.label(), revision)), move || {
                Some(pull_requests::list(sources, shown))
            });
        let chosen = self.0.chosen.get();
        let read = {
            let chosen = chosen.clone();
            let runner = chosen
                .as_ref()
                .map(|(root, _)| self.0.git.runner(root).map_err(|error| error.to_string()));
            let key = chosen.clone().map(|chosen| (chosen, revision));
            self.0.detail.latest(cx, key, move || {
                let (_, number) = chosen?;
                Some(runner?.and_then(|runner| {
                    runner
                        .pull_request_detail(number)
                        .map_err(|error| error.to_string())
                }))
            })
        };
        // The lines are fetched once a file is opened, not for every glance.
        let changes = {
            let wanted = chosen.clone().filter(|_| !self.0.opened.get().is_empty());
            let runner = wanted
                .as_ref()
                .map(|(root, _)| self.0.git.runner(root).map_err(|error| error.to_string()));
            let key = wanted.clone().map(|wanted| (wanted, revision));
            self.0.changes.latest(cx, key, move || {
                let (_, number) = wanted?;
                Some(runner?.and_then(|runner| {
                    runner
                        .pull_request_changes(number)
                        .map_err(|error| error.to_string())
                }))
            })
        };
        let threads = {
            let chosen = chosen.clone();
            let runner = chosen.as_ref().map(|(root, _)| self.runner(root));
            let key = chosen.clone().map(|chosen| (chosen, revision));
            self.0.threads.latest(cx, key, move || {
                let (_, number) = chosen?;
                Some(runner?.and_then(|runner| {
                    runner
                        .pull_request_threads(number)
                        .map_err(|error| error.to_string())
                }))
            })
        };
        let stack = {
            let chosen = chosen.clone();
            let runner = chosen.as_ref().and_then(|(root, _)| self.runner(root).ok());
            let key = chosen.clone().map(|chosen| (chosen, revision));
            self.0
                .stack
                .latest(cx, key, move || runner?.pull_request_stack(chosen?.1))
        };
        let choices = {
            let root = chosen.clone().filter(|_| self.0.choosing.get());
            let root = root.map(|(root, _)| root);
            let runner = root.as_ref().map(|root| self.runner(root));
            self.0
                .choices
                .latest(cx, root.map(|root| (root, revision)), move || {
                    Some(runner?.and_then(|runner| {
                        runner
                            .pull_request_choices()
                            .map_err(|error| error.to_string())
                    }))
                })
        };
        let list = self.list(
            inset,
            projects.is_empty(),
            listing.as_deref(),
            chosen.as_ref(),
        );
        let Some(chosen) = chosen else {
            return list;
        };
        let panel = self.panel(
            &chosen,
            read.as_deref(),
            &Parts {
                changes: changes.as_deref(),
                threads: threads.as_deref(),
                choices: choices.as_deref(),
                stack: stack.as_ref(),
                clipboard,
                start,
                read: read_diff,
            },
        );
        beside(list, panel)
    }

    fn list(
        &self,
        inset: f32,
        no_projects: bool,
        listing: Option<&Listing>,
        chosen: Option<&Chosen>,
    ) -> Widget {
        let shown = self.0.shown.get();
        let page = self.clone();
        let state = Button::with_child(
            format!("Filter by state: {}", shown.label()),
            Row::new([
                say(shown.label(), 14.0, FontWeight::W400, ink_color()),
                icon("chevron-down", 14.0, muted_color()),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Outline)
                .height(32.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0)),
        )
        .on_click(popover::toggle(&self.0.state_menu));
        let views = {
            let page = self.clone();
            let filters = PullRequestFilters {
                shown,
                sort: self.0.sort.get(),
            };
            let show = Rc::new(move |view: &SavedView<PullRequestFilters>| {
                page.0.search.set_text(view.search.clone());
                page.0.typed.set(view.search.clone());
                page.0.shown.set(view.filters.shown);
                page.0.sort.set(view.filters.sort);
            });
            self.0.views.view(&self.0.typed.get(), filters, show)
        };
        let controls = Row::new([
            Widget::from(Expanded::new(field(
                &self.0.search,
                "Search pull requests",
                "Search pull requests, or label:bug",
                32.0,
                Some(self.0.typed.clone()),
            ))),
            choice_menu(
                &self.0.state_menu,
                160.0,
                state.into(),
                Shown::ALL.map(|shown| (shown, shown.label())).to_vec(),
                self.0.shown.clone(),
            ),
            choice_menu(
                &self.0.sort_menu,
                200.0,
                square("Sort pull requests", "arrow-up-down", {
                    let toggle = popover::toggle(&self.0.sort_menu);
                    move || toggle()
                }),
                Sort::ALL.map(|sort| (sort, sort.label())).to_vec(),
                self.0.sort.clone(),
            ),
            views,
            square("Refresh pull requests", "refresh-cw", move || {
                page.refresh()
            }),
        ])
        .spacing(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let mut rows = vec![Widget::from(
            Container::new()
                .padding(EdgeInsets::from_ltrb(0.0, 12.0, 0.0, 12.0))
                .child(controls),
        )];
        rows.extend(self.rows(no_projects, listing, chosen));
        Column::new([
            Widget::from(
                Container::new()
                    .height(HEADER)
                    .padding(EdgeInsets::only(inset, 0.0, 16.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .child(say("Pull requests", 14.0, FontWeight::W500, ink_color())),
            ),
            Expanded::new(SingleChildScrollView::new(
                Container::new()
                    .padding(EdgeInsets::from_ltrb(16.0, 0.0, 16.0, 24.0))
                    .child(
                        Column::new(rows)
                            .main_axis_size(MainAxisSize::Min)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    ),
            ))
            .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    fn rows(
        &self,
        no_projects: bool,
        listing: Option<&Listing>,
        chosen: Option<&Chosen>,
    ) -> Vec<Widget> {
        if no_projects {
            return vec![notice(
                "No projects in this workspace",
                "Add a project, and the pull requests from its repository appear here.",
            )];
        }
        let Some(listing) = listing else {
            return vec![notice("Loading pull requests…", "")];
        };
        let typed = self.0.typed.get();
        let query = pull_request_query::parse(&typed);
        let found = listing.matching(&query.text, &query.filters);
        let mut rows = listing
            .problems
            .iter()
            .map(|problem| {
                Container::new()
                    .padding(EdgeInsets::from_ltrb(12.0, 0.0, 12.0, 8.0))
                    .child(problem_line(problem))
                    .into()
            })
            .collect::<Vec<Widget>>();
        if found.is_empty() {
            if !rows.is_empty() && listing.entries.is_empty() {
                return rows;
            }
            rows.push(if !listing.hosted {
                notice(
                    "No GitHub repositories",
                    "Pull requests from projects with a GitHub remote appear here.",
                )
            } else if !typed.trim().is_empty() {
                notice(
                    &format!("Nothing matches “{}”", typed.trim()),
                    "Try fewer words, or search by number, author or label.",
                )
            } else if self.0.shown.get() == Shown::All {
                notice(
                    "No pull requests",
                    "Pull requests from every project in this workspace appear here.",
                )
            } else {
                notice(
                    "Nothing under these filters",
                    "Widen the state filter to see more.",
                )
            });
            return rows;
        }
        for group in Group::ALL {
            let mut members = found
                .iter()
                .copied()
                .filter(|entry| listing.group(entry) == group)
                .collect::<Vec<_>>();
            self.0
                .sort
                .get()
                .arrange(group, !query.text.is_empty(), &mut members);
            if members.is_empty() {
                continue;
            }
            let glyph = match group {
                Group::Authored => "pen-line",
                Group::ReviewRequested => "eye",
                Group::Others => "users",
            };
            rows.push(group_heading(glyph, group.label(), members.len()));
            rows.extend(members.into_iter().map(|entry| self.row(entry, chosen)));
            rows.push(SizedBox::new().height(12.0).into());
        }
        rows
    }

    fn row(&self, entry: &Entry, chosen: Option<&Chosen>) -> Widget {
        let request = &entry.request;
        let target = (entry.project.clone(), request.number);
        let selected = chosen == Some(&target);
        let (glyph, color, _) = state_mark(request.state, request.is_draft);
        let mut name = vec![
            Widget::from(
                Text::new(format!("#{}", request.number))
                    .style(typography::monospace().font_size(12.0).color(muted_color())),
            ),
            Flexible::new(say(&request.title, 14.0, FontWeight::W400, ink_color())).into(),
        ];
        if let Some(checks) = overall(&request.checks) {
            let (glyph, color, _) = check_mark(checks);
            name.push(icon(glyph, 14.0, color));
        }
        let mut second = vec![
            small(&request.author.login),
            small(&entry.project_title),
            Expanded::new(small(&format!(
                "{} → {}",
                request.head_ref_name, request.base_ref_name
            )))
            .into(),
        ];
        if let Some(decision) = request.review_decision {
            let (words, color) = decision_words(decision);
            second.push(say(words, 12.0, FontWeight::W400, color));
        }
        if let Some(since) = since(&request.updated_at) {
            second.push(small(&since));
        }
        let line = |parts: Vec<Widget>| {
            Widget::from(
                Row::new(parts)
                    .spacing(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            )
        };
        let first = vec![
            Widget::from(Expanded::new(line(name))),
            counts(request.additions, request.deletions),
        ];
        let page = self.clone();
        Button::with_child(
            format!("Open pull request {}: {}", request.number, request.title),
            Row::new([
                icon(glyph, 16.0, color),
                Expanded::new(
                    Column::new([line(first), line(second)])
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                )
                .into(),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(if selected {
                    crate::theme::rgba(244, 244, 245, 255)
                } else {
                    Color::TRANSPARENT
                })
                .height(56.0)
                .padding(EdgeInsets::symmetric(12.0, 0.0)),
        )
        .on_click(move || page.choose(Some(target.clone())))
        .into()
    }

    fn panel(&self, chosen: &Chosen, read: Option<&Read>, with: &Parts<'_>) -> Widget {
        let page = self.clone();
        let mut bar = vec![say(
            &format!("#{}", chosen.1),
            14.0,
            FontWeight::W500,
            ink_color(),
        )];
        bar.push(SizedBox::new().width(6.0).into());
        bar.extend(
            with.stack
                .and_then(|stack| self.stack(chosen, stack, stack.position(chosen.1)?)),
        );
        bar.push(Expanded::new(SizedBox::shrink()).into());
        if let Some(Ok(detail)) = read {
            let url = detail.summary.url.clone();
            let (open, link) = (with.read.clone(), url.clone());
            bar.push(ghost("Read the whole diff", "file-diff", move || {
                open(&link);
            }));
            bar.push(ghost("Open on GitHub", "external-link", move || {
                if let Err(error) = open::that_detached(&url) {
                    eprintln!("Butler: could not open the browser: {error}");
                }
            }));
        }
        bar.push(ghost("Close pull request panel", "x", move || {
            page.choose(None);
        }));
        let body = match read {
            None => notice("Loading pull request…", ""),
            Some(Err(problem)) => notice("Could not load the pull request", problem),
            Some(Ok(detail)) => self.detail(chosen, detail, with),
        };
        Column::new([
            Widget::from(
                Container::new()
                    .height(HEADER)
                    .padding(EdgeInsets::only(16.0, 0.0, 8.0, 0.0))
                    .child(Row::new(bar).cross_axis_alignment(CrossAxisAlignment::Center)),
            ),
            Expanded::new(SingleChildScrollView::new(
                Container::new()
                    .padding(EdgeInsets::from_ltrb(16.0, 4.0, 16.0, 24.0))
                    .child(body),
            ))
            .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    /// "2/3": the pull requests that this one builds on and those over it.
    fn stack(&self, chosen: &Chosen, stack: &Rc<Stack>, position: usize) -> Option<Widget> {
        let size = stack.layers.len();
        let anchor = Button::with_child(
            format!("Stack {}, layer {position} of {size}", stack.number),
            Row::new([
                icon("layers", 14.0, muted_color()),
                small(&format!("{position}/{size}")),
            ])
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            quiet()
                .height(28.0)
                .padding(EdgeInsets::symmetric(8.0, 0.0)),
        )
        .on_click(crate::popover::toggle(&self.0.stack_menu));
        #[expect(clippy::cast_precision_loss, reason = "a handful of layers")]
        let height = (size as f32).mul_add(44.0, 80.0).min(400.0);
        let idle = !self.0.busy.get();
        let method = self.0.method.get();
        let (page, stack, chosen) = (self.clone(), stack.clone(), chosen.clone());
        Some(crate::popover::panel(
            &self.0.stack_menu,
            Size::new(320.0, height),
            anchor.into(),
            move || {
                let rows = stack.layers.iter().map(|layer| {
                    let (glyph, color, state) = state_mark(layer.state, layer.is_draft);
                    let target = (chosen.0.clone(), layer.number);
                    let here = target == chosen;
                    let page = page.clone();
                    let words = Column::new([
                        say(
                            &layer.title,
                            13.0,
                            if here {
                                FontWeight::W500
                            } else {
                                FontWeight::W400
                            },
                            ink_color(),
                        ),
                        small(&format!("#{} · {} · {state}", layer.number, layer.branch)),
                    ])
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch);
                    Widget::from(
                        Button::with_child(
                            format!("#{} {}", layer.number, layer.title),
                            Row::new([icon(glyph, 16.0, color), Expanded::new(words).into()])
                                .spacing(8.0)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .into(),
                        )
                        .style(
                            quiet()
                                .height(44.0)
                                .border_radius(6.0)
                                .padding(EdgeInsets::symmetric(8.0, 0.0)),
                        )
                        .on_click(move || {
                            page.0.stack_menu.close();
                            if !here {
                                page.choose(Some(target.clone()));
                            }
                        }),
                    )
                });
                let title = Container::new()
                    .height(28.0)
                    .padding(EdgeInsets::symmetric(8.0, 6.0))
                    .child(small(&format!("Stack #{}", stack.number)));
                let mut parts = vec![Widget::from(title)];
                parts.extend(rows);
                let button = |label: &str, count: Option<usize>, asked: Asked| {
                    let page = page.clone();
                    Button::new(label)
                        .style(plain())
                        .enabled(idle && count.is_some())
                        .on_click(move || {
                            page.0.stack_menu.close();
                            page.ask(asked.clone());
                        })
                        .into()
                };
                let several = |count: Option<usize>| match count {
                    Some(1) => "1 pull request".to_owned(),
                    count => format!("{} pull requests", count.unwrap_or_default()),
                };
                let merged = stack.mergeable(chosen.1).map(|layers| layers.len());
                let moved = stack.rebasable().map(|layers| layers.len());
                let acts: [Widget; 2] = [
                    button(
                        "Merge stack",
                        merged,
                        Asked {
                            act: Act::MergeStack((*stack).clone(), method),
                            title: format!("Merge {}?", several(merged)),
                            consequence: format!(
                                "{}: #{} and the unmerged ones under it go into {}. GitHub checks their rules first, and moves the rest of the stack afterwards.",
                                method.label(),
                                chosen.1,
                                stack.base
                            ),
                        },
                    ),
                    button(
                        "Rebase stack",
                        moved,
                        Asked {
                            act: Act::RebaseStack((*stack).clone()),
                            title: format!("Rebase {}?", several(moved)),
                            consequence: format!(
                                "Each branch moves onto the one under it, the lowest onto {}. This rewrites their history on GitHub and may start checks again. If one does not apply, those before it stay moved.",
                                stack.base
                            ),
                        },
                    ),
                ];
                parts.push(
                    Container::new()
                        .padding(EdgeInsets::from_ltrb(8.0, 6.0, 8.0, 6.0))
                        .child(Row::new(acts).spacing(8.0))
                        .into(),
                );
                SingleChildScrollView::new(
                    Container::new().padding(EdgeInsets::all(4.0)).child(
                        Column::new(parts)
                            .main_axis_size(MainAxisSize::Min)
                            .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    ),
                )
                .into()
            },
        ))
    }

    fn detail(&self, chosen: &Chosen, detail: &Detail, with: &Parts<'_>) -> Widget {
        let request = &detail.summary;
        *self.0.url.borrow_mut() = Some((chosen.clone(), request.url.clone()));
        let (glyph, color, state) = state_mark(request.state, request.is_draft);
        let markdown = chat_markdown_view::Page {
            clipboard: with.clipboard,
            files: None,
            tasks: None,
        };
        let mut facts = vec![
            icon(glyph, 14.0, color),
            say(state, 12.0, FontWeight::W500, color),
            Flexible::new(small(&format!(
                "{} wants to merge {} into {}",
                request.author.login, request.head_ref_name, request.base_ref_name
            )))
            .into(),
        ];
        if let Some(decision) = request.review_decision {
            let (words, color) = decision_words(decision);
            facts.push(say(words, 12.0, FontWeight::W400, color));
        }
        let mut parts = vec![
            Text::new(&request.title)
                .style(
                    typography::interface()
                        .font_size(18.0)
                        .line_height_absolute(26.0)
                        .font_weight(FontWeight::W600)
                        .color(ink_color()),
                )
                .into(),
            Container::new()
                .padding(EdgeInsets::from_ltrb(0.0, 4.0, 0.0, 12.0))
                .child(
                    Row::new(facts)
                        .spacing(6.0)
                        .cross_axis_alignment(CrossAxisAlignment::Center),
                )
                .into(),
            self.actions(chosen, detail, with.start),
        ];
        if request.state == State::Open
            && let Some(blocked) = detail.blocked()
        {
            parts.push(SizedBox::new().height(8.0).into());
            parts.push(prose(&blocked));
        }
        if let Some(problem) = self.0.problem.get() {
            parts.push(SizedBox::new().height(8.0).into());
            parts.push(problem_line(&problem));
        }
        parts.push(SizedBox::new().height(12.0).into());
        parts.push(self.tabs(detail.files.len(), with.threads));
        if self.0.tab.get() == Tab::Code {
            parts.extend(self.code(&Code {
                chosen,
                detail,
                changes: with.changes,
                threads: with.threads,
                markdown: &markdown,
            }));
            return Column::new(parts)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into();
        }
        parts.push(heading("Description"));
        parts.push(if detail.body.trim().is_empty() {
            prose("No description.")
        } else {
            chat_markdown_view::view(&detail.body, false, &markdown)
        });
        let labels: Vec<_> = request
            .labels
            .iter()
            .map(|label| label.name.clone())
            .collect();
        parts.push(
            self.edited(chosen, with, "Labels", &labels, |name, on| Act::Label {
                name,
                on,
            }),
        );
        let people: Vec<_> = request.reviewers().map(str::to_owned).collect();
        parts.push(
            self.edited(chosen, with, "Reviewers", &people, |login, on| {
                Act::Reviewer { login, on }
            }),
        );
        parts.push(heading("Checks"));
        if request.checks.is_empty() {
            parts.push(prose("No checks reported."));
        }
        parts.extend(request.checks.iter().map(check_row));
        parts.push(heading("Conversation"));
        parts.extend(conversation(&detail.conversation(), &markdown));
        parts.push(self.reply_form(chosen, request));
        Column::new(parts)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }

    fn tabs(&self, files: usize, threads: Option<&Result<Vec<Thread>, String>>) -> Widget {
        let open = threads
            .and_then(|threads| threads.as_ref().ok())
            .map_or(0, |all| {
                all.iter().filter(|thread| !thread.resolved).count()
            });
        let mut code = format!("Code ({files})");
        if open > 0 {
            code += &format!(" · {open} open");
        }
        let tab = |name: String, tab: Tab| {
            let (current, active) = (self.0.tab.clone(), self.0.tab.get() == tab);
            Widget::from(
                Button::new(name)
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .height(28.0)
                            .padding(EdgeInsets::symmetric(10.0, 0.0))
                            .foreground(if active { ink_color() } else { muted_color() })
                            .background(if active {
                                crate::theme::rgba(244, 244, 245, 255)
                            } else {
                                Color::TRANSPARENT
                            }),
                    )
                    .on_click(move || {
                        current.set(tab);
                    }),
            )
        };
        row_of(vec![
            tab("Summary".into(), Tab::Summary),
            tab(code, Tab::Code),
        ])
    }

    /// Names with a menu that adds and removes them.
    fn edited(
        &self,
        chosen: &Chosen,
        with: &Parts<'_>,
        title: &'static str,
        names: &[String],
        act: fn(String, bool) -> Act,
    ) -> Widget {
        let labels = title == "Labels";
        let menu = if labels {
            &self.0.label_menu
        } else {
            &self.0.people_menu
        };
        let (toggle, page) = (popover::toggle(menu), self.clone());
        let trigger = Button::with_child(
            if labels {
                "Change labels"
            } else {
                "Request a review"
            },
            icon("pencil", 12.0, muted_color()),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .fixed_size(Size::new(20.0, 20.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(move || {
            page.0.choosing.set(true);
            toggle();
        });
        let offered = with.choices.map(|choices| {
            choices.as_ref().map(|choices| {
                let all = if labels {
                    &choices.labels
                } else {
                    &choices.people
                };
                let mut all = all.clone();
                all.extend(
                    names
                        .iter()
                        .filter(|name| !all.contains(name))
                        .cloned()
                        .collect::<Vec<_>>(),
                );
                all
            })
        });
        let offered = match offered {
            Some(Ok(all)) => Ok(all),
            Some(Err(problem)) => Err(problem.clone()),
            None => Err("Loading…".to_owned()),
        };
        #[expect(clippy::cast_precision_loss, reason = "the menu is capped")]
        let height = offered.as_ref().map_or(56.0, |all| {
            (all.len().max(1) as f32 * 32.0 + 10.0).min(320.0)
        });
        let (page, chosen, current) = (self.clone(), chosen.clone(), names.to_vec());
        let panel = popover::panel(menu, Size::new(240.0, height), trigger.into(), move || {
            let rows: Vec<Widget> = match &offered {
                Err(words) => vec![prose(words)],
                Ok(all) if all.is_empty() => vec![prose(if labels {
                    "This repository has no labels."
                } else {
                    "Nobody else has access to this repository."
                })],
                Ok(all) => {
                    let row = |name: &String| {
                        let on = current.contains(name);
                        let mut line = vec![Widget::from(Expanded::new(say(
                            name,
                            14.0,
                            FontWeight::W400,
                            ink_color(),
                        )))];
                        if on {
                            line.push(icon("check", 14.0, ink_color()));
                        }
                        let (page, chosen, name) = (page.clone(), chosen.clone(), name.clone());
                        Button::with_child(
                            format!("{} {name}", if on { "Remove" } else { "Add" }),
                            Row::new(line)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .into(),
                        )
                        .style(
                            ButtonStyle::new()
                                .variant(ButtonVariant::Ghost)
                                .height(32.0)
                                .padding(EdgeInsets::symmetric(8.0, 0.0)),
                        )
                        .on_click(move || page.act(&chosen, act(name.clone(), !on)))
                        .into()
                    };
                    all.iter().map(row).collect()
                }
            };
            SingleChildScrollView::new(
                Container::new().padding(EdgeInsets::all(4.0)).child(
                    Column::new(rows)
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                ),
            )
            .into()
        });
        Column::new([
            Widget::from(
                Row::new([
                    heading(title),
                    Container::new()
                        .padding(EdgeInsets::only(0.0, 0.0, 0.0, 7.0))
                        .child(panel)
                        .into(),
                ])
                .spacing(4.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::End),
            ),
            prose(&if names.is_empty() {
                "None".to_owned()
            } else {
                names.join(", ")
            }),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Start)
        .into()
    }

    fn actions(&self, chosen: &Chosen, detail: &Detail, start: &StartThread) -> Widget {
        let request = &detail.summary;
        let idle = !self.0.busy.get();
        let mut buttons = Vec::new();
        let button = |label: &str, act: Act| {
            let (page, chosen) = (self.clone(), chosen.clone());
            Widget::from(
                Button::new(label)
                    .style(plain())
                    .enabled(idle)
                    .on_click(move || page.act(&chosen, act.clone())),
            )
        };
        match request.state {
            State::Open => {
                if request.is_draft {
                    buttons.push(button("Ready for review", Act::Ready));
                } else {
                    let method = self.0.method.get();
                    let page = self.clone();
                    let asked = Asked {
                        act: Act::Merge(method),
                        title: format!("Merge pull request #{}?", request.number),
                        consequence: format!(
                            "{}: \"{}\" goes into {} on GitHub. This cannot be undone from Butler.",
                            method.label(),
                            request.title,
                            request.base_ref_name
                        ),
                    };
                    buttons.push(
                        Button::new(method.label())
                            .style(primary_footer_style(false))
                            .enabled(idle && detail.blocked().is_none())
                            .on_click(move || page.ask(asked.clone()))
                            .into(),
                    );
                    buttons.push(choice_menu(
                        &self.0.merge_menu,
                        220.0,
                        Button::with_child(
                            "Choose how to merge",
                            icon("chevron-down", 14.0, muted_color()),
                        )
                        .style(
                            plain()
                                .fixed_size(Size::new(28.0, 28.0))
                                .padding(EdgeInsets::ZERO),
                        )
                        .on_click(popover::toggle(&self.0.merge_menu))
                        .into(),
                        Method::ALL.map(|method| (method, method.label())).to_vec(),
                        self.0.method.clone(),
                    ));
                    buttons.push(button("Convert to draft", Act::Draft));
                }
                let page = self.clone();
                let asked = Asked {
                    act: Act::Close,
                    title: format!("Close pull request #{}?", request.number),
                    consequence: "It is closed on GitHub without merging. It can be reopened."
                        .into(),
                };
                buttons.push(
                    Button::new("Close")
                        .style(plain())
                        .enabled(idle)
                        .on_click(move || page.ask(asked.clone()))
                        .into(),
                );
            }
            State::Closed => buttons.push(button("Reopen", Act::Reopen)),
            State::Merged => {}
        }
        if request.state == State::Open {
            if !request.is_draft && detail.waits() {
                let (page, method) = (self.clone(), self.0.method.get());
                let asked = Asked {
                    act: Act::MergeWhenReady(method),
                    title: format!("Merge pull request #{} when it is ready?", request.number),
                    consequence: format!(
                        "GitHub merges it into {} on its own once its requirements are met.",
                        request.base_ref_name
                    ),
                };
                buttons.push(
                    Button::new("Enable auto-merge")
                        .style(plain())
                        .enabled(idle)
                        .on_click(move || page.ask(asked.clone()))
                        .into(),
                );
            }
            buttons.push(button("Check out", Act::CheckOut));
            let (start, root, prompt) = (start.clone(), chosen.0.clone(), detail.prompt());
            buttons.push(
                Button::new("Start thread")
                    .style(plain())
                    .on_click(move || start(root.clone(), prompt.clone()))
                    .into(),
            );
        }
        if buttons.is_empty() {
            return SizedBox::shrink().into();
        }
        if !idle {
            buttons.push(small("Working…"));
        }
        row_of(buttons)
    }

    fn reply_form(&self, chosen: &Chosen, request: &Summary) -> Widget {
        let idle = !self.0.busy.get();
        let button = |label: &str, make: fn(String) -> Act, needs_words: bool| {
            let (page, chosen) = (self.clone(), chosen.clone());
            Widget::from(
                Button::new(label)
                    .style(plain())
                    .enabled(idle)
                    .on_click(move || {
                        let text = page.0.comment.text().trim().to_owned();
                        if needs_words && text.is_empty() {
                            page.0.problem.set(Some("Write a comment first.".into()));
                            return;
                        }
                        page.act(&chosen, make(text));
                    }),
            )
        };
        let mut buttons = vec![button("Comment", Act::Comment, true)];
        if request.state == State::Open {
            buttons.push(button("Approve", Act::Approve, false));
            buttons.push(button("Request changes", Act::RequestChanges, true));
        }
        Column::new([
            SizedBox::new().height(8.0).into(),
            field(
                &self.0.comment,
                "Pull request comment",
                "Leave a comment",
                76.0,
                None,
            ),
            SizedBox::new().height(8.0).into(),
            row_of(buttons),
        ])
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    /// The question before a merge or a close.
    pub fn overlay(&self, workspace: Widget) -> Widget {
        let (Some(asked), Some(chosen)) = (self.0.asked.get(), self.0.chosen.get()) else {
            return workspace;
        };
        let (cancel, page) = (self.0.asked.clone(), self.clone());
        destructive_confirmation_overlay(
            workspace,
            asked.title,
            asked.consequence,
            self.0.focus.0.clone(),
            self.0.focus.1.clone(),
            Rc::new(move || {
                cancel.set(None);
            }),
            Rc::new(move || {
                page.0.asked.set(None);
                page.act(&chosen, asked.act.clone());
            }),
        )
    }
}

/// Buttons at their own width, on more lines where there is no room.
pub(crate) fn row_of(buttons: Vec<Widget>) -> Widget {
    let buttons = buttons
        .into_iter()
        .map(|button| Row::new([button]).main_axis_size(MainAxisSize::Min).into());
    Wrap::new(buttons.collect::<Vec<Widget>>())
        .spacing(8.0)
        .run_spacing(8.0)
        .into()
}

pub(crate) fn plain() -> ButtonStyle {
    ButtonStyle::new()
        .variant(ButtonVariant::Outline)
        .height(28.0)
        .padding(EdgeInsets::symmetric(10.0, 0.0))
}

/// A row of a menu, or a button that shows only its words.
fn quiet() -> ButtonStyle {
    ButtonStyle::new()
        .variant(ButtonVariant::Ghost)
        .background(Color::TRANSPARENT)
}

pub(crate) fn ghost(label: &str, glyph: &str, press: impl Fn() + 'static) -> Widget {
    Button::with_child(label, icon(glyph, 16.0, muted_color()))
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .fixed_size(Size::new(28.0, 28.0))
                .padding(EdgeInsets::ZERO),
        )
        .on_click(press)
        .into()
}

/// The chosen one beside the list where both fit, otherwise over it.
pub(crate) fn beside(list: Widget, panel: Widget) -> Widget {
    LayoutBuilder::new(move |_, room| {
        let width = room.max_width();
        let panel_width = if width < 720.0 { width } else { width * DETAIL };
        let mut parts: Vec<Widget> = Vec::new();
        if panel_width < width {
            parts.push(Expanded::new(list.clone()).into());
            parts.push(Container::new().width(1.0).color(rule_color()).into());
        }
        parts.push(
            SizedBox::new()
                .width((panel_width - 1.0).max(0.0))
                .child(panel.clone())
                .into(),
        );
        Row::new(parts)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    })
    .into()
}

pub(crate) fn group_heading(glyph: &str, label: &str, count: usize) -> Widget {
    Container::new()
        .padding(EdgeInsets::from_ltrb(12.0, 4.0, 0.0, 4.0))
        .child(
            Row::new([
                icon(glyph, 14.0, muted_color()),
                say(label, 12.0, FontWeight::W500, muted_color()),
                small(&count.to_string()),
                Expanded::new(Container::new().height(1.0).color(rule_color())).into(),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
        .into()
}

pub(crate) fn conversation(replies: &[Reply], page: &chat_markdown_view::Page<'_>) -> Vec<Widget> {
    if replies.is_empty() {
        return vec![prose("No comments yet.")];
    }
    let cards = replies.iter().map(|reply| {
        let mut line = vec![
            say(&reply.author, 12.0, FontWeight::W500, ink_color()),
            Expanded::new(small(reply.did)).into(),
        ];
        line.extend(since(&reply.at).map(|since| small(&since)));
        let mut card = vec![Widget::from(Row::new(line).spacing(6.0))];
        if !reply.body.trim().is_empty() {
            card.push(chat_markdown_view::view(&reply.body, false, page));
        }
        Container::new()
            .padding(EdgeInsets::all(12.0))
            .margin(EdgeInsets::only(0.0, 0.0, 0.0, 8.0))
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Column::new(card)
                    .spacing(6.0)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    });
    cards.collect()
}

fn check_row(check: &Check) -> Widget {
    let (glyph, color, words) = check_mark(check.state());
    let line = Row::new([
        icon(glyph, 14.0, color),
        Expanded::new(say(check.title(), 13.0, FontWeight::W400, ink_color())).into(),
        small(words),
    ])
    .spacing(8.0)
    .cross_axis_alignment(CrossAxisAlignment::Center);
    let Some(url) = check.url().map(str::to_owned) else {
        return Container::new().height(26.0).child(line).into();
    };
    Button::with_child(format!("Open check {}", check.title()), line.into())
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(Color::TRANSPARENT)
                .height(26.0)
                .padding(EdgeInsets::ZERO),
        )
        .on_click(move || {
            if let Err(error) = open::that_detached(&url) {
                eprintln!("Butler: could not open the browser: {error}");
            }
        })
        .into()
}
