//! The source actions that Butler actually implements in the local command palette.
use incular::prelude::*;
use std::{cell::Cell, rc::Rc};

const RECENT_LIMIT: usize = 12;
const SEARCH_THREAD_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ThreadHere,
    ChooseThread,
    Scratch,
    NewProject,
    AddProject,
    FindCurrent,
    OpenRecent(uuid::Uuid),
    OpenProject(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub action: Action,
    pub title: String,
    pub subtitle: Option<String>,
    pub active: bool,
    pub icon: &'static str,
    search: &'static str,
}

fn entry(action: Action, title: &str, icon: &'static str, search: &'static str) -> Entry {
    Entry {
        action,
        title: title.to_owned(),
        subtitle: None,
        active: false,
        icon,
        search,
    }
}

pub fn entries(
    project: Option<&str>,
    can_add: bool,
    can_scratch: bool,
    can_find: bool,
) -> Vec<Entry> {
    let mut actions = Vec::new();
    if let Some(project) = project {
        actions.push(entry(
            Action::ThreadHere,
            &format!("New thread in {project}"),
            "square-pen",
            "new thread chat create draft",
        ));
        actions.push(entry(
            Action::ChooseThread,
            "New thread in...",
            "square-pen",
            "new thread project pick choose select",
        ));
    }
    if can_scratch {
        actions.push(entry(
            Action::Scratch,
            "New thread without a project",
            "message-square-dashed",
            "new thread no project without project none chat",
        ));
    }
    if can_find {
        actions.push(entry(
            Action::FindCurrent,
            "Find in current thread",
            "text-search",
            "find search messages plans",
        ));
    }
    if can_add {
        actions.push(entry(
            Action::NewProject,
            "New project",
            "folder-git-2",
            "create project empty repository repo git init",
        ));
        actions.push(entry(
            Action::AddProject,
            "Add project",
            "palette-folder-plus",
            "folder directory browse clone remote repository repo git url environment",
        ));
    }
    actions
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentChoice {
    pub id: uuid::Uuid,
    pub active: bool,
    pub title: String,
    pub subtitle: String,
}

impl RecentChoice {
    pub fn entry(&self) -> Entry {
        Entry {
            action: Action::OpenRecent(self.id),
            title: self.title.clone(),
            subtitle: Some(self.subtitle.clone()),
            active: self.active,
            icon: "message-square",
            search: "recent thread chat",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectChoice {
    pub project: butler::projects::LocalProject,
    pub subtitle: String,
}

impl ProjectChoice {
    pub fn entry(&self, index: usize) -> Entry {
        Entry {
            action: Action::OpenProject(index),
            title: self.project.title(),
            subtitle: Some(self.subtitle.clone()),
            active: false,
            icon: "folder",
            search: "local project",
        }
    }
}

impl Entry {
    pub fn section(&self) -> u8 {
        match self.action {
            Action::OpenRecent(_) => 1,
            Action::OpenProject(_) => 2,
            _ => 0,
        }
    }
}

pub fn filtered(actions: &[Entry], query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        let mut count = 0;
        return actions
            .iter()
            .filter(|item| {
                if matches!(item.action, Action::OpenProject(_)) {
                    return false;
                }
                if let Action::OpenRecent(_) = item.action {
                    if item.active || count == RECENT_LIMIT {
                        return false;
                    }
                    count += 1;
                }
                true
            })
            .cloned()
            .collect();
    }
    let words = query.split_whitespace().collect::<Vec<_>>();
    let mut matching = actions
        .iter()
        .filter_map(|entry| {
            let title = entry.title.to_lowercase();
            let phrases = format!(
                "{title} {} {}",
                entry.search,
                entry.subtitle.as_deref().unwrap_or_default().to_lowercase()
            );
            if !words.iter().all(|word| phrases.contains(word)) {
                return None;
            }
            let rank = if title == query {
                0
            } else if title.starts_with(&query) {
                1
            } else if title.contains(&query) {
                2
            } else {
                3
            };
            Some((rank, entry.clone()))
        })
        .collect::<Vec<_>>();
    matching.sort_by_key(|(rank, item)| (item.section(), *rank));
    let mut threads = 0;
    matching
        .into_iter()
        .map(|(_, entry)| entry)
        .filter(|entry| {
            if matches!(entry.action, Action::OpenRecent(_)) {
                if threads == SEARCH_THREAD_LIMIT {
                    return false;
                }
                threads += 1;
            }
            true
        })
        .collect()
}

#[derive(Clone)]
pub struct RootPalette {
    pub edit: TextEditingController,
    pub focus: FocusNode,
    pub query: Signal<String>,
    pub selected: Signal<Option<usize>>,
    pub recent: Signal<Vec<RecentChoice>>,
    pub projects: Signal<Vec<ProjectChoice>>,
    pub scroll: ScrollController,
    generation: Rc<Cell<u64>>,
    load_pending: Rc<Cell<bool>>,
    submenu: Rc<Cell<bool>>,
}

impl RootPalette {
    pub fn new() -> Self {
        Self {
            edit: TextEditingController::new(),
            focus: FocusNode::new(),
            query: Signal::new(String::new()),
            selected: Signal::new(Some(0)),
            recent: Signal::new(Vec::new()),
            projects: Signal::new(Vec::new()),
            scroll: ScrollController::new(),
            generation: Rc::new(Cell::new(0)),
            load_pending: Rc::new(Cell::new(false)),
            submenu: Rc::new(Cell::new(false)),
        }
    }

    pub fn open(&self) {
        self.edit.clear();
        self.recent.set(Vec::new());
        self.projects.set(Vec::new());
        self.generation.set(self.generation.get().wrapping_add(1));
        self.load_pending.set(true);
        self.changed("");
        self.submenu.set(false);
        self.focus.request_focus();
    }

    pub fn take_recent_request(&self) -> Option<u64> {
        self.load_pending
            .replace(false)
            .then(|| self.generation.get())
    }

    pub fn show_results(
        &self,
        generation: u64,
        recent: Vec<RecentChoice>,
        projects: Vec<ProjectChoice>,
    ) {
        if generation == self.generation.get() {
            self.recent.set(recent);
            self.projects.set(projects);
        }
    }

    pub fn reveal(&self, target: usize, entries: &[Entry], viewport: f32) {
        let mut previous = None;
        let mut top = 8.0;
        for (index, entry) in entries.iter().enumerate() {
            let section = entry.section();
            if previous != Some(section) {
                top += if previous.is_some() { 34.0 } else { 28.0 };
                previous = Some(section);
            }
            let bottom = top + if section != 0 { 48.0 } else { 32.0 };
            if index == target {
                let scroll = self.scroll.offset();
                if top < scroll {
                    self.scroll.jump_to(top);
                } else if bottom > scroll + list_height(viewport) {
                    self.scroll.jump_to(bottom - list_height(viewport));
                }
                break;
            }
            top = bottom;
        }
    }

    pub fn changed(&self, text: &str) {
        self.query.set(text.to_owned());
        self.scroll.jump_to(0.0);
        self.selected.set(Some(0));
    }

    pub fn remember_root(&self, from_root: bool) {
        self.submenu.set(from_root);
    }

    pub fn returns_to_root(&self) -> bool {
        self.submenu.get()
    }
}

pub fn list_height(viewport: f32) -> f32 {
    (viewport * 0.7).min(448.0).min((viewport - 172.0).max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_thread_search_is_not_limited_to_the_twelve_recent_entries() {
        let choices = (0..24)
            .map(|index| {
                RecentChoice {
                    id: uuid::Uuid::from_u128(index as u128 + 1),
                    active: index == 0,
                    title: if index == 22 {
                        "Older migration thread".into()
                    } else {
                        format!("Local thread {index}")
                    },
                    subtitle: "Release engineering".into(),
                }
                .entry()
            })
            .collect::<Vec<_>>();
        let recent = filtered(&choices, "");
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert!(!recent.iter().any(|entry| entry.active));
        let results = filtered(&choices, "release engineering");
        assert_eq!(results.len(), SEARCH_THREAD_LIMIT);
        assert!(results.iter().any(|entry| entry.active));
        assert_eq!(
            filtered(&choices, "older migration")[0].title,
            "Older migration thread"
        );
    }

    #[test]
    fn root_palette_only_offers_supported_actions_and_ranks_title_matches_first() {
        let actions = entries(Some("Alpha"), true, false, false);
        assert_eq!(
            filtered(&actions, "new project")[0].action,
            Action::NewProject
        );
        assert_eq!(filtered(&actions, "CLONE")[0].action, Action::AddProject);
        assert_eq!(
            filtered(&actions, "thread alpha")[0].action,
            Action::ThreadHere
        );
        assert!(filtered(&actions, "agent restart").is_empty());
        assert!(!actions.iter().any(|entry| entry.action == Action::Scratch));
    }
}
