//! Git actions in Thread details: the suggested next step, its menu, the
//! progress of a running action and the question before a default branch is
//! changed. Pinned T3 GitActionsControl.tsx.

use crate::{
    git_commit_dialog::{Intent, dialog_shell, paragraph},
    git_commit_session::Target,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    agent::writer::Writer,
    branches::Branch,
    git_action_state::{
        Action, ChangeRequest, MenuItem, Quick, Status, default_branch_prompt,
        feature_branch_disabled, menu, menu_disabled_reason, quick,
    },
    git_actions::{ActionError, Outcome, PullRequest, Request, Runner, Visibility},
    workspace_branch::{GitActionFacts, WorkingTreeState},
};
use incular::{prelude::*, runtime::BuildContext};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

const SUCCESS_VISIBLE: Duration = Duration::from_secs(10);

/// Where a run gets its programs. Tests replace the whole thing.
type Job = Box<dyn FnOnce(&Repository, &dyn Fn(&str)) -> Result<Outcome, ActionError> + Send>;
type Prepare = Rc<dyn Fn(&Path) -> Result<Repository, ActionError>>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Note {
    Running { status: String, since: Instant },
    Succeeded { outcome: Outcome, until: Instant },
    Failed { title: String, reason: String },
}

struct Pending {
    target: Target,
    request: Request,
    branch: String,
    dirty: bool,
}

/// The open "Publish repository" dialog.
#[derive(Clone)]
struct Publishing {
    target: Target,
    name: TextEditingController,
    visibility: Signal<Visibility>,
}

/// A running action's messages, listened to one at a time.
struct Channel {
    root: PathBuf,
    /// Shown when it fails.
    failure: &'static str,
    receive: async_channel::Receiver<Update>,
    listening: Cell<bool>,
}

#[derive(Clone, Debug)]
pub enum BranchChoice {
    Existing(Branch),
    New(String),
}

enum Update {
    Step(String),
    Done(Result<Outcome, String>),
}

struct Inner {
    prepare: Prepare,
    /// By checkout, so an action keeps its place when threads are switched.
    notes: RefCell<HashMap<PathBuf, Note>>,
    waiting: RefCell<Vec<(PathBuf, &'static str, Job)>>,
    channels: RefCell<Vec<Rc<Channel>>>,
    pending: RefCell<Option<Pending>>,
    publishing: RefCell<Option<Publishing>>,
    changed: Signal<u64>,
    finished: Cell<u64>,
    ticking: Cell<bool>,
}

#[derive(Clone)]
pub struct GitControls(Rc<Inner>);

/// What the details card shows for one thread's checkout.
#[derive(Clone)]
pub struct Row {
    /// Read again after every action, unlike the branch in the header.
    pub branch: Option<String>,
    pub quick: Quick,
    pub items: Vec<(MenuItem, Option<String>)>,
    pub note: Option<Note>,
    pub pull_request: Option<PullRequest>,
    pub run: Rc<dyn Fn(Action)>,
    pub pick: Rc<dyn Fn(Action)>,
    pub dismiss: Rc<dyn Fn()>,
}

pub fn status(facts: &GitActionFacts, open_request: bool) -> Option<Status> {
    if facts.worktree == WorkingTreeState::Incomplete {
        return None;
    }
    Some(Status {
        named_ref: facts.branch.is_some(),
        dirty: facts.worktree == WorkingTreeState::Dirty,
        upstream: facts.upstream.is_some(),
        primary_remote: facts.primary_remote.is_some(),
        default_ref: facts.default_ref,
        open_change_request: open_request,
        kind: ChangeRequest::Pull,
        ahead: facts.ahead,
        behind: facts.behind,
        ahead_of_default: Some(facts.ahead_of_default),
    })
}

impl GitControls {
    #[cfg(test)]
    pub fn new(prepare: impl Fn(&Path) -> Result<Runner, ActionError> + 'static) -> Self {
        Self::with(move |root| prepare(root).map(Repository::from))
    }

