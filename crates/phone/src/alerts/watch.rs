//! Listens to the servers while the service runs. Android can end the app at
//! any time and start the service again without a window, so this reads what it
//! needs from the app's files.

use super::{
    desk::{Desk, Order, Place, Wishes},
    system,
};
use crate::{saved, saved::Saved, vault};
use butler_protocol::{
    Address, Alert, Refusal, ServerId,
    client::{ConnectError, Listener},
};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    runtime::{Builder, Runtime},
    sync::Notify,
    task::JoinHandle,
    time::sleep,
};

const FILE: &str = "alerts.json";
const SHORTEST_PAUSE: Duration = Duration::from_secs(2);
/// Android's own look at the service comes as often, see `Listening.kt`.
const LONGEST_PAUSE: Duration = Duration::from_secs(10 * 60);
/// After this many tries a server counts as out of reach, and not as a phone
/// that changes from one network to another.
const TRIES: u32 = 4;
/// How long the phone stays awake to connect, and to take in what came.
const TO_CONNECT: Duration = Duration::from_secs(30);
const TO_HEAR: Duration = Duration::from_secs(5);

/// How it stands with one server's alerts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Link {
    Connecting,
    Listening,
    OutOfReach,
    /// The server knows nothing of alerts yet, or has another version.
    TooOld,
    /// This phone has no access any more.
    Refused,
}

/// What Android lets the app do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Allowed {
    pub alerts: bool,
    /// Left out of Android's battery saving.
    pub runs_freely: bool,
}

struct Keeper {
    /// So that a keeper that was replaced cannot speak for the new one.
    number: u64,
    name: String,
    address: Address,
    token: String,
    nudge: Arc<Notify>,
    task: JoinHandle<()>,
    link: Link,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Tell = Box<dyn Fn() + Send>;

struct Watch {
    desk: Desk,
    /// The desk as it is in its file.
    saved: Vec<u8>,
    allowed: Allowed,
    /// Whether Android runs the service.
    runs: bool,
    keepers: HashMap<ServerId, Keeper>,
    /// Those that this phone has no access to any more, until the app's
    /// servers change.
    refused: Vec<ServerId>,
    count: u64,
    runtime: Option<Runtime>,
    /// Tells the window, if there is one.
    tell: Option<Tell>,
}

static WATCH: LazyLock<Mutex<Watch>> = LazyLock::new(|| {
    let saved = fs::read(saved::folder().join(FILE)).unwrap_or_default();
    Mutex::new(Watch {
        desk: serde_json::from_slice(&saved).unwrap_or_default(),
        saved,
        allowed: Allowed {
            alerts: cfg!(not(target_os = "android")),
            runs_freely: cfg!(not(target_os = "android")),
        },
        runs: false,
        keepers: HashMap::new(),
        refused: Vec::new(),
        count: 0,
        runtime: None,
        tell: None,
    })
});

fn watch() -> MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(PoisonError::into_inner)
}

// For the window.

pub fn wishes() -> Wishes {
    watch().desk.wishes
}

pub fn allowed() -> Allowed {
    watch().allowed
}

/// The servers that are listened to now.
pub fn links() -> Vec<(ServerId, Link)> {
    let watch = watch();
    let links = watch.keepers.iter().map(|(id, keeper)| (*id, keeper.link));
    let refused = watch.refused.iter().map(|id| (*id, Link::Refused));
    links.chain(refused).collect()
}

/// Called from any thread whenever one of the above changed.
pub fn on_change(tell: impl Fn() + Send + 'static) {
    watch().tell = Some(Box::new(tell));
}

pub fn wish(wishes: Wishes) {
    watch().change(|desk| desk.wish(wishes));
    watch().see_to_service();
}

/// The chat on the screen, if any.
pub fn look_at(place: Option<Place>) {
    watch().change(|desk| desk.look_at(place));
}

pub fn about(place: Place) -> Option<Alert> {
    watch().desk.about(place).cloned()
}

/// Call after the app's servers were saved.
pub fn servers_changed() {
    let mut watch = watch();
    watch.refused.clear();
    watch.read_servers();
    watch.see_to_service();
}

/// The window is there. Android may have ended the service since.
pub fn open_app() {
    watch().see_to_service();
}

// For Android.

