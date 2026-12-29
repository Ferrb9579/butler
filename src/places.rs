//! Where each thread sits in the sidebar: pinned, active, snoozed or settled.
//! Ported from T3 Code v0.1.11 `resolveSidebarThreadSection` and
//! `thread-settled.ts` (MIT; see LICENSES).

use crate::threads::ThreadStore;
use jiff::{Timestamp, ToSpan, Unit, Zoned, civil::Weekday};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
};
use uuid::Uuid;

/// What the user did with a thread. Times are milliseconds since the epoch.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Place {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<u64>,
    /// When the user last took it off the Settled shelf.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_at: Option<u64>,
    /// Marked to be looked at again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unread: bool,
    /// It settles only when the user settles it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stays: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Pinned,
    Active,
    Snoozed { until: u64 },
    Settled { at: u64 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Move {
    Pin,
    Unpin,
    Settle,
    Unsettle,
    Snooze {
        until: u64,
    },
    Wake,
    Unread,
    /// The user opened it.
    Seen,
    /// Whether it may settle by itself.
    AutoSettle(bool),
}

impl Place {
    /// New activity brings a settled thread back, as sending does in T3 Code.
    /// After `idle` without anything new, an unpinned thread settles itself.
    pub fn section(self, changed_at: u64, now: u64, idle: Option<u64>) -> Section {
        if let Some(until) = self.snoozed_until.filter(|until| *until > now) {
            Section::Snoozed { until }
        } else if let Some(at) = self.settled_at.filter(|at| changed_at <= *at) {
            Section::Settled { at }
        } else if self.pinned_at.is_some() {
            Section::Pinned
        } else if let Some(at) = idle
            .filter(|_| !self.stays)
            .map(|idle| {
                changed_at
                    .max(self.kept_at.unwrap_or(0))
                    .saturating_add(idle)
            })
            .filter(|at| *at <= now)
        {
            Section::Settled { at }
        } else {
            Section::Active
        }
    }

    /// The thread's snooze ended and nobody has opened it since.
    pub fn woke(self, now: u64) -> bool {
        self.snoozed_until.is_some_and(|until| until <= now)
    }

    fn apply(&mut self, change: Move, now: u64) {
        match change {
            Move::Pin => {
                *self = Self {
                    pinned_at: Some(now),
                    unread: self.unread,
                    stays: self.stays,
                    ..Self::default()
                };
            }
            Move::Unpin => self.pinned_at = None,
            Move::Settle => {
                *self = Self {
                    settled_at: Some(now),
                    stays: self.stays,
                    ..Self::default()
                };
            }
            Move::Unsettle => {
                self.settled_at = None;
                self.kept_at = Some(now);
            }
            Move::Snooze { until } => {
                self.snoozed_until = Some(until);
                self.settled_at = None;
            }
            Move::Wake => self.snoozed_until = None,
            Move::Unread => self.unread = true,
            Move::Seen => {
                self.unread = false;
                self.snoozed_until = self.snoozed_until.filter(|until| *until > now);
            }
            Move::AutoSettle(on) => self.stays = !on,
        }
    }
}

/// One choice in the snooze menu.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snooze {
    pub label: &'static str,
    pub detail: String,
    pub until: u64,
}

/// T3 Code's default choices, soonest first, one for each wake minute.
pub fn snoozes(now: &Zoned) -> Vec<Snooze> {
    let clock = |at: &Zoned| at.strftime("%-I:%M %p").to_string();
    let day_clock = |at: &Zoned| {
        if at.date() == now.date() {
            clock(at)
        } else {
            at.strftime("%a %-I:%M %p").to_string()
        }
    };
    let at_hour = |days: i64, hour: i8| {
        now.date()
            .checked_add(days.days())
            .ok()?
            .at(hour, 0, 0, 0)
            .to_zoned(now.time_zone().clone())
            .ok()
    };
    let to_monday = match now.weekday().until(Weekday::Monday) {
        0 => 7,
        days => i64::from(days),
    };
    let mut choices = [
        now.checked_add(1.hour())
            .ok()
            .map(|at| ("In 1 hour", day_clock(&at), at)),
        now.checked_add(3.hours())
            .ok()
            .map(|at| ("In 3 hours", day_clock(&at), at)),
        at_hour(0, 18).map(|at| ("This evening", clock(&at), at)),
        at_hour(1, 9).map(|at| ("Tomorrow", clock(&at), at)),
        at_hour(to_monday, 9).map(|at| ("Next week", day_clock(&at), at)),
    ]
    .into_iter()
    .flatten()
    .filter(|(_, _, at)| at > now)
    .collect::<Vec<_>>();
    choices.sort_by(|a, b| a.2.cmp(&b.2));
    let minute = |at: &Zoned| at.timestamp().as_second().div_euclid(60);
    choices.dedup_by(|later, first| minute(&later.2) == minute(&first.2));
    choices
        .into_iter()
        .filter_map(|(label, detail, at)| {
            Some(Snooze {
                label,
                detail,
                until: u64::try_from(at.timestamp().as_millisecond()).ok()?,
            })
        })
        .collect()
}