    fn with(prepare: impl Fn(&Path) -> Result<Repository, ActionError> + 'static) -> Self {
        Self(Rc::new(Inner {
            prepare: Rc::new(prepare),
            notes: RefCell::default(),
            waiting: RefCell::default(),
            channels: RefCell::default(),
            pending: RefCell::default(),
            publishing: RefCell::default(),
            changed: Signal::new(0),
            finished: Cell::new(0),
            ticking: Cell::new(false),
        }))
    }

    /// Butler's own programs and the first agent that can write short texts.
    pub fn for_chat(chat: &crate::agent_chat::Chat) -> Self {
        let chat = chat.clone();
        Self::with(move |root| {
            if remote::is_remote(root) {
                return Ok(Repository::There {
                    root: root.to_owned(),
                    style: chat.style(),
                    writer: chat.available().into_iter().find(|one| !one.speaks_acp()),
                });
            }
            let programs = chat.programs();
            let writer = Writer::choose(
                &programs.programs(),
                chat.available()
                    .into_iter()
                    .map(|provider| (provider, programs.chosen(provider))),
            );
            Runner::new(&programs.tools(), root, writer)
                .map(|runner| runner.styled(chat.style()).into())
        })
    }

    fn change(&self) {
        self.0
            .changed
            .update(|count| *count = count.wrapping_add(1));
    }

    /// Changes after every finished action, to read the checkout again.
    pub fn revision(&self) -> u64 {
        self.0.changed.get();
        self.0.finished.get()
    }

    pub fn repository(&self, root: &Path) -> Result<Repository, ActionError> {
        (self.0.prepare)(root)
    }

    /// For what works only on this computer's projects so far.
    pub fn runner(&self, root: &Path) -> Result<Runner, ActionError> {
        match self.repository(root)? {
            Repository::Here(runner) => Ok(runner),
            Repository::There { .. } => Err(ActionError::Elsewhere),
        }
    }

    /// Turns the project's folder into a repository. Quick enough to wait for
    /// on this computer.
    pub fn initialize(&self, root: &Path) {
        if remote::is_remote(root) {
            let job: Job = Box::new(|repository, progress| {
                progress("Initializing Git...");
                repository.initialize()?;
                Ok(Outcome {
                    title: "Initialized Git".into(),
                    ..Outcome::default()
                })
            });
            self.start_job(root.to_owned(), "Could not initialize Git", job);
            return;
        }
        if let Err(error) = self.runner(root).and_then(|runner| runner.initialize()) {
            eprintln!("Butler: could not initialize Git: {error}");
        }
        self.0.finished.set(self.0.finished.get().wrapping_add(1));
        self.change();
    }

    fn running(&self, root: &Path) -> bool {
        matches!(self.0.notes.borrow().get(root), Some(Note::Running { .. }))
    }

    pub fn is_asking(&self) -> bool {
        self.0.pending.borrow().is_some() || self.0.publishing.borrow().is_some()
    }

    pub fn cancel(&self) {
        self.0.pending.borrow_mut().take();
        self.0.publishing.borrow_mut().take();
        self.change();
    }

    /// Asks for a name and who may see it.
    fn ask_publish(&self, target: &Target) {
        if self.running(&target.root) {
            return;
        }
        let name = TextEditingController::new();
        name.set_text(
            target
                .root
                .file_name()
                .map(|name| name.to_string_lossy().replace(' ', "-"))
                .unwrap_or_default(),
        );
        *self.0.publishing.borrow_mut() = Some(Publishing {
            target: target.clone(),
            name,
            visibility: Signal::new(Visibility::Private),
        });
        self.change();
    }

