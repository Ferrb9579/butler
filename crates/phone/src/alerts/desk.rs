//! Decides which alerts are up. It gets what each server has for the user,
//! and answers with what Android has to show or take down.

use butler_protocol::{Alert, Concern, ServerId, ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the user wants to be told.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Wishes {
    /// None until the user was asked.
    pub on: Option<bool>,
    pub approvals: bool,
    pub questions: bool,
    pub finished: bool,
    pub problems: bool,
    /// Also say which chat it is while the phone is locked.
    pub names_when_locked: bool,
}

impl Default for Wishes {
    fn default() -> Self {
        Self {
            on: None,
            approvals: true,
            questions: true,
            finished: true,
            problems: true,
            names_when_locked: false,
        }
    }
}

impl Wishes {
    fn want(&self, concern: Concern) -> bool {
        self.on == Some(true)
            && match concern {
                Concern::Approval => self.approvals,
                Concern::Question => self.questions,
                Concern::Finished => self.finished,
                Concern::Failed | Concern::Stopped => self.problems,
            }
    }
}

/// One chat has at most one alert, for the newest thing in it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    pub server: ServerId,
    pub thread: ThreadId,
}

/// An alert as Android shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Card {
    pub place: Place,
    /// Whether the agent cannot go on without the user.
    pub waits: bool,
    pub title: String,
    pub words: String,
    /// For when Android hides what is private.
    pub discreet: &'static str,
    pub since_millis: u64,
    /// Not loud when only the words of one that is up already change.
    pub loud: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Order {
    Show(Card),
    Clear(Place),
}

/// What is remembered of one server.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct Told {
    /// Up to when each thread's news are known to the user.
    seen: BTreeMap<ThreadId, u64>,
    /// Alerts that are up, unless the user wiped them away.
    up: BTreeMap<ThreadId, Alert>,
}

/// Kept in a file, so an alert comes once even if Android ends the app.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Desk {
    pub wishes: Wishes,
    servers: BTreeMap<ServerId, Told>,
    /// Nothing is on the screen and the phone counts as locked until it is
    /// known better.
    #[serde(skip)]
    open: Option<Place>,
    #[serde(skip)]
    unlocked: bool,
}

impl Desk {
    /// Everything that this server has for the user now.
    pub fn hear(&mut self, server: ServerId, alerts: Vec<Alert>) -> Vec<Order> {
        let mut orders = Vec::new();
        let place = |thread| Place { server, thread };
        let open = self.open;
        let first = !self.servers.contains_key(&server);
        let told = self.servers.entry(server).or_default();
        // What was over before the user wanted alerts is no news.
        if first {
            for alert in alerts.iter().filter(|alert| !alert.concern.waits()) {
                told.seen.insert(alert.thread, alert.since_millis);
            }
        }
        told.seen
            .retain(|thread, _| alerts.iter().any(|alert| alert.thread == *thread));
        let over: Vec<_> = told
            .up
            .iter()
            .filter(|(_, up)| {
                !alerts
                    .iter()
                    .any(|alert| alert.thread == up.thread && alert.since_millis == up.since_millis)
            })
            .map(|(thread, _)| *thread)
            .collect();
        for thread in over {
            told.up.remove(&thread);
            orders.push(Order::Clear(place(thread)));
        }
        let mut new = Vec::new();
        for alert in alerts {
            let seen = told.seen.entry(alert.thread).or_default();
            if alert.since_millis <= *seen {
                continue;
            }
            *seen = alert.since_millis;
            if open != Some(place(alert.thread)) && self.wishes.want(alert.concern) {
                new.push(alert);
            }
        }
        for alert in new {
            orders.retain(|order| *order != Order::Clear(place(alert.thread)));
            orders.push(Order::Show(self.card(server, &alert, true)));
            if let Some(told) = self.servers.get_mut(&server) {
                told.up.insert(alert.thread, alert);
            }
        }
        orders
    }

    fn card(&self, server: ServerId, alert: &Alert, loud: bool) -> Card {
        let (words, discreet) = match alert.concern {
            Concern::Approval => ("Needs your approval", "An agent needs your approval"),
            Concern::Question => ("Has a question for you", "An agent has a question for you"),
            Concern::Finished => ("Is done", "An agent is done"),
            Concern::Failed => ("Ended with a problem", "An agent ended with a problem"),
            Concern::Stopped => (
                "Stopped when the server restarted",
                "An agent stopped when the server restarted",
            ),
        };
        let (title, words) = if self.unlocked || self.wishes.names_when_locked {
            let place = &alert.project_name;
            (alert.title.clone(), format!("{words} · {place}"))
        } else {
            (discreet.to_owned(), String::new())
        };
        Card {
            place: Place {
                server,
                thread: alert.thread,
            },
            waits: alert.concern.waits(),
            title,
            words,
            discreet,
            since_millis: alert.since_millis,
            loud,
        }
    }

