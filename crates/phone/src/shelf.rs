//! What the phone last heard about the projects on its servers. Everything is
//! asked again when its page is shown, and the last answer stays until then.

use crate::{
    phone::{Phone, here},
    reading::{Patch, TextFile},
};
use butler_protocol::{Bytes, ProjectId, ServerId, ThreadId, client::RemoteProject};
use butler_workspace::{
    calls::{ChangedFile, Changes, IndexFiles, ListFolder, ReadImage, ReadText, SearchText},
    project_file_views::{
        ContentOptions, ContentResults, ExplorerChildren, Index, PICKER_RESULT_LIMIT,
        matching_files,
    },
    remote::{Ask, Fault, ask_host},
    workspace_branch::{WorkingFileRow, WorkingReview, WorkingScope},
};
use incular::prelude::Signal;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::Hash,
    rc::Rc,
    sync::{Arc, OnceLock},
};

/// A project on one of the servers, and the chat it was opened from.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Desk {
    pub server: ServerId,
    pub project: ProjectId,
    pub thread: Option<ThreadId>,
}

/// One file in a list of changes.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Changed {
    pub scope: WorkingScope,
    /// As Git has it, which can be more than text.
    pub path: Vec<u8>,
}

/// What files are searched for.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Hunt {
    #[default]
    Names,
    Text,
}

pub enum Shown {
    Text(TextFile),
    Picture(Arc<[u8]>),
}

/// The files that fit a search, and whether there are more.
pub enum Found {
    Names(Vec<String>, bool),
    Text(ContentResults),
}

pub struct Slot<T> {
    /// The last good answer.
    pub here: Option<Rc<T>>,
    /// Why the last question got none.
    pub problem: Option<Fault>,
    /// The newest question, if its answer is not there yet.
    waits: Option<u64>,
}

impl<T> Slot<T> {
    pub fn is_loading(&self) -> bool {
        self.waits.is_some()
    }
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            here: None,
            problem: None,
            waits: None,
        }
    }
}

// A derived one would want `T: Clone`.
impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self {
            here: self.here.clone(),
            problem: self.problem.clone(),
            waits: self.waits,
        }
    }
}

pub struct Drawer<K, T>(RefCell<HashMap<K, Signal<Slot<T>>>>);

impl<K, T> Default for Drawer<K, T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<K: Eq + Hash, T: 'static> Drawer<K, T> {
    fn slot(&self, key: K) -> Signal<Slot<T>> {
        let mut slots = self.0.borrow_mut();
        let empty = || Signal::new(Slot::default());
        slots.entry(key).or_insert_with(empty).clone()
    }

    /// Whoever builds with it builds again when an answer comes.
    pub fn get(&self, key: K) -> Slot<T> {
        self.slot(key).get()
    }

    /// An answer to a question that was asked again since is dropped.
    fn answer(&self, key: K, asked: u64, answer: Result<T, Fault>) {
        self.slot(key).update(|slot| {
            if slot.waits != Some(asked) {
                return;
            }
            slot.waits = None;
            slot.problem = None;
            match answer {
                Ok(answer) => slot.here = Some(Rc::new(answer)),
                Err(problem) => slot.problem = Some(problem),
            }
        });
    }
}

#[derive(Default)]
pub struct Shelf {
    /// By the folder's path, which is empty for the project itself.
    pub folders: Drawer<(Desk, String), ExplorerChildren>,
    pub files: Drawer<(Desk, String), Shown>,
    pub changes: Drawer<(Desk, WorkingScope), WorkingReview>,
    pub patches: Drawer<(Desk, Changed), Patch>,
    pub found: Drawer<(Desk, Hunt, String), Found>,
    /// Every file's name, which one search after another looks through.
    names: RefCell<HashMap<Desk, Arc<OnceLock<Index>>>>,
    asked: Cell<u64>,
}

impl Shelf {
    /// Once no page of a project is left.
    pub fn clear(&self) {
        self.forget_searches();
        self.folders.0.borrow_mut().clear();
        self.files.0.borrow_mut().clear();
        self.changes.0.borrow_mut().clear();
        self.patches.0.borrow_mut().clear();
    }

    /// A search that is opened again looks at the files as they are then.
    pub fn forget_searches(&self) {
        self.names.borrow_mut().clear();
        self.found.0.borrow_mut().clear();
    }
}

fn ask<A: Ask>(project: &RemoteProject, call: A) -> Result<A::Answer, Fault> {
    ask_host(project, call, &|_| ())
}

/// Files that an `Image` can show.
pub fn is_picture(path: &str) -> bool {
    let ending = path.rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|ending| {
        ["png", "jpg", "jpeg", "gif", "webp"]
            .iter()
            .any(|known| ending.eq_ignore_ascii_case(known))
    })
}

