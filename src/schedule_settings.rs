//! Settings > Scheduled tasks, and the clock that starts them.
//! Pinned T3 ScheduledTasksSettings.tsx.

use crate::{
    account_settings::entry_box,
    agent_chat::Chat,
    empty_workspace::{ink_color, rule_color},
    provider_settings::settings_switch,
    pull_requests_page::{field, plain, problem_line, prose, row_of, say, small},
    thread_list::ThreadList,
    ui::Button,
};
use butler::{
    places,
    projects::LocalProjects,
    schedules::{Plan, Schedule, ScheduleError, Schedules, Task, ThreadMode},
};
use incular::{prelude::*, runtime::BuildContext};
use jiff::{Timestamp, Zoned, tz::TimeZone};
use std::{cell::Cell, collections::BTreeSet, path::PathBuf, rc::Rc};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Daily,
    Every,
    Once,
}

#[derive(Clone)]
pub struct ScheduledTasks(Rc<Inner>);

struct Inner {
    chat: Chat,
    projects: Option<LocalProjects>,
    threads: ThreadList,
    all: Signal<Rc<Schedules>>,
    starting: Cell<bool>,
    /// Moves when a task may be due.
    minute: Signal<u64>,
    ticking: Cell<bool>,
    problem: Signal<Option<String>>,
    deleting: Signal<Option<Uuid>>,
    /// The task that the form changes, instead of adding one.
    editing: Signal<Option<Uuid>>,
    title: TextEditingController,
    prompt: TextEditingController,
    time: TextEditingController,
    date: TextEditingController,
    minutes: TextEditingController,
    kind: Signal<Kind>,
    days: Signal<BTreeSet<i8>>,
    project: Signal<Option<PathBuf>>,
    thread_mode: Signal<ThreadMode>,
}