#[cfg_attr(
    not(target_os = "android"),
    expect(dead_code, reason = "Android calls")
)]
mod called {
    use super::*;

    pub fn set_allowed(allowed: Allowed) {
        let mut watch = watch();
        if watch.allowed != allowed {
            watch.allowed = allowed;
            watch.tell();
        }
        watch.see_to_service();
    }

    /// The service was started. `restarted` after the phone was off.
    pub fn begin(restarted: bool) {
        let mut watch = watch();
        watch.runs = true;
        if restarted {
            watch.change(|desk| {
                desk.phone_restarted();
                Vec::new()
            });
        }
        if watch.is_wanted() {
            watch.read_servers();
        } else {
            system::run(false);
        }
    }

    pub fn end() {
        let mut watch = watch();
        watch.runs = false;
        watch.keepers.clear();
        watch.tell();
    }

    /// The network changed, the phone woke up, or a while has passed.
    pub fn nudge() {
        for keeper in watch().keepers.values() {
            keeper.nudge.notify_one();
        }
    }

    pub fn lock(locked: bool) {
        watch().change(|desk| desk.lock(locked));
    }
}
#[cfg(target_os = "android")]
pub use called::{begin, end, lock, nudge, set_allowed};

impl Watch {
    fn tell(&self) {
        if let Some(tell) = &self.tell {
            tell();
        }
    }

    /// Does what the desk says, and keeps what it has to remember.
    fn change(&mut self, change: impl FnOnce(&mut Desk) -> Vec<Order>) {
        let orders = change(&mut self.desk);
        // First of all. If Android ends the app before the rest, an alert comes
        // twice, which is better than never.
        for order in orders {
            match order {
                Order::Show(card) => system::show(&card),
                Order::Clear(place) => system::clear(place),
            }
        }
        // Which chat is on the screen changes often and is not in the file.
        if let Ok(bytes) = serde_json::to_vec(&self.desk)
            && bytes != self.saved
        {
            if let Err(problem) = saved::write(&saved::folder().join(FILE), &bytes) {
                system::log(&format!("could not remember which alerts came: {problem}"));
            }
            self.saved = bytes;
        }
    }

    fn is_wanted(&self) -> bool {
        self.desk.wishes.on == Some(true)
            && self.allowed.alerts
            && Saved::read().is_ok_and(|saved| {
                let mut servers = saved.servers.iter();
                servers.any(|server| !self.refused.contains(&server.id))
            })
    }

    fn see_to_service(&self) {
        let wanted = self.is_wanted();
        if wanted != self.runs {
            system::run(wanted);
        }
    }

    fn read_servers(&mut self) {
        let saved = match Saved::read() {
            Ok(saved) => saved.servers,
            Err(problem) => {
                system::log(&format!("could not read the servers: {problem}"));
                return;
            }
        };
        let ids: Vec<_> = saved.iter().map(|server| server.id).collect();
        self.change(|desk| desk.keep_only(&ids));
        self.keepers.retain(|id, _| ids.contains(id));
        if !self.runs {
            return;
        }
        if let Err(problem) = vault::open() {
            system::log(&problem.to_string());
            return;
        }
        for server in saved {
            if self.refused.contains(&server.id) {
                continue;
            }
            let token = match vault::token(server.id) {
                Ok(Some(token)) => token,
                Ok(None) => {
                    self.keepers.remove(&server.id);
                    continue;
                }
                Err(problem) => {
                    system::log(&problem.to_string());
                    continue;
                }
            };
            let same = self.keepers.get(&server.id).is_some_and(|keeper| {
                keeper.token == token
                    && keeper.address == server.address
                    && !keeper.task.is_finished()
            });
            if !same {
                self.keep(server.id, server.name, server.address, token);
            }
        }
        self.say();
    }

    fn keep(&mut self, server: ServerId, name: String, address: Address, token: String) {
        let runtime = self.runtime.take().or_else(|| {
            let threads = Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("alerts")
                .enable_all()
                .build();
            threads
                .inspect_err(|problem| system::log(&format!("no thread for alerts: {problem}")))
                .ok()
        });
        let Some(runtime) = runtime else { return };
        self.count += 1;
        let number = self.count;
        let nudge = Arc::new(Notify::new());
        let task = runtime.spawn(listen(
            server,
            number,
            address.clone(),
            token.clone(),
            nudge.clone(),
        ));
        self.runtime = Some(runtime);
        let keeper = Keeper {
            number,
            name,
            address,
            token,
            nudge,
            task,
            link: Link::Connecting,
        };
        self.keepers.insert(server, keeper);
    }