impl Phone {
    /// Asks the server away from the window's thread, and puts the answer on
    /// the shelf.
    fn fetch<K, T>(
        &self,
        desk: Desk,
        drawer: fn(&Shelf) -> &Drawer<K, T>,
        key: K,
        work: impl FnOnce(&RemoteProject) -> Result<T, Fault> + Send + 'static,
    ) where
        K: Clone + Eq + Hash + Send + 'static,
        T: Send + 'static,
    {
        let Some(project) = self.project(desk) else {
            return;
        };
        let shelf = self.shelf();
        let asked = shelf.asked.get() + 1;
        shelf.asked.set(asked);
        drawer(shelf)
            .slot(key.clone())
            .update(|slot| slot.waits = Some(asked));
        let ui = self.ui();
        self.tokio().spawn_blocking(move || {
            let answer = work(&project);
            ui.dispatch(move |_| {
                here(|phone| drawer(phone.shelf()).answer(key, asked, answer));
            });
        });
    }

    pub fn fetch_folder(&self, desk: Desk, path: &str) {
        let folder = (!path.is_empty()).then(|| path.to_owned());
        let key = (desk, path.to_owned());
        self.fetch(
            desk,
            |shelf| &shelf.folders,
            key,
            |project| ask(project, ListFolder { folder }),
        );
    }

    pub fn fetch_file(&self, desk: Desk, path: &str) {
        let (key, path) = ((desk, path.to_owned()), path.to_owned());
        self.fetch(
            desk,
            |shelf| &shelf.files,
            key,
            move |project| {
                if is_picture(&path) {
                    let Bytes(bytes) = ask(project, ReadImage { path })?;
                    return Ok(Shown::Picture(bytes.into()));
                }
                let preview = ask(project, ReadText { path: path.clone() })?;
                Ok(Shown::Text(TextFile::new(&path, preview)))
            },
        );
    }

    pub fn fetch_changes(&self, desk: Desk, scope: WorkingScope) {
        self.fetch(
            desk,
            |shelf| &shelf.changes,
            (desk, scope),
            move |project| changes(project, scope),
        );
    }

    /// Looks at the list again first, since the file may have changed once
    /// more or not at all any more.
    pub fn fetch_patch(&self, desk: Desk, changed: Changed) {
        let key = (desk, changed.clone());
        self.fetch(
            desk,
            |shelf| &shelf.patches,
            key,
            move |project| {
                let review = changes(project, changed.scope)?;
                let Some(file) = file_of(&review, &changed.path) else {
                    return Ok(Patch::NoLines);
                };
                let call = ChangedFile {
                    head: review.head.clone(),
                    baseline: review.baseline.clone(),
                    path: file.path.clone(),
                    previous: file.previous_path.clone(),
                    ignore_whitespace: false,
                    whole: false,
                };
                let patch = ask(project, call)?
                    .ok_or_else(|| Fault::other("Git could not compare this file."))?;
                let path = String::from_utf8_lossy(&changed.path);
                Patch::new(&path, &patch.0).map_err(Fault::other)
            },
        );
    }

    pub fn search(&self, desk: Desk, hunt: Hunt, query: &str) {
        let (key, query) = ((desk, hunt, query.to_owned()), query.to_owned());
        let names = {
            let mut names = self.shelf().names.borrow_mut();
            names.entry(desk).or_default().clone()
        };
        self.fetch(
            desk,
            |shelf| &shelf.found,
            key,
            move |project| match hunt {
                Hunt::Names => {
                    let index = match names.get() {
                        Some(index) => index,
                        None => {
                            let index = ask(project, IndexFiles {})?;
                            names.get_or_init(|| index)
                        }
                    };
                    let found = matching_files(index, &query);
                    let names = found
                        .iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect();
                    let more = index.truncated || found.len() == PICKER_RESULT_LIMIT;
                    Ok(Found::Names(names, more))
                }
                Hunt::Text => {
                    let options = ContentOptions::default();
                    ask(project, SearchText { query, options }).map(Found::Text)
                }
            },
        );
    }
}

fn changes(project: &RemoteProject, scope: WorkingScope) -> Result<WorkingReview, Fault> {
    let call = Changes {
        scope,
        base: None,
        ignore_whitespace: false,
    };
    ask(project, call)?.ok_or_else(|| {
        Fault::other("Git could not compare this project. It may have no commit yet.")
    })
}

pub fn file_of<'a>(review: &'a WorkingReview, path: &[u8]) -> Option<&'a WorkingFileRow> {
    review.files.iter().find(|file| file.path == path)
}