    /// Says the same again, with the words that fit now.
    fn again(&self) -> Vec<Order> {
        self.servers
            .iter()
            .flat_map(|(server, told)| {
                let alerts = told.up.values();
                alerts.map(|alert| Order::Show(self.card(*server, alert, false)))
            })
            .collect()
    }

    /// Android says whether the phone is locked.
    pub fn lock(&mut self, locked: bool) -> Vec<Order> {
        if self.unlocked != locked {
            return Vec::new();
        }
        self.unlocked = !locked;
        if self.wishes.names_when_locked {
            return Vec::new();
        }
        self.again()
    }

    /// The chat on the screen, whose news the user sees there.
    pub fn look_at(&mut self, place: Option<Place>) -> Vec<Order> {
        self.open = place;
        let Some(place) = place else {
            return Vec::new();
        };
        let told = self.servers.get_mut(&place.server);
        match told.and_then(|told| told.up.remove(&place.thread)) {
            Some(_) => vec![Order::Clear(place)],
            None => Vec::new(),
        }
    }

    pub fn wish(&mut self, wishes: Wishes) -> Vec<Order> {
        let words_change = wishes.names_when_locked != self.wishes.names_when_locked;
        self.wishes = wishes;
        let mut orders = Vec::new();
        for (&server, told) in &mut self.servers {
            told.up.retain(|&thread, alert| {
                let wanted = wishes.want(alert.concern);
                if !wanted {
                    orders.push(Order::Clear(Place { server, thread }));
                }
                wanted
            });
        }
        if wishes.on != Some(true) {
            // Turned on again later, it starts from what is new by then.
            self.servers.clear();
        }
        if words_change {
            orders.extend(self.again());
        }
        orders
    }

    /// Only these servers still have a say.
    pub fn keep_only(&mut self, servers: &[ServerId]) -> Vec<Order> {
        let mut orders = Vec::new();
        self.servers.retain(|&server, told| {
            let stays = servers.contains(&server);
            if !stays {
                let threads = told.up.keys();
                orders.extend(threads.map(|&thread| Order::Clear(Place { server, thread })));
            }
            stays
        });
        orders
    }

    /// Android forgets its alerts when the phone is turned off. What still
    /// waits comes again.
    pub fn phone_restarted(&mut self) {
        for told in self.servers.values_mut() {
            for alert in std::mem::take(&mut told.up).into_values() {
                if alert.concern.waits() {
                    told.seen.remove(&alert.thread);
                }
            }
        }
    }

