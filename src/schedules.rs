//! Prompts that start a thread by themselves at a set time, while Butler is
//! open. Pinned T3 Schedule.ts and ScheduledTaskService.ts.

use crate::agent::TurnOptions;
use jiff::{Timestamp, ToSpan, Zoned, civil::Weekday};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const FILE: &str = "scheduled-tasks.json";
/// A daily run that is missed by more than this waits for its next day.
const GRACE: i64 = 10 * 60;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum Schedule {
    Every {
        minutes: u32,
    },
    /// No days means every day. Monday is 1 and Sunday 7.
    Daily {
        hour: i8,
        minute: i8,
        days: Vec<i8>,
    },
    Once {
        at: Timestamp,
    },
}

/// Where the runs of a task go. T3 Code's ScheduledTaskThreadMode.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadMode {
    #[default]
    NewThread,
    /// One thread, whose conversation goes on.
    Continue,
    /// One thread, where the agent starts over each time.
    FreshSession,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: Uuid,
    pub title: String,
    pub prompt: String,
    /// None starts a thread without a project.
    pub project: Option<PathBuf>,
    pub schedule: Schedule,
    pub enabled: bool,
    /// The model and permissions that were chosen when it was made.
    pub options: TurnOptions,
    #[serde(default)]
    pub thread_mode: ThreadMode,
    /// The thread that its first run started, in the modes with one thread.
    #[serde(default)]
    pub thread: Option<Uuid>,
    pub next: Option<Timestamp>,
    #[serde(default)]
    pub last: Option<Timestamp>,
    #[serde(default)]
    pub problem: Option<String>,
}

/// What the user fills in for a task.
#[derive(Clone, Debug)]
pub struct Plan {
    pub title: String,
    pub prompt: String,
    pub project: Option<PathBuf>,
    pub schedule: Schedule,
    pub thread_mode: ThreadMode,
}

