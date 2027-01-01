//! Commands a project keeps at hand, and the ones its checked-in `t3.json`
//! offers. Pinned T3 projectScripts.ts and t3ProjectFile.ts.

use crate::{
    dev_servers,
    keybindings::{Rule, Shortcut, resolve_native},
    project_file_views, remote,
};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};

/// The file that T3 Code reads, so a repository needs only one.
pub const FILE: &str = "t3.json";
const FILE_LIMIT: u64 = 1024 * 1024;
const MAX_IMPORTED: usize = 50;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    #[default]
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

impl Icon {
    pub const ALL: [Self; 6] = [
        Self::Play,
        Self::Test,
        Self::Lint,
        Self::Configure,
        Self::Build,
        Self::Debug,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Test => "Test",
            Self::Lint => "Lint",
            Self::Configure => "Configure",
            Self::Build => "Build",
            Self::Debug => "Debug",
        }
    }
}

fn yes() -> bool {
    true
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde asks for it")]
fn is_yes(value: &bool) -> bool {
    *value
}

impl Default for ProjectAction {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            icon: Icon::default(),
            run_on_worktree_create: false,
            beside_agent: true,
            run_on_settle: false,
            stop_on_settle: false,
            preview_url: None,
            auto_open_preview: false,
            shortcut: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAction {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub icon: Icon,
    /// Runs by itself in each new worktree.
    #[serde(default)]
    pub run_on_worktree_create: bool,
    /// False holds the agent until the setup has ended.
    #[serde(rename = "async", default = "yes", skip_serializing_if = "is_yes")]
    pub beside_agent: bool,
    /// Runs in a thread's own worktree each time the thread settles.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub run_on_settle: bool,
    /// Its terminal is closed when the thread that ran it settles.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop_on_settle: bool,
    /// The page on this computer that it serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    /// Opens that page once it answers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_open_preview: bool,
    /// As in keybindings.json: "mod+shift+t".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Invalid {
    #[error("Name is required.")]
    Name,
    #[error("Command is required.")]
    Command,
    #[error("Write the shortcut as mod+shift+t.")]
    Shortcut,
    #[error("The preview must be an http address on this computer.")]
    Preview,
}

impl ProjectAction {
    pub fn checked(mut self) -> Result<Self, Invalid> {
        self.name = self.name.trim().to_owned();
        self.command = self.command.trim().to_owned();
        self.shortcut = self
            .shortcut
            .map(|keys| keys.trim().to_owned())
            .filter(|keys| !keys.is_empty());
        self.preview_url = self
            .preview_url
            .map(|address| address.trim().to_owned())
            .filter(|address| !address.is_empty());
        if self.name.is_empty() {
            Err(Invalid::Name)
        } else if self.command.is_empty() {
            Err(Invalid::Command)
        } else if self
            .shortcut
            .as_ref()
            .is_some_and(|keys| Shortcut::parse(keys).is_none())
        {
            Err(Invalid::Shortcut)
        } else if self
            .preview_url
            .as_ref()
            .is_some_and(|address| !dev_servers::is_local(address))
        {
            Err(Invalid::Preview)
        } else {
            Ok(self)
        }
    }

    /// What to type into the terminal. Shells that ignore lines starting
    /// with a space keep it out of their history.
    pub fn input(&self) -> Vec<u8> {
        format!(" {}\r", self.command).into_bytes()
    }

    /// The same, leaving `ended` behind however the command ends: by itself,
    /// by Ctrl+C, or with its terminal. Any shell can start it.
    pub fn input_until(&self, ended: &Path) -> Vec<u8> {
        let script = format!(
            "trap 'touch {}' EXIT; trap 'exit 130' INT HUP TERM; {}",
            ended.display(),
            self.command
        );
        let quoted = script.replace('\'', r"'\''");
        format!(" sh -c '{quoted}'\r").into_bytes()
    }
}

/// The action whose shortcut this key is.
pub fn pressed<'a>(
    actions: &'a [ProjectAction],
    event: &incular::prelude::KeyboardEvent,
    mac: bool,
) -> Option<&'a ProjectAction> {
    let rules = actions
        .iter()
        .enumerate()
        .filter_map(|(index, action)| {
            Rule::compile(index.to_string(), action.shortcut.as_deref()?, None)
        })
        .collect::<Vec<_>>();
    let index = resolve_native(&rules, event, mac, &|_| false)?;
    actions.get(index.parse::<usize>().ok()?)
}

/// The one a single press runs.
pub fn primary(actions: &[ProjectAction]) -> Option<&ProjectAction> {
    actions
        .iter()
        .find(|action| !action.run_on_worktree_create && !action.run_on_settle)
        .or(actions.first())
}

pub fn setup(actions: &[ProjectAction]) -> Option<&ProjectAction> {
    actions.iter().find(|action| action.run_on_worktree_create)
}

/// Put an action in its place, or at the end. Only one can set up worktrees.
pub fn put(actions: &mut Vec<ProjectAction>, place: Option<usize>, action: ProjectAction) {
    if action.run_on_worktree_create {
        for other in actions.iter_mut() {
            other.run_on_worktree_create = false;
        }
    }
    match place.and_then(|place| actions.get_mut(place)) {
        Some(slot) => *slot = action,
        None => actions.push(action),
    }
}

/// The variables that scripts written for T3 Code look for.
pub fn environment(project: &Path, checkout: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    let mut variables = vec![("T3CODE_PROJECT_ROOT", project.into())];
    if checkout != project {
        variables.push(("T3CODE_WORKTREE_PATH", checkout.into()));
    }
    variables
}

