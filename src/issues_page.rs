//! The Issues page: every GitHub project's issues in one list, and the chosen
//! one beside it. Pinned T3 IssuesPage.tsx and IssueDetailPanel.tsx.

use crate::{
    chat_markdown_view,
    diff_panel::Lookup,
    empty_workspace::{ink_color, muted_color},
    git_controls::{GitControls, primary_footer_style},
    popover,
    preferences::Preferences,
    pull_requests_page::{
        HEADER, beside, choice_menu, conversation, field, ghost, green, group_heading, heading,
        notice, plain, problem_line, prose, row_of, say, since, small, square,
    },
    saved_view_menu::SavedViewMenu,
    settings_icons::icon,
    thread_details::ClipboardWriter,
    typography,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    issues::{self, Act, Detail, Entry, Group, Issue, Listing, Shown, State},
    projects::LocalProjects,
    pull_request_query,
    saved_views::{IssueFilters, SavedView},
};
use incular::{prelude::*, runtime::BuildContext, widgets::MenuController};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

type Chosen = (PathBuf, u64);
type Read = Result<Detail, String>;
/// Opens an unsent thread in this project, with this text.
pub type StartThread = Rc<dyn Fn(PathBuf, String)>;

#[derive(Clone)]
pub struct Issues(Rc<Inner>);

struct Inner {
    git: GitControls,
    projects: Option<LocalProjects>,
    views: SavedViewMenu<IssueFilters>,
    search: TextEditingController,
    typed: Signal<String>,
    shown: Signal<Shown>,
    state_menu: MenuController,
    chosen: Signal<Option<Chosen>>,
    revision: Signal<u64>,
    listing: Lookup<(&'static str, u64), Listing>,
    detail: Lookup<(Chosen, u64), Read>,
    comment: TextEditingController,
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
    waiting: RefCell<Option<(Chosen, Act)>>,
}

fn state_mark(issue: &Issue) -> (&'static str, Color, &'static str) {
    match issue.state {
        State::Open => ("circle-dot", green(), "Open"),
        State::Closed => (
            "circle-check",
            crate::theme::rgba(124, 58, 237, 255),
            "Closed",
        ),
    }
}

impl Issues {
    pub fn new(
        git: GitControls,
        projects: Option<LocalProjects>,
        preferences: Preferences,
    ) -> Self {
        Self(Rc::new(Inner {
            git,
            projects,
            views: SavedViewMenu::new(
                preferences,
                "Saved issue views:",
                |settings| &settings.issue_views,
                |settings| &mut settings.issue_views,
            ),
            search: TextEditingController::new(),
            typed: Signal::new(String::new()),
            shown: Signal::new(Shown::Open),
            state_menu: MenuController::new(),
            chosen: Signal::new(None),
            revision: Signal::new(0),
            listing: Lookup::default(),
            detail: Lookup::default(),
            comment: TextEditingController::new(),
            busy: Signal::new(false),
            problem: Signal::new(None),
            waiting: RefCell::default(),
        }))
    }

