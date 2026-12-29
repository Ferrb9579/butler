//! The source actions that Butler actually implements in the local command palette.
use crate::provider_settings::PaletteTarget;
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
    GoToFile,
    SearchContents,
    OpenRecent(uuid::Uuid),
    OpenMessage(uuid::Uuid),
    OpenProject(usize),
    OpenSetting(PaletteTarget),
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
    if cfg!(any(target_os = "linux", target_os = "macos")) {
        actions.push(entry(
            Action::GoToFile,
            "Go to file",
            "file-search",
            "go to file open file file picker find file quick open",
        ));
        actions.push(entry(
            Action::SearchContents,
            "Search project contents",
            "text-search",
            "search project find in files grep content search text search",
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

/// Only show source rows that open a working destination in Butler.
pub fn settings_entries() -> [Entry; 5] {
    use PaletteTarget::*;
    [
        (
            AddProjectStartsIn,
            "Add project starts in",
            "Threads",
            "base directory folder browser path home",
        ),
        (
            CloneHostFolders,
            "Clone into host folders",
            "Threads",
            "ghq clone destination host owner repository root layout",
        ),
        (
            OpenSourceLicenses,
            "Open source licenses",
            "About",
            "third-party notices dependencies",
        ),
        (
            Keybindings,
            "Keybindings",
            "Keybindings",
            "keyboard shortcuts hotkeys commands bindings json",
        ),
        (
            Providers,
            "Providers",
            "Providers",
            "agents cli Codex Claude Cursor instances models configuration display name",
        ),
    ]
    .map(|(target, title, section, aliases)| {
        let mut item = entry(Action::OpenSetting(target), title, "settings", aliases);
        item.subtitle = Some(format!("Settings · {section}"));
        item
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentChoice {
    pub id: uuid::Uuid,
    pub active: bool,
    pub workspace: butler::threads::Workspace,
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

pub fn message_entry(thread: &RecentChoice, hit: &crate::message_search::MessageHit) -> Entry {
    Entry {
        action: Action::OpenMessage(thread.id),
        title: thread.title.clone(),
        subtitle: Some(hit.snippet.clone()),
        active: thread.active,
        icon: "message-square",
        search: "",
    }
}

/// Source ThreadSearchMatch.tsx keeps snippets on the subtitle line and
/// paints source captions and matching words without a highlight background.
pub fn message_excerpt(hit: &crate::message_search::MessageHit, query: &str) -> Widget {
    use crate::message_search::MessageSource;
    let body = &hit.snippet;
    let base = crate::typography::interface()
        .font_size(12.0)
        .line_height_absolute(16.0)
        .color(crate::theme::rgba(113, 113, 123, 255));
    let emphasized = base
        .clone()
        .font_weight(FontWeight::W600)
        .color(crate::theme::rgba(24, 24, 27, 255));
    let (caption, color) = match hit.source {
        MessageSource::User => ("You: ", crate::theme::rgba(20, 71, 230, 255)),
        MessageSource::Assistant => ("Agent: ", crate::theme::rgba(0, 122, 85, 255)),
    };
    let mut ranges = query
        .split_whitespace()
        .flat_map(|word| crate::thread_find::find_ranges(body, word.trim_matches(['"', '\'', '`'])))
        .collect::<Vec<_>>();
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut combined = Vec::<std::ops::Range<usize>>::new();
    for range in ranges {
        if let Some(previous) = combined.last_mut()
            && range.start <= previous.end
        {
            previous.end = previous.end.max(range.end);
        } else {
            combined.push(range);
        }
    }
    let mut parts = vec![TextSpan::new(caption).style(base.clone().color(color))];
    let mut end = 0;
    for range in combined {
        parts.push(TextSpan::new(&body[end..range.start]));
        parts.push(TextSpan::new(&body[range.clone()]).style(emphasized.clone()));
        end = range.end;
    }
    parts.push(TextSpan::new(&body[end..]));
    crate::typography::rich(TextSpan::empty().style(base).children(parts))
        .max_lines(Some(1))
        .overflow(TextOverflow::Ellipsis)
        .into()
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
            Action::OpenRecent(_) | Action::OpenMessage(_) => 1,
            Action::OpenProject(_) => 2,
            Action::OpenSetting(_) => 3,
            _ => 0,
        }
    }
}

pub fn filtered(actions: &[Entry], query: &str) -> Vec<Entry> {
    let actions_only = query.starts_with('>');
    let query = crate::sidebar_search::fold_query(query.strip_prefix('>').unwrap_or(query));
    let in_scope = |item: &Entry| !actions_only || item.section() == 0;
    if query.is_empty() {
        let mut count = 0;
        return actions
            .iter()
            .filter(|item| {
                if !in_scope(item) {
                    return false;
                }
                if matches!(
                    item.action,
                    Action::OpenProject(_) | Action::OpenMessage(_) | Action::OpenSetting(_)
                ) {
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
            if !in_scope(entry) {
                return None;
            }
            let title = crate::sidebar_search::fold_query(&entry.title);
            let phrases = format!(
                "{title} {} {}",
                crate::sidebar_search::fold_query(entry.search),
                crate::sidebar_search::fold_query(entry.subtitle.as_deref().unwrap_or_default())
            );
            if !matches!(entry.action, Action::OpenMessage(_))
                && !words.iter().all(|word| phrases.contains(word))
            {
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
            if matches!(entry.action, Action::OpenRecent(_) | Action::OpenMessage(_)) {
                if threads == SEARCH_THREAD_LIMIT {
                    return false;
                }
                threads += 1;
            }
            true
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    First,
    None,
    Action(Action),
}

fn selected_index(selection: Selection, choices: &[Entry]) -> Option<usize> {
    match selection {
        Selection::First => (!choices.is_empty()).then_some(0),
        Selection::None => None,
        Selection::Action(wanted) => choices.iter().position(|row| row.action == wanted),
    }
}

#[derive(Clone)]
pub struct RootPalette {
    pub edit: TextEditingController,
    pub focus: FocusNode,
    pub query: Signal<String>,
    selected: Signal<Selection>,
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
            selected: Signal::new(Selection::First),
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

    pub fn selected_index(&self, choices: &[Entry]) -> Option<usize> {
        selected_index(self.selected.get(), choices)
    }

    pub fn select(&self, index: Option<usize>, choices: &[Entry]) {
        self.selected.set(
            index
                .and_then(|index| choices.get(index))
                .map_or(Selection::None, |choice| Selection::Action(choice.action)),
        );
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
        self.selected.set(Selection::First);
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
    fn actions_prefix_excludes_settings_and_saved_threads_without_hiding_real_actions() {
        let mut choices = entries(Some("Café"), true, true, false);
        choices.extend(settings_entries());
        assert!(
            filtered(&choices, "ghq")
                .iter()
                .any(|entry| entry.section() == 3)
        );
        assert!(filtered(&choices, ">ghq").is_empty());
        assert!(
            filtered(&choices, ">")
                .iter()
                .all(|entry| entry.section() == 0)
        );
        assert_eq!(
            filtered(&choices, ">thread cafe")[0].action,
            Action::ThreadHere
        );
    }

    #[test]
    fn a_late_message_hit_cannot_retarget_an_explicit_keyboard_selection() {
        let original = entry(Action::NewProject, "New project", "folder", "");
        let incoming = entry(
            Action::OpenMessage(uuid::Uuid::from_u128(1)),
            "Message",
            "message-square",
            "",
        );
        let chosen = Selection::Action(original.action);
        assert_eq!(selected_index(chosen, &[original.clone()]), Some(0));
        assert_eq!(
            selected_index(chosen, &[incoming.clone(), original]),
            Some(1)
        );
        assert_eq!(selected_index(chosen, &[incoming]), None);
    }

    #[test]
    fn typed_thread_search_is_not_limited_to_the_twelve_recent_entries() {
        let choices = (0..24)
            .map(|index| {
                RecentChoice {
                    id: uuid::Uuid::from_u128(index as u128 + 1),
                    active: index == 0,
                    workspace: butler::threads::Workspace::Scratch,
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