impl Plan {
    /// Its words without space around them, and its first run.
    fn checked(mut self, now: &Zoned) -> Result<(Self, Timestamp), ScheduleError> {
        for words in [&mut self.title, &mut self.prompt] {
            *words = words.trim().to_owned();
            if words.is_empty() {
                return Err(ScheduleError::Words);
            }
        }
        let next = self.schedule.next(now).ok_or(ScheduleError::Past)?;
        Ok((self, next))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ScheduleError {
    #[error("Could not save the scheduled tasks: {0}")]
    Io(#[from] io::Error),
    #[error("Could not read the scheduled tasks: {0}")]
    Unreadable(#[from] serde_json::Error),
    #[error("Give the task a name and a prompt.")]
    Words,
    #[error("Choose a time that is still ahead.")]
    Past,
    #[error("Write the time as 09:30, and the length in whole minutes.")]
    Time,
}

fn weekday(day: Weekday) -> i8 {
    day.to_monday_one_offset()
}

impl Schedule {
    /// "09:30" on these days.
    pub fn daily(time: &str, mut days: Vec<i8>) -> Result<Self, ScheduleError> {
        let (hour, minute) = time.trim().split_once(':').ok_or(ScheduleError::Time)?;
        let read = |text: &str, limit: i8| {
            text.parse::<i8>()
                .ok()
                .filter(|value| (0..limit).contains(value))
                .ok_or(ScheduleError::Time)
        };
        days.sort_unstable();
        days.dedup();
        if days.len() == 7 {
            days.clear();
        }
        Ok(Self::Daily {
            hour: read(hour, 24)?,
            minute: read(minute, 60)?,
            days,
        })
    }

    pub fn every(minutes: &str) -> Result<Self, ScheduleError> {
        minutes
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|minutes| (1..=525_600).contains(minutes))
            .map(|minutes| Self::Every { minutes })
            .ok_or(ScheduleError::Time)
    }

    pub fn next(&self, from: &Zoned) -> Option<Timestamp> {
        match self {
            Self::Every { minutes } => from
                .timestamp()
                .checked_add(i64::from((*minutes).max(1)).minutes())
                .ok(),
            Self::Once { at } => (*at > from.timestamp()).then_some(*at),
            Self::Daily { hour, minute, days } => (0..=7).find_map(|offset| {
                let day = from.date().checked_add(offset.days()).ok()?;
                let at = day
                    .at(*hour, *minute, 0, 0)
                    .to_zoned(from.time_zone().clone())
                    .ok()?;
                let wanted = days.is_empty() || days.contains(&weekday(day.weekday()));
                (wanted && at > *from).then(|| at.timestamp())
            }),
        }
    }

    pub fn words(&self, zone: &jiff::tz::TimeZone) -> String {
        const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        match self {
            Self::Every { minutes: 1 } => "Every minute".into(),
            Self::Every { minutes } if minutes % 60 == 0 => match minutes / 60 {
                1 => "Every hour".into(),
                hours => format!("Every {hours} hours"),
            },
            Self::Every { minutes } => format!("Every {minutes} minutes"),
            Self::Once { at } => at
                .to_zoned(zone.clone())
                .strftime("Once, %b %-d at %H:%M")
                .to_string(),
            Self::Daily { hour, minute, days } => {
                let named = days
                    .iter()
                    .filter_map(|day| NAMES.get(usize::try_from(*day - 1).ok()?).copied())
                    .collect::<Vec<_>>();
                let named = if named.is_empty() {
                    "Every day".to_owned()
                } else {
                    named.join(", ")
                };
                format!("{named} at {hour:02}:{minute:02}")
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schedules {
    directory: Option<PathBuf>,
    pub tasks: Vec<Task>,
}

impl Schedules {
    pub fn load(directory: Option<&Path>) -> Result<Self, ScheduleError> {
        let tasks = match directory.map(|folder| fs::read_to_string(folder.join(FILE))) {
            Some(Ok(text)) => serde_json::from_str(&text)?,
            Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error.into());
            }
            _ => Vec::new(),
        };
        Ok(Self {
            directory: directory.map(Path::to_owned),
            tasks,
        })
    }

    pub fn add(
        &mut self,
        plan: Plan,
        options: TurnOptions,
        now: &Zoned,
    ) -> Result<(), ScheduleError> {
        let (plan, next) = plan.checked(now)?;
        let task = Task {
            id: Uuid::new_v4(),
            title: plan.title,
            prompt: plan.prompt,
            project: plan.project,
            schedule: plan.schedule,
            enabled: true,
            options,
            thread_mode: plan.thread_mode,
            thread: None,
            next: Some(next),
            last: None,
            problem: None,
        };
        self.change(|tasks| tasks.push(task))
    }

    /// Its model and permissions stay as they were.
    pub fn replace(&mut self, id: Uuid, plan: Plan, now: &Zoned) -> Result<(), ScheduleError> {
        let (plan, next) = plan.checked(now)?;
        self.edit(id, |task| {
            // A thread stays in its project.
            if task.project != plan.project {
                task.thread = None;
            }
            task.title = plan.title;
            task.prompt = plan.prompt;
            task.project = plan.project;
            task.thread_mode = plan.thread_mode;
            // The same times keep a run that is already waiting.
            if task.schedule != plan.schedule || !task.enabled {
                task.schedule = plan.schedule;
                task.next = Some(next);
                task.enabled = true;
            }
        })
    }

    pub fn remove(&mut self, id: Uuid) -> Result<(), ScheduleError> {
        self.change(|tasks| tasks.retain(|task| task.id != id))
    }

    /// Turned on again, a task counts from now.
    pub fn enable(&mut self, id: Uuid, on: bool, now: &Zoned) -> Result<(), ScheduleError> {
        self.edit(id, |task| {
            task.next = task.schedule.next(now).filter(|_| on);
            task.enabled = task.next.is_some();
        })
    }

    /// The task's later runs go to this thread.
    pub fn keeps(&mut self, id: Uuid, thread: Uuid) -> Result<(), ScheduleError> {
        self.edit(id, |task| task.thread = Some(thread))
    }

    pub fn failed(&mut self, id: Uuid, problem: String) -> Result<(), ScheduleError> {
        self.edit(id, |task| task.problem = Some(problem))
    }

    /// What is due now. Each one is moved to its next time on disk before
    /// it runs, so that a crash cannot run it over and over.
    pub fn take_due(&mut self, now: &Zoned) -> Result<Vec<Task>, ScheduleError> {
        let at = now.timestamp();
        if !self.has_due(at) {
            return Ok(Vec::new());
        }
        let mut due = Vec::new();
        self.change(|tasks| {
            for task in tasks {
                let Some(next) = task.next.filter(|next| task.enabled && *next <= at) else {
                    continue;
                };
                let missed = matches!(task.schedule, Schedule::Daily { .. })
                    && at.as_second() - next.as_second() > GRACE;
                task.next = task.schedule.next(now);
                task.enabled = task.next.is_some();
                if !missed {
                    task.last = Some(at);
                    task.problem = None;
                    due.push(task.clone());
                }
            }
        })?;
        Ok(due)
    }

    pub fn has_due(&self, at: Timestamp) -> bool {
        self.tasks
            .iter()
            .any(|task| task.enabled && task.next.is_some_and(|next| next <= at))
    }

    fn edit(&mut self, id: Uuid, change: impl FnOnce(&mut Task)) -> Result<(), ScheduleError> {
        self.change(|tasks| {
            if let Some(task) = tasks.iter_mut().find(|task| task.id == id) {
                change(task);
            }
        })
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<Task>)) -> Result<(), ScheduleError> {
        let mut next = self.tasks.clone();
        change(&mut next);
        let folder = self
            .directory
            .as_ref()
            .ok_or_else(|| io::Error::other("No local profile."))?;
        fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(&serde_json::to_vec_pretty(&next)?)?;
        file.as_file().sync_all()?;
        file.persist(folder.join(FILE))
            .map_err(|error| error.error)?;
        self.tasks = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(title: &str, prompt: &str, schedule: Schedule) -> Plan {
        Plan {
            title: title.into(),
            prompt: prompt.into(),
            project: None,
            schedule,
            thread_mode: ThreadMode::default(),
        }
    }
    use crate::{agent::catalog, profile::Provider};

    fn at(text: &str) -> Zoned {
        format!("{text}[UTC]").parse().unwrap()
    }

    #[test]
    fn each_schedule_finds_its_next_time() {
        // A Tuesday.
        let now = at("2026-12-29T10:00");
        let next = |schedule: &Schedule| {
            schedule
                .next(&now)
                .map(|at| at.strftime("%d %H:%M").to_string())
        };
        assert_eq!(next(&Schedule::every("90").unwrap()).unwrap(), "29 11:30");
        assert_eq!(
            next(&Schedule::daily("10:30", vec![]).unwrap()).unwrap(),
            "29 10:30"
        );
        assert_eq!(
            next(&Schedule::daily("10:00", vec![]).unwrap()).unwrap(),
            "30 10:00"
        );
        let days = Schedule::daily("9:05", vec![2, 1, 2]).unwrap();
        assert_eq!(next(&days).unwrap(), "04 09:05");
        assert_eq!(days.words(&jiff::tz::TimeZone::UTC), "Mon, Tue at 09:05");
        let past = Schedule::Once {
            at: now.timestamp(),
        };
        assert_eq!(next(&past), None);
        for time in ["24:00", "9", "9:60", "x:1", "-1:00"] {
            assert!(Schedule::daily(time, vec![]).is_err(), "{time}");
        }
        assert!(Schedule::every("0").is_err() && Schedule::every("1.5").is_err());
    }

    #[test]
    fn due_tasks_run_once_and_a_long_missed_day_is_skipped() {
        let folder = tempfile::tempdir().unwrap();
        let mut all = Schedules::load(Some(folder.path())).unwrap();
        let options = TurnOptions {
            model: catalog::default_choice(Provider::Claude),
            runtime: Default::default(),
            interaction: Default::default(),
        };
        let start = at("2026-12-29T10:00");
        let once = Schedule::Once {
            at: at("2026-12-29T10:05").timestamp(),
        };
        for (title, schedule) in [
            ("daily", Schedule::daily("10:05", vec![]).unwrap()),
            ("every", Schedule::every("5").unwrap()),
            ("once", once),
        ] {
            all.add(plan(title, "Do it", schedule), options.clone(), &start)
                .unwrap();
        }
        assert!(matches!(
            all.add(
                plan(" ", "x", Schedule::every("5").unwrap()),
                options,
                &start
            ),
            Err(ScheduleError::Words)
        ));
        assert!(all.take_due(&at("2026-12-29T10:04")).unwrap().is_empty());
        let mut later = Schedules::load(Some(folder.path())).unwrap();
        let titles = |due: Vec<Task>| due.into_iter().map(|task| task.title).collect::<Vec<_>>();
        assert_eq!(
            titles(all.take_due(&at("2026-12-29T10:05")).unwrap()),
            ["daily", "every", "once"]
        );
        assert!(all.take_due(&at("2026-12-29T10:05")).unwrap().is_empty());
        assert!(!all.tasks[2].enabled, "a single run is over");
        // The same file opened after hours away from the computer.
        assert_eq!(
            titles(later.take_due(&at("2026-12-29T15:00")).unwrap()),
            ["every", "once"]
        );
        let id = later.tasks[1].id;
        let (options, waiting) = (later.tasks[1].options.clone(), later.tasks[1].next);
        let same = later.tasks[1].schedule.clone();
        let now = at("2026-12-29T15:02");
        later
            .replace(id, plan("Often", "Do more", same), &now)
            .unwrap();
        assert_eq!(later.tasks[1].next, waiting, "the same times stay");
        let hourly = Schedule::every("60").unwrap();
        later
            .replace(id, plan("Often", "Do more", hourly), &now)
            .unwrap();
        let task = &later.tasks[1];
        assert_eq!((task.title.as_str(), &task.options), ("Often", &options));
        assert_eq!(task.next, Some(at("2026-12-29T16:02").timestamp()));
        later.enable(id, false, &start).unwrap();
        assert!(!later.has_due(at("2027-12-29T15:00").timestamp()) || later.tasks[0].enabled);
        later.remove(id).unwrap();
        assert_eq!(
            Schedules::load(Some(folder.path())).unwrap().tasks,
            later.tasks
        );
    }
}