    pub fn refresh(&self) {
        self.0
            .revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    fn choose(&self, chosen: Option<Chosen>) {
        self.0.comment.clear();
        self.0.problem.set(None);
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
        let spoken = matches!(act, Act::Comment(_));
        let page = self.clone();
        let _ = cx.spawn_blocking(
            move || {
                runner.and_then(|runner| {
                    runner
                        .act_on_issue(chosen.1, &act)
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
                Some(issues::list(sources, shown))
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
                        .issue_detail(number)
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
        match chosen {
            Some(chosen) => {
                let panel = self.panel(&chosen, read.as_deref(), clipboard, start);
                beside(list, panel)
            }
            None => list,
        }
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
        .style(plain().height(32.0))
        .on_click(popover::toggle(&self.0.state_menu));
        let views = {
            let page = self.clone();
            let show = Rc::new(move |view: &SavedView<IssueFilters>| {
                page.0.search.set_text(view.search.clone());
                page.0.typed.set(view.search.clone());
                page.0.shown.set(view.filters.shown);
            });
            let typed = self.0.typed.get();
            self.0.views.view(&typed, IssueFilters { shown }, show)
        };
        let controls = Row::new([
            Widget::from(Expanded::new(field(
                &self.0.search,
                "Search issues",
                "Search issues, or label:bug",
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
            views,
            square("Refresh issues", "refresh-cw", move || page.refresh()),
        ])
        .spacing(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let mut rows = vec![Widget::from(
            Container::new()
                .padding(EdgeInsets::symmetric(0.0, 12.0))
                .child(controls),
        )];
        rows.extend(self.rows(no_projects, listing, chosen));
        Column::new([
            Widget::from(
                Container::new()
                    .height(HEADER)
                    .padding(EdgeInsets::only(inset, 0.0, 16.0, 0.0))
                    .alignment(Alignment::CENTER_LEFT)
                    .child(say("Issues", 14.0, FontWeight::W500, ink_color())),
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
                "Add a project, and the issues from its repository appear here.",
            )];
        }
        let Some(listing) = listing else {
            return vec![notice("Loading issues…", "")];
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
                    "Issues from projects with a GitHub remote appear here.",
                )
            } else if typed.trim().is_empty() {
                notice("No issues", "Nothing here is in this state.")
            } else {
                notice(
                    &format!("Nothing matches “{}”", typed.trim()),
                    "Try fewer words, or search by number, author or label.",
                )
            });
            return rows;
        }
        for group in Group::ALL {
            let members = found
                .iter()
                .filter(|entry| listing.group(entry) == group)
                .collect::<Vec<_>>();
            if members.is_empty() {
                continue;
            }
            let glyph = match group {
                Group::Assigned => "eye",
                Group::Authored => "pen-line",
                Group::Others => "users",
            };
            rows.push(group_heading(glyph, group.label(), members.len()));
            rows.extend(members.into_iter().map(|entry| self.row(entry, chosen)));
            rows.push(SizedBox::new().height(12.0).into());
        }
        rows
    }

    fn row(&self, entry: &Entry, chosen: Option<&Chosen>) -> Widget {
        let issue = &entry.issue;
        let target = (entry.project.clone(), issue.number);
        let selected = chosen == Some(&target);
        let (glyph, color, _) = state_mark(issue);
        let labels = issue
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let mut second = vec![
            small(&issue.author.login),
            small(&entry.project_title),
            Expanded::new(small(&labels)).into(),
        ];
        second.extend(since(&issue.updated_at).map(|since| small(&since)));
        let line = |parts: Vec<Widget>| {
            Widget::from(
                Row::new(parts)
                    .spacing(6.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            )
        };
        let first = vec![
            Widget::from(
                Text::new(format!("#{}", issue.number))
                    .style(typography::monospace().font_size(12.0).color(muted_color())),
            ),
            Expanded::new(say(&issue.title, 14.0, FontWeight::W400, ink_color())).into(),
        ];
        let page = self.clone();
        Button::with_child(
            format!("Open issue {}: {}", issue.number, issue.title),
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

    fn panel(
        &self,
        chosen: &Chosen,
        read: Option<&Read>,
        clipboard: &ClipboardWriter,
        start: &StartThread,
    ) -> Widget {
        let page = self.clone();
        let mut bar = vec![
            say(
                &format!("#{}", chosen.1),
                14.0,
                FontWeight::W500,
                ink_color(),
            ),
            Expanded::new(SizedBox::shrink()).into(),
        ];
        if let Some(Ok(detail)) = read {
            let url = detail.issue.url.clone();
            bar.push(ghost("Open on GitHub", "external-link", move || {
                if let Err(error) = open::that_detached(&url) {
                    eprintln!("Butler: could not open the browser: {error}");
                }
            }));
        }
        bar.push(ghost("Close issue panel", "x", move || page.choose(None)));
        let body = match read {
            None => notice("Loading issue…", ""),
            Some(Err(problem)) => notice("Could not load this issue", problem),
            Some(Ok(detail)) => self.detail(chosen, detail, clipboard, start),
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

    fn detail(
        &self,
        chosen: &Chosen,
        detail: &Detail,
        clipboard: &ClipboardWriter,
        start: &StartThread,
    ) -> Widget {
        let issue = &detail.issue;
        let idle = !self.0.busy.get();
        let (glyph, color, state) = state_mark(issue);
        let markdown = chat_markdown_view::Page {
            clipboard,
            files: None,
            tasks: None,
        };
        let (start, project, prompt) = (start.clone(), chosen.0.clone(), detail.prompt());
        let mut buttons = vec![Widget::from(
            Button::new("Start thread")
                .style(primary_footer_style(false))
                .on_click(move || start(project.clone(), prompt.clone())),
        )];
        let (label, act) = match issue.state {
            State::Open => ("Close issue", Act::Close),
            State::Closed => ("Reopen issue", Act::Reopen),
        };
        let (page, target) = (self.clone(), chosen.clone());
        buttons.push(
            Button::new(label)
                .style(plain())
                .enabled(idle)
                .on_click(move || page.act(&target, act.clone()))
                .into(),
        );
        if !idle {
            buttons.push(small("Working…"));
        }
        let facts = Row::new([
            icon(glyph, 14.0, color),
            say(state, 12.0, FontWeight::W500, color),
            Flexible::new(small(&format!("opened by {}", issue.author.login))).into(),
        ])
        .spacing(6.0)
        .cross_axis_alignment(CrossAxisAlignment::Center);
        let mut parts = vec![
            Text::new(&issue.title)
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
                .child(facts)
                .into(),
            row_of(buttons),
        ];
        if let Some(problem) = self.0.problem.get() {
            parts.push(SizedBox::new().height(8.0).into());
            parts.push(problem_line(&problem));
        }
        parts.push(heading("Description"));
        parts.push(if detail.body.trim().is_empty() {
            prose("No description provided.")
        } else {
            chat_markdown_view::view(&detail.body, false, &markdown)
        });
        let names = |names: Vec<&str>| names.join(", ");
        if !issue.labels.is_empty() {
            parts.push(heading("Labels"));
            let labels = issue.labels.iter().map(|label| label.name.as_str());
            parts.push(prose(&names(labels.collect())));
        }
        if !issue.assignees.is_empty() {
            parts.push(heading("Assignees"));
            let people = issue.assignees.iter().map(|person| person.login.as_str());
            parts.push(prose(&names(people.collect())));
        }
        parts.push(heading("Activity"));
        parts.extend(conversation(&detail.conversation(), &markdown));
        let (page, target) = (self.clone(), chosen.clone());
        parts.extend([
            SizedBox::new().height(8.0).into(),
            field(
                &self.0.comment,
                "Issue comment",
                "Leave a comment",
                76.0,
                None,
            ),
            SizedBox::new().height(8.0).into(),
            row_of(vec![
                Button::new("Comment")
                    .style(plain())
                    .enabled(idle)
                    .on_click(move || {
                        let text = page.0.comment.text().trim().to_owned();
                        if text.is_empty() {
                            page.0.problem.set(Some("Write a comment first.".into()));
                        } else {
                            page.act(&target, Act::Comment(text));
                        }
                    })
                    .into(),
            ]),
        ]);
        Column::new(parts)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
    }
}