    /// The line that Android shows while the service runs.
    fn say(&self) {
        let named = |link: Link| {
            let names = self.keepers.values().filter(|keeper| keeper.link == link);
            let mut names: Vec<_> = names.map(|keeper| keeper.name.as_str()).collect();
            names.sort_unstable();
            (!names.is_empty()).then(|| names.join(" and "))
        };
        let words = if let Some(names) = named(Link::OutOfReach) {
            format!("Can't reach {names}, so its alerts are late")
        } else if let Some(names) = named(Link::TooOld) {
            format!("Update the server on {names} to get alerts")
        } else if let Some(names) = named(Link::Listening) {
            format!("Listening to {names}")
        } else {
            "Connecting".to_owned()
        };
        system::say(&words);
    }
}

/// False if this keeper was replaced.
fn note(server: ServerId, number: u64, link: Link) {
    let mut watch = watch();
    let keeper = watch.keepers.get_mut(&server);
    let Some(keeper) = keeper.filter(|keeper| keeper.number == number && keeper.link != link)
    else {
        return;
    };
    keeper.link = link;
    system::log(&format!("connection {number}: {link:?}"));
    watch.say();
    watch.tell();
}

fn hear(server: ServerId, number: u64, alerts: Vec<Alert>) {
    let mut watch = watch();
    let keeper = watch.keepers.get(&server);
    if keeper.is_some_and(|keeper| keeper.number == number) {
        watch.change(|desk| desk.hear(server, alerts));
    }
}

fn give_up(server: ServerId, number: u64) {
    let mut watch = watch();
    let keeper = watch.keepers.get(&server);
    if keeper.is_some_and(|keeper| keeper.number == number) {
        // The task is this one, which ends by itself.
        watch.keepers.remove(&server);
        watch.refused.push(server);
        watch.say();
        watch.see_to_service();
        watch.tell();
    }
}

/// Comes back after every loss. A sleeping phone stops this thread's clock, so
/// Android's nudges are what brings it back in time then.
async fn listen(
    server: ServerId,
    number: u64,
    address: Address,
    token: String,
    nudge: Arc<Notify>,
) {
    let mut pause = SHORTEST_PAUSE;
    let mut tries = 0;
    loop {
        system::stay_awake(TO_CONNECT);
        let problem = match Listener::open(&address, token.clone()).await {
            Ok(listener) => {
                (pause, tries) = (SHORTEST_PAUSE, 0);
                note(server, number, Link::Listening);
                follow(server, number, listener, &nudge).await
            }
            Err(problem) => problem,
        };
        match problem {
            ConnectError::Refused(Refusal::Access | Refusal::Code) => {
                // Whoever has no access has no alerts either.
                hear(server, number, Vec::new());
                give_up(server, number);
                return;
            }
            ConnectError::NoAlerts | ConnectError::Refused(Refusal::Version) => {
                note(server, number, Link::TooOld);
                pause = LONGEST_PAUSE;
            }
            problem => {
                tries += 1;
                system::log(&format!(
                    "connection {number} is lost, try {tries}: {problem}"
                ));
                let gone = tries >= TRIES;
                let link = if gone {
                    Link::OutOfReach
                } else {
                    Link::Connecting
                };
                note(server, number, link);
            }
        }
        tokio::select! {
            () = sleep(pause) => pause = (pause * 2).min(LONGEST_PAUSE),
            () = nudge.notified() => {}
        }
    }
}

async fn follow(
    server: ServerId,
    number: u64,
    mut listener: Listener,
    nudge: &Notify,
) -> ConnectError {
    loop {
        tokio::select! {
            heard = listener.next() => match heard {
                Ok(alerts) => {
                    system::stay_awake(TO_HEAR);
                    hear(server, number, alerts);
                }
                Err(problem) => return problem,
            },
            () = nudge.notified() => {
                system::stay_awake(TO_CONNECT);
                if let Err(problem) = listener.probe().await {
                    return problem;
                }
            }
        }
    }
}