    /// What an alert is about, for a chat that the app may not know yet.
    pub fn about(&self, place: Place) -> Option<&Alert> {
        self.servers.get(&place.server)?.up.get(&place.thread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler_protocol::ProjectId;

    struct Phone {
        desk: Desk,
        server: ServerId,
        thread: ThreadId,
    }

    impl Phone {
        /// Alerts are on, the phone is in use, and the server was heard once.
        fn new() -> Self {
            let mut desk = Desk::default();
            desk.wish(Wishes {
                on: Some(true),
                ..Wishes::default()
            });
            desk.lock(false);
            let (server, thread) = (ServerId::new(), ThreadId::new());
            assert_eq!(desk.hear(server, vec![]), []);
            Self {
                desk,
                server,
                thread,
            }
        }

        fn place(&self) -> Place {
            Place {
                server: self.server,
                thread: self.thread,
            }
        }

        fn alert(&self, concern: Concern, since_millis: u64) -> Alert {
            Alert {
                thread: self.thread,
                project: ProjectId(self.thread.0),
                project_name: "web-shop".into(),
                title: "Fix the queue".into(),
                concern,
                since_millis,
            }
        }

        fn hear(&mut self, concern: Concern, since_millis: u64) -> Vec<Order> {
            let alert = self.alert(concern, since_millis);
            self.desk.hear(self.server, vec![alert])
        }
    }

    fn shown(orders: &[Order]) -> Vec<(&str, &str, bool)> {
        orders
            .iter()
            .map(|order| match order {
                Order::Show(card) => (card.title.as_str(), card.words.as_str(), card.loud),
                Order::Clear(_) => ("", "", false),
            })
            .collect()
    }

    #[test]
    fn each_thing_is_told_once_and_goes_when_it_is_over() {
        let mut phone = Phone::new();
        let asked = phone.hear(Concern::Approval, 10);
        let words = "Needs your approval · web-shop";
        assert_eq!(shown(&asked), [("Fix the queue", words, true)]);
        // The same list after a lost connection, also in an app that Android
        // ended meanwhile.
        assert_eq!(phone.hear(Concern::Approval, 10), []);
        let kept = serde_json::to_string(&phone.desk).unwrap();
        phone.desk = serde_json::from_str(&kept).unwrap();
        phone.desk.lock(false);
        assert_eq!(phone.hear(Concern::Approval, 10), []);
        // Answered on another device.
        let cleared = phone.desk.hear(phone.server, vec![]);
        assert_eq!(cleared, [Order::Clear(phone.place())]);
        // The next one takes the place of the last without a gap.
        phone.hear(Concern::Question, 20);
        let done = phone.hear(Concern::Finished, 30);
        assert_eq!(
            shown(&done),
            [("Fix the queue", "Is done · web-shop", true)]
        );
        // Of two that waited, the newer one was answered.
        phone.hear(Concern::Approval, 50);
        assert_eq!(
            phone.hear(Concern::Approval, 40),
            [Order::Clear(phone.place())]
        );
    }

    #[test]
    fn the_chat_on_the_screen_stays_quiet() {
        let mut phone = Phone::new();
        phone.hear(Concern::Approval, 10);
        let place = phone.place();
        assert_eq!(phone.desk.about(place).unwrap().title, "Fix the queue");
        assert_eq!(phone.desk.look_at(Some(place)), [Order::Clear(place)]);
        assert_eq!(phone.hear(Concern::Question, 20), []);
        // Seen there, so it does not come up when the chat is left.
        assert_eq!(phone.desk.look_at(None), []);
        assert_eq!(phone.hear(Concern::Question, 20), []);
        assert_eq!(phone.hear(Concern::Finished, 30).len(), 1);
    }

    #[test]
    fn a_locked_phone_does_not_say_which_chat() {
        let mut phone = Phone::new();
        phone.hear(Concern::Approval, 10);
        let locked = phone.desk.lock(true);
        assert_eq!(
            shown(&locked),
            [("An agent needs your approval", "", false)]
        );
        assert_eq!(phone.desk.lock(true), []);
        let done = phone.hear(Concern::Finished, 20);
        assert_eq!(shown(&done), [("An agent is done", "", true)]);
        let open = phone.desk.lock(false);
        assert_eq!(
            shown(&open),
            [("Fix the queue", "Is done · web-shop", false)]
        );
        // Unless the user wants it to.
        let mut wishes = phone.desk.wishes;
        wishes.names_when_locked = true;
        phone.desk.wish(wishes);
        assert_eq!(phone.desk.lock(true), []);
        let asked = phone.hear(Concern::Approval, 30);
        assert_eq!(shown(&asked)[0].0, "Fix the queue");
        // Nobody knows yet whether a phone that just started is locked.
        assert!(!Desk::default().unlocked);
    }

    #[test]
    fn only_what_the_user_wants_is_told() {
        let mut phone = Phone::new();
        phone.hear(Concern::Finished, 10);
        let mut wishes = phone.desk.wishes;
        wishes.finished = false;
        assert_eq!(phone.desk.wish(wishes), [Order::Clear(phone.place())]);
        assert_eq!(phone.hear(Concern::Finished, 20), []);
        assert_eq!(phone.hear(Concern::Failed, 30).len(), 1);
        wishes.on = Some(false);
        assert_eq!(phone.desk.wish(wishes), [Order::Clear(phone.place())]);
        assert_eq!(phone.hear(Concern::Approval, 40), []);
    }

    #[test]
    fn old_news_stay_quiet_but_what_waits_does_not() {
        for (concern, count) in [(Concern::Finished, 0), (Concern::Approval, 1)] {
            let mut phone = Phone::new();
            phone.desk.keep_only(&[]);
            assert_eq!(phone.hear(concern, 10).len(), count, "{concern:?}");
        }
    }

    #[test]
    fn a_forgotten_server_takes_its_alerts_along() {
        let mut phone = Phone::new();
        phone.hear(Concern::Approval, 10);
        assert_eq!(phone.desk.keep_only(&[phone.server]), []);
        assert_eq!(phone.desk.keep_only(&[]), [Order::Clear(phone.place())]);
    }

    #[test]
    fn what_still_waits_comes_again_after_the_phone_was_off() {
        let mut phone = Phone::new();
        phone.hear(Concern::Approval, 10);
        phone.desk.phone_restarted();
        assert_eq!(phone.hear(Concern::Approval, 10).len(), 1);
        phone.hear(Concern::Finished, 20);
        phone.desk.phone_restarted();
        assert_eq!(phone.hear(Concern::Finished, 20), []);
    }
}
