//! Local-project source palette and path field. Visual reference: T3 v0.1.11 desktop.

use crate::root_palette::{self, RootPalette};
use crate::settings_icons::icon;
use crate::ui::{Button, ButtonStyle, ButtonVariant};
use butler::RealPath;
use icu_normalizer::ComposingNormalizer;
use incular::{
    gestures::GestureCallbacks,
    prelude::*,
    widgets::{
        BackdropFilter, GestureDetector,
        internal::{ActionSurface, ExplicitSemantics},
    },
};

use butler::{
    clone_runner, managed_projects,
    projects::{FolderListing, LocalProject, normalize_absolute_folder_path},
    remote_projects::{self, RemoteProject},
};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::empty_workspace::{ink_color, label, muted_color, page_color, rule_color, space};

// T3's light CommandFooter mixes zinc-900 into its surface at these opacities.
fn footer_rule_color() -> Color {
    crate::theme::rgba(24, 24, 27, 18)
}
fn footer_fill_color() -> Color {
    crate::theme::rgba(24, 24, 27, 6)
}
fn footer_key_color() -> Color {
    crate::theme::rgba(24, 24, 27, 20)
}
fn footer_ink_color() -> Color {
    crate::theme::rgba(24, 24, 27, 255)
}
const NEW_EXISTING: &str = "Add existing project";
const NEW_EXISTING_DESCRIPTION: &str = "Open a folder or clone a repository";
fn new_highlight_color() -> Color {
    crate::theme::rgba(24, 24, 27, 23)
}
const BROWSE_ROW_HEIGHT: f32 = 32.0;
const BROWSE_LIST_MAX_HEIGHT: f32 = 224.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Picker {
    Closed,
    Root,
    Files,
    Sources,
    Local,
    New,
    RemoteUrl,
    CloneDestination,
    ThreadProjects,
}

pub enum ProjectRequest {
    RootAction(root_palette::Action),
    Open {
        input: PathBuf,
        create_if_missing: bool,
    },
    StartThread(PathBuf),
    /// Asks for a folder with the computer's own chooser, from this one on.
    PickFolder(Option<PathBuf>),
    Create(String),
    Clone {
        remote: RemoteProject,
        destination: String,
    },
}

#[derive(Clone)]
pub struct NewProject {
    editor: TextEditingController,
    preview: Signal<String>,
    existing_selected: Signal<bool>,
}

impl NewProject {
    pub fn new() -> Self {
        Self {
            editor: TextEditingController::new(),
            preview: Signal::new(String::new()),
            existing_selected: Signal::new(false),
        }
    }

    pub fn reset(&self) {
        self.editor.clear();
        self.preview.set(String::new());
        self.existing_selected.set(false);
    }

    fn can_create(data: Option<&Path>, name: &str) -> bool {
        data.is_some_and(|base| managed_projects::preview_root(base, name).is_ok())
    }

    fn open_sources(&self, step: &Signal<Picker>) {
        self.existing_selected.set(false);
        step.set(Picker::Sources);
    }

    /// This listener is only on the editable Project name field, not the
    /// palette ancestor. Unrelated focus and child button activation are left
    /// to the regular widget route.
    fn editor_key(
        &self,
        event: &KeyboardEvent,
        step: &Signal<Picker>,
        creating: bool,
        project_data: Option<&Path>,
        submit: &impl Fn(ProjectRequest),
    ) -> bool {
        if step.get() != Picker::New
            || !event.state.is_down()
            || event.is_composing
            || self.editor.preedit().is_some()
            || self.editor.composing().is_some()
        {
            return false;
        }
        let m = event.modifiers;
        let plain = !m.ctrl() && !m.meta() && !m.alt() && !m.shift();
        if plain && matches!(event.code, Code::ArrowUp | Code::ArrowDown) && !creating {
            if !event.repeat {
                self.existing_selected.set(true);
            }
            return true;
        }
        if !matches!(event.code, Code::Enter | Code::NumpadEnter) {
            return false;
        }
        if creating || event.repeat {
            return true;
        }
        let primary = if cfg!(target_os = "macos") {
            m.meta() && !m.ctrl()
        } else {
            m.ctrl() && !m.meta()
        };
        let selected = self.existing_selected.get();
        if selected && plain {
            self.open_sources(step);
        } else if primary || (!selected && plain && event.code == Code::NumpadEnter) {
            let name = self.editor.text();
            if Self::can_create(project_data, &name) {
                submit(ProjectRequest::Create(name));
            }
        } else if !selected && plain {
            // An ordinary Enter still uses the existing editor completion.
            return false;
        }
        // In particular, an unsupported modified Enter must not fall into
        // EditableText's generic Return action and create a project.
        true
    }
}

#[cfg(test)]
mod new_project_tests {
    use super::*;

    #[test]
    fn composing_new_project_keys_do_not_dispatch_picker_actions() {
        let form = NewProject::new();
        let step = Signal::new(Picker::New);
        form.existing_selected.set(true);
        let no_action = |_| panic!("composition dispatched a project action");
        let mut enter = KeyboardEvent::key_down(KeyboardKey::Named(NamedKey::Enter), Code::Enter);
        enter.is_composing = true;
        assert!(!form.editor_key(&enter, &step, false, None, &no_action));
        assert_eq!(step.get(), Picker::New);
        assert!(form.existing_selected.get());
    }
}

#[derive(Clone)]
pub struct ThreadProjects {
    query: TextEditingController,
    focus: FocusNode,
    filter: Signal<String>,
    choices: Signal<Vec<LocalProject>>,
}

impl ThreadProjects {
    pub fn new() -> Self {
        Self {
            query: TextEditingController::new(),
            focus: FocusNode::new(),
            filter: Signal::new(String::new()),
            choices: Signal::new(Vec::new()),
        }
    }

    pub fn begin(&self, choices: Vec<LocalProject>) {
        self.query.clear();
        self.filter.set(String::new());
        self.choices.set(choices);
    }

    pub fn request_focus(&self) {
        self.focus.request_focus();
    }