/// A length that the snooze form offers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Span {
    Minutes,
    #[default]
    Hours,
    Days,
}

impl Span {
    pub const ALL: [Self; 3] = [Self::Minutes, Self::Hours, Self::Days];

    pub fn label(self) -> &'static str {
        match self {
            Self::Minutes => "minutes",
            Self::Hours => "hours",
            Self::Days => "days",
        }
    }
}

fn millis(at: &Zoned) -> Option<u64> {
    u64::try_from(at.timestamp().as_millisecond()).ok()
}

/// "2026-12-31" and "9:30", "21:30" or "9:30 pm", if that is still ahead.
pub fn snooze_at(date: &str, time: &str, now: &Zoned) -> Option<u64> {
    let date = date.trim().parse::<jiff::civil::Date>().ok()?;
    let time = time.trim().to_lowercase();
    let (time, half) = match time.strip_suffix("pm") {
        Some(time) => (time, Some(12)),
        None => time
            .strip_suffix("am")
            .map_or((time.as_str(), None), |time| (time, Some(0))),
    };
    let (hour, minute) = time.trim().split_once(':').unwrap_or((time.trim(), "0"));
    let (mut hour, minute) = (hour.parse::<i8>().ok()?, minute.parse::<i8>().ok()?);
    if let Some(half) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + half;
    }
    let time = jiff::civil::Time::new(hour, minute, 0, 0).ok()?;
    let at = date
        .to_datetime(time)
        .to_zoned(now.time_zone().clone())
        .ok()?;
    millis(&at).filter(|_| at > *now)
}

/// "2" or "1.5" of a span from now.
pub fn snooze_for(amount: &str, span: Span, now: &Zoned) -> Option<u64> {
    let amount = amount.trim().parse::<f64>().ok()?;
    let minutes = amount
        * match span {
            Span::Minutes => 1.0,
            Span::Hours => 60.0,
            Span::Days => 1_440.0,
        };
    // A year is as far as a snooze goes.
    if !minutes.is_finite() || minutes <= 0.0 || minutes > 527_040.0 {
        return None;
    }
    #[expect(clippy::cast_possible_truncation, reason = "at most a year")]
    let seconds = (minutes * 60.0).round() as i64;
    millis(&now.checked_add(seconds.max(1).seconds()).ok()?)
}

