//! Settles a thread once the pull request of its own worktree is merged.
//! Pinned T3 PullRequestSyncReactor.ts.

use crate::git_controls::GitControls;
use butler::threads::ThreadStore;
use incular::{prelude::*, runtime::BuildContext};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Clone)]
pub struct MergeWatch(Rc<Inner>);

struct Inner {
    git: GitControls,
    store: Option<PathBuf>,
    looked: Cell<Option<Instant>>,
    busy: Cell<bool>,
    /// Asked once more after a merge was made here.
    wanted: Signal<bool>,
    /// A thread that the user takes back stays open.
    settled: RefCell<BTreeSet<Uuid>>,
}

impl MergeWatch {
    pub fn new(git: GitControls, store: Option<PathBuf>) -> Self {
        Self(Rc::new(Inner {
            git,
            store,
            looked: Cell::new(None),
            busy: Cell::new(false),
            wanted: Signal::new(false),
            settled: RefCell::default(),
        }))
    }

    pub fn look_soon(&self) {
        self.0.looked.set(None);
        self.0.wanted.update(|wanted| *wanted = !*wanted);
    }

    /// Runs while the window builds. `threads` are the ones still open and
    /// at rest.
    pub fn poll(&self, cx: &BuildContext, threads: Vec<Uuid>, settle: impl Fn(Uuid) + 'static) {
        self.0.wanted.get();
        let due = self.0.looked.get().is_none_or(|at| at.elapsed() >= EVERY);
        let settled = self.0.settled.borrow();
        let threads = threads
            .into_iter()
            .filter(|thread| !settled.contains(thread))
            .collect::<Vec<_>>();
        drop(settled);
        let Some(store) = self.0.store.clone().filter(|_| due && !threads.is_empty()) else {
            return;
        };
        if self.0.busy.replace(true) {
            return;
        }
        self.0.looked.set(Some(Instant::now()));
        // Without a stand-in for the store, a thread's own folder is read here.
        let places = threads
            .into_iter()
            .filter_map(|thread| {
                let found = ThreadStore::new(&store).load_active(thread).ok()??;
                let runner = self.0.git.runner(&found.worktree?).ok()?;
                Some((thread, runner))
            })
            .collect::<Vec<_>>();
        if places.is_empty() {
            self.0.busy.set(false);
            return;
        }
        let watch = self.clone();
        let _ = cx.spawn_blocking(
            move || {
                places
                    .into_iter()
                    .filter(|(_, runner)| runner.is_merged())
                    .map(|(thread, _)| thread)
                    .collect::<Vec<_>>()
            },
            move |merged, _| {
                watch.0.busy.set(false);
                for thread in merged.unwrap_or_default() {
                    watch.0.settled.borrow_mut().insert(thread);
                    settle(thread);
                }
            },
        );
    }
}