    fn publish(&self, ask: &Publishing) {
        self.0.publishing.borrow_mut().take();
        let (name, visibility) = (ask.name.text(), ask.visibility.get());
        self.start_job(
            ask.target.root.clone(),
            "Publish failed",
            Box::new(move |runner, progress| {
                progress("Publishing repository...");
                runner.publish(&name, visibility)
            }),
        );
    }

    /// Starts what the person picked, after asking when it would change the
    /// default branch on the remote.
    pub fn request(&self, target: &Target, request: Request, facts: &GitActionFacts) {
        if self.running(&target.root) {
            return;
        }
        let dirty = facts.worktree == WorkingTreeState::Dirty;
        if !request.on_new_branch
            && facts.default_ref
            && let Some(branch) = &facts.branch
            && default_branch_prompt(request.action, branch, dirty, ChangeRequest::Pull).is_some()
        {
            *self.0.pending.borrow_mut() = Some(Pending {
                target: target.clone(),
                branch: branch.clone(),
                request,
                dirty,
            });
            self.change();
            return;
        }
        self.start(target.root.clone(), request);
    }

    pub fn commit(&self, root: PathBuf, intent: Intent) {
        if !self.running(&root) {
            self.start(
                root,
                Request {
                    message: intent.message,
                    files: (!intent.all_files).then_some(intent.files),
                    on_new_branch: intent.on_new_branch,
                    ..Request::new(Action::Commit)
                },
            );
        }
    }

    fn start(&self, root: PathBuf, request: Request) {
        let failure = if request.action == Action::Pull {
            "Pull failed"
        } else {
            "Action failed"
        };
        self.start_job(
            root,
            failure,
            Box::new(move |runner, progress| runner.run(&request, progress)),
        );
    }

    /// Moves the checkout to another branch, or to a new one.
    pub fn switch_branch(&self, root: PathBuf, choice: BranchChoice) {
        if self.running(&root) {
            return;
        }
        let failure = match &choice {
            BranchChoice::Existing(_) => "Could not switch branch",
            BranchChoice::New(_) => "Could not create the branch",
        };
        self.start_job(
            root,
            failure,
            Box::new(move |runner, progress| {
                let name = match &choice {
                    BranchChoice::Existing(branch) => {
                        progress("Switching branch...");
                        runner.switch_branch(branch)?;
                        &branch.name
                    }
                    BranchChoice::New(name) => {
                        progress("Creating branch...");
                        runner.create_branch(name)?;
                        name
                    }
                };
                Ok(Outcome {
                    title: format!("Switched to {name}"),
                    ..Outcome::default()
                })
            }),
        );
    }

    /// The reason the last action on this checkout failed, until dismissed.
    pub fn failure(&self, root: &Path) -> Option<String> {
        self.0.changed.get();
        match self.0.notes.borrow().get(root) {
            Some(Note::Failed { title, reason }) => Some(format!("{title}: {reason}")),
            _ => None,
        }
    }

    fn start_job(&self, root: PathBuf, failure: &'static str, job: Job) {
        self.0.notes.borrow_mut().insert(
            root.clone(),
            Note::Running {
                status: "Preparing...".into(),
                since: Instant::now(),
            },
        );
        self.0.waiting.borrow_mut().push((root, failure, job));
        self.change();
    }