/// What `t3.json` offers. A file that cannot be read offers nothing.
pub fn offered(project: &Path) -> Vec<ProjectAction> {
    #[derive(Deserialize)]
    struct ProjectFile {
        #[serde(default)]
        scripts: Vec<ProjectAction>,
    }
    let read = || {
        if remote::is_remote(project) {
            let text = project_file_views::read_text(project, Path::new(FILE)).ok()?;
            return serde_json::from_str::<ProjectFile>(&text.text).ok();
        }
        let path = project.join(FILE);
        if !std::fs::metadata(&path).ok()?.is_file() {
            return None;
        }
        let mut text = String::new();
        File::open(path)
            .ok()?
            .take(FILE_LIMIT)
            .read_to_string(&mut text)
            .ok()?;
        serde_json::from_str::<ProjectFile>(&text).ok()
    };
    read()
        .map(|file| file.scripts)
        .unwrap_or_default()
        .into_iter()
        .take(MAX_IMPORTED)
        .filter_map(|mut action| {
            // An address elsewhere does not cost the project its script.
            action.preview_url = action
                .preview_url
                .filter(|address| dev_servers::is_local(address.trim()));
            action.checked().ok()
        })
        .collect()
}

/// The offered ones that the project does not have yet.
pub fn importable(offered: &[ProjectAction], actions: &[ProjectAction]) -> Vec<ProjectAction> {
    offered
        .iter()
        .filter(|offer| {
            !actions.iter().any(|action| {
                action.command == offer.command
                    || action.name.to_lowercase() == offer.name.to_lowercase()
            })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(name: &str, setup: bool) -> ProjectAction {
        ProjectAction {
            name: name.into(),
            command: format!("run {name}"),
            run_on_worktree_create: setup,
            ..ProjectAction::default()
        }
    }

    #[test]
    fn one_action_sets_up_worktrees_and_another_is_first() {
        let mut actions = Vec::new();
        put(&mut actions, None, action("install", true));
        put(&mut actions, None, action("test", false));
        assert_eq!(primary(&actions).unwrap().name, "test");
        assert_eq!(setup(&actions).unwrap().name, "install");
        put(&mut actions, Some(1), action("prepare", true));
        assert_eq!(actions.len(), 2);
        assert_eq!(setup(&actions).unwrap().name, "prepare");
        assert_eq!(primary(&actions).unwrap().name, "install");
    }

    #[test]
    fn an_action_needs_a_name_and_a_command() {
        assert_eq!(action(" ", false).checked(), Err(Invalid::Name));
        let mut blank = action("x", false);
        blank.command = "\n".into();
        assert_eq!(blank.checked(), Err(Invalid::Command));
        assert_eq!(action("a", false).input(), b" run a\r");
        let mut keys = action("a", false);
        keys.shortcut = Some(" ".into());
        assert_eq!(keys.clone().checked().unwrap().shortcut, None);
        keys.shortcut = Some("mod+shift".into());
        assert_eq!(keys.checked(), Err(Invalid::Shortcut));
    }

    #[cfg(unix)]
    #[test]
    fn a_setup_says_when_it_ended_also_after_a_failure() {
        let folder = tempfile::tempdir().unwrap();
        let ended = folder.path().join("ended");
        let mut setup = action("install", true);
        setup.command = "echo 'it''s' > said; exit 3".into();
        let line = String::from_utf8(setup.input_until(&ended)).unwrap();
        let status = std::process::Command::new("sh")
            .args(["-c", line.trim_end()])
            .current_dir(folder.path())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(3));
        assert!(ended.exists());
        let said = std::fs::read_to_string(folder.path().join("said")).unwrap();
        assert_eq!(said, "its\n");
    }

    #[test]
    fn the_project_file_offers_what_is_not_there_yet() {
        let folder = tempfile::tempdir().unwrap();
        assert!(offered(folder.path()).is_empty());
        std::fs::write(folder.path().join(FILE), "{").unwrap();
        assert!(offered(folder.path()).is_empty());
        std::fs::write(
            folder.path().join(FILE),
            r#"{"iconPath":"a.svg","scripts":[
                {"name":" Test ","command":"npm test","icon":"test","previewUrl":"http://localhost:5173/","autoOpenPreview":true},
                {"name":"","command":"x"},
                {"name":"Setup","command":"npm i","runOnWorktreeCreate":true,"async":false}]}"#,
        )
        .unwrap();
        let offers = offered(folder.path());
        assert_eq!(offers.len(), 2);
        assert_eq!(
            (offers[0].name.as_str(), offers[0].icon),
            ("Test", Icon::Test)
        );
        assert!(offers[1].run_on_worktree_create && !offers[1].beside_agent);
        assert!(offers[0].beside_agent && offers[0].auto_open_preview);
        let mut away = offers[0].clone();
        away.preview_url = Some("http://example.com".into());
        assert_eq!(away.checked(), Err(Invalid::Preview));
        let mine = [action("TEST", false)];
        assert_eq!(importable(&offers, &mine)[0].name, "Setup");
    }

    #[test]
    fn scripts_learn_the_project_and_the_worktree() {
        let (project, tree) = (Path::new("/p"), Path::new("/w"));
        assert_eq!(environment(project, project).len(), 1);
        assert_eq!(environment(project, tree)[1].1, "/w");
    }
}