/// "now", "5m", "3h", "2d" and so on, as sidebar rows show a thread's age.
pub fn age(then: u64, now: u64) -> String {
    let seconds = now.saturating_sub(then) / 1_000;
    match seconds {
        0..60 => "now".into(),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// How long until a snoozed thread returns.
pub fn wakes_in(until: u64, now: u64) -> String {
    let minutes = (until / 60_000).saturating_sub(now / 60_000).max(1);
    match minutes {
        _ if until <= now => "now".into(),
        0..60 => format!("{minutes}m"),
        60..1_440 => format!("{}h", minutes.div_ceil(60)),
        _ => format!("{}d", minutes.div_ceil(1_440)),
    }
}

/// How times of day are written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Clock {
    Hours12,
    Hours24,
}

/// The local clock time of a message, such as "9:12 PM", with
/// the day where it was not today.
pub fn message_time(at: u64, now: &Zoned, clock: Clock) -> Option<String> {
    let at = Timestamp::from_millisecond(i64::try_from(at).ok()?)
        .ok()?
        .to_zoned(now.time_zone().clone());
    let day = if at.date() >= now.date() {
        ""
    } else if at.date().tomorrow().ok() == Some(now.date()) {
        "yesterday at "
    } else if at.year() == now.year() {
        "%-m/%-d "
    } else {
        "%-m/%-d/%Y "
    };
    let time = match clock {
        Clock::Hours12 => "%-I:%M %p",
        Clock::Hours24 => "%H:%M",
    };
    Some(at.strftime(&format!("{day}{time}")).to_string())
}

pub fn now_millis() -> u64 {
    u64::try_from(Timestamp::now().as_millisecond()).unwrap_or_default()
}

/// The start of the next minute, when ages are due to change.
pub fn until_next_minute(now: &Zoned) -> std::time::Duration {
    now.round(Unit::Second)
        .ok()
        .and_then(|now| u64::try_from(60 - i64::from(now.second())).ok())
        .map_or(
            std::time::Duration::from_secs(60),
            std::time::Duration::from_secs,
        )
}

type Places = BTreeMap<Uuid, Place>;

impl ThreadStore {
    fn places_file(&self) -> PathBuf {
        self.state().join("thread-places.json")
    }

    pub fn places(&self) -> io::Result<Places> {
        match fs::read(self.places_file()) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Places::new()),
            Err(error) => Err(error),
        }
    }

    pub fn place(&self, id: Uuid, change: Move) -> io::Result<()> {
        // A nil id never names a thread, so its lock guards the shared file.
        let _lock = self.lock(Uuid::nil())?;
        // A damaged file must not make every later change fail.
        let mut places = match self.places() {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Places::new(),
            places => places?,
        };
        let place = places.entry(id).or_default();
        let before = *place;
        place.apply(change, now_millis());
        let after = *place;
        if after == before {
            return Ok(());
        }
        if after == Place::default() {
            places.remove(&id);
        }
        let mut file = tempfile::NamedTempFile::new_in(self.state())?;
        file.write_all(&serde_json::to_vec(&places)?)?;
        file.as_file().sync_all()?;
        file.persist(self.places_file())?;
        #[cfg(unix)]
        File::open(self.state())?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_can_be_unread_and_can_stay_open() {
        let mut place = Place::default();
        place.apply(Move::Unread, 10);
        place.apply(Move::AutoSettle(false), 10);
        place.apply(Move::Pin, 10);
        place.apply(Move::Unpin, 11);
        assert!(place.unread && place.stays);
        assert_eq!(place.section(1, 1_000, Some(5)), Section::Active);
        place.apply(Move::Snooze { until: 20 }, 11);
        place.apply(Move::Seen, 30);
        assert!(!place.unread && !place.woke(30));
        place.apply(Move::AutoSettle(true), 30);
        assert_eq!(place.section(1, 1_000, Some(5)), Section::Settled { at: 6 });
    }

    #[test]
    fn a_thread_returns_when_its_snooze_ends_or_it_changes() {
        let snoozed = Place {
            snoozed_until: Some(100),
            pinned_at: Some(1),
            settled_at: None,
            ..Place::default()
        };
        assert_eq!(
            snoozed.section(10, 99, None),
            Section::Snoozed { until: 100 }
        );
        assert_eq!(snoozed.section(10, 100, None), Section::Pinned);
        assert!(snoozed.woke(100) && !snoozed.woke(99));
        let settled = Place {
            settled_at: Some(50),
            ..Place::default()
        };
        assert_eq!(settled.section(50, 99, None), Section::Settled { at: 50 });
        assert_eq!(settled.section(51, 99, None), Section::Active);

        let mut idle = Place::default();
        assert_eq!(idle.section(10, 59, Some(50)), Section::Active);
        assert_eq!(idle.section(10, 60, Some(50)), Section::Settled { at: 60 });
        idle.apply(Move::Unsettle, 60);
        assert_eq!(idle.section(10, 61, Some(50)), Section::Active);
        idle.apply(Move::Pin, 60);
        assert_eq!(idle.section(10, 999, Some(50)), Section::Pinned);
    }

    #[test]
    fn a_snooze_can_be_typed_as_a_time_or_a_length() {
        let now: Zoned = "2026-12-29T10:00[UTC]".parse().unwrap();
        let start = millis(&now).unwrap();
        let hours = |hours: u64| Some(start + hours * 3_600_000);
        assert_eq!(snooze_at("2026-12-29", "12:00", &now), hours(2));
        assert_eq!(snooze_at(" 2026-12-29 ", "9:00 PM", &now), hours(11));
        assert_eq!(snooze_at("2026-12-30", "12am", &now), hours(14));
        for (date, time) in [
            ("2026-12-29", "9:00"),
            ("2026-12-32", "9:00"),
            ("2026-12-30", "25:00"),
            ("2026-12-30", "13 pm"),
            ("tomorrow", "9:00"),
        ] {
            assert_eq!(snooze_at(date, time, &now), None, "{date} {time}");
        }
        assert_eq!(snooze_for("1.5", Span::Days, &now), hours(36));
        assert_eq!(snooze_for("120", Span::Minutes, &now), hours(2));
        for amount in ["0", "-1", "x", "", "NaN", "9999999"] {
            assert_eq!(snooze_for(amount, Span::Hours, &now), None);
        }
    }

    #[test]
    fn snooze_choices_are_ordered_and_skip_a_past_evening() {
        let afternoon: Zoned = "2026-03-06T14:20:00[Asia/Kolkata]".parse().unwrap();
        let shown = |now: &Zoned| {
            snoozes(now)
                .into_iter()
                .map(|choice| format!("{} {}", choice.label, choice.detail))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&afternoon),
            [
                "In 1 hour 3:20 PM",
                "In 3 hours 5:20 PM",
                "This evening 6:00 PM",
                "Tomorrow 9:00 AM",
                "Next week Mon 9:00 AM"
            ]
        );
        let sunday: Zoned = "2026-03-08T23:30:00[Asia/Kolkata]".parse().unwrap();
        assert_eq!(
            shown(&sunday),
            [
                "In 1 hour Mon 12:30 AM",
                "In 3 hours Mon 2:30 AM",
                "Tomorrow 9:00 AM"
            ]
        );
    }

    #[test]
    fn ages_and_wake_times_are_short() {
        assert_eq!(age(0, 59_999), "now");
        assert_eq!(age(0, 3_599_000), "59m");
        assert_eq!(age(0, 86_399_000), "23h");
        assert_eq!(age(0, 86_400_000 * 9), "9d");
        assert_eq!(wakes_in(3_600_000, 0), "1h");
        assert_eq!(wakes_in(3_660_000, 0), "2h");
        let now: Zoned = "2026-03-06T14:20:00[UTC]".parse().unwrap();
        let at = u64::try_from(now.timestamp().as_millisecond()).unwrap();
        assert_eq!(message_time(at, &now, Clock::Hours12).unwrap(), "2:20 PM");
        assert_eq!(message_time(at, &now, Clock::Hours24).unwrap(), "14:20");
        assert_eq!(
            message_time(at - 86_400_000, &now, Clock::Hours12).unwrap(),
            "yesterday at 2:20 PM"
        );
        assert_eq!(
            message_time(at - 86_400_000 * 2, &now, Clock::Hours12).unwrap(),
            "3/4 2:20 PM"
        );
    }

    #[test]
    fn moves_are_saved_and_a_default_place_is_forgotten() {
        let state = tempfile::tempdir().unwrap();
        let store = ThreadStore::new(state.path());
        let id = Uuid::new_v4();
        store.place(id, Move::Pin).unwrap();
        assert!(store.places().unwrap()[&id].pinned_at.is_some());
        store.place(id, Move::Settle).unwrap();
        let place = store.places().unwrap()[&id];
        assert!(place.settled_at.is_some() && place.pinned_at.is_none());
        store.place(id, Move::Unsettle).unwrap();
        let place = store.places().unwrap()[&id];
        assert!(place.settled_at.is_none() && place.kept_at.is_some());
        let other = Uuid::new_v4();
        store.place(other, Move::Pin).unwrap();
        store.place(other, Move::Unpin).unwrap();
        assert!(!store.places().unwrap().contains_key(&other));
    }
}