    /// Runs on every build of the window.
    pub fn poll(&self, cx: &BuildContext) {
        self.0.changed.get();
        for (root, failure, job) in self.0.waiting.take() {
            let runner = match (self.0.prepare)(&root) {
                Ok(runner) => runner,
                Err(error) => {
                    self.0.notes.borrow_mut().insert(
                        root,
                        Note::Failed {
                            title: failure.into(),
                            reason: error.to_string(),
                        },
                    );
                    continue;
                }
            };
            let (send, receive) = async_channel::unbounded();
            std::thread::spawn(move || {
                let steps = send.clone();
                let result = job(&runner, &move |step| {
                    let _ = steps.send_blocking(Update::Step(step.to_owned()));
                });
                let _ = send.send_blocking(Update::Done(result.map_err(|e| e.to_string())));
            });
            self.0.channels.borrow_mut().push(Rc::new(Channel {
                root,
                failure,
                receive,
                listening: Cell::new(false),
            }));
        }
        let channels = self.0.channels.borrow().clone();
        for channel in channels {
            if !channel.listening.replace(true) {
                self.listen(cx, channel);
            }
        }
        let now = Instant::now();
        self.0
            .notes
            .borrow_mut()
            .retain(|_, note| !matches!(note, Note::Succeeded { until, .. } if *until <= now));
        if self
            .0
            .notes
            .borrow()
            .values()
            .any(|note| !matches!(note, Note::Failed { .. }))
            && !self.0.ticking.replace(true)
        {
            let next = self.clone();
            cx.spawn_into(
                incular::runtime::sleep(Duration::from_secs(1)),
                move |_, _| {
                    next.0.ticking.set(false);
                    next.change();
                },
            );
        }
    }

    fn listen(&self, cx: &BuildContext, channel: Rc<Channel>) {
        let controls = self.clone();
        let receive = channel.receive.clone();
        cx.spawn_into(
            async move { receive.recv().await.ok() },
            move |update, _| {
                channel.listening.set(false);
                let root = &channel.root;
                match update.ok().flatten() {
                    Some(Update::Step(step)) => {
                        if let Some(Note::Running { status, .. }) =
                            controls.0.notes.borrow_mut().get_mut(root)
                        {
                            *status = step;
                        }
                    }
                    done => {
                        let result = match done {
                            Some(Update::Done(result)) => result,
                            _ => Err("The action stopped early.".into()),
                        };
                        controls.finish(root.clone(), channel.failure, result);
                        controls
                            .0
                            .channels
                            .borrow_mut()
                            .retain(|other| !Rc::ptr_eq(other, &channel));
                    }
                }
                controls.change();
            },
        );
    }

    fn finish(&self, root: PathBuf, failure: &'static str, result: Result<Outcome, String>) {
        self.0.finished.set(self.0.finished.get().wrapping_add(1));
        let note = match result {
            Ok(outcome) => Note::Succeeded {
                outcome,
                until: Instant::now() + SUCCESS_VISIBLE,
            },
            Err(reason) => Note::Failed {
                title: failure.into(),
                reason,
            },
        };
        self.0.notes.borrow_mut().insert(root, note);
    }

    fn dismiss_if(&self, root: &Path, matches: impl Fn(&Note) -> bool) {
        let mut notes = self.0.notes.borrow_mut();
        if notes.get(root).is_some_and(matches) {
            notes.remove(root);
            drop(notes);
            self.change();
        }
    }

    pub fn row(
        &self,
        target: &Target,
        facts: Rc<GitActionFacts>,
        pull_request: Option<PullRequest>,
        review: Rc<dyn Fn()>,
    ) -> Row {
        let busy = self.running(&target.root);
        let state = status(&facts, pull_request.is_some());
        let run: Rc<dyn Fn(Action)> = {
            let (controls, target, facts) = (self.clone(), target.clone(), facts.clone());
            Rc::new(move |action| match action {
                Action::PublishRepository => controls.ask_publish(&target),
                action => controls.request(&target, Request::new(action), &facts),
            })
        };
        let pick: Rc<dyn Fn(Action)> = {
            let run = run.clone();
            Rc::new(move |action| match action {
                Action::Commit => review(),
                action => run(action),
            })
        };
        Row {
            branch: facts.branch.clone(),
            quick: quick(state, busy),
            items: menu(state, busy)
                .into_iter()
                .map(|item| {
                    let reason = menu_disabled_reason(&item, state, busy);
                    (item, reason)
                })
                .collect(),
            note: self.0.notes.borrow().get(&target.root).cloned(),
            pull_request,
            run,
            pick,
            dismiss: {
                let (controls, root) = (self.clone(), target.root.clone());
                Rc::new(move || {
                    controls.dismiss_if(&root, |note| !matches!(note, Note::Running { .. }));
                })
            },
        }
    }

