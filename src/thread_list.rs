//! The saved threads of every project, as the sidebar lists them.

use butler::{
    places::{Move, Place},
    projects::LocalProjects,
    threads::{ListedThread, ThreadStore, Workspace},
};
use incular::prelude::Signal;
use std::{
    path::PathBuf,
    {cell::RefCell, rc::Rc},
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub thread: ListedThread,
    /// The project's name, or "No project".
    pub project: String,
}

impl Row {
    pub fn id(&self) -> Uuid {
        self.thread.summary.id
    }

    pub fn title(&self) -> &str {
        &self.thread.summary.title
    }

    pub fn root(&self) -> Option<&PathBuf> {
        match &self.thread.workspace {
            Workspace::Scratch => None,
            Workspace::Local(root) => Some(root),
        }
    }
}

#[derive(Clone)]
pub struct ThreadList {
    store: Option<ThreadStore>,
    projects: Option<LocalProjects>,
    rows: Signal<Rc<[Row]>>,
    /// Told about each thread that is settled.
    on_settle: Rc<RefCell<Option<Rc<dyn Fn(Uuid)>>>>,
}

impl ThreadList {
    pub fn new(store: Option<ThreadStore>, projects: Option<LocalProjects>) -> Self {
        Self {
            store,
            projects,
            rows: Signal::new(Rc::new([])),
            on_settle: Rc::default(),
        }
    }

    pub fn get(&self) -> Rc<[Row]> {
        self.rows.get()
    }

    /// Read the threads again. A failure keeps the rows shown and is returned
    /// for the caller to report.
    pub fn refresh(&self) -> Option<String> {
        match self.read() {
            Ok(rows) => {
                self.rows.set(rows.into());
                None
            }
            Err(error) => Some(format!("Could not read threads: {error}")),
        }
    }

    fn read(&self) -> std::io::Result<Vec<Row>> {
        let Some(store) = &self.store else {
            return Ok(Vec::new());
        };
        let projects = self
            .projects
            .as_ref()
            .map(LocalProjects::list)
            .transpose()?
            .unwrap_or_default();
        let mut workspaces = vec![Workspace::Scratch];
        workspaces.extend(
            projects
                .iter()
                .map(|project| Workspace::Local(project.root.clone())),
        );
        Ok(store
            .listed(&workspaces)?
            .into_iter()
            .map(|thread| Row {
                project: match &thread.workspace {
                    Workspace::Scratch => None,
                    Workspace::Local(root) => projects.iter().find(|project| &project.root == root),
                }
                .map_or_else(|| "No project".into(), |project| project.title()),
                thread,
            })
            .collect())
    }

    pub fn remove(&self, id: Uuid) {
        self.rows.set(
            self.get()
                .iter()
                .filter(|row| row.id() != id)
                .cloned()
                .collect(),
        );
    }

    pub fn workspace(&self, id: Uuid) -> Option<Workspace> {
        self.get()
            .iter()
            .find(|row| row.id() == id)
            .map(|row| row.thread.workspace.clone())
    }

    pub fn title(&self, id: Uuid) -> String {
        let rows = self.get();
        let row = rows.iter().find(|row| row.id() == id);
        row.map_or_else(String::new, |row| row.title().to_owned())
    }

    pub fn place(&self, id: Uuid) -> Option<Place> {
        self.get()
            .iter()
            .find(|row| row.id() == id)
            .map(|row| row.thread.place)
    }

    pub fn set_on_settle(&self, told: Rc<dyn Fn(Uuid)>) {
        *self.on_settle.borrow_mut() = Some(told);
    }

    pub fn arrange(&self, id: Uuid, change: Move) -> Option<String> {
        let store = self.store.as_ref()?;
        match store.place(id, change) {
            Ok(()) => {
                let told = self.on_settle.borrow().clone();
                if let Some(told) = told.filter(|_| change == Move::Settle) {
                    told(id);
                }
                self.refresh()
            }
            Err(error) => Some(format!("Could not move the thread: {error}")),
        }
    }
}