    fn matching(&self, query: &str) -> Vec<LocalProject> {
        let query = query.to_lowercase();
        self.choices
            .get()
            .into_iter()
            .filter(|project| {
                let text = format!("{} {}", project.title(), project.root.display()).to_lowercase();
                query.split_whitespace().all(|term| text.contains(term))
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct LocalBrowse {
    requested: Signal<Option<PathBuf>>,
    listing: Signal<Option<FolderListing>>,
    leaf: Signal<String>,
    error: Signal<Option<String>>,
    home: Signal<Option<PathBuf>>,
    home_relative: Signal<bool>,
    project_root: Signal<Option<PathBuf>>,
    previous_query: Signal<String>,
    focus: FocusNode,
    highlighted: Signal<Option<PathBuf>>,
    scroll: ScrollController,
}

impl LocalBrowse {
    pub fn new() -> Self {
        Self {
            requested: Signal::new(None),
            listing: Signal::new(None),
            leaf: Signal::new(String::new()),
            error: Signal::new(None),
            home: Signal::new(None),
            home_relative: Signal::new(false),
            project_root: Signal::new(None),
            previous_query: Signal::new(String::new()),
            focus: FocusNode::new(),
            highlighted: Signal::new(None),
            scroll: ScrollController::default(),
        }
    }

    fn reset(
        &self,
        home: Option<&Path>,
        project_root: Option<&Path>,
        configured_start: &str,
        editor: &TextEditingController,
    ) {
        self.project_root.set(
            project_root
                .filter(|root| root.is_absolute())
                .map(Path::to_owned),
        );
        self.clear_highlight();
        self.leaf.set(String::new());
        self.requested.set(None);
        self.listing.set(None);
        self.error.set(None);
        let home = home
            .filter(|p| p.is_absolute())
            .and_then(|p| p.real_path().ok());
        self.home.set(home.clone());
        let initial = initial_project_folder_query(configured_start, home.is_some());
        self.edited(&initial);
        set_folder_query(editor, initial);
    }

    fn load(&self, directory: &Path) -> bool {
        if self.requested.get().as_deref() == Some(directory) {
            return self.listing.get().is_some();
        }
        self.requested.set(Some(directory.to_owned()));
        match FolderListing::read_for_picker(directory) {
            Ok(listing) => {
                self.listing.set(Some(listing));
                self.error.set(None);
                true
            }
            Err(error) => {
                self.listing.set(None);
                self.error
                    .set(Some(format!("Could not browse folder: {error}")));
                false
            }
        }
    }

    fn edited(&self, text: &str) {
        self.clear_highlight();
        self.previous_query.set(text.to_owned());
        let (directory, leaf) = split_folder_query(text);
        self.leaf.set(leaf.to_owned());
        self.home_relative.set(is_home_path(text));
        let home = self.home.get();
        let project_root = self.project_root.get();
        let explicit = is_explicit_project_path(text.trim());
        let target = match directory {
            Some(p) => resolve_local_picker_path(p, home.as_deref(), project_root.as_deref()),
            None if explicit => None,
            None => home,
        };
        if let Some(directory) = target {
            self.load(&directory);
        } else {
            self.requested.set(None);
            self.listing.set(None);
            self.error.set(None);
        }
    }

    fn user_edited(&self, next: &str, editor: &TextEditingController, step: &Signal<Picker>) {
        let previous = self.previous_query.get();
        let resolved = crate::folder_paste::resolve_pasted_folder_query(&previous, next);
        self.edited(&resolved);
        if next.is_empty() && self.home.get().is_some() {
            step.set(Picker::Sources);
        } else if resolved != next {
            set_folder_query(editor, resolved);
        }
    }

    fn browse_to(&self, directory: &Path, editor: &TextEditingController) {
        // A row is navigation only. It never opens or registers a project.
        let relative = self.relative_navigation_query(directory);
        if self.load(directory) {
            self.clear_highlight();
            self.leaf.set(String::new());
            let home = self.home.get();
            let mut text = if let Some(relative) = relative {
                relative
            } else if self.home_relative.get()
                && let Some(tail) = home
                    .as_ref()
                    .and_then(|root| directory.strip_prefix(root).ok())
            {
                format!("~{}{}", std::path::MAIN_SEPARATOR, tail.display())
            } else {
                self.home_relative.set(false);
                directory.to_string_lossy().into_owned()
            };
            if !text.ends_with(std::path::is_separator) {
                text.push(std::path::MAIN_SEPARATOR);
            }
            self.previous_query.set(text.clone());
            set_folder_query(editor, text);
        }
    }

    fn relative_navigation_query(&self, target: &Path) -> Option<String> {
        let query = self.previous_query.get();
        if !is_explicit_project_path(&query) {
            return None;
        }
        let listing = self.listing.get()?;
        let directory = split_folder_query(&query).0?.to_str()?;
        let separator = if directory.ends_with('\\') { '\\' } else { '/' };
        if let Some(parent) = explicit_browse_parent(directory)
            && self.relative_folder(&parent).as_deref() == Some(target)
        {
            return Some(parent);
        }
        let name = target.file_name()?.to_str()?;
        (target.parent() == Some(listing.directory.as_path()))
            .then(|| format!("{directory}{name}{separator}"))
    }

    fn needs_active_project(&self) -> bool {
        is_explicit_project_path(self.previous_query.get().trim())
            && self.project_root.get().is_none()
    }

    fn relative_folder(&self, query: &str) -> Option<PathBuf> {
        resolve_local_picker_path(Path::new(query), None, self.project_root.get().as_deref())
    }

    fn clear_highlight(&self) {
        self.highlighted.set(None);
        self.scroll.jump_to(0.0);
    }

    fn browse_rows(&self, listing: &FolderListing) -> Vec<(&'static str, String, PathBuf)> {
        let query = self.previous_query.get();
        let parent = if is_explicit_project_path(&query) {
            split_folder_query(&query)
                .0
                .and_then(Path::to_str)
                .and_then(explicit_browse_parent)
                .and_then(|path| self.relative_folder(&path))
        } else if !self.home_relative.get()
            || self.home.get().as_deref() != Some(listing.directory.as_path())
        {
            listing.directory.parent().map(Path::to_owned)
        } else {
            None
        };
        let up = parent.map(|path| ("corner-left-up", "..".to_owned(), path));
        up.into_iter()
            .chain(
                self.visible_children(listing)
                    .into_iter()
                    .map(|(name, path)| ("folder", name, path)),
            )
            .collect()
    }

    fn reveal_highlight(&self, index: usize, row_count: usize) {
        let viewport = (row_count as f32 * BROWSE_ROW_HEIGHT).min(BROWSE_LIST_MAX_HEIGHT);
        let origin = index as f32 * BROWSE_ROW_HEIGHT;
        let bottom = origin + BROWSE_ROW_HEIGHT;
        let offset = self.scroll.offset();
        if origin < offset {
            self.scroll.jump_to(origin);
        } else if bottom > offset + viewport {
            self.scroll.jump_to(bottom - viewport);
        }
    }

    fn visible_children(&self, listing: &FolderListing) -> Vec<(String, PathBuf)> {
        matching_directory_rows(listing, &self.leaf.get())
    }

    fn open_target(&self, text: &str) -> Option<(PathBuf, bool)> {
        let text = text.trim();
        if text.is_empty() || matches!(text, "." | "..") {
            return None;
        }
        let _ = self.leaf.get();
        let listing = self.listing.get();
        let candidate = if let Some(exact) = listing
            .as_ref()
            .filter(|_| self.previous_query.get() == text)
            .and_then(|listing| {
                let (directory, leaf) = split_folder_query(text);
                directory?;
                exact_browse_child(&listing.children, leaf)
            }) {
            exact.to_owned()
        } else {
            resolve_local_picker_path(
                Path::new(text),
                self.home.get().as_deref(),
                self.project_root.get().as_deref(),
            )?
        };
        let candidate = normalize_absolute_folder_path(&candidate)?;
        match std::fs::metadata(&candidate) {
            Ok(meta) if meta.is_dir() => Some((candidate, false)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((candidate, true)),
            _ => None,
        }
    }

    // Keep editing focus in the input and move the virtual row highlight.
    // Ordinary Enter on a highlighted row browses; a primary modifier
    // explicitly adds the typed existing directory instead.
    fn editor_key(
        &self,
        event: &KeyboardEvent,
        step: &Signal<Picker>,
        editor: &TextEditingController,
        submit: &impl Fn(ProjectRequest),
    ) -> bool {
        if step.get() != Picker::Local
            || !matches!(
                event.code,
                Code::Tab | Code::ArrowUp | Code::ArrowDown | Code::Enter | Code::NumpadEnter
            )
            || !event.state.is_down()
            || event.is_composing
            || editor.preedit().is_some()
            || editor.composing().is_some()
        {
            return false;
        }
        let enter = matches!(event.code, Code::Enter | Code::NumpadEnter);
        let mods = event.modifiers;
        let plain = !mods.ctrl() && !mods.meta() && !mods.alt() && !mods.shift();
        let primary = !mods.alt()
            && !mods.shift()
            && if cfg!(target_os = "macos") {
                mods.meta() && !mods.ctrl()
            } else {
                mods.ctrl() && !mods.meta()
            };
        if !plain && !(enter && primary) {
            return false;
        }
        if enter && (primary || self.highlighted.get().is_none()) {
            if !event.repeat
                && let Some((input, create_if_missing)) = self.open_target(&editor.text())
            {
                submit(ProjectRequest::Open {
                    input,
                    create_if_missing,
                });
            }
            return true;
        }
        let Some(listing) = self.listing.get() else {
            return event.code == Code::Tab;
        };
        let rows = self.browse_rows(&listing);
        let selected = self.highlighted.get();
        let current = rows
            .iter()
            .position(|(_, _, path)| selected.as_ref() == Some(path));
        if matches!(event.code, Code::ArrowUp | Code::ArrowDown) {
            let next = next_browse_highlight(current, rows.len(), event.code == Code::ArrowDown);
            self.highlighted
                .set(next.map(|index| rows[index].2.clone()));
            if let Some(index) = next {
                self.reveal_highlight(index, rows.len());
            }
            return !rows.is_empty();
        }
        if let Some(index) = current {
            if !event.repeat {
                self.browse_to(&rows[index].2, editor);
            }
            return true;
        }
        if event.code != Code::Tab {
            return false;
        }
        let children = self.visible_children(&listing);
        let text = editor.text();
        let (directory, leaf) = split_folder_query(&text);
        match folder_tab_completion(&children, leaf) {
            Some(FolderTab::Descend(target)) => self.browse_to(target, editor),
            Some(FolderTab::Prefix(name)) => {
                let prefix = directory.and_then(Path::to_str).unwrap_or("");
                let next = format!("{prefix}{name}");
                self.edited(&next);
                set_folder_query(editor, next);
            }
            None => {}
        }
        true
    }
}

fn set_folder_query(editor: &TextEditingController, text: String) {
    let caret = text.len();
    editor.set_value(TextEditingValue::new(text).with_selection(TextSelection::collapsed(caret)));
}

fn next_browse_highlight(current: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match (current, forward) {
        (None, true) => Some(0),
        (None, false) => Some(count - 1),
        (Some(index), true) => (index + 1 < count).then_some(index + 1),
        (Some(index), false) => index.checked_sub(1),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum FolderTab<'a> {
    Descend(&'a Path),
    Prefix(String),
}

fn folder_tab_completion<'a>(
    visible: &'a [(String, PathBuf)],
    leaf: &str,
) -> Option<FolderTab<'a>> {
    let nfc = ComposingNormalizer::new_nfc();
    let query = leaf.to_lowercase();
    let normalized = nfc.normalize(leaf).to_lowercase();
    let matches: Vec<_> = visible
        .iter()
        .filter(|(name, _)| {
            name.to_lowercase().starts_with(&query)
                || nfc.normalize(name).to_lowercase().starts_with(&normalized)
        })
        .collect();
    let (first, rest) = matches.split_first()?;
    if rest.is_empty() {
        return Some(FolderTab::Descend(&first.1));
    }
    let mut prefix: Vec<char> = first.0.chars().collect();
    for (name, _) in rest {
        let shared = prefix
            .iter()
            .copied()
            .zip(name.chars())
            .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            .count();
        prefix.truncate(shared);
    }
    let name: String = prefix.into_iter().collect();
    let folded = name.to_lowercase();
    (folded.encode_utf16().count() > query.encode_utf16().count()
        && matches
            .iter()
            .all(|(name, _)| name.to_lowercase().starts_with(&folded)))
    .then_some(FolderTab::Prefix(name))
}

fn split_folder_query(text: &str) -> (Option<&Path>, &str) {
    if is_explicit_project_path(text) {
        if let Some(separator) = text.rfind(['/', '\\']) {
            let end = separator + 1;
            return (Some(Path::new(&text[..end])), &text[end..]);
        }
    } else if Path::new(text).is_absolute() || is_home_path(text) {
        if let Some(separator) = text.rfind(std::path::is_separator) {
            let end = separator + 1;
            return (Some(Path::new(&text[..end])), &text[end..]);
        }
    }
    (None, text)
}

fn is_home_path(text: &str) -> bool {
    text.strip_prefix('~')
        .and_then(|tail| tail.chars().next())
        .is_some_and(std::path::is_separator)
}

fn initial_project_folder_query(configured: &str, has_home: bool) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return if has_home { "~/" } else { "" }.to_owned();
    }
    let windows = matches!(trimmed.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
        || trimmed.starts_with("\\\\");
    let unix = !windows && trimmed.starts_with('/');
    let anchored = windows
        || unix
        || trimmed == "~"
        || trimmed.starts_with("~/")
        || is_explicit_project_path(trimmed);
    let mut result = if anchored {
        trimmed.to_owned()
    } else {
        format!("~/{trimmed}")
    };
    if !(result.ends_with('/') || !unix && result.ends_with('\\')) {
        result.push(if windows || !unix && result.contains('\\') {
            '\\'
        } else {
            '/'
        });
    }
    result
}

fn is_explicit_project_path(text: &str) -> bool {
    matches!(text, "." | "..")
        || ["./", "../", ".\\", "..\\"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
}

fn explicit_browse_parent(directory: &str) -> Option<String> {
    let trimmed = directory.trim_end_matches(['/', '\\']);
    let separator = directory
        .chars()
        .last()
        .filter(|c| matches!(c, '/' | '\\'))?;
    let last = trimmed.rfind(['/', '\\'])?;
    Some(format!("{}{separator}", &trimmed[..last]))
}

fn resolve_local_picker_path(
    path: &Path,
    home: Option<&Path>,
    project_root: Option<&Path>,
) -> Option<PathBuf> {
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    let text = path.to_str()?;
    if is_explicit_project_path(text) {
        let mut result = project_root.filter(|path| path.is_absolute())?.to_owned();
        for part in text.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => {
                    result.pop();
                }
                _ => {
                    let segment = Path::new(part);
                    // Do not allow a drive-prefixed segment to replace the active base.
                    if !matches!(
                        segment.components().next(),
                        Some(std::path::Component::Normal(_))
                    ) {
                        return None;
                    }
                    result.push(segment);
                }
            }
        }
        return Some(result);
    }
    if !is_home_path(text) {
        return None;
    }
    // Strip a literal home prefix, not shell variables. Removing extra
    // separators keeps the remainder relative to the recorded home.
    let tail = Path::new(text[1..].trim_start_matches(std::path::is_separator));
    if tail.has_root()
        || matches!(
            tail.components().next(),
            Some(std::path::Component::Prefix(_))
        )
    {
        return None;
    }
    home.map(|base| base.join(tail))
}

fn matching_directory_rows(listing: &FolderListing, leaf: &str) -> Vec<(String, PathBuf)> {
    let query = leaf.to_lowercase();
    let nfc = ComposingNormalizer::new_nfc();
    let normalized_query = nfc.normalize(leaf).to_lowercase();
    let mut matches = listing
        .children
        .iter()
        .filter(|(name, _)| leaf.starts_with('.') || !name.starts_with('.'))
        .filter_map(|entry| {
            [
                folder_match(&entry.0.to_lowercase(), &query),
                folder_match(&nfc.normalize(&entry.0).to_lowercase(), &normalized_query),
            ]
            .into_iter()
            .flatten()
            .min()
            .map(|score| (score, entry))
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|(score, _)| *score);
    matches
        .into_iter()
        .map(|(_, entry)| entry.clone())
        .collect()
}

// T3 filesystem.ts:137–142 prefers the literal spelling, then exactly
// one NFC-equivalent directory. A fuzzy prefix isn't the typed target.
fn exact_browse_child<'a>(children: &'a [(String, PathBuf)], leaf: &str) -> Option<&'a Path> {
    if leaf.is_empty() {
        return None;
    }
    if let Some((_, path)) = children.iter().find(|(name, _)| name == leaf) {
        return Some(path);
    }
    let normalizer = ComposingNormalizer::new_nfc();
    let target = normalizer.normalize(leaf);
    let mut equivalent = children
        .iter()
        .filter(|(name, _)| normalizer.normalize(name) == target);
    let (_, path) = equivalent.next()?;
    equivalent.next().is_none().then_some(path.as_path())
}

/// Rank typed directory names without re-reading the same parent on each edit.
fn folder_match(value: &str, query: &str) -> Option<(u8, usize)> {
    let penalty = value
        .encode_utf16()
        .count()
        .saturating_sub(query.encode_utf16().count())
        .min(64);
    if query.is_empty() || value == query {
        return Some((0, 0));
    }
    if value.starts_with(query) {
        return Some((1, penalty));
    }
    if let Some((index, marker)) = value.char_indices().find(|(index, c)| {
        matches!(c, ' ' | '-' | '_' | '.') && value[index + c.len_utf8()..].starts_with(query)
    }) {
        return Some((
            2,
            value[..index + marker.len_utf8()].encode_utf16().count() * 2 + penalty,
        ));
    }
    if let Some(index) = value.find(query) {
        return Some((3, value[..index].encode_utf16().count() * 2 + penalty));
    }
    let mut remaining = value.encode_utf16().enumerate();
    let mut last = None;
    let mut score = penalty;
    for character in query.encode_utf16() {
        let (index, _) = remaining.find(|(_, candidate)| *candidate == character)?;
        score += last.map_or(index * 2, |previous| (index - previous - 1) * 4);
        last = Some(index);
    }
    Some((4, score))
}

#[cfg(test)]
mod local_browse_tests {
    use super::*;

    #[test]
    fn directory_leaf_preserves_dots_and_the_navigation_separator() {
        let absolute = if cfg!(windows) {
            "C:\\Home\\"
        } else {
            "/Home/"
        };
        let typed = format!("{absolute}.");
        assert_eq!(split_folder_query(&typed), (Some(Path::new(absolute)), "."));
        assert_eq!(
            split_folder_query(absolute),
            (Some(Path::new(absolute)), "")
        );
        assert_eq!(split_folder_query("alpha"), (None, "alpha"));
    }

    #[test]
    fn literal_home_paths_keep_the_browse_prefix_and_do_not_expand_shell_names() {
        let home = Path::new(if cfg!(windows) { "C:\\Home" } else { "/Home" });
        assert_eq!(
            split_folder_query("~/some/AL"),
            (Some(Path::new("~/some/")), "AL")
        );
        assert_eq!(
            resolve_local_picker_path(Path::new("~//some"), Some(home), None),
            Some(home.join("some"))
        );
        assert_eq!(
            resolve_local_picker_path(Path::new("~/"), Some(home), None),
            Some(home.to_owned())
        );
        assert_eq!(resolve_local_picker_path(Path::new("~/"), None, None), None);
        assert_eq!(
            resolve_local_picker_path(Path::new("~other/some"), Some(home), None),
            None
        );
        assert_eq!(
            resolve_local_picker_path(Path::new("$HOME/some"), Some(home), None),
            None
        );
    }

    #[test]
    fn configured_folder_queries_follow_reference_anchoring_and_separators() {
        for (configured, home, expected) in [
            ("", true, "~/"),
            ("    ", true, "~/"),
            ("", false, ""),
            (" Desktop/dev ", true, "~/Desktop/dev/"),
            ("~/Workspace", true, "~/Workspace/"),
            ("~", true, "~/"),
            ("/var/source", false, "/var/source/"),
            ("./src", true, "./src/"),
            ("../other/", true, "../other/"),
            (r"C:\Users\Example", true, r"C:\Users\Example\"),
            (r"..\apps", true, r"..\apps\"),
        ] {
            assert_eq!(initial_project_folder_query(configured, home), expected);
        }
    }

    #[test]
    fn explicit_relative_dispatch_uses_only_an_absolute_active_project() {
        let base = if cfg!(windows) {
            Path::new(r"C:\\fixture\\repo\\app")
        } else {
            Path::new("/fixture/repo/app")
        };
        let home = base.join("simulated-home");
        assert_eq!(
            resolve_local_picker_path(Path::new("./src/"), Some(&home), Some(base)),
            Some(base.join("src"))
        );
        assert_eq!(
            resolve_local_picker_path(Path::new(r"..\\other\\"), Some(&home), Some(base)),
            Some(base.parent().unwrap().join("other"))
        );
        assert_eq!(
            resolve_local_picker_path(Path::new("./missing/../src"), Some(&home), Some(base)),
            Some(base.join("src")),
            "relative dot segments are removed lexically before reading the filesystem"
        );
        assert_eq!(
            resolve_local_picker_path(Path::new("."), None, Some(base)),
            Some(base.to_owned())
        );
        for (query, root) in [
            ("./src/", None),
            ("../other/", None),
            ("src/", Some(base)),
            ("./src/", Some(Path::new("relative-base"))),
        ] {
            assert_eq!(
                resolve_local_picker_path(Path::new(query), Some(&home), root),
                None,
                "{query}"
            );
        }
        assert_eq!(explicit_browse_parent("./"), None);
        assert_eq!(explicit_browse_parent("../"), None);
        assert_eq!(explicit_browse_parent("./src/").as_deref(), Some("./"));
        assert_eq!(
            explicit_browse_parent(r"..\\other\\").as_deref(),
            Some(r"..\\")
        );
        assert_eq!(
            split_folder_query("./src/fea"),
            (Some(Path::new("./src/")), "fea")
        );
        assert_eq!(split_folder_query("src/"), (None, "src/"));
    }

    #[test]
    fn folder_ranking_prefers_exact_prefix_boundary_then_subsequence() {
        assert_eq!(folder_match("alpha", "alpha"), Some((0, 0)));
        assert_eq!(folder_match("alphabets", "alpha"), Some((1, 4)));
        assert_eq!(folder_match("top-alpha", "alpha"), Some((2, 12)));
        assert_eq!(folder_match("topalpha", "alpha"), Some((3, 9)));
        assert_eq!(folder_match("t-a-l-p-h-a", "alpha"), Some((4, 26)));
        assert_eq!(folder_match("alpine", "alpha"), None);
    }

    #[test]
    fn clone_browsing_keeps_a_same_named_folder_instead_of_appending_the_leaf_twice() {
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-pinned-clone-{}", uuid::Uuid::new_v4()));
        let ordinary = root.join("Alpine");
        let same = root.join("example");
        std::fs::create_dir_all(&ordinary).unwrap();
        std::fs::create_dir(&same).unwrap();
        let flow = RemoteFlow::new();
        flow.candidate
            .set(Some(remote_projects::parse("Fixture/example").unwrap()));
        flow.home.set(Some(root.clone()));
        flow.set_destination("~/example".into());
        flow.navigate_to(&ordinary);
        assert_eq!(flow.destination.text(), "~/Alpine/example");
        flow.navigate_to(&root);
        assert_eq!(flow.destination.text(), "~/example");
        flow.navigate_to(&same);
        assert_eq!(flow.destination.text(), "~/example/");
        assert!(!ordinary.join("example").exists());
        assert!(!same.join("example").exists());
        assert_eq!(std::fs::read_dir(&same).unwrap().count(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn add_targets_literal_spelling_or_a_unique_nfc_equivalent() {
        let nfd = "Cafe\u{301}".to_owned();
        let nfc = "Café".to_owned();
        let children = vec![(nfd.clone(), PathBuf::from(&nfd))];
        assert_eq!(exact_browse_child(&children, &nfc), Some(Path::new(&nfd)));
        assert_eq!(exact_browse_child(&children, "Caf"), None);
        assert_eq!(exact_browse_child(&children, "CAFÉ"), None);
        let both = [children[0].clone(), (nfc.clone(), PathBuf::from(&nfc))];
        assert_eq!(exact_browse_child(&both, &nfc), Some(Path::new(&nfc)));
        assert_eq!(exact_browse_child(&both, &nfd), Some(Path::new(&nfd)));
        let ambiguous = ["a\u{0323}\u{0301}", "a\u{0301}\u{0323}"]
            .into_iter()
            .map(|name| (name.to_owned(), PathBuf::from(name)))
            .collect::<Vec<_>>();
        assert_eq!(exact_browse_child(&ambiguous, "ạ\u{0301}"), None);
    }

    #[test]
    fn tab_only_completes_prefixes_and_never_splits_unicode_scalars() {
        let entries = |names: &[&str]| {
            names
                .iter()
                .map(|name| (name.to_string(), PathBuf::from(name)))
                .collect::<Vec<_>>()
        };
        let list = entries(&["Alpha", "Alpine", "top-alpha"]);
        assert_eq!(
            folder_tab_completion(&list, "a"),
            Some(FolderTab::Prefix("Alp".into()))
        );
        assert_eq!(folder_tab_completion(&list, "alp"), None);
        assert_eq!(
            folder_tab_completion(&list, "alpi"),
            Some(FolderTab::Descend(Path::new("Alpine")))
        );
        assert_eq!(
            folder_tab_completion(&entries(&["top-alpha"]), "alpha"),
            None
        );
        let accented = entries(&["Café"]);
        assert_eq!(
            folder_tab_completion(&accented, "Cafe\u{301}"),
            Some(FolderTab::Descend(Path::new("Café")))
        );
        assert_eq!(
            folder_tab_completion(&entries(&["😀one", "😁two"]), ""),
            None
        );
        assert_eq!(folder_tab_completion(&entries(&["ΟΣα", "οσβ"]), "ο"), None);
    }

    #[test]
    fn browse_arrows_include_an_unhighlighted_step_at_both_edges() {
        assert_eq!(next_browse_highlight(None, 0, true), None);
        assert_eq!(next_browse_highlight(None, 3, true), Some(0));
        assert_eq!(next_browse_highlight(None, 3, false), Some(2));
        assert_eq!(next_browse_highlight(Some(0), 3, false), None);
        assert_eq!(next_browse_highlight(Some(1), 3, true), Some(2));
        assert_eq!(next_browse_highlight(Some(2), 3, true), None);
    }
}

#[derive(Clone)]
pub struct RemoteFlow {
    url: TextEditingController,
    url_text: Signal<String>,
    /// The address stands for a repository on GitHub, as `owner/repo`.
    github: Signal<bool>,
    /// What the list of sources is searched for.
    sources: TextEditingController,
    sources_text: Signal<String>,
    sources_focus: FocusNode,
    url_focus: FocusNode,
    destination: TextEditingController,
    destination_focus: FocusNode,
    destination_text: Signal<String>,
    candidate: Signal<Option<RemoteProject>>,
    error: Signal<Option<String>>,
    browse: Signal<Option<FolderListing>>,
    browse_directory: Signal<Option<PathBuf>>,
    browse_leaf: Signal<String>,
    highlighted: Signal<Option<PathBuf>>,
    scroll: ScrollController,
    home: Signal<Option<PathBuf>>,
    active_project: Signal<Option<PathBuf>>,
    browse_error: Signal<Option<String>>,
}

impl RemoteFlow {
    pub fn new() -> Self {
        Self {
            url: TextEditingController::new(),
            url_text: Signal::new(String::new()),
            github: Signal::new(false),
            sources: TextEditingController::new(),
            sources_text: Signal::new(String::new()),
            sources_focus: FocusNode::new(),
            url_focus: FocusNode::new(),
            destination: TextEditingController::new(),
            destination_focus: FocusNode::new(),
            destination_text: Signal::new(String::new()),
            candidate: Signal::new(None),
            error: Signal::new(None),
            browse: Signal::new(None),
            browse_directory: Signal::new(None),
            browse_leaf: Signal::new(String::new()),
            highlighted: Signal::new(None),
            scroll: ScrollController::default(),
            home: Signal::new(None),
            active_project: Signal::new(None),
            browse_error: Signal::new(None),
        }
    }

    /// Shows where a project can come from, ready to be searched. What had the
    /// focus before the window opened would keep it otherwise.
    pub fn open_sources(&self, step: &Signal<Picker>) {
        self.forget_search();
        step.set(Picker::Sources);
        self.sources_focus.request_focus();
    }

    fn forget_search(&self) {
        self.sources.clear();
        self.sources_text.set(String::new());
    }

    fn reset(&self) {
        self.forget_search();
        self.github.set(false);
        self.url.clear();
        self.url_text.set(String::new());
        self.destination.clear();
        self.destination_text.set(String::new());
        self.candidate.set(None);
        self.error.set(None);
        self.browse.set(None);
        self.browse_directory.set(None);
        self.browse_leaf.set(String::new());
        self.highlighted.set(None);
        self.scroll.jump_to(0.0);
        self.home.set(None);
        self.active_project.set(None);
        self.browse_error.set(None);
    }

    fn continue_to_destination(
        &self,
        input: &str,
        step: &Signal<Picker>,
        home: Option<&Path>,
        configured_start: &str,
        host_layout: bool,
        active_project: Option<&Path>,
    ) {
        let result = remote_projects::parse(input).and_then(|candidate| {
            clone_runner::validate_url(&candidate.url)?;
            Ok(candidate)
        });
        match result {
            Ok(candidate) => {
                let initial = initial_project_folder_query(configured_start, home.is_some());
                let suggestion = candidate.suggested_destination_for_layout(&initial, host_layout);
                self.candidate.set(Some(candidate));
                self.error.set(None);
                self.browse.set(None);
                self.browse_directory.set(None);
                self.browse_error.set(None);
                self.home.set(home.map(Path::to_owned));
                self.active_project.set(active_project.map(Path::to_owned));
                self.set_destination(suggestion);
                step.set(Picker::CloneDestination);
                self.destination_focus.request_focus();
            }
            Err(error) => {
                self.candidate.set(None);
                self.error.set(Some(error.to_string()));
            }
        }
    }

    fn refresh_browse(&self, query: &str) {
        self.highlighted.set(None);
        self.scroll.jump_to(0.0);
        let (directory, leaf) = split_folder_query(query);
        let candidate = self.candidate.get();
        self.browse_leaf.set(
            if candidate
                .as_ref()
                .is_some_and(|repo| clone_names_match(&repo.leaf, leaf))
            {
                String::new()
            } else {
                leaf.to_owned()
            },
        );
        let base = self.active_project.get();
        let explicitly_relative = is_explicit_project_path(query.trim());
        let directory = directory.and_then(|path| {
            resolve_local_picker_path(path, self.home.get().as_deref(), base.as_deref())
        });
        if directory.is_none() {
            self.browse_directory.set(None);
            self.browse.set(None);
            self.browse_error.set(
                (explicitly_relative && base.is_none())
                    .then(|| "Relative paths require an active project.".to_owned()),
            );
            return;
        }
        let Some(directory) = directory else { return };
        if self.browse_directory.get().as_ref() == Some(&directory) {
            return;
        }
        self.browse_directory.set(Some(directory.clone()));
        match FolderListing::read_for_picker(&directory) {
            Ok(listing) => {
                self.browse.set(Some(listing));
                self.browse_error.set(None);
            }
            Err(error) => {
                self.browse.set(None);
                // A possible future clone parent is not an I/O error yet.
                self.browse_error.set(
                    (error.kind() != std::io::ErrorKind::NotFound)
                        .then(|| format!("Could not browse folder: {error}")),
                );
            }
        }
    }

    fn edited_destination(&self, text: &str) {
        let previous = self.destination_text.get();
        let text = crate::folder_paste::resolve_pasted_folder_query(&previous, text);
        if self.destination.text() != text {
            set_folder_query(&self.destination, text.clone());
        }
        self.destination_text.set(text.clone());
        self.refresh_browse(&text);
    }

    fn parent_for_review(&self, listing: &FolderListing) -> Option<PathBuf> {
        let input = self.destination_text.get();
        let prefix = split_folder_query(&input).0?.to_str()?;
        if is_explicit_project_path(prefix) || is_home_path(prefix) {
            let parent = explicit_browse_parent(prefix)?;
            return resolve_local_picker_path(
                Path::new(&parent),
                self.home.get().as_deref(),
                self.active_project.get().as_deref(),
            );
        }
        listing.directory.parent().map(Path::to_owned)
    }

    fn display_review_directory(&self, path: &Path, listing: &FolderListing) -> Option<String> {
        let input = self.destination_text.get();
        let prefix = split_folder_query(&input).0?.to_str()?;
        let separator = clone_query_separator(prefix);
        if self.parent_for_review(listing).as_deref() == Some(path) {
            if is_explicit_project_path(prefix) || is_home_path(prefix) {
                return explicit_browse_parent(prefix);
            }
            let mut parent = path.to_str()?.to_owned();
            if !parent.ends_with(std::path::is_separator) {
                parent.push(separator);
            }
            return Some(parent);
        }
        if path.parent() == Some(listing.directory.as_path()) {
            // Reuse what the person typed as the browse prefix. In particular,
            // navigating inside ~/ and ./ does not force an absolute path.
            return Some(format!(
                "{prefix}{}{separator}",
                path.file_name()?.to_str()?
            ));
        }
        None
    }

    fn navigate_to(&self, directory: &Path) {
        let Some(candidate) = self.candidate.get() else {
            return;
        };
        let already_named = directory
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| clone_names_match(name, &candidate.leaf));
        let mut query = self
            .browse
            .get()
            .and_then(|listing| self.display_review_directory(directory, &listing))
            .unwrap_or_else(|| {
                let mut query = directory.to_string_lossy().into_owned();
                if !query.ends_with(std::path::is_separator) {
                    query.push(std::path::MAIN_SEPARATOR);
                }
                query
            });
        let navigates_up = self
            .browse
            .get()
            .is_some_and(|listing| self.parent_for_review(&listing).as_deref() == Some(directory));
        if navigates_up || !already_named {
            query.push_str(&candidate.leaf);
        }
        self.set_destination(query);
    }

    fn visible_browse(&self, listing: &FolderListing) -> Vec<(String, PathBuf)> {
        matching_directory_rows(listing, &self.browse_leaf.get())
    }

    fn browse_rows(&self, listing: &FolderListing) -> Vec<(&'static str, String, PathBuf)> {
        let up = self
            .parent_for_review(listing)
            .map(|path| ("corner-left-up", "Parent directory".to_owned(), path));
        up.into_iter()
            .chain(
                self.visible_browse(listing)
                    .into_iter()
                    .map(|(name, path)| ("folder", name, path)),
            )
            .collect()
    }

    fn editor_key(
        &self,
        event: &KeyboardEvent,
        step: &Signal<Picker>,
        busy: bool,
        submit: &impl Fn(ProjectRequest),
    ) -> bool {
        if busy
            || step.get() != Picker::CloneDestination
            || !event.state.is_down()
            || event.is_composing
            || self.destination.preedit().is_some()
            || self.destination.composing().is_some()
        {
            return false;
        }
        let mods = event.modifiers;
        let enter = matches!(event.code, Code::Enter | Code::NumpadEnter);
        let plain = !mods.ctrl() && !mods.meta() && !mods.alt() && !mods.shift();
        let primary = !mods.alt()
            && !mods.shift()
            && if cfg!(target_os = "macos") {
                mods.meta() && !mods.ctrl()
            } else {
                mods.ctrl() && !mods.meta()
            };
        if !plain && !(enter && primary) {
            return false;
        }
        let highlighted = self.highlighted.get();
        if enter && (primary || highlighted.is_none()) {
            if !event.repeat
                && let Some(remote) = self.candidate.get()
            {
                let destination = self.destination.text();
                if !destination.trim().is_empty() {
                    submit(ProjectRequest::Clone {
                        remote,
                        destination,
                    });
                }
            }
            return true;
        }
        let Some(listing) = self.browse.get() else {
            return false;
        };
        let rows = self.browse_rows(&listing);
        let current = rows
            .iter()
            .position(|(_, _, path)| highlighted.as_ref() == Some(path));
        if matches!(event.code, Code::ArrowUp | Code::ArrowDown) {
            let next = next_browse_highlight(current, rows.len(), event.code == Code::ArrowDown);
            self.highlighted
                .set(next.map(|index| rows[index].2.clone()));
            if let Some(index) = next {
                let viewport = (rows.len() as f32 * BROWSE_ROW_HEIGHT).min(160.0);
                let top = index as f32 * BROWSE_ROW_HEIGHT;
                let offset = self.scroll.offset();
                if top < offset {
                    self.scroll.jump_to(top);
                } else if top + BROWSE_ROW_HEIGHT > offset + viewport {
                    self.scroll.jump_to(top + BROWSE_ROW_HEIGHT - viewport);
                }
            }
            return !rows.is_empty();
        }
        if !enter && event.code != Code::Tab {
            return false;
        }
        if let Some(index) = current {
            if !event.repeat {
                self.navigate_to(&rows[index].2);
            }
            return true;
        }
        if event.code == Code::Tab {
            let children = self.visible_browse(&listing);
            let filter = self.browse_leaf.get();
            if let Some(FolderTab::Descend(target)) = folder_tab_completion(&children, &filter) {
                self.navigate_to(target);
            }
            // The reference does not insert a multi-row prefix with a pinned clone leaf.
            return true;
        }
        false
    }

    fn browse_action(&self, glyph: &str, name: &str, directory: PathBuf, busy: bool) -> Widget {
        let remote = self.clone();
        let selected = self.highlighted.get().as_ref() == Some(&directory);
        let content = row(
            32.0,
            Row::new(vec![
                icon(glyph, 16.0, muted_color()),
                Expanded::new(
                    Text::new(if glyph == "corner-left-up" {
                        ".."
                    } else {
                        name
                    })
                    .style(
                        crate::typography::interface()
                            .font_size(14.0)
                            .line_height_absolute(20.0)
                            .color(footer_ink_color()),
                    )
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis),
                )
                .into(),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        );
        let surface = ActionSurface::with_child(
            Container::new()
                .decoration(
                    BoxDecoration::new()
                        .color(if selected {
                            new_highlight_color()
                        } else {
                            Color::TRANSPARENT
                        })
                        .border_radius(BorderRadius::circular(4.0)),
                )
                .child(content),
        )
        .label(name)
        .enabled(!busy)
        .size(Size::new(574.0, 32.0))
        .hover_color(crate::theme::rgba(241, 241, 244, 255));
        if busy {
            surface.into()
        } else {
            surface
                .on_press(move || remote.navigate_to(&directory))
                .into()
        }
    }

    fn set_destination(&self, value: String) {
        set_folder_query(&self.destination, value.clone());
        self.destination_text.set(value.clone());
        self.refresh_browse(&value);
    }
}

fn clone_query_separator(prefix: &str) -> char {
    if prefix.ends_with('\\') { '\\' } else { '/' }
}

fn clone_names_match(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.to_lowercase() == right.to_lowercase()
    } else {
        left == right
    }
}

pub fn overlay(
    workspace: Widget,
    step: Signal<Picker>,
    path: TextEditingController,
    new_project: NewProject,
    remote: RemoteFlow,
    thread_projects: ThreadProjects,
    root: RootPalette,
    palette_messages: crate::message_search::Results,
    device: &str,
    current_name: Option<&str>,
    viewport_height: f32,
    can_scratch: bool,
    can_find: bool,
    current_project: Option<&Path>,
    project_data: Option<PathBuf>,
    creating: bool,
    home: Option<PathBuf>,
    configured_start: String,
    host_layout: bool,
    local_browse: LocalBrowse,
    error: Option<String>,
    submit: impl Fn(ProjectRequest) + Clone + 'static,
) -> Widget {
    let footer_submit = submit.clone();
    let current = step.get();
    let relative_without_project = current == Picker::Local && local_browse.needs_active_project();
    let local_target = (current == Picker::Local)
        .then(|| local_browse.open_target(&path.text()))
        .flatten();
    let local_creates_path = local_browse.highlighted.get().is_none()
        && local_target.as_ref().is_some_and(|(_, create)| *create);
    let local_creation_hint = local_creates_path
        && project_data.is_some()
        && error.is_none()
        && local_browse
            .listing
            .get()
            .is_none_or(|listing| local_browse.browse_rows(&listing).is_empty());
    if current == Picker::Closed {
        root.remember_root(false);
    }
    if matches!(current, Picker::Closed | Picker::Files) {
        return workspace;
    }
    let mut actions =
        root_palette::entries(current_name, project_data.is_some(), can_scratch, can_find);
    let root_query = if current == Picker::Root {
        root.query.get()
    } else {
        String::new()
    };
    let root_matches = if current == Picker::Root {
        let hits = match &palette_messages {
            crate::message_search::Results::Ready(results) => results.as_slice(),
            _ => &[],
        };
        actions.extend(root.recent.get().iter().map(|thread| {
            let title = thread.entry();
            if let Some(hit) = hits.iter().find(|hit| hit.thread_id == thread.id)
                && root_palette::filtered(std::slice::from_ref(&title), &root_query).is_empty()
            {
                root_palette::message_entry(thread, hit)
            } else {
                title
            }
        }));
        actions.extend(
            root.projects
                .get()
                .iter()
                .enumerate()
                .map(|(index, project)| project.entry(index)),
        );
        actions.extend(root_palette::settings_entries());
        root_palette::filtered(&actions, &root_query)
    } else {
        Vec::new()
    };
    let return_to_root = root.returns_to_root();
    let back_root = root.clone();
    let back = step.clone();
    let back_sources = remote.clone();
    let close = step.clone();
    let shortcut_step = step.clone();
    let outside = step.clone();
    let (forget, forget_too) = (remote.clone(), remote.clone());
    let shortcut_sources = remote.sources.clone();
    let shortcut_edit = new_project.clone();
    let shortcut_url = remote.url.clone();
    let shortcut_root = root.edit.clone();
    let shortcut_thread_picker = thread_projects.query.clone();
    let shortcut_root_focus = root.focus.clone();
    let shortcut_local = path.clone();
    let shortcut_clone = remote.destination.clone();
    let new_existing_selected = current == Picker::New && new_project.existing_selected.get();
    let header_create: Widget = if current == Picker::RemoteUrl {
        let enabled = !remote.url_text.get().trim().is_empty();
        let remote = remote.clone();
        let section = step.clone();
        let browse_home = home.clone();
        let browse_base = configured_start.clone();
        let active = current_project.map(Path::to_owned);
        palette_submit("Continue", "Continue (Enter)", true, enabled, move || {
            remote.continue_to_destination(
                &remote.url.text(),
                &section,
                browse_home.as_deref(),
                &browse_base,
                host_layout,
                active.as_deref(),
            );
        })
    } else if current == Picker::CloneDestination {
        let pending = remote.candidate.get();
        let enabled =
            !creating && pending.is_some() && !remote.destination_text.get().trim().is_empty();
        let field = remote.destination.clone();
        let submit = submit.clone();
        let key = if remote.highlighted.get().is_none() {
            "Enter"
        } else if cfg!(target_os = "macos") {
            "⌘ Enter"
        } else {
            "Ctrl Enter"
        };
        palette_submit_with_key(
            if creating {
                "Cloning"
            } else {
                "Create & Clone"
            },
            "Create & Clone",
            Some(key),
            enabled,
            move || {
                if let Some(remote) = pending.clone() {
                    submit(ProjectRequest::Clone {
                        remote,
                        destination: field.text(),
                    });
                }
            },
        )
    } else if current == Picker::Local {
        let highlight = local_browse.highlighted.get().is_some();
        let key = if !highlight {
            "Enter"
        } else if cfg!(target_os = "macos") {
            "⌘ Enter"
        } else {
            "Ctrl Enter"
        };
        let enabled = !creating && project_data.is_some() && local_target.is_some();
        let action = if local_creates_path {
            "Create & Add"
        } else {
            "Add"
        };
        let accessible = if local_creates_path {
            "Create and add folder"
        } else {
            "Add folder"
        };
        let add = local_browse.clone();
        let editor = path.clone();
        let route = step.clone();
        let submit = submit.clone();
        Button::with_child(
            accessible,
            Row::new(vec![
                Text::new(action)
                    .style(
                        crate::typography::interface()
                            .font_size(12.0)
                            .line_height_absolute(16.0)
                            .font_weight(FontWeight::W500)
                            .color(footer_ink_color()),
                    )
                    .into(),
                shortcut_cap(label(key, 12.0, FontWeight::W500, muted_color())),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(4.0)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Outline)
                .height(24.0)
                .padding(EdgeInsets::symmetric(7.0, 0.0)),
        )
        .enabled(enabled)
        .on_click(move || {
            if route.get() == Picker::Local
                && let Some((input, create_if_missing)) = add.open_target(&editor.text())
            {
                submit(ProjectRequest::Open {
                    input,
                    create_if_missing,
                });
            }
        })
        .into()
    } else if current == Picker::New {
        let label_key = if new_existing_selected {
            if cfg!(target_os = "macos") {
                "⌘ Enter"
            } else {
                "Ctrl Enter"
            }
        } else {
            "Enter"
        };
        let allow_create = !creating
            && NewProject::can_create(project_data.as_deref(), &new_project.preview.get());
        let controller = new_project.editor.clone();
        let create_step = step.clone();
        let create_data = project_data.clone();
        let submit = submit.clone();
        let text = if creating { "Creating" } else { "Create" };
        Button::with_child(
            format!("Create ({label_key})"),
            Row::new(vec![
                label(text, 12.0, FontWeight::W500, ink_color()),
                Container::new()
                    .height(16.0)
                    .padding(EdgeInsets::symmetric(4.0, 0.0))
                    .alignment(Alignment::CENTER)
                    .decoration(
                        BoxDecoration::new()
                            .color(crate::theme::rgba(24, 24, 27, 18))
                            .border_radius(BorderRadius::all(Radius::circular(4.0))),
                    )
                    .child(label(label_key, 10.0, FontWeight::W400, muted_color()))
                    .into(),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(6.0)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Outline)
                .height(24.0)
                .padding(EdgeInsets::symmetric(6.0, 0.0)),
        )
        .enabled(allow_create)
        .on_click(move || {
            let name = controller.text();
            if create_step.get() == Picker::New
                && NewProject::can_create(create_data.as_deref(), &name)
            {
                submit(ProjectRequest::Create(name));
            }
        })
        .into()
    } else {
        SizedBox::new().width(0.0).into()
    };
    let mut rows = vec![row_with_end_inset(
        48.0,
        if matches!(current, Picker::Local | Picker::CloneDestination) {
            10.0
        } else {
            16.0
        },
        Row::new(vec![
            if current == Picker::Root {
                icon("search", 16.0, muted_color())
            } else {
                Button::with_child("Back", icon("arrow-left", 16.0, muted_color()))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(16.0, 24.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .enabled(!creating)
                    .on_click(move || {
                        if creating {
                            return;
                        }
                        if return_to_root
                            && matches!(
                                current,
                                Picker::Sources | Picker::New | Picker::ThreadProjects
                            )
                        {
                            back_root.focus.request_focus();
                            back.set(Picker::Root);
                        } else if matches!(
                            current,
                            Picker::Local
                                | Picker::New
                                | Picker::RemoteUrl
                                | Picker::CloneDestination
                        ) {
                            back_sources.open_sources(&back);
                        } else {
                            back.set(Picker::Closed);
                        }
                    })
                    .into()
            },
            Widget::from(SizedBox::new().width(8.0)),
            if current == Picker::Root {
                let changed = root.clone();
                let key_root = root.clone();
                let run = submit.clone();
                Expanded::new(
                    KeyboardListener::new(
                        EditableText::new(root.edit.clone())
                            .center_single_line_vertically(true)
                            .focus_node(root.focus.clone())
                            .autofocus(true)
                            .placeholder("Search commands, projects, and threads...")
                            .placeholder_color(muted_color())
                            .style(
                                crate::typography::interface()
                                    .font_size(14.0)
                                    .line_height_absolute(20.0)
                                    .color(footer_ink_color()),
                            )
                            .on_changed(move |value| changed.changed(value)),
                    )
                    .include_semantics(false)
                    .on_key(move |event| {
                        if !event.state.is_down()
                            || event.is_composing
                            || key_root.edit.preedit().is_some()
                            || key_root.edit.composing().is_some()
                            || event.modifiers.ctrl()
                            || event.modifiers.meta()
                            || event.modifiers.alt()
                            || event.modifiers.shift()
                        {
                            return false;
                        }
                        let choices = root_palette::filtered(&actions, &key_root.query.get());
                        let current = key_root.selected_index(&choices);
                        match event.code {
                            Code::ArrowUp | Code::ArrowDown => {
                                let selection = next_browse_highlight(
                                    current,
                                    choices.len(),
                                    event.code == Code::ArrowDown,
                                );
                                key_root.select(selection, &choices);
                                if let Some(index) = selection {
                                    key_root.reveal(index, &choices, viewport_height);
                                }
                                true
                            }
                            Code::Enter | Code::NumpadEnter => {
                                if !event.repeat
                                    && let Some(choice) = current.and_then(|i| choices.get(i))
                                {
                                    run(ProjectRequest::RootAction(choice.action));
                                }
                                true
                            }
                            _ => false,
                        }
                    }),
                )
                .into()
            } else if current == Picker::ThreadProjects {
                let edit = thread_projects.clone();
                let search = thread_projects.clone();
                let submit = submit.clone();
                Expanded::new(
                    EditableText::new(thread_projects.query.clone())
                        .center_single_line_vertically(true)
                        .focus_node(thread_projects.focus.clone())
                        .autofocus(true)
                        .placeholder("New thread in...")
                        .placeholder_color(muted_color())
                        .style(
                            crate::typography::interface()
                                .font_size(15.0)
                                .color(ink_color()),
                        )
                        .on_changed(move |value| {
                            edit.filter.set(value.to_owned());
                        })
                        .on_submit(move |value| {
                            if let Some(project) = search.matching(&value).into_iter().next() {
                                submit(ProjectRequest::StartThread(project.root));
                            }
                        }),
                )
                .into()
            } else if current == Picker::RemoteUrl {
                let edit = remote.clone();
                let review = remote.clone();
                let step = step.clone();
                let browse_home = home.clone();
                let browse_base = configured_start.clone();
                let active = current_project.map(Path::to_owned);
                Expanded::new(
                    EditableText::new(remote.url.clone())
                        .center_single_line_vertically(true)
                        .focus_node(remote.url_focus.clone())
                        .autofocus(true)
                        .placeholder(if remote.github.get() {
                            "Enter GitHub repository (owner/repo)"
                        } else {
                            "Enter Git clone URL"
                        })
                        .placeholder_color(muted_color())
                        .style(
                            crate::typography::interface()
                                .font_size(15.0)
                                .color(ink_color()),
                        )
                        .on_changed(move |value| {
                            edit.url_text.set(value.to_owned());
                            edit.error.set(None);
                        })
                        .on_submit(move |value| {
                            if !value.trim().is_empty() {
                                review.continue_to_destination(
                                    &value,
                                    &step,
                                    browse_home.as_deref(),
                                    &browse_base,
                                    host_layout,
                                    active.as_deref(),
                                );
                            }
                        }),
                )
                .into()
            } else if current == Picker::CloneDestination {
                let edit = remote.clone();
                let confirmation = remote.clone();
                let submit = submit.clone();
                let step = step.clone();
                Expanded::new(
                    KeyboardListener::new(
                        EditableText::new(remote.destination.clone())
                            .center_single_line_vertically(true)
                            .focus_node(remote.destination_focus.clone())
                            .autofocus(true)
                            .placeholder("Enter path (e.g. ~/projects/my-app)")
                            .placeholder_color(muted_color())
                            .read_only(creating)
                            .style(
                                crate::typography::interface()
                                    .font_size(15.0)
                                    .color(ink_color()),
                            )
                            .on_changed(move |value| edit.edited_destination(value)),
                    )
                    .include_semantics(false)
                    .on_key(move |event| confirmation.editor_key(&event, &step, creating, &submit)),
                )
                .into()
            } else if current == Picker::New {
                let edit = new_project.clone();
                let completion = new_project.clone();
                let completion_step = step.clone();
                let completion_data = project_data.clone();
                let completion_submit = submit.clone();
                let keys = new_project.clone();
                let key_step = step.clone();
                let key_data = project_data.clone();
                let key_submit = submit.clone();
                Expanded::new(
                    KeyboardListener::new(
                        EditableText::new(new_project.editor.clone())
                            .center_single_line_vertically(true)
                            .placeholder("Project name")
                            .read_only(creating)
                            .placeholder_color(muted_color())
                            .style(
                                crate::typography::interface()
                                    .font_size(15.0)
                                    .color(ink_color()),
                            )
                            .on_changed(move |value| {
                                edit.existing_selected.set(false);
                                edit.preview.set(value.to_owned());
                            })
                            .on_submit(move |value| {
                                if !creating
                                    && completion_step.get() == Picker::New
                                    && !completion.existing_selected.get()
                                    && NewProject::can_create(completion_data.as_deref(), &value)
                                {
                                    completion_submit(ProjectRequest::Create(value));
                                }
                            }),
                    )
                    .include_semantics(false)
                    .on_key(move |event| {
                        keys.editor_key(
                            &event,
                            &key_step,
                            creating,
                            key_data.as_deref(),
                            &key_submit,
                        )
                    }),
                )
                .into()
            } else if current == Picker::Local {
                let edit = local_browse.clone();
                let changed_path = path.clone();
                let changed_step = step.clone();
                let keys = local_browse.clone();
                let key_path = path.clone();
                let key_step = step.clone();
                let key_submit = submit.clone();
                Expanded::new(
                    KeyboardListener::new(
                        EditableText::new(path.clone())
                            .center_single_line_vertically(true)
                            .focus_node(local_browse.focus.clone())
                            .autofocus(true)
                            .placeholder("Absolute folder path")
                            .placeholder_color(muted_color())
                            .style(
                                crate::typography::interface()
                                    .font_size(14.0)
                                    .line_height_absolute(20.0)
                                    .color(footer_ink_color()),
                            )
                            .on_changed(move |value| {
                                edit.user_edited(value, &changed_path, &changed_step);
                            }),
                    )
                    .include_semantics(false)
                    .on_key(move |event| {
                        if creating {
                            return false;
                        }
                        keys.editor_key(&event, &key_step, &key_path, &key_submit)
                    }),
                )
                .into()
            } else {
                let typed = remote.sources_text.clone();
                Expanded::new(
                    EditableText::new(remote.sources.clone())
                        .center_single_line_vertically(true)
                        .focus_node(remote.sources_focus.clone())
                        .autofocus(true)
                        .placeholder("Search...")
                        .placeholder_color(muted_color())
                        .style(
                            crate::typography::interface()
                                .font_size(14.0)
                                .color(ink_color()),
                        )
                        .on_changed(move |value| {
                            typed.set(value.to_owned());
                        }),
                )
                .into()
            },
            header_create,
        ])
        .cross_axis_alignment(CrossAxisAlignment::Center),
    )];
    match current {
        Picker::Root => {
            if root_matches.is_empty() {
                rows.push(
                    Container::new()
                        .height(100.0)
                        .child(Center::new(
                            Text::new(match &palette_messages {
                                crate::message_search::Results::Pending => {
                                    "Searching thread messages…"
                                }
                                crate::message_search::Results::Failed => {
                                    "Couldn't search thread messages."
                                }
                                _ if root_query.starts_with('>') => "No matching actions.",
                                _ => "No matching commands, projects, or threads.",
                            })
                            .style(
                                crate::typography::interface()
                                    .font_size(14.0)
                                    .line_height_absolute(20.0)
                                    .color(muted_color()),
                            ),
                        ))
                        .into(),
                );
            } else {
                let selected = root.selected_index(&root_matches);
                let mut options = vec![space(8.0)];
                let mut list_height = 16.0;
                let mut section = None;
                for (index, entry) in root_matches.iter().enumerate() {
                    let group = entry.section();
                    if section != Some(group) {
                        if section.is_some() {
                            options.push(space(6.0));
                            list_height += 6.0;
                        }
                        options.push(folder_group_heading(match group {
                            0 => "Actions",
                            1 if root_query.trim().is_empty() => "Recent Threads",
                            1 => "Threads",
                            2 => "Projects",
                            _ => "Settings",
                        }));
                        list_height += 28.0;
                        section = Some(group);
                    }
                    let run = submit.clone();
                    let action = entry.action;
                    let item_height = if group == 0 { 32.0 } else { 48.0 };
                    let title = Text::new(entry.title.clone())
                        .max_lines(Some(1))
                        .overflow(TextOverflow::Ellipsis)
                        .style(
                            crate::typography::interface()
                                .font_size(14.0)
                                .line_height_absolute(20.0)
                                .color(footer_ink_color()),
                        );
                    let text: Widget = if let Some(subtitle) = &entry.subtitle {
                        let hit = match (entry.action, &palette_messages) {
                            (
                                root_palette::Action::OpenMessage(id),
                                crate::message_search::Results::Ready(rows),
                            ) => rows.iter().find(|hit| hit.thread_id == id),
                            _ => None,
                        };
                        let description: Widget = if let Some(hit) = hit {
                            root_palette::message_excerpt(hit, &root_query)
                        } else {
                            Text::new(subtitle.clone())
                                .max_lines(Some(1))
                                .overflow(TextOverflow::Ellipsis)
                                .style(
                                    crate::typography::interface()
                                        .font_size(12.0)
                                        .line_height_absolute(16.0)
                                        .color(muted_color()),
                                )
                                .into()
                        };
                        Column::new(vec![Widget::from(title), description])
                            .main_axis_size(MainAxisSize::Min)
                            .cross_axis_alignment(CrossAxisAlignment::Start)
                            .into()
                    } else {
                        title.into()
                    };
                    let glyph = if group == 2 {
                        crate::project_icon_view::project_mark(&entry.title, None, 16.0)
                    } else {
                        icon(entry.icon, 16.0, muted_color())
                    };
                    let mut content = vec![glyph, Expanded::new(text).into()];
                    match action {
                        root_palette::Action::ChooseThread => {
                            content.push(icon("chevron-right", 16.0, muted_color()));
                        }
                        root_palette::Action::ThreadHere => {
                            content.push(label(
                                if cfg!(target_os = "macos") {
                                    "⇧⌘N"
                                } else {
                                    "Ctrl+Shift+N"
                                },
                                12.0,
                                FontWeight::W500,
                                muted_color(),
                            ));
                        }
                        root_palette::Action::FindCurrent => {
                            content.push(label(
                                if cfg!(target_os = "macos") {
                                    "⌘F"
                                } else {
                                    "Ctrl+F"
                                },
                                12.0,
                                FontWeight::W500,
                                muted_color(),
                            ));
                        }
                        root_palette::Action::GoToFile => {
                            content.push(label(
                                if cfg!(target_os = "macos") {
                                    "⌘P"
                                } else {
                                    "Ctrl+P"
                                },
                                12.0,
                                FontWeight::W500,
                                muted_color(),
                            ));
                        }
                        root_palette::Action::SearchContents => {
                            content.push(label(
                                if cfg!(target_os = "macos") {
                                    "⇧⌘F"
                                } else {
                                    "Ctrl+Shift+F"
                                },
                                12.0,
                                FontWeight::W500,
                                muted_color(),
                            ));
                        }
                        root_palette::Action::Scratch => {
                            content.push(label(
                                if cfg!(target_os = "macos") {
                                    "⌥⌘N"
                                } else {
                                    "Ctrl+Alt+N"
                                },
                                12.0,
                                FontWeight::W500,
                                muted_color(),
                            ));
                        }
                        _ => {}
                    }
                    let content = row_with_insets(
                        item_height,
                        8.0,
                        8.0,
                        Row::new(content)
                            .spacing(8.0)
                            .cross_axis_alignment(CrossAxisAlignment::Center),
                    );
                    let surface = ActionSurface::with_child(
                        Container::new()
                            .decoration(
                                BoxDecoration::new()
                                    .color(if selected == Some(index) {
                                        crate::theme::rgba(244, 244, 245, 255)
                                    } else {
                                        Color::TRANSPARENT
                                    })
                                    .border_radius(BorderRadius::circular(4.0)),
                            )
                            .child(content),
                    )
                    .size(Size::new(558.0, item_height))
                    .label(match group {
                        1 if matches!(action, root_palette::Action::OpenMessage(_)) => {
                            format!("Open matching message in {}", entry.title)
                        }
                        1 => format!("Open recent thread: {}", entry.title),
                        2 => format!("Open project: {}", entry.title),
                        3 => format!("Open setting: {}", entry.title),
                        _ => entry.title.clone(),
                    })
                    .hover_color(crate::theme::rgba(241, 241, 244, 255))
                    .on_press(move || run(ProjectRequest::RootAction(action)));
                    options.push(
                        Container::new()
                            .padding(EdgeInsets::from_ltrb(8.0, 0.0, 8.0, 0.0))
                            .child(surface)
                            .into(),
                    );
                    list_height += item_height;
                }
                options.push(space(8.0));
                let max_height = root_palette::list_height(viewport_height);
                rows.push(
                    Container::new()
                        .height(list_height.min(max_height))
                        .child(
                            SingleChildScrollView::new(
                                Column::new(options)
                                    .main_axis_size(MainAxisSize::Min)
                                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
                            )
                            .controller(root.scroll.clone()),
                        )
                        .into(),
                );
            }
            if let Some(message) = error {
                rows.push(row(
                    30.0,
                    label(
                        &message,
                        13.0,
                        FontWeight::W400,
                        crate::theme::rgba(161, 38, 38, 255),
                    ),
                ));
            }
        }
        Picker::Sources => {
            let query = remote.sources_text.get().trim().to_lowercase();
            // Pinned T3 CommandPalette.tsx, `buildAddProjectSourceGroups`.
            let wanted = |terms: &str| query.is_empty() || terms.contains(&query);
            rows.push(row(
                28.0,
                label("Sources", 12.0, FontWeight::W500, muted_color()),
            ));
            let before = rows.len();
            let create_source = row(
                48.0,
                source(
                    "palette-folder-git",
                    "New project",
                    "Start a new Git repository from a name",
                    project_data.is_some(),
                ),
            );
            if !wanted("new project create empty repository git init") {
                // Not what the search is for.
            } else if project_data.is_some() {
                let step = step.clone();
                let new_project = new_project.clone();
                rows.push(
                    ActionSurface::with_child(create_source)
                        .label("New project")
                        .size(Size::new(574.0, 48.0))
                        .hover_color(crate::theme::rgba(241, 241, 244, 255))
                        .on_press(move || {
                            new_project.reset();
                            step.set(Picker::New);
                        })
                        .into(),
                );
            } else {
                rows.push(create_source);
            }
            if wanted("local folder directory browse") {
                rows.push(
                    ActionSurface::with_child(row(
                        48.0,
                        source(
                            "palette-folder-plus",
                            "Local folder",
                            "Browse a folder on disk",
                            true,
                        ),
                    ))
                    .label("Local folder")
                    .size(Size::new(574.0, 48.0))
                    .hover_color(crate::theme::rgba(241, 241, 244, 255))
                    .on_press({
                        let local_browse = local_browse.clone();
                        let local_editor = path.clone();
                        let step = step.clone();
                        let project_root = current_project.map(Path::to_owned);
                        move || {
                            local_browse.reset(
                                home.as_deref(),
                                project_root.as_deref(),
                                &configured_start,
                                &local_editor,
                            );
                            step.set(Picker::Local);
                            // The source picker swaps its input into an already
                            // open modal. Request the incoming editor, rather than
                            // competing with the source row's retained focus.
                            local_browse.focus.request_focus();
                        }
                    })
                    .into(),
                );
            }
            for (glyph, title, description, terms, github) in [
                (
                    "palette-link",
                    "Git URL",
                    "Clone from a remote URL",
                    "git url clone remote repository repo",
                    false,
                ),
                (
                    "palette-git",
                    "GitHub repository",
                    "Clone GitHub owner/repo",
                    "github repository clone remote repo git",
                    true,
                ),
            ] {
                if !wanted(terms) {
                    continue;
                }
                let line = row(
                    48.0,
                    source(glyph, title, description, project_data.is_some()),
                );
                if project_data.is_none() {
                    rows.push(line);
                    continue;
                }
                let (remote, step) = (remote.clone(), step.clone());
                rows.push(
                    ActionSurface::with_child(line)
                        .label(title)
                        .size(Size::new(574.0, 48.0))
                        .hover_color(crate::theme::rgba(241, 241, 244, 255))
                        .on_press(move || {
                            remote.reset();
                            remote.github.set(github);
                            step.set(Picker::RemoteUrl);
                            remote.url_focus.request_focus();
                        })
                        .into(),
                );
            }
            if rows.len() == before {
                rows.push(row(
                    48.0,
                    label(
                        "No matching sources.",
                        14.0,
                        FontWeight::W400,
                        muted_color(),
                    ),
                ));
            }
        }
        Picker::Local if relative_without_project || local_creation_hint => {
            // CommandPaletteResults.tsx uses py-10, centered text-sm and
            // muted-foreground for both non-error empty states.
            let message = if relative_without_project {
                "Relative paths require an active project."
            } else {
                "Press Enter to create this folder and add it as a project."
            };
            rows.push(
                Container::new()
                    .width(574.0)
                    .height(100.0)
                    .child(Center::new(
                        Text::new(message).style(
                            crate::typography::interface()
                                .font_size(14.0)
                                .line_height_absolute(20.0)
                                .color(muted_color()),
                        ),
                    ))
                    .into(),
            );
        }
        Picker::Local => {
            let listing = local_browse.listing.get();
            // LegendList applies 8 px to both ends; the group heading uses
            // 6 px vertical padding around a 16 px text line.
            rows.push(space(8.0));
            rows.push(folder_group_heading("Directories"));
            if let Some(listing) = listing {
                let mut dirs = Vec::new();
                let selected = local_browse.highlighted.get();
                for (glyph, name, target) in local_browse.browse_rows(&listing) {
                    let highlighted = selected.as_ref() == Some(&target);
                    dirs.push(browse_action(
                        glyph,
                        &name,
                        target,
                        local_browse.clone(),
                        path.clone(),
                        highlighted,
                    ));
                }
                if !dirs.is_empty() {
                    let list_height =
                        (dirs.len() as f32 * BROWSE_ROW_HEIGHT).min(BROWSE_LIST_MAX_HEIGHT);
                    rows.push(
                        Container::new()
                            .height(list_height)
                            .child(
                                SingleChildScrollView::new(
                                    Column::new(dirs)
                                        .main_axis_size(MainAxisSize::Min)
                                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                                )
                                .controller(local_browse.scroll.clone()),
                            )
                            .into(),
                    );
                }
            }
            rows.push(space(8.0));
            for message in [local_browse.error.get(), error].into_iter().flatten() {
                rows.push(row(
                    30.0,
                    label(
                        &message,
                        13.0,
                        FontWeight::W400,
                        crate::theme::rgba(161, 38, 38, 255),
                    ),
                ));
            }
        }
        Picker::New => {
            let name = new_project.preview.get();
            let destination = project_data.as_ref().map(|base| {
                if name.trim().is_empty() {
                    base.join("projects")
                } else {
                    managed_projects::preview_root(base, &name)
                        .unwrap_or_else(|_| base.join("projects"))
                }
            });
            let location = destination
                .as_ref()
                .map(|path| {
                    format!(
                        "{} {}",
                        if name.trim().is_empty() {
                            "Goes in"
                        } else {
                            "Creates"
                        },
                        path.display()
                    )
                })
                .unwrap_or_else(|| "No local profile directory".into());
            // NewProjectSummary (p-2 pb-0) wraps a 48px two-line row.
            rows.push(space(8.0));
            rows.push(row(
                48.0,
                source(
                    "palette-folder-git",
                    if name.trim().is_empty() {
                        "New project"
                    } else {
                        name.trim()
                    },
                    &location,
                    true,
                ),
            ));
            // CommandPaletteVirtualizedResults applies 8px at both list ends.
            rows.push(space(8.0));
            let existing = step.clone();
            let form = new_project.clone();
            let existing_row = Container::new()
                .padding(EdgeInsets::symmetric(8.0, 0.0))
                .child(
                    Container::new()
                        .height(48.0)
                        .padding(EdgeInsets::symmetric(8.0, 0.0))
                        .alignment(Alignment::CENTER_LEFT)
                        .decoration(
                            BoxDecoration::new()
                                .color(if new_existing_selected {
                                    new_highlight_color()
                                } else {
                                    Color::TRANSPARENT
                                })
                                .border_radius(BorderRadius::circular(4.0)),
                        )
                        .child(source(
                            "palette-folder-plus",
                            NEW_EXISTING,
                            NEW_EXISTING_DESCRIPTION,
                            true,
                        )),
                );
            rows.push(
                Widget::from(
                    ActionSurface::with_child(existing_row)
                        .label(NEW_EXISTING)
                        .size(Size::new(574.0, 48.0))
                        .hover_color(crate::theme::rgba(241, 241, 244, 255))
                        .enabled(!creating)
                        .on_press(move || {
                            if !creating && existing.get() == Picker::New {
                                form.open_sources(&existing);
                            }
                        }),
                )
                .semantics(
                    ExplicitSemantics::new(SemanticRole::Button)
                        .label(NEW_EXISTING)
                        .description(NEW_EXISTING_DESCRIPTION)
                        .state(SemanticState {
                            enabled: !creating,
                            focusable: !creating,
                            selected: !creating && new_existing_selected,
                            ..SemanticState::default()
                        })
                        .actions(if creating {
                            Vec::new()
                        } else {
                            vec![SemanticActionKind::Focus, SemanticActionKind::Activate]
                        }),
                ),
            );
            rows.push(space(8.0));
            if let Some(message) = error {
                rows.push(row(
                    30.0,
                    label(
                        &message,
                        13.0,
                        FontWeight::W400,
                        crate::theme::rgba(161, 38, 38, 255),
                    ),
                ));
            }
        }
        Picker::RemoteUrl => {
            // The reference no-results state is a 20px line with 40px
            // above and below. It does not mount the padded results list.
            rows.push(
                Container::new()
                    .height(100.0)
                    .alignment(Alignment::CENTER)
                    .child(
                        Text::new(if remote.github.get() {
                            "Enter a repository path and press Enter to continue."
                        } else {
                            "Enter a Git clone URL and press Enter to continue."
                        })
                        .style(
                            crate::typography::interface()
                                .font_size(14.0)
                                .line_height_absolute(20.0)
                                .color(muted_color()),
                        ),
                    )
                    .into(),
            );
            if let Some(error) = remote.error.get() {
                rows.push(row(
                    30.0,
                    label(
                        &error,
                        13.0,
                        FontWeight::W400,
                        crate::theme::rgba(161, 38, 38, 255),
                    ),
                ));
            }
        }
        Picker::CloneDestination => {
            rows.push(space(8.0));
            if let Some(candidate) = remote.candidate.get() {
                rows.push(folder_group_heading("Repository"));
                rows.push(row(
                    48.0,
                    source("palette-link", &candidate.input, &candidate.url, true),
                ));
                rows.push(space(6.0));
            }
            rows.push(folder_group_heading("Select where to clone"));
            let mut has_choices = false;
            if let Some(listing) = remote.browse.get() {
                let choices = remote
                    .browse_rows(&listing)
                    .into_iter()
                    .map(|(glyph, name, path)| remote.browse_action(glyph, &name, path, creating))
                    .collect::<Vec<_>>();
                if !choices.is_empty() {
                    has_choices = true;
                    rows.push(
                        Container::new()
                            .height((choices.len() as f32 * 32.0).min(160.0))
                            .child(
                                SingleChildScrollView::new(
                                    Column::new(choices)
                                        .main_axis_size(MainAxisSize::Min)
                                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                                )
                                .controller(remote.scroll.clone()),
                            )
                            .into(),
                    );
                }
            }
            rows.push(space(8.0));
            if let Some(message) = remote.browse_error.get() {
                rows.push(row(
                    30.0,
                    label(&message, 13.0, FontWeight::W400, muted_color()),
                ));
            }
            if !has_choices {
                rows.push(row(
                    48.0,
                    label(
                        "Choose a destination path and select Create & Clone.",
                        14.0,
                        FontWeight::W400,
                        muted_color(),
                    ),
                ));
            }
            if let Some(error) = error {
                rows.push(row(
                    30.0,
                    label(
                        &error,
                        13.0,
                        FontWeight::W400,
                        crate::theme::rgba(161, 38, 38, 255),
                    ),
                ));
            }
        }
        Picker::ThreadProjects => {
            rows.push(row(
                28.0,
                label("Projects", 12.0, FontWeight::W500, muted_color()),
            ));
            let matches = thread_projects.matching(&thread_projects.filter.get());
            if matches.is_empty() {
                rows.push(row(
                    48.0,
                    label("No projects found", 14.0, FontWeight::W400, muted_color()),
                ));
            } else {
                let options = matches
                    .into_iter()
                    .map(|project| {
                        let title = project.title();
                        let location = format!("{device} · {}", project.root.display());
                        let is_current = current_project == Some(project.root.as_path());
                        let title_with_status = if is_current {
                            format!("{title}  ·  Current")
                        } else {
                            title.clone()
                        };
                        let submit = submit.clone();
                        ActionSurface::with_child(row(
                            48.0,
                            source("palette-folder-git", &title_with_status, &location, true),
                        ))
                        .label(format!("New thread in {title}"))
                        .size(Size::new(574.0, 48.0))
                        .hover_color(crate::theme::rgba(241, 241, 244, 255))
                        .on_press(move || submit(ProjectRequest::StartThread(project.root.clone())))
                        .into()
                    })
                    .collect::<Vec<Widget>>();
                rows.push(
                    Container::new()
                        .height((options.len() as f32 * 48.0).min(240.0))
                        .child(SingleChildScrollView::new(
                            Column::new(options)
                                .cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .main_axis_size(MainAxisSize::Min),
                        ))
                        .into(),
                );
            }
            if let Some(message) = error {
                rows.push(row(
                    30.0,
                    label(
                        &message,
                        13.0,
                        FontWeight::W400,
                        crate::theme::rgba(161, 38, 38, 255),
                    ),
                ));
            }
        }
        Picker::Closed | Picker::Files => unreachable!(),
    }
    let footer = if current == Picker::Root {
        local_folder_footer(
            root.selected_index(&root_matches).is_some(),
            false,
            None,
            move || {
                close.set(Picker::Closed);
            },
        )
    } else if current == Picker::RemoteUrl {
        remote_url_footer(move || {
            close.set(Picker::Closed);
        })
    } else if matches!(current, Picker::Local | Picker::CloneDestination) {
        let show_select = if current == Picker::Local {
            local_browse.highlighted.get().is_some()
        } else {
            remote.highlighted.get().is_some()
        };
        let chooser = (current == Picker::Local).then(|| {
            let (submit, start) = (
                footer_submit,
                local_browse.listing.get().map(|listing| listing.directory),
            );
            Button::new(if cfg!(target_os = "macos") {
                "Open in Finder"
            } else {
                "Open in Files"
            })
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .height(24.0)
                    .padding(EdgeInsets::symmetric(8.0, 0.0)),
            )
            .on_click(move || submit(ProjectRequest::PickFolder(start.clone())))
            .into()
        });
        local_folder_footer(show_select, true, chooser, move || {
            close.set(Picker::Closed);
        })
    } else if current == Picker::New {
        let hint = |key, sentence| {
            Widget::from(
                Row::new(vec![
                    shortcut_key(key),
                    label(sentence, 14.0, FontWeight::W400, muted_color()),
                ])
                .main_axis_size(MainAxisSize::Min)
                .spacing(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            )
        };
        row(
            40.0,
            Row::new(vec![
                Row::new(vec![
                    shortcut_cap(icon("arrow-up", 12.0, muted_color())),
                    shortcut_cap(icon("arrow-down", 12.0, muted_color())),
                    label("Navigate", 14.0, FontWeight::W400, muted_color()),
                ])
                .main_axis_size(MainAxisSize::Min)
                .spacing(4.0)
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
                hint(
                    "Enter",
                    if new_existing_selected {
                        "Select"
                    } else {
                        "Create"
                    },
                ),
                hint("Backspace", "Back"),
                Button::with_child(
                    "Close",
                    Row::new(vec![
                        shortcut_key("Esc"),
                        label("Close", 14.0, FontWeight::W400, muted_color()),
                    ])
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .spacing(4.0)
                    .into(),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .height(30.0)
                        .padding(EdgeInsets::ZERO),
                )
                .enabled(!creating)
                .on_click(move || {
                    close.set(Picker::Closed);
                })
                .into(),
            ])
            .main_axis_size(MainAxisSize::Min)
            .spacing(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        )
    } else {
        row(
            40.0,
            short_action("Close", move || {
                close.set(Picker::Closed);
            }),
        )
    };
    if !matches!(
        current,
        Picker::Root | Picker::New | Picker::RemoteUrl | Picker::Local | Picker::CloneDestination
    ) {
        rows.push(space(16.0));
    }
    if !matches!(
        current,
        Picker::RemoteUrl | Picker::Local | Picker::CloneDestination
    ) {
        rows.push(Container::new().height(1.0).color(rule_color()).into());
    }
    rows.push(footer);

    let popup = Container::new()
        .width(576.0)
        .margin(EdgeInsets::only(0.0, 80.0, 0.0, 0.0))
        .decoration(
            BoxDecoration::new()
                .color(page_color())
                .border(Border::new(1.0, rule_color()))
                .box_shadow([BoxShadow::new(
                    Color::rgba(18, 18, 24, 79),
                    Offset::new(0.0, 18.0),
                    32.0,
                    0.0,
                )])
                .border_radius(BorderRadius::all(Radius::circular(16.0))),
        )
        .child(
            Column::new(rows)
                .main_axis_size(MainAxisSize::Min)
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
        );
    Stack::new(vec![
        workspace,
        BackdropFilter::new(
            GaussianBlur::uniform(4.0),
            GestureDetector::new(Container::new().color(Color::rgba(252, 252, 252, 84))).on_tap(
                move || {
                    if !creating {
                        forget.forget_search();
                        outside.set(Picker::Closed);
                    }
                },
            ),
        )
        .into(),
        GestureDetector::new(popup)
            .callbacks(GestureCallbacks {
                on_key: Some(Rc::new(move |event| {
                    let active_editor = match current {
                        Picker::Root => Some(&shortcut_root),
                        Picker::ThreadProjects => Some(&shortcut_thread_picker),
                        Picker::New => Some(&shortcut_edit.editor),
                        Picker::RemoteUrl => Some(&shortcut_url),
                        Picker::Sources => Some(&shortcut_sources),
                        Picker::Local => Some(&shortcut_local),
                        Picker::CloneDestination => Some(&shortcut_clone),
                        _ => None,
                    };
                    if creating
                        || !event.state.is_down()
                        || active_editor.is_some_and(|edit| {
                            edit.preedit().is_some() || edit.composing().is_some()
                        })
                    {
                        return false;
                    }
                    if event.code == Code::Escape {
                        forget_too.forget_search();
                        shortcut_step.set(Picker::Closed);
                        true
                    } else if event.code == Code::Backspace
                        && match current {
                            Picker::New => shortcut_edit.editor.text().is_empty(),
                            Picker::RemoteUrl => shortcut_url.text().is_empty(),
                            Picker::Local => shortcut_local.text().is_empty(),
                            Picker::CloneDestination => shortcut_clone.text().is_empty(),
                            Picker::ThreadProjects if return_to_root => {
                                shortcut_thread_picker.text().is_empty()
                            }
                            _ => false,
                        }
                    {
                        if return_to_root && matches!(current, Picker::New | Picker::ThreadProjects)
                        {
                            shortcut_step.set(Picker::Root);
                            shortcut_root_focus.request_focus();
                        } else {
                            forget_too.open_sources(&shortcut_step);
                        }
                        true
                    } else {
                        false
                    }
                })),
                ..GestureCallbacks::default()
            })
            .into(),
    ])
    .alignment(Alignment::TOP_CENTER)
    .into()
}

fn local_folder_footer(
    show_select: bool,
    show_back: bool,
    chooser: Option<Widget>,
    close: impl Fn() + 'static,
) -> Widget {
    let text = |value| {
        Text::new(value)
            .style(
                crate::typography::interface()
                    .font_size(14.0)
                    .line_height_absolute(20.0)
                    .font_weight(FontWeight::W500)
                    .color(muted_color()),
            )
            .into()
    };
    let group = |children: Vec<Widget>| {
        Row::new(children)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(4.0)
    };
    let key = |content: Widget| {
        Container::new()
            .height(20.0)
            .constraints(Constraints::new(20.0, f32::INFINITY, 20.0, 20.0))
            .padding(EdgeInsets::symmetric(4.0, 0.0))
            .alignment(Alignment::CENTER)
            .decoration(
                BoxDecoration::new()
                    .color(footer_key_color())
                    .border_radius(BorderRadius::circular(4.0)),
            )
            .child(content)
            .into()
    };
    let key_text = |value| {
        key(Text::new(value)
            .style(
                crate::typography::interface()
                    .font_size(12.0)
                    .font_weight(FontWeight::W500)
                    .color(footer_ink_color()),
            )
            .into())
    };
    let mut hints: Vec<Widget> = vec![
        group(vec![
            key(icon("arrow-up", 12.0, footer_ink_color())),
            key(icon("arrow-down", 12.0, footer_ink_color())),
            text("Navigate"),
        ])
        .into(),
    ];
    if show_select {
        hints.push(group(vec![key_text("Enter"), text("Select")]).into());
    }
    if show_back {
        hints.push(group(vec![key_text("Backspace"), text("Back")]).into());
    }
    hints.push(
        ActionSurface::with_child(group(vec![key_text("Esc"), text("Close")]))
            .label("Close")
            .on_press(close)
            .into(),
    );
    Container::new()
        .decoration(
            BoxDecoration::new()
                .color(footer_fill_color())
                .border_radius(BorderRadius::vertical(Radius::ZERO, Radius::circular(15.0))),
        )
        .child(
            Column::new(vec![
                Container::new()
                    .height(1.0)
                    .color(footer_rule_color())
                    .into(),
                row(
                    40.0,
                    Row::new({
                        if let Some(chooser) = chooser {
                            hints.extend([Spacer::new().into(), chooser]);
                        }
                        hints
                    })
                    .spacing(12.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
                ),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

/// CommandPaletteContent.tsx, ui/command.tsx and ui/kbd.tsx.
/// Only hint at keys Butler actually handles. Keep the existing pointer Close
/// action: the stock palette does not yet match T3's modal focus handling.
fn remote_url_footer(close: impl Fn() + 'static) -> Widget {
    let hint = |key: &'static str, title: &'static str| {
        let children: Vec<Widget> = vec![
            Container::new()
                .height(20.0)
                .constraints(Constraints::new(20.0, f32::INFINITY, 20.0, 20.0))
                .padding(EdgeInsets::symmetric(4.0, 0.0))
                .alignment(Alignment::CENTER)
                .decoration(
                    BoxDecoration::new()
                        .color(footer_key_color())
                        .border_radius(BorderRadius::all(Radius::circular(4.0))),
                )
                .child(
                    Text::new(key).style(
                        crate::typography::interface()
                            .font_size(12.0)
                            .line_height_absolute(16.0)
                            .font_weight(FontWeight::W500)
                            .color(footer_ink_color()),
                    ),
                )
                .into(),
            Text::new(title)
                .style(
                    crate::typography::interface()
                        .font_size(14.0)
                        .line_height_absolute(20.0)
                        .font_weight(FontWeight::W500)
                        .color(muted_color()),
                )
                .into(),
        ];
        Row::new(children)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(4.0)
    };
    let items: Vec<Widget> = vec![
        hint("Enter", "Continue").into(),
        hint("Backspace", "Back").into(),
        ActionSurface::with_child(hint("Esc", "Close"))
            .label("Close")
            .on_press(close)
            .into(),
    ];
    let items = Row::new(items)
        .main_axis_size(MainAxisSize::Min)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .spacing(12.0);
    Container::new()
        .decoration(
            BoxDecoration::new()
                .color(footer_fill_color())
                .border_radius(BorderRadius::vertical(Radius::ZERO, Radius::circular(15.0))),
        )
        .child(
            Column::new(vec![
                Container::new()
                    .height(1.0)
                    .color(footer_rule_color())
                    .into(),
                row(40.0, items),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}

fn source(icon_text: &str, title: &str, description: &str, ready: bool) -> Widget {
    let line = |text, size, ink| {
        Widget::from(
            Text::new(text)
                .style(crate::typography::interface().font_size(size).color(ink))
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis),
        )
    };
    let mut items = vec![
        if icon_text.starts_with("palette-") {
            icon(icon_text, 16.0, muted_color())
        } else {
            label(icon_text, 16.0, FontWeight::W400, muted_color())
        },
        SizedBox::new().width(8.0).into(),
        Expanded::new(
            Column::new(vec![
                line(title, 14.0, if ready { ink_color() } else { muted_color() }),
                line(description, 12.0, muted_color()),
            ])
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Start),
        )
        .into(),
    ];
    if title == "Add existing project" {
        items.push(icon("chevron-right", 16.0, muted_color()));
    }
    Row::new(items)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .into()
}

fn palette_submit(
    text: &str,
    accessible: &str,
    with_enter: bool,
    enabled: bool,
    click: impl Fn() + 'static,
) -> Widget {
    palette_submit_with_key(
        text,
        accessible,
        with_enter.then_some("Enter"),
        enabled,
        click,
    )
}

fn palette_submit_with_key(
    text: &str,
    accessible: &str,
    key: Option<&str>,
    enabled: bool,
    click: impl Fn() + 'static,
) -> Widget {
    let mut children = vec![label(text, 12.0, FontWeight::W500, ink_color())];
    if let Some(key) = key {
        children.push(shortcut_key(key));
    }
    Button::with_child(
        accessible,
        Row::new(children)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .spacing(4.0)
            .into(),
    )
    .style(
        ButtonStyle::new()
            .variant(ButtonVariant::Outline)
            .height(24.0)
            .padding(EdgeInsets::symmetric(7.0, 0.0)),
    )
    .enabled(enabled)
    .on_click(click)
    .into()
}

fn shortcut_key(text: &str) -> Widget {
    shortcut_cap(label(text, 12.0, FontWeight::W400, ink_color()))
}

fn shortcut_cap(child: Widget) -> Widget {
    Container::new()
        .height(20.0)
        .padding(EdgeInsets::symmetric(4.0, 0.0))
        .alignment(Alignment::CENTER)
        .decoration(
            BoxDecoration::new()
                .color(crate::theme::rgba(24, 24, 27, 18))
                .border_radius(BorderRadius::all(Radius::circular(4.0))),
        )
        .child(child)
        .into()
}

fn folder_group_heading(title: &str) -> Widget {
    row(
        28.0,
        Text::new(title).style(
            crate::typography::interface()
                .font_size(12.0)
                .line_height_absolute(16.0)
                .font_weight(FontWeight::W500)
                .color(muted_color()),
        ),
    )
}

fn row(height: f32, child: impl Into<Widget>) -> Widget {
    row_with_end_inset(height, 16.0, child)
}

fn row_with_end_inset(height: f32, end: f32, child: impl Into<Widget>) -> Widget {
    row_with_insets(height, 16.0, end, child)
}

fn row_with_insets(height: f32, start: f32, end: f32, child: impl Into<Widget>) -> Widget {
    Container::new()
        .height(height)
        .padding(EdgeInsets::from_ltrb(start, 0.0, end, 0.0))
        .alignment(Alignment::CENTER_LEFT)
        .child(child)
        .into()
}

fn short_action(text: &str, click: impl Fn() + 'static) -> Widget {
    Button::new(text)
        .style(
            ButtonStyle::new()
                .height(26.0)
                .background(page_color())
                .foreground(ink_color())
                .variant(ButtonVariant::Ghost)
                .text_style(crate::typography::interface().font_size(14.0)),
        )
        .on_click(click)
        .into()
}

fn browse_action(
    glyph: &str,
    name: &str,
    target: PathBuf,
    browse: LocalBrowse,
    path: TextEditingController,
    highlighted: bool,
) -> Widget {
    let content = row(
        BROWSE_ROW_HEIGHT,
        Row::new(vec![
            icon(glyph, 16.0, muted_color()),
            Expanded::new(
                Text::new(name)
                    .style(
                        crate::typography::interface()
                            .font_size(14.0)
                            .line_height_absolute(20.0)
                            .color(footer_ink_color()),
                    )
                    .max_lines(Some(1))
                    .overflow(TextOverflow::Ellipsis),
            )
            .into(),
        ])
        .spacing(8.0)
        .cross_axis_alignment(CrossAxisAlignment::Center),
    );
    ActionSurface::with_child(
        Container::new()
            .decoration(
                BoxDecoration::new()
                    .color(if highlighted {
                        new_highlight_color()
                    } else {
                        Color::TRANSPARENT
                    })
                    .border_radius(BorderRadius::circular(4.0)),
            )
            .child(content),
    )
    .size(Size::new(574.0, BROWSE_ROW_HEIGHT))
    .label(if glyph == "corner-left-up" {
        "Parent directory"
    } else {
        name
    })
    .hover_color(crate::theme::rgba(241, 241, 244, 255))
    .on_press(move || {
        browse.browse_to(&target, &path);
    })
    .into()
}