    fn publish_dialog(&self, workspace: Widget, ask: Publishing) -> Widget {
        let close = {
            let controls = self.clone();
            Rc::new(move || controls.cancel())
        };
        let (abort, controls) = (close.clone(), self.clone());
        dialog_shell(
            workspace,
            "Publish repository",
            480.0,
            close,
            move |compact| {
                let shown = ask.visibility.get();
                let choice = |visibility: Visibility, label: &str, detail: &str| {
                    let select = ask.visibility.clone();
                    let mut line = vec![Widget::from(Expanded::new(
                        Column::new([
                            paragraph(label, 14.0, false),
                            paragraph(detail, 12.0, false),
                        ])
                        .main_axis_size(MainAxisSize::Min)
                        .cross_axis_alignment(CrossAxisAlignment::Start),
                    ))];
                    if shown == visibility {
                        line.push(crate::settings_icons::icon(
                            "check",
                            16.0,
                            crate::empty_workspace::ink_color(),
                        ));
                    }
                    Widget::from(
                        Button::with_child(
                            label,
                            incular::prelude::Row::new(line)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .into(),
                        )
                        .style(
                            ButtonStyle::new()
                                .variant(ButtonVariant::Outline)
                                .height(52.0)
                                .padding(EdgeInsets::symmetric(12.0, 0.0)),
                        )
                        .on_click(move || {
                            select.set(visibility);
                        }),
                    )
                };
                let (abort, controls, answer) = (abort.clone(), controls.clone(), ask.clone());
                Column::new([
                paragraph("Publish repository", 20.0, true),
                paragraph(
                    "Creates a repository on GitHub with your GitHub CLI sign-in, and pushes this branch to it.",
                    14.0,
                    false,
                ),
                crate::preferences::text_field(&ask.name, "name or owner/name", Rc::new(|| {})),
                choice(
                    Visibility::Private,
                    "Private",
                    "Only you and people you invite can see it.",
                ),
                choice(Visibility::Public, "Public", "Anyone on the internet can see it."),
                incular::prelude::Row::new([
                    Widget::from(
                        Button::new("Cancel")
                            .style(footer_style(compact))
                            .on_click(move || abort()),
                    ),
                    Button::new("Publish")
                        .style(primary_footer_style(compact))
                        .on_click(move || controls.publish(&answer))
                        .into(),
                ])
                .spacing(8.0)
                .main_axis_alignment(MainAxisAlignment::End)
                .into(),
            ])
            .spacing(12.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch)
            .into()
            },
        )
    }