impl ScheduledTasks {
    pub fn new(
        chat: Chat,
        directory: Option<PathBuf>,
        projects: Option<LocalProjects>,
        threads: ThreadList,
    ) -> Self {
        let (all, problem) = match Schedules::load(directory.as_deref()) {
            Ok(all) => (all, None),
            // Without its folder nothing is saved over a file that may be fixed.
            Err(error) => (Schedules::default(), Some(error.to_string())),
        };
        let typed = |text: &str| {
            let input = TextEditingController::new();
            input.set_text(text);
            input
        };
        Self(Rc::new(Inner {
            chat,
            projects,
            threads,
            all: Signal::new(Rc::new(all)),
            starting: Cell::new(false),
            minute: Signal::new(0),
            ticking: Cell::new(false),
            problem: Signal::new(problem),
            deleting: Signal::new(None),
            editing: Signal::new(None),
            title: typed(""),
            prompt: typed(""),
            time: typed("09:00"),
            date: typed(&Zoned::now().strftime("%Y-%m-%d").to_string()),
            minutes: typed("60"),
            kind: Signal::new(Kind::Daily),
            days: Signal::new(BTreeSet::new()),
            project: Signal::new(None),
            thread_mode: Signal::new(ThreadMode::default()),
        }))
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut Schedules) -> Result<T, ScheduleError>,
    ) -> Option<T> {
        let mut all = (*self.0.all.get()).clone();
        match change(&mut all) {
            Ok(done) => {
                self.0.all.set(Rc::new(all));
                self.0.problem.set(None);
                Some(done)
            }
            Err(error) => {
                self.0.problem.set(Some(error.to_string()));
                None
            }
        }
    }

    /// Runs while the window builds, and once a minute while a task waits.
    pub fn poll(&self, cx: &BuildContext) {
        self.0.minute.get();
        let waits = self.0.all.get().tasks.iter().any(|task| task.enabled);
        if waits && !self.0.ticking.replace(true) {
            let page = self.clone();
            let wait = places::until_next_minute(&Zoned::now());
            cx.spawn_into(incular::runtime::sleep(wait), move |_, _| {
                page.0.ticking.set(false);
                page.0.minute.set(page.0.minute.get().wrapping_add(1));
            });
        }
        if !self.0.all.get().has_due(Timestamp::now()) || self.0.starting.replace(true) {
            return;
        }
        let page = self.clone();
        // A thread cannot be started in the middle of a build.
        let _ = cx.spawn_blocking(
            || (),
            move |_, _| {
                let due = page.change(|all| all.take_due(&Zoned::now()));
                for task in due.unwrap_or_default() {
                    page.start(&task);
                }
                page.0.starting.set(false);
            },
        );
    }

    fn run(&self, task: &Task) -> std::io::Result<()> {
        let chat = &self.0.chat;
        let fresh = task.thread_mode == ThreadMode::FreshSession;
        let kept = task
            .thread
            .filter(|_| task.thread_mode != ThreadMode::NewThread);
        if let Some(thread) = kept
            && chat.send_to(thread, &task.prompt, fresh)?.is_some()
        {
            return Ok(());
        }
        let started = chat.begin_as(
            Uuid::new_v4(),
            task.project.clone(),
            &task.prompt,
            task.options.clone(),
        )?;
        if task.thread_mode != ThreadMode::NewThread {
            self.change(|all| all.keeps(task.id, started.id));
        }
        Ok(())
    }

    fn start(&self, task: &Task) {
        let gone = task.project.as_ref().filter(|root| !root.is_dir());
        let started = match gone {
            Some(root) => Err(format!("{} is not there.", root.display())),
            None => self.run(task).map_err(|error| error.to_string()),
        };
        match started {
            Ok(()) => {
                let _ = self.0.threads.refresh();
            }
            Err(problem) => {
                self.change(|all| all.failed(task.id, problem));
            }
        }
    }

    fn add(&self) {
        let form = &self.0;
        let schedule = match form.kind.get() {
            Kind::Daily => {
                Schedule::daily(&form.time.text(), form.days.get().into_iter().collect())
            }
            Kind::Every => Schedule::every(&form.minutes.text()),
            Kind::Once => places::snooze_at(&form.date.text(), &form.time.text(), &Zoned::now())
                .and_then(|at| Timestamp::from_millisecond(i64::try_from(at).ok()?).ok())
                .map(|at| Schedule::Once { at })
                .ok_or(ScheduleError::Past),
        };
        let options = form.chat.draft_options();
        let added = self.change(|all| {
            let plan = Plan {
                title: form.title.text(),
                prompt: form.prompt.text(),
                project: form.project.get(),
                schedule: schedule?,
                thread_mode: form.thread_mode.get(),
            };
            let now = Zoned::now();
            match form.editing.get() {
                Some(id) => all.replace(id, plan, &now),
                None => all.add(plan, options, &now),
            }
        });
        if added.is_some() {
            form.editing.set(None);
            form.title.clear();
            form.prompt.clear();
        }
    }

    /// Puts the task in the form.
    fn edit(&self, task: &Task) {
        let form = &self.0;
        form.title.set_text(task.title.clone());
        form.prompt.set_text(task.prompt.clone());
        form.project.set(task.project.clone());
        form.thread_mode.set(task.thread_mode);
        match &task.schedule {
            Schedule::Every { minutes } => {
                form.kind.set(Kind::Every);
                form.minutes.set_text(minutes.to_string());
            }
            Schedule::Daily { hour, minute, days } => {
                form.kind.set(Kind::Daily);
                form.time.set_text(format!("{hour:02}:{minute:02}"));
                form.days.set(days.iter().copied().collect());
            }
            Schedule::Once { at } => {
                let at = at.to_zoned(TimeZone::system());
                form.kind.set(Kind::Once);
                form.date.set_text(at.strftime("%Y-%m-%d").to_string());
                form.time.set_text(at.strftime("%H:%M").to_string());
            }
        }
        form.editing.set(Some(task.id));
    }

    pub fn view(&self) -> Widget {
        let mut parts = vec![prose(
            "A scheduled task sends its prompt to an agent. Tasks run only while Butler is open.",
        )];
        if let Some(problem) = self.0.problem.get() {
            parts.push(problem_line(&problem));
        }
        let all = self.0.all.get();
        parts.extend(all.tasks.iter().map(|task| self.row(task)));
        // Without an agent there is no model to run it with.
        parts.push(if self.0.chat.available().is_empty() {
            prose("Turn on an installed agent in Providers to add a scheduled task.")
        } else {
            self.form()
        });
        column(parts, 16.0)
    }

    fn row(&self, task: &Task) -> Widget {
        let zone = TimeZone::system();
        let when = |at: Timestamp| {
            at.to_zoned(zone.clone())
                .strftime("%b %-d, %H:%M")
                .to_string()
        };
        let mut words = task.schedule.words(&zone);
        match task.next.filter(|_| task.enabled) {
            Some(next) => words += &format!(" · next {}", when(next)),
            None => words += " · off",
        }
        if let Some(last) = task.last {
            words += &format!(" · last {}", when(last));
        }
        let place = task.project.as_ref().and_then(|root| root.file_name());
        words += &place.map_or_else(
            || " · no project".to_owned(),
            |name| format!(" · {}", name.to_string_lossy()),
        );
        let (page, id, on) = (self.clone(), task.id, task.enabled);
        let sure = self.0.deleting.get() == Some(id);
        let (remove, now) = (self.clone(), self.clone());
        let chosen = task.clone();
        let (edit, edited) = (self.clone(), task.clone());
        let mut parts = vec![
            Row::new([
                Widget::from(Expanded::new(say(
                    &task.title,
                    14.0,
                    FontWeight::W500,
                    ink_color(),
                ))),
                settings_switch(format!("Run {}", task.title), on, false, true, move || {
                    page.change(|all| all.enable(id, !on, &Zoned::now()));
                }),
            ])
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
            small(&words),
            prose(&task.prompt),
        ];
        if let Some(problem) = &task.problem {
            parts.push(problem_line(&format!(
                "The last run did not start: {problem}"
            )));
        }
        parts.push(row_of(vec![
            Button::new("Run now")
                .style(plain())
                .on_click(move || now.start(&chosen))
                .into(),
            Button::with_child(
                format!("Edit {}", task.title),
                say("Edit", 13.0, FontWeight::W500, ink_color()),
            )
            .style(plain())
            .on_click(move || edit.edit(&edited))
            .into(),
            Button::new(if sure { "Delete this task" } else { "Delete" })
                .style(plain())
                .on_click(move || {
                    if sure {
                        remove.0.deleting.set(None);
                        remove.change(|all| all.remove(id));
                    } else {
                        remove.0.deleting.set(Some(id));
                    }
                })
                .into(),
        ]));
        boxed(parts)
    }

    fn form(&self) -> Widget {
        let form = &self.0;
        let kind = form.kind.get();
        let editing = form.editing.get();
        let kinds = [
            ("On days", Kind::Daily),
            ("Repeating", Kind::Every),
            ("Once", Kind::Once),
        ]
        .map(|(label, value)| {
            let pick = form.kind.clone();
            toggle(label, kind == value, move || {
                pick.set(value);
            })
        });
        let mut parts = vec![
            say(
                if editing.is_some() {
                    "Edit scheduled task"
                } else {
                    "New scheduled task"
                },
                14.0,
                FontWeight::W500,
                ink_color(),
            ),
            field(&form.title, "Task name", "Name", 32.0, None),
            field(
                &form.prompt,
                "Task prompt",
                "What should the agent do?",
                76.0,
                None,
            ),
            row_of(kinds.into()),
        ];
        let time = || entry_box(&form.time, "Task time", "09:00", 120.0);
        match kind {
            Kind::Daily => {
                let chosen = form.days.get();
                let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
                let days = (1..).zip(days).map(|(number, label)| {
                    let days = form.days.clone();
                    toggle(label, chosen.contains(&number), move || {
                        days.update(|days| {
                            if !days.remove(&number) {
                                days.insert(number);
                            }
                        });
                    })
                });
                parts.push(row_of(days.collect()));
                parts.push(small("With no day chosen, it runs every day."));
                parts.push(row_of(vec![time()]));
            }
            Kind::Every => parts.push(row_of(vec![
                entry_box(&form.minutes, "Minutes between runs", "60", 120.0),
                small("minutes between runs"),
            ])),
            Kind::Once => parts.push(row_of(vec![
                entry_box(&form.date, "Task date", "2026-12-31", 140.0),
                time(),
            ])),
        }
        let projects = form
            .projects
            .as_ref()
            .and_then(|store| store.list().ok())
            .unwrap_or_default();
        let current = form.project.get();
        let names = std::iter::once((None, "No project".to_owned()))
            .chain(
                projects
                    .iter()
                    .map(|row| (Some(row.root.clone()), row.title())),
            )
            .map(|(root, name)| {
                let (pick, on) = (form.project.clone(), root == current);
                toggle(&name, on, move || {
                    pick.set(root.clone());
                })
            });
        parts.push(row_of(names.collect()));
        let mode = form.thread_mode.get();
        let modes = [
            ("New thread each run", ThreadMode::NewThread),
            (
                "One thread, continuing the conversation",
                ThreadMode::Continue,
            ),
            (
                "One thread, fresh session each run",
                ThreadMode::FreshSession,
            ),
        ];
        parts.push(row_of(
            modes
                .map(|(label, value)| {
                    let pick = form.thread_mode.clone();
                    toggle(label, mode == value, move || {
                        pick.set(value);
                    })
                })
                .into(),
        ));
        if mode != ThreadMode::NewThread {
            parts.push(small(
                "The first run starts the thread. If it is gone, the next run starts another.",
            ));
        }
        let options =
            all_options(&form.all.get(), editing).unwrap_or_else(|| form.chat.draft_options());
        let model = butler::agent::catalog::find(&options.model)
            .map_or(options.model.model.clone(), |model| model.name.to_owned());
        parts.push(prose(&if editing.is_some() {
            format!("It keeps running with {model} and the permissions it was made with.")
        } else {
            format!("It runs with {model} and the permissions now chosen in the message box.")
        }));
        let page = self.clone();
        let mut buttons = vec![
            Button::new(if editing.is_some() {
                "Save scheduled task"
            } else {
                "Add scheduled task"
            })
            .style(plain())
            .on_click(move || page.add())
            .into(),
        ];
        if editing.is_some() {
            let page = self.clone();
            buttons.push(
                Button::new("Cancel")
                    .style(plain())
                    .on_click(move || {
                        page.0.editing.set(None);
                        page.0.title.clear();
                        page.0.prompt.clear();
                    })
                    .into(),
            );
        }
        parts.push(row_of(buttons));
        boxed(parts)
    }
}

fn all_options(all: &Schedules, id: Option<Uuid>) -> Option<butler::agent::TurnOptions> {
    let task = all.tasks.iter().find(|task| Some(task.id) == id)?;
    Some(task.options.clone())
}

fn toggle(label: &str, on: bool, press: impl Fn() + 'static) -> Widget {
    Button::new(label)
        .style(if on {
            plain().background(crate::theme::rgba(228, 228, 231, 255))
        } else {
            plain()
        })
        .on_click(press)
        .into()
}

fn column(parts: Vec<Widget>, gap: f32) -> Widget {
    Column::new(parts)
        .spacing(gap)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
}

fn boxed(parts: Vec<Widget>) -> Widget {
    Container::new()
        .padding(EdgeInsets::all(16.0))
        .decoration(
            BoxDecoration::new()
                .border(Border::new(1.0, rule_color()))
                .border_radius(BorderRadius::circular(12.0)),
        )
        .child(column(parts, 10.0))
        .into()
}
