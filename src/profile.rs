//! Profile-local, durable first-run completion. Missing data is not completion.
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const COMPLETED_V1: &[u8] = b"butler-onboarding-complete-v1\n";
const ADD_PROJECT_BASE_FILE: &str = "add-project-base-directory";
const CLONE_HOST_LAYOUT_FILE: &str = "clone-into-host-folders";
const PREFERRED_EDITOR_FILE: &str = "preferred-editor-v1";
const BASE_DIRECTORY_LIMIT: usize = 128 * 1024;
const RIGHT_PANELS_FILE: &str = "right-panels-v1.json";
const RIGHT_PANELS_LIMIT: u64 = 1024 * 1024;
const TERMINAL_DRAWER_HEIGHTS_FILE: &str = "terminal-drawer-heights-v1.json";
const TERMINAL_DRAWER_HEIGHTS_LIMIT: u64 = 256 * 1024;
const DIFF_SELECTIONS_FILE: &str = "diff-selections-v1.json";
const DIFF_SELECTIONS_LIMIT: u64 = 1024 * 1024;
const KEYBINDING_CONFIG_FILE: &str = "keybindings.json";
// Larger than a full valid config; leave room for retained opaque values.
const KEYBINDING_CONFIG_LIMIT: u64 = 4 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn valid_drawer_height(height: f32) -> bool {
    height.is_finite() && height > 0.0 && height <= 20_000.0
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    directory: PathBuf,
}

#[derive(Debug, Eq, PartialEq)]
pub enum KeybindingConfigIssue {
    Malformed(String),
    UnrecognizedEntry(usize),
}

#[derive(Debug)]
pub struct KeybindingSnapshot {
    pub rules: Vec<crate::keybindings::Rule>,
    pub issues: Vec<KeybindingConfigIssue>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FilePaneWidth {
    pub root: PathBuf,
    pub thread: Option<uuid::Uuid>,
    pub width: f32,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FilePaneWidths {
    pub explorer: Option<f32>,
    pub panels: Vec<FilePaneWidth>,
}

impl FilePaneWidths {
    const MAX_SCOPES: usize = 128;
    const STORAGE_LIMIT: usize = 256 * 1024;

    fn valid_width(width: f32) -> bool {
        width.is_finite() && (1.0..=20_000.0).contains(&width)
    }

    fn valid(&self) -> bool {
        self.explorer.is_none_or(Self::valid_width)
            && self.panels.len() <= Self::MAX_SCOPES
            && self
                .panels
                .iter()
                .all(|row| row.root.is_absolute() && Self::valid_width(row.width))
    }

    pub fn get_panel(&self, root: &Path, thread: Option<uuid::Uuid>) -> Option<f32> {
        self.panels
            .iter()
            .rev()
            .find(|row| row.root == root && row.thread == thread)
            .map(|row| row.width)
    }

    pub fn set_panel(&mut self, root: PathBuf, thread: Option<uuid::Uuid>, width: f32) {
        if !root.is_absolute() || !Self::valid_width(width) {
            return;
        }
        self.panels
            .retain(|row| row.root != root || row.thread != thread);
        self.panels.push(FilePaneWidth {
            root,
            thread,
            width,
        });
        if self.panels.len() > Self::MAX_SCOPES {
            self.panels.drain(..(self.panels.len() - Self::MAX_SCOPES));
        }
    }
}

/// Durable local right-panel state. Do not store file bytes, a pending
/// reveal line, find state, focus, current pointer state, or secret data.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SavedRightSurface {
    File { path: PathBuf },
    Folder { path: PathBuf, trail: PathBuf },
    Diff,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedRightPanel {
    pub root: PathBuf,
    pub thread: uuid::Uuid,
    pub surfaces: Vec<SavedRightSurface>,
    pub active: Option<usize>,
    pub hidden: bool,
    pub maximized: bool,
    #[serde(default)]
    pub launcher_open: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedRightPanels {
    panels: Vec<SavedRightPanel>,
}

impl SavedRightPanel {
    const MAX_SURFACES: usize = 128;

    fn valid(&self) -> bool {
        if !self.root.is_absolute()
            || !self
                .root
                .to_str()
                .is_some_and(|root| root.len() <= 4096 && !root.contains('\0'))
            || self.surfaces.len() > Self::MAX_SURFACES
            || self
                .active
                .is_some_and(|active| active >= self.surfaces.len())
            || self.launcher_open && (self.hidden || !self.surfaces.is_empty())
            || self.maximized && (self.hidden || self.active.is_none() && !self.launcher_open)
        {
            return false;
        }
        let mut paths = std::collections::BTreeSet::new();
        let mut diff = false;
        self.surfaces.iter().all(|surface| match surface {
            SavedRightSurface::File { path } => valid_tree_relative(path) && paths.insert(path),
            SavedRightSurface::Folder { path, trail } => {
                (path.as_os_str().is_empty() || valid_tree_relative(path))
                    && (trail.as_os_str().is_empty() || valid_tree_relative(trail))
                    && trail.starts_with(path)
                    && paths.insert(path)
            }
            SavedRightSurface::Diff => !std::mem::replace(&mut diff, true),
        })
    }
}

impl SavedRightPanels {
    const MAX_SCOPES: usize = 128;

    fn valid(&self) -> bool {
        let mut scopes = std::collections::BTreeSet::new();
        self.panels.len() <= Self::MAX_SCOPES
            && self
                .panels
                .iter()
                .all(|panel| panel.valid() && scopes.insert((&panel.root, panel.thread)))
    }

    pub fn get(&self, root: &Path, thread: uuid::Uuid) -> Option<&SavedRightPanel> {
        self.panels
            .iter()
            .find(|panel| panel.root == root && panel.thread == thread)
    }

    /// Returns whether the durable view changed. An empty default view
    /// removes the entry while an explicitly hidden view remains saved.
    pub fn set(&mut self, panel: SavedRightPanel) -> io::Result<bool> {
        if !panel.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid right panel.",
            ));
        }
        let previous = self.get(&panel.root, panel.thread);
        let empty = panel.surfaces.is_empty() && !panel.hidden && !panel.launcher_open;
        if previous == Some(&panel) || previous.is_none() && empty {
            return Ok(false);
        }
        self.panels
            .retain(|prior| prior.root != panel.root || prior.thread != panel.thread);
        if !empty {
            self.panels.push(panel);
            if self.panels.len() > Self::MAX_SCOPES {
                self.panels.remove(0);
            }
        }
        Ok(true)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileTreeExpansion {
    root: PathBuf,
    open: Vec<PathBuf>,
}

const FILE_TREE_PREFS: &str = "file-tree-expansion.json";
const FILE_TREE_LIMIT: usize = 256 * 1024;
const FILE_TREE_ROOT_LIMIT: usize = 64;
const FILE_TREE_FOLDER_LIMIT: usize = 256;

fn valid_tree_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .to_str()
            .is_some_and(|p| p.len() <= 4096 && !p.contains('\0'))
        && path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(name) if name != ".git"))
}