    /// Asks before committing to, pushing or proposing from the default branch.
    pub fn overlay(&self, workspace: Widget, current: Option<&Target>) -> Widget {
        self.0.changed.get();
        let publishing = self.0.publishing.borrow().clone();
        if let Some(ask) = publishing {
            if current.is_some_and(|target| {
                target.thread == ask.target.thread && target.root == ask.target.root
            }) {
                return self.publish_dialog(workspace, ask);
            }
            self.0.publishing.borrow_mut().take();
        }
        // The answer belongs to the checkout that was asked about.
        let same = self.0.pending.borrow().as_ref().is_some_and(|pending| {
            current.is_some_and(|target| {
                target.thread == pending.target.thread && target.root == pending.target.root
            })
        });
        if !same {
            self.0.pending.borrow_mut().take();
            return workspace;
        }
        let pending = self.0.pending.borrow();
        let Some(ask) = pending.as_ref() else {
            return workspace;
        };
        let Some(prompt) = default_branch_prompt(
            ask.request.action,
            &ask.branch,
            ask.dirty,
            ChangeRequest::Pull,
        ) else {
            return workspace;
        };
        let new_branch_reason = feature_branch_disabled(ask.request.action, &ask.branch, ask.dirty);
        let (root, request) = (ask.target.root.clone(), ask.request.clone());
        let controls = self.clone();
        let close = {
            let controls = self.clone();
            Rc::new(move || controls.cancel())
        };
        let abort = close.clone();
        let title = prompt.title.clone();
        dialog_shell(workspace, &title, 576.0, close, move |compact| {
            let answer = |label: &str, on_new_branch: bool, variant: ButtonVariant, on: bool| {
                let controls = controls.clone();
                let root = root.clone();
                let request = Request {
                    on_new_branch,
                    ..request.clone()
                };
                Widget::from(
                    Button::new(label)
                        .style(match variant {
                            ButtonVariant::Primary => primary_footer_style(compact),
                            variant => footer_style(compact).variant(variant),
                        })
                        .enabled(on)
                        .on_click(move || {
                            controls.0.pending.borrow_mut().take();
                            controls.start(root.clone(), request.clone());
                        }),
                )
            };
            let abort = abort.clone();
            let mut lines = vec![
                paragraph(&prompt.title, 20.0, true),
                paragraph(&prompt.description, 14.0, false),
            ];
            if let Some(reason) = &new_branch_reason {
                lines.push(paragraph(reason, 12.0, false));
            }
            lines.push(
                Wrap::new([
                    Button::new("Abort")
                        .style(footer_style(compact))
                        .on_click(move || abort())
                        .into(),
                    answer(&prompt.continue_label, false, ButtonVariant::Outline, true),
                    answer(
                        "Check out feature branch & continue",
                        true,
                        ButtonVariant::Primary,
                        new_branch_reason.is_none(),
                    ),
                ])
                .spacing(8.0)
                .run_spacing(8.0)
                .into(),
            );
            Column::new(lines)
                .spacing(12.0)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                .into()
        })
    }
}

pub(crate) fn footer_style(compact: bool) -> ButtonStyle {
    ButtonStyle::new()
        .height(if compact { 32.0 } else { 28.0 })
        .padding(EdgeInsets::symmetric(9.0, 0.0))
}

pub(crate) fn primary_footer_style(compact: bool) -> ButtonStyle {
    footer_style(compact)
        .variant(ButtonVariant::Primary)
        .background(crate::theme::rgba(27, 78, 216, 255))
        .foreground(Color::WHITE)
}

/// The icon for a step, as GitQuickActionIcon picks it.
pub fn action_icon(action: Option<Action>, label: &str) -> &'static str {
    match action {
        Some(Action::Commit) => "git-commit-horizontal",
        Some(Action::Push | Action::CommitPush | Action::PublishRepository) => "cloud-upload",
        Some(Action::Pull) => "cloud-download",
        Some(Action::CreateRequest | Action::CommitPushRequest) => "git-pull-request",
        None if label == "Commit" => "git-commit-horizontal",
        None if label == "Push" => "cloud-upload",
        None => "info",
    }
}

/// "12s", then "1m 5s", as formatGitActionElapsed.
pub fn elapsed(since: Instant) -> String {
    let seconds = since.elapsed().as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incomplete_scan_offers_no_action() {
        let facts = GitActionFacts {
            head: "a".into(),
            branch: Some("main".into()),
            primary_remote: Some("origin".into()),
            upstream: Some("refs/remotes/origin/main".into()),
            default_ref: true,
            ahead: 1,
            behind: 0,
            ahead_of_default: 0,
            worktree: WorkingTreeState::Incomplete,
        };
        assert!(status(&facts, false).is_none());
        let clean = GitActionFacts {
            worktree: WorkingTreeState::Clean,
            ..facts
        };
        assert_eq!(
            quick(status(&clean, false), false),
            Quick::Available {
                label: "Push".into(),
                action: Action::CommitPush
            }
        );
    }
}