fn valid_base_directory(value: &str) -> bool {
    value.len() <= BASE_DIRECTORY_LIMIT && !value.contains(['\0', '\r', '\n'])
}

impl Profile {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    fn marker(&self) -> PathBuf {
        self.directory.join("onboarding")
    }

    pub fn provider_name(&self, provider: Provider) -> io::Result<String> {
        let file = match File::open(self.directory.join(provider.filename())) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(provider.label().into()),
            Err(e) => return Err(e),
        };
        let mut name = String::new();
        file.take(257).read_to_string(&mut name)?;
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid stored provider name.",
            ));
        }
        Ok(name)
    }

    pub fn save_provider_name(&self, provider: Provider, name: &str) -> io::Result<String> {
        let name = name.trim();
        if name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use at most 64 characters on one line.",
            ));
        }
        let name = if name.is_empty() {
            provider.label()
        } else {
            name
        };
        self.write_setting(provider.filename(), name.as_bytes())?;
        Ok(name.into())
    }

    pub fn provider_enabled(&self, provider: Provider) -> io::Result<bool> {
        let file = match File::open(self.directory.join(provider.enabled_filename())) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(provider.enabled_by_default());
            }
            Err(e) => return Err(e),
        };
        let mut data = Vec::new();
        file.take(2).read_to_end(&mut data)?;
        match data.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid provider enablement.",
            )),
        }
    }

    pub fn save_provider_enabled(&self, provider: Provider, enabled: bool) -> io::Result<()> {
        self.write_setting(
            provider.enabled_filename(),
            if enabled { b"1" } else { b"0" },
        )
    }

    /// Where Butler keeps its own files.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn settings(&self) -> io::Result<crate::settings::Settings> {
        crate::settings::load(&self.directory)
    }

    /// Change settings against what is on disk, so another Butler window's
    /// edits to other fields survive.
    pub fn update_settings(
        &self,
        change: impl FnOnce(&mut crate::settings::Settings),
    ) -> io::Result<crate::settings::Settings> {
        let mut settings = self.settings()?;
        let before = settings.clone();
        change(&mut settings);
        if settings != before {
            let data = serde_json::to_vec_pretty(&settings).map_err(io::Error::other)?;
            self.write_setting(crate::settings::FILE, &data)?;
        }
        Ok(settings)
    }

    /// T3 remembers only the editor identifier, not an executable or path.
    /// Whether the preferred editor is still installed is decided by the
    /// separate local host inventory.
    pub fn preferred_editor(&self) -> io::Result<Option<crate::editor_launch::Editor>> {
        use crate::editor_launch::EDITORS;
        let path = self.directory.join(PREFERRED_EDITOR_FILE);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !metadata.is_file() || metadata.len() > 64 {
            return Ok(None);
        }
        let mut raw = Vec::new();
        File::open(path)?.take(65).read_to_end(&mut raw)?;
        Ok(EDITORS
            .iter()
            .copied()
            .find(|editor| editor.id.as_bytes() == raw))
    }

    pub fn set_preferred_editor(&self, id: &str) -> io::Result<()> {
        if !crate::editor_launch::EDITORS
            .iter()
            .any(|editor| editor.id == id)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Unknown editor.",
            ));
        }
        self.write_setting(PREFERRED_EDITOR_FILE, id.as_bytes())
    }

    pub fn add_project_base_directory(&self) -> io::Result<String> {
        let file = match File::open(self.directory.join(ADD_PROJECT_BASE_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
            Err(error) => return Err(error),
        };
        let mut value = String::new();
        file.take(BASE_DIRECTORY_LIMIT as u64 + 1)
            .read_to_string(&mut value)?;
        if !valid_base_directory(&value) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid stored project base directory.",
            ));
        }
        Ok(value)
    }

    pub fn save_add_project_base_directory(&self, value: &str) -> io::Result<String> {
        let value = value.trim();
        if !valid_base_directory(value) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Enter a single directory path.",
            ));
        }
        self.write_setting(ADD_PROJECT_BASE_FILE, value.as_bytes())?;
        Ok(value.to_owned())
    }

    pub fn clone_into_host_folders(&self) -> io::Result<bool> {
        let file = match File::open(self.directory.join(CLONE_HOST_LAYOUT_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut value = Vec::new();
        file.take(2).read_to_end(&mut value)?;
        match value.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid stored clone layout.",
            )),
        }
    }

    pub fn save_clone_into_host_folders(&self, enabled: bool) -> io::Result<()> {
        self.write_setting(CLONE_HOST_LAYOUT_FILE, if enabled { b"1" } else { b"0" })
    }

    pub fn confirm_terminal_close(&self) -> io::Result<bool> {
        let file = match File::open(self.directory.join("confirm-terminal-close")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error),
        };
        let mut value = Vec::new();
        file.take(2).read_to_end(&mut value)?;
        match value.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid terminal confirmation preference.",
            )),
        }
    }

    pub fn save_confirm_terminal_close(&self, enabled: bool) -> io::Result<()> {
        self.write_setting("confirm-terminal-close", if enabled { b"1" } else { b"0" })
    }

    pub fn sidebar_open(&self) -> io::Result<bool> {
        let file = match File::open(self.directory.join("workspace-sidebar-open")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error),
        };
        let mut value = Vec::new();
        file.take(2).read_to_end(&mut value)?;
        match value.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid saved sidebar state.",
            )),
        }
    }

    pub fn save_sidebar_open(&self, open: bool) -> io::Result<()> {
        self.write_setting("workspace-sidebar-open", if open { b"1" } else { b"0" })
    }

    pub fn file_explorer_open(&self) -> io::Result<bool> {
        let file = match File::open(self.directory.join("file-explorer-open")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error),
        };
        let mut value = Vec::new();
        file.take(2).read_to_end(&mut value)?;
        match value.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid saved file explorer state.",
            )),
        }
    }

    pub fn save_file_explorer_open(&self, open: bool) -> io::Result<()> {
        self.write_setting("file-explorer-open", if open { b"1" } else { b"0" })
    }

    pub fn rendered_file_markdown(&self) -> io::Result<bool> {
        let file = match File::open(self.directory.join("rendered-file-markdown")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut value = Vec::new();
        file.take(2).read_to_end(&mut value)?;
        match value.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid Markdown preview preference.",
            )),
        }
    }

    pub fn save_rendered_file_markdown(&self, rendered: bool) -> io::Result<()> {
        self.write_setting("rendered-file-markdown", if rendered { b"1" } else { b"0" })
    }

    fn diff_display_flag(&self, key: &str) -> io::Result<bool> {
        let file = match File::open(self.directory.join(key)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(2).read_to_end(&mut bytes)?;
        match bytes.as_slice() {
            b"0" => Ok(false),
            b"1" => Ok(true),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid Changes display setting.",
            )),
        }
    }

    pub fn diff_file_tree_open(&self) -> io::Result<bool> {
        self.diff_display_flag("diff-file-tree-open")
    }

    pub fn save_diff_file_tree_open(&self, open: bool) -> io::Result<()> {
        self.write_setting("diff-file-tree-open", if open { b"1" } else { b"0" })
    }

    pub fn diff_hide_test_files(&self) -> io::Result<bool> {
        self.diff_display_flag("diff-hide-test-files")
    }

    pub fn save_diff_hide_test_files(&self, hide: bool) -> io::Result<()> {
        self.write_setting("diff-hide-test-files", if hide { b"1" } else { b"0" })
    }

    /// Independent of the preview explorer, as in t3code:diff-file-tree-width.
    pub fn diff_file_tree_width(&self) -> io::Result<Option<f32>> {
        let file = match File::open(self.directory.join("diff-file-tree-width")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(33).read_to_end(&mut data)?;
        let value = (data.len() <= 32)
            .then(|| std::str::from_utf8(&data).ok())
            .flatten()
            .and_then(|text| text.parse::<f32>().ok())
            .filter(|value| (160.0..=560.0).contains(value));
        value.map(Some).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid Changes Files width.")
        })
    }

    pub fn save_diff_file_tree_width(&self, width: f32) -> io::Result<()> {
        if !(160.0..=560.0).contains(&width) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid Changes Files width.",
            ));
        }
        self.write_setting("diff-file-tree-width", width.to_string().as_bytes())
    }

    /// The layout that an older Butler kept in a file of its own. Reading it
    /// retires the file.
    pub fn take_diff_layout(&self) -> io::Result<Option<crate::review_patch::DiffLayout>> {
        let path = self.directory.join("diff-layout");
        let saved = match fs::read(&path) {
            Ok(saved) => saved,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        fs::remove_file(path)?;
        Ok((saved == b"split").then_some(crate::review_patch::DiffLayout::Split))
    }

    pub fn terminal_drawer_heights(&self) -> io::Result<BTreeMap<uuid::Uuid, f32>> {
        let file = match File::open(self.directory.join(TERMINAL_DRAWER_HEIGHTS_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(TERMINAL_DRAWER_HEIGHTS_LIMIT + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 <= TERMINAL_DRAWER_HEIGHTS_LIMIT
            && let Ok(heights) = serde_json::from_slice::<BTreeMap<uuid::Uuid, f32>>(&data)
            && heights.values().all(|h| valid_drawer_height(*h))
        {
            return Ok(heights);
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid terminal drawer heights.",
        ))
    }

    pub fn save_terminal_drawer_heights(
        &self,
        heights: &BTreeMap<uuid::Uuid, f32>,
    ) -> io::Result<()> {
        if !heights.values().all(|h| valid_drawer_height(*h)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid terminal drawer height.",
            ));
        }
        let data = serde_json::to_vec(heights)?;
        if data.len() as u64 > TERMINAL_DRAWER_HEIGHTS_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Terminal drawer storage limit exceeded.",
            ));
        }
        self.write_setting(TERMINAL_DRAWER_HEIGHTS_FILE, &data)
    }

    pub fn saved_right_panels(&self) -> io::Result<SavedRightPanels> {
        let file = match File::open(self.directory.join(RIGHT_PANELS_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(RIGHT_PANELS_LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 <= RIGHT_PANELS_LIMIT
            && let Ok(panels) = serde_json::from_slice::<SavedRightPanels>(&data)
            && panels.valid()
        {
            return Ok(panels);
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid saved right panels.",
        ))
    }

    pub fn save_right_panels(&self, panels: &SavedRightPanels) -> io::Result<()> {
        if !panels.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid right panels.",
            ));
        }
        let data = serde_json::to_vec(panels)?;
        if data.len() as u64 > RIGHT_PANELS_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Right panel storage limit exceeded.",
            ));
        }
        self.write_setting(RIGHT_PANELS_FILE, &data)
    }

    pub fn diff_selections(&self) -> io::Result<crate::diff_selection::DiffSelections> {
        let file = match File::open(self.directory.join(DIFF_SELECTIONS_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(DIFF_SELECTIONS_LIMIT + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > DIFF_SELECTIONS_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Diff selections exceed the storage limit.",
            ));
        }
        serde_json::from_slice(&data)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn save_diff_selections(
        &self,
        state: &crate::diff_selection::DiffSelections,
    ) -> io::Result<()> {
        let data = serde_json::to_vec(state)?;
        if data.len() as u64 > DIFF_SELECTIONS_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Diff selections exceed the storage limit.",
            ));
        }
        self.write_setting(DIFF_SELECTIONS_FILE, &data)
    }

    pub fn file_pane_widths(&self) -> io::Result<FilePaneWidths> {
        let file = match File::open(self.directory.join("file-pane-widths.json")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(FilePaneWidths::default());
            }
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(FilePaneWidths::STORAGE_LIMIT as u64 + 1)
            .read_to_end(&mut data)?;
        let widths = if data.len() <= FilePaneWidths::STORAGE_LIMIT {
            serde_json::from_slice::<FilePaneWidths>(&data)
                .ok()
                .filter(FilePaneWidths::valid)
        } else {
            None
        };
        widths
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid file pane widths."))
    }

    pub fn save_file_pane_widths(&self, values: &FilePaneWidths) -> io::Result<()> {
        if !values.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid file pane widths.",
            ));
        }
        let data = serde_json::to_vec(values)?;
        if data.len() > FilePaneWidths::STORAGE_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "File pane widths exceed the storage limit.",
            ));
        }
        self.write_setting("file-pane-widths.json", &data)
    }

    fn file_tree_state(&self) -> io::Result<Vec<FileTreeExpansion>> {
        let file = match File::open(self.directory.join(FILE_TREE_PREFS)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(FILE_TREE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        let state = if bytes.len() <= FILE_TREE_LIMIT {
            serde_json::from_slice::<Vec<FileTreeExpansion>>(&bytes)
                .ok()
                .filter(|rows| {
                    rows.len() <= FILE_TREE_ROOT_LIMIT
                        && rows.iter().all(|row| {
                            row.root.is_absolute()
                                && row.open.len() <= FILE_TREE_FOLDER_LIMIT
                                && row.open.iter().all(|path| valid_tree_relative(path))
                        })
                })
        } else {
            None
        };
        state.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid saved file tree state.")
        })
    }

    pub fn expanded_file_tree_folders(&self, root: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(self
            .file_tree_state()?
            .into_iter()
            .find(|row| row.root == root)
            .map_or_else(Vec::new, |row| row.open))
    }

    pub fn save_expanded_file_tree_folders(
        &self,
        root: &Path,
        mut open: Vec<PathBuf>,
    ) -> io::Result<()> {
        if !root.is_absolute() || open.iter().any(|p| !valid_tree_relative(p)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid file tree folder path.",
            ));
        }
        open.sort();
        open.dedup();
        open.truncate(FILE_TREE_FOLDER_LIMIT);
        let mut state = self.file_tree_state()?;
        state.retain(|row| row.root != root);
        if !open.is_empty() {
            state.push(FileTreeExpansion {
                root: root.to_owned(),
                open,
            });
        }
        if state.len() > FILE_TREE_ROOT_LIMIT {
            state.drain(..state.len() - FILE_TREE_ROOT_LIMIT);
        }
        let data = serde_json::to_vec(&state)?;
        if data.len() > FILE_TREE_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "File tree state exceeds its storage limit.",
            ));
        }
        self.write_setting(FILE_TREE_PREFS, &data)
    }

    pub fn keybinding_config_path(&self) -> PathBuf {
        self.directory.join(KEYBINDING_CONFIG_FILE)
    }

    /// Returns only the known, existing profile-owned file for a local
    /// editor action. A directory or symlink is not the registered file.
    pub fn existing_keybinding_editor_target(&self) -> io::Result<(PathBuf, PathBuf)> {
        let profile = fs::canonicalize(&self.directory)?;
        let target = profile.join(KEYBINDING_CONFIG_FILE);
        let metadata = fs::symlink_metadata(&target)?;
        if !metadata.is_file() || fs::canonicalize(&target)? != target {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The keybindings file is not a regular file in this profile.",
            ));
        }
        Ok((profile, target))
    }

    /// Materialize factory rules only when an explicitly requested local
    /// editor needs a missing file. Existing bytes are never changed.
    pub fn prepare_keybinding_editor_target(&self) -> io::Result<(PathBuf, PathBuf)> {
        use crate::{
            keybinding_config::Entry,
            keybindings::{When, defaults},
        };
        match self.existing_keybinding_editor_target() {
            Ok(target) => return Ok(target),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let entries: Vec<_> = defaults()
            .into_iter()
            .map(|rule| Entry {
                command: rule.command,
                key: rule.shortcut.input(),
                when: rule.when.as_ref().map(When::input_expression),
            })
            .collect();
        let mut bytes = serde_json::to_vec_pretty(&entries)?;
        bytes.push(b'\n');
        // Publish a complete file under an exclusive name. If an editor or
        // concurrent settings save wins, keep their content unchanged.
        let (temporary, mut file) = self.create_pending_file("keybindings")?;
        let target = self.keybinding_config_path();
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            match fs::hard_link(&temporary, &target) {
                Ok(()) => sync_directory(&self.directory)?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
            self.existing_keybinding_editor_target()
        })();
        let _ = fs::remove_file(temporary);
        result
    }

    /// Reads the profile's local keybinding file. Missing means no custom
    /// rules. A malformed document is an error (the read side may surface the
    /// error alongside the defaults; the write side must not overwrite it).
    pub fn keybinding_config(
        &self,
        known: &impl Fn(&str) -> bool,
    ) -> io::Result<crate::keybinding_config::Document> {
        use crate::keybinding_config::Document;
        let file = match File::open(self.keybinding_config_path()) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Document::from_array(Vec::new(), known));
            }
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(KEYBINDING_CONFIG_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > KEYBINDING_CONFIG_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Keybindings configuration exceeds the size limit.",
            ));
        }
        let raw = std::str::from_utf8(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Document::parse(raw, known)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    /// Runtime reload rejects invalid entries individually and falls back to
    /// the pinned defaults if the JSON document is malformed. An I/O error
    /// remains distinct from a syntactically malformed document.
    pub fn keybinding_snapshot(
        &self,
        defaults: &[crate::keybindings::Rule],
        known: &impl Fn(&str) -> bool,
    ) -> io::Result<KeybindingSnapshot> {
        use crate::keybindings::merge;
        match self.keybinding_config(known) {
            Ok(document) => {
                let custom = document.custom_rules().cloned().collect::<Vec<_>>();
                Ok(KeybindingSnapshot {
                    rules: merge(defaults, &custom),
                    issues: document
                        .unrecognized_indices()
                        .map(KeybindingConfigIssue::UnrecognizedEntry)
                        .collect(),
                })
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Ok(KeybindingSnapshot {
                rules: merge(defaults, &[]),
                issues: vec![KeybindingConfigIssue::Malformed(error.to_string())],
            }),
            Err(error) => Err(error),
        }
    }

    /// Internal local-environment persistence port. Authorization still
    /// belongs to the caller, before invoking any mutation on a live profile.
    pub fn edit_keybinding_config<T>(
        &self,
        known: &impl Fn(&str) -> bool,
        edit: impl FnOnce(&mut crate::keybinding_config::Document) -> io::Result<T>,
    ) -> io::Result<T> {
        fs::create_dir_all(&self.directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.directory.join(".keybindings.lock"))?;
        lock.lock()?;
        let mut document = self.keybinding_config(known)?;
        let response = edit(&mut document)?;
        let mut out = serde_json::to_vec_pretty(&document.into_array()?)?;
        out.push(b'\n');
        if out.len() as u64 > KEYBINDING_CONFIG_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Keybindings configuration exceeds the size limit.",
            ));
        }
        self.write_setting(KEYBINDING_CONFIG_FILE, &out)?;
        Ok(response)
    }

    fn write_setting(&self, filename: &str, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let (path, mut file) = self.create_pending_file("setting")?;
        let result = (|| {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&path, self.directory.join(filename))?;
            sync_directory(&self.directory)
        })();
        let _ = fs::remove_file(path);
        result
    }

    pub fn onboarding_completed(&self) -> io::Result<bool> {
        let file = match File::open(self.marker()) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let mut data = Vec::new();
        file.take(COMPLETED_V1.len() as u64 + 1)
            .read_to_end(&mut data)?;
        if data == COMPLETED_V1 {
            Ok(true)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unsupported or corrupt onboarding marker",
            ))
        }
    }

    pub fn complete_onboarding(&self) -> io::Result<()> {
        if self.onboarding_completed()? {
            return Ok(());
        }
        fs::create_dir_all(&self.directory)?;
        let (path, mut file) = self.create_pending_file("onboarding")?;
        let result = (|| {
            file.write_all(COMPLETED_V1)?;
            file.sync_all()?;
            drop(file);
            // A concurrent application window may already have completed setup.
            if let Err(error) = fs::rename(&path, self.marker())
                && !self.onboarding_completed().unwrap_or(false)
            {
                return Err(error);
            }
            sync_directory(&self.directory)
        })();
        let _ = fs::remove_file(path);
        result
    }

    fn create_pending_file(&self, kind: &str) -> io::Result<(PathBuf, File)> {
        loop {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = self
                .directory
                .join(format!(".{kind}-{}-{sequence}", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((path, file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

#[derive(
    Clone, Copy, Debug, serde::Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Codex,
    Claude,
    Cursor,
    Grok,
    OpenCode,
    Kiro,
}

impl Provider {
    pub const COUNT: usize = 6;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Codex,
        Self::Claude,
        Self::Cursor,
        Self::Grok,
        Self::OpenCode,
        Self::Kiro,
    ];

    /// Agents that Butler talks to over the Agent Client Protocol.
    pub fn speaks_acp(self) -> bool {
        !matches!(self, Self::Codex | Self::Claude)
    }

    pub fn enabled_by_default(self) -> bool {
        !self.speaks_acp()
    }

    fn enabled_filename(self) -> &'static str {
        match self {
            Self::Codex => "provider-enabled-codex",
            Self::Claude => "provider-enabled-claude",
            Self::Cursor => "provider-enabled-cursor",
            Self::Grok => "provider-enabled-grok",
            Self::OpenCode => "provider-enabled-opencode",
            Self::Kiro => "provider-enabled-kiro",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Cursor => "Cursor",
            Self::Grok => "Grok",
            Self::OpenCode => "OpenCode",
            Self::Kiro => "Kiro",
        }
    }

    fn filename(self) -> &'static str {
        match self {
            Self::Codex => "provider-name-codex",
            Self::Claude => "provider-name-claude",
            Self::Cursor => "provider-name-cursor",
            Self::Grok => "provider-name-grok",
            Self::OpenCode => "provider-name-opencode",
            Self::Kiro => "provider-name-kiro",
        }
    }
}

#[cfg(unix)]
fn sync_directory(directory: &Path) -> io::Result<()> {
    File::open(directory)?.sync_all()
}

#[cfg(not(unix))]
fn sync_directory(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;

    struct TestRoot(PathBuf);

    impl TestRoot {
        fn create() -> Self {
            loop {
                let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().real_path().unwrap().join(format!(
                    "butler-profile-test-{}-{sequence}",
                    std::process::id()
                ));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("cannot create test profile: {error}"),
                }
            }
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn local_right_panels_restore_independent_order_without_preview_state() {
        use SavedRightSurface::{Diff, File, Folder};
        let root = TestRoot::create();
        let profile = Profile::new(&root.0);
        let a = uuid::Uuid::new_v4();
        let b = uuid::Uuid::new_v4();
        let project = root.0.join("workspace");
        let first = SavedRightPanel {
            root: project.clone(),
            thread: a,
            surfaces: vec![
                File {
                    path: "src/project-note.txt".into(),
                },
                Diff,
                Folder {
                    path: "src".into(),
                    trail: "src/project-note.txt".into(),
                },
            ],
            active: Some(1),
            hidden: false,
            maximized: true,
            launcher_open: false,
        };
        let other = SavedRightPanel {
            root: project.clone(),
            thread: b,
            surfaces: vec![],
            active: None,
            hidden: true,
            maximized: false,
            launcher_open: false,
        };
        let mut state = profile.saved_right_panels().unwrap();
        assert!(state.set(first.clone()).unwrap());
        assert!(state.set(other.clone()).unwrap());
        assert!(!state.set(first.clone()).unwrap());
        profile.save_right_panels(&state).unwrap();
        let reopened = Profile::new(&root.0).saved_right_panels().unwrap();
        assert_eq!(reopened.get(&project, a), Some(&first));
        assert_eq!(reopened.get(&project, b), Some(&other));
        assert!(reopened.get(&project.join("another"), a).is_none());
        // Profiles written before empty-launcher persistence stay readable.
        let mut old = serde_json::to_value(&state).unwrap();
        for row in old["panels"].as_array_mut().unwrap() {
            row.as_object_mut().unwrap().remove("launcher_open");
        }
        fs::write(
            root.0.join(RIGHT_PANELS_FILE),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        assert_eq!(profile.saved_right_panels().unwrap(), state);
    }

    #[test]
    fn terminal_drawer_height_storage_is_bounded_and_valid() {
        let root = TestRoot::create();
        let profile = Profile::new(&root.0);
        let north = uuid::Uuid::new_v4();
        let south = uuid::Uuid::new_v4();
        let heights = BTreeMap::from([(north, 380.0), (south, 195.0)]);
        assert!(profile.terminal_drawer_heights().unwrap().is_empty());
        profile.save_terminal_drawer_heights(&heights).unwrap();
        assert_eq!(
            Profile::new(&root.0).terminal_drawer_heights().unwrap(),
            heights
        );
        assert_eq!(
            profile
                .save_terminal_drawer_heights(&BTreeMap::from([(north, f32::NAN)]))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(profile.terminal_drawer_heights().unwrap(), heights);
        fs::write(
            root.0.join(TERMINAL_DRAWER_HEIGHTS_FILE),
            vec![b' '; TERMINAL_DRAWER_HEIGHTS_LIMIT as usize + 1],
        )
        .unwrap();
        assert_eq!(
            profile.terminal_drawer_heights().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn local_right_panel_storage_rejects_escaping_paths_and_invalid_state() {
        let root = TestRoot::create();
        let profile = Profile::new(&root.0);
        let mut panel = SavedRightPanel {
            root: root.0.join("workspace"),
            thread: uuid::Uuid::new_v4(),
            surfaces: vec![SavedRightSurface::Diff],
            active: Some(0),
            hidden: false,
            maximized: false,
            launcher_open: false,
        };
        let mut state = profile.saved_right_panels().unwrap();
        state.set(panel.clone()).unwrap();
        for path in [
            "../private.txt",
            ".git/config",
            "src/../../private.txt",
            "nul\0.txt",
            "",
        ] {
            panel
                .surfaces
                .push(SavedRightSurface::File { path: path.into() });
            assert_eq!(
                state.set(panel.clone()).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            panel.surfaces.pop();
        }
        panel.surfaces.push(SavedRightSurface::Diff);
        assert_eq!(
            state.set(panel.clone()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        panel.surfaces.pop();
        panel.active = Some(1);
        assert_eq!(
            state.set(panel.clone()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        panel.active = Some(0);
        panel.hidden = true;
        panel.maximized = true;
        let corrupt = SavedRightPanels {
            panels: vec![panel],
        };
        let bytes = serde_json::to_vec(&corrupt).unwrap();
        let path = root.0.join(RIGHT_PANELS_FILE);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            profile.saved_right_panels().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn malformed_keybinding_config_refuses_edits_without_changing_bytes() {
        let root = TestRoot::create();
        let profile = Profile::new(root.0.clone());
        let path = root.0.join(KEYBINDING_CONFIG_FILE);
        let known = |command: &str| command == "chat.find";
        assert_eq!(
            profile
                .keybinding_config(&known)
                .unwrap()
                .custom_rules()
                .count(),
            0
        );
        for invalid in [b"not json".as_slice(), b"{}", b"[\xff]", b"null"] {
            fs::write(&path, invalid).unwrap();
            let result = profile.edit_keybinding_config(&known, |_| -> io::Result<()> {
                panic!("the edit must not run")
            });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(fs::read(&path).unwrap(), invalid);
            let default = crate::keybindings::Rule::compile("chat.find", "mod+f", None).unwrap();
            let snapshot = profile
                .keybinding_snapshot(std::slice::from_ref(&default), &known)
                .unwrap();
            assert_eq!(snapshot.rules, [default]);
            assert!(matches!(
                snapshot.issues.as_slice(),
                [KeybindingConfigIssue::Malformed(_)]
            ));
        }
    }

    #[test]
    fn keybinding_config_keeps_json_strings_and_serializes_simultaneous_edits() {
        use crate::keybinding_config::Entry;
        use std::{sync::Barrier, thread};

        let root = TestRoot::create();
        let profile = Profile::new(root.0.clone());
        let path = root.0.join(KEYBINDING_CONFIG_FILE);
        let known = |command: &str| command == "chat.find";
        fs::write(
            &path,
            r#"[
                // Human notes and trailing commas are accepted.
                {"command":"chat.find","key":"mod+f",},
                /* Keep the unknown value. */
                {"future":"https://invalid.example/path/*literal*/"},
            ]"#,
        )
        .unwrap();
        let initial = profile.keybinding_config(&known).unwrap();
        assert_eq!(initial.custom_rules().count(), 1);
        assert_eq!(initial.unrecognized_indices().collect::<Vec<_>>(), [1]);
        let snapshot = profile.keybinding_snapshot(&[], &known).unwrap();
        assert_eq!(snapshot.rules.len(), 1);
        assert_eq!(
            snapshot.issues,
            [KeybindingConfigIssue::UnrecognizedEntry(1)]
        );

        let start = Barrier::new(2);
        thread::scope(|scope| {
            for key in ["mod+x", "mod+y"] {
                let profile = &profile;
                let start = &start;
                let known = &known;
                scope.spawn(move || {
                    start.wait();
                    profile
                        .edit_keybinding_config(known, |doc| {
                            doc.upsert(
                                Entry {
                                    command: "chat.find".into(),
                                    key: key.into(),
                                    when: None,
                                },
                                None,
                                &[],
                                known,
                            )
                            .unwrap();
                            Ok(())
                        })
                        .unwrap();
                });
            }
        });
        let values: Vec<serde_json::Value> =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            values[1]["future"],
            "https://invalid.example/path/*literal*/"
        );
        let result = profile.keybinding_config(&known).unwrap();
        let mut keys: Vec<_> = result.custom_rules().map(|r| r.shortcut.input()).collect();
        keys.sort();
        assert_eq!(keys, ["mod+f", "mod+x", "mod+y"]);
    }

    #[test]
    fn preferred_editor_stores_only_an_exact_id_in_its_own_profile() {
        let root = TestRoot::create();
        let first = Profile::new(root.0.join("one"));
        let second = Profile::new(root.0.join("two"));
        assert_eq!(first.preferred_editor().unwrap(), None);
        first.set_preferred_editor("vscode-insiders").unwrap();
        assert!(
            first
                .set_preferred_editor("/usr/bin/something-else")
                .is_err()
        );
        let reopened = Profile::new(root.0.join("one"));
        assert_eq!(
            reopened.preferred_editor().unwrap().unwrap().id,
            "vscode-insiders"
        );
        assert_eq!(second.preferred_editor().unwrap(), None);
        fs::write(
            root.0.join("one").join(PREFERRED_EDITOR_FILE),
            b"cursor\ncode",
        )
        .unwrap();
        assert_eq!(reopened.preferred_editor().unwrap(), None);
    }

    #[test]
    fn add_project_directory_is_profile_local_and_rejects_multiline_replacement() {
        let root = TestRoot::create();
        let first = Profile::new(root.0.join("one"));
        let second = Profile::new(root.0.join("two"));
        assert_eq!(first.add_project_base_directory().unwrap(), "");
        assert_eq!(
            first
                .save_add_project_base_directory("  Desktop/dev  ")
                .unwrap(),
            "Desktop/dev"
        );
        assert!(first.save_add_project_base_directory("bad\nvalue").is_err());
        assert_eq!(first.add_project_base_directory().unwrap(), "Desktop/dev");
        assert_eq!(second.add_project_base_directory().unwrap(), "");
        first.save_add_project_base_directory("").unwrap();
        assert_eq!(first.add_project_base_directory().unwrap(), "");
    }

    #[test]
    fn setup_survives_restart_and_is_isolated_per_profile() {
        let root = TestRoot::create();
        let profile = Profile::new(root.0.join("one"));
        assert!(!profile.onboarding_completed().unwrap());
        profile.complete_onboarding().unwrap();
        profile.complete_onboarding().unwrap();
        assert!(
            Profile::new(root.0.join("one"))
                .onboarding_completed()
                .unwrap()
        );
        assert!(
            !Profile::new(root.0.join("two"))
                .onboarding_completed()
                .unwrap()
        );
    }

    #[test]
    fn interrupted_write_does_not_count_as_completion() {
        let root = TestRoot::create();
        fs::write(root.0.join(".onboarding-interrupted"), b"partial").unwrap();
        let profile = Profile::new(&root.0);
        assert!(!profile.onboarding_completed().unwrap());
        profile.complete_onboarding().unwrap();
        assert!(profile.onboarding_completed().unwrap());
    }

    #[test]
    fn corrupted_marker_surfaces_as_an_error_and_is_not_overwritten() {
        let root = TestRoot::create();
        let profile = Profile::new(&root.0);
        fs::write(profile.marker(), b"unknown").unwrap();
        assert_eq!(
            profile.onboarding_completed().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(profile.complete_onboarding().is_err());
        assert_eq!(fs::read(profile.marker()).unwrap(), b"unknown");
    }

    #[test]
    fn changes_files_width_is_bounded_and_separate_from_the_preview() {
        let root = TestRoot::create();
        let profile = Profile::new(&root.0);
        profile
            .save_file_pane_widths(&FilePaneWidths {
                explorer: Some(222.0),
                panels: Vec::new(),
            })
            .unwrap();
        assert_eq!(profile.diff_file_tree_width().unwrap(), None);
        assert!(!profile.diff_file_tree_open().unwrap());
        profile.save_diff_file_tree_open(true).unwrap();
        assert!(Profile::new(&root.0).diff_file_tree_open().unwrap());
        assert!(profile.file_explorer_open().unwrap());
        profile.save_diff_file_tree_open(false).unwrap();
        assert!(!Profile::new(&root.0).diff_file_tree_open().unwrap());
        profile.save_diff_file_tree_width(216.4).unwrap();
        assert_eq!(
            Profile::new(&root.0).diff_file_tree_width().unwrap(),
            Some(216.4)
        );
        assert_eq!(profile.file_pane_widths().unwrap().explorer, Some(222.0));
        assert!(profile.save_diff_file_tree_width(f32::NAN).is_err());
        assert_eq!(profile.diff_file_tree_width().unwrap(), Some(216.4));
        fs::write(root.0.join("diff-file-tree-width"), b"9999").unwrap();
        assert_eq!(
            profile.diff_file_tree_width().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn diff_selections_persist_in_the_profile_and_invalid_input_is_not_a_missing_default() {
        let root = TestRoot::create();
        let profile = Profile::new(&root.0);
        let thread = uuid::Uuid::from_u128(4);
        let mut selections = profile.diff_selections().unwrap();
        selections.select_base_ref(thread, Some("main"));
        selections.select_uncommitted(thread);
        profile.save_diff_selections(&selections).unwrap();
        let saved = Profile::new(&root.0).diff_selections().unwrap();
        assert_eq!(saved.base_ref(thread), Some("main"));
        assert_eq!(
            saved.selected(thread),
            crate::diff_selection::DiffSelection::Uncommitted
        );
        fs::write(
            root.0.join(DIFF_SELECTIONS_FILE),
            b"{not a saved diff state",
        )
        .unwrap();
        assert_eq!(
            profile.diff_selections().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
