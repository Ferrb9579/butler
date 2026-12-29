//! Typed local editor options and argument construction from pinned T3 Code.
//! No commands, URLs, PATH search, or workspace actions run from this module.

use crate::RealPath;
use std::{
    ffi::OsString,
    num::NonZeroU32,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Style {
    Goto,
    Direct,
    LineColumn,
    FileManager,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Editor {
    pub id: &'static str,
    pub label: &'static str,
    pub executables: &'static [&'static str],
    prefixes: &'static [&'static str],
    style: Style,
}

macro_rules! editor {
    ($id:literal, $label:literal, $style:ident, [$($exe:literal),*] $(, [$($arg:literal),*])?) => {
        Editor { id: $id, label: $label, style: Style::$style,
                 executables: &[$($exe),*], prefixes: &[$($($arg),*)?] }
    };
}

// The contract and the settings menu both put file managers last.
pub const EDITORS: &[Editor] = &[
    editor!("cursor", "Cursor", Goto, ["cursor"], ["--classic"]),
    editor!("trae", "Trae", Goto, ["trae"]),
    editor!("kiro", "Kiro", Goto, ["kiro"], ["ide"]),
    editor!("vscode", "VS Code", Goto, ["code"]),
    editor!(
        "vscode-insiders",
        "VS Code Insiders",
        Goto,
        ["code-insiders"]
    ),
    editor!("vscodium", "VSCodium", Goto, ["codium"]),
    editor!("zed", "Zed", Direct, ["zed", "zeditor"]),
    editor!(
        "antigravity",
        "Antigravity",
        Goto,
        ["antigravity-ide", "agy-ide"]
    ),
    editor!("idea", "IntelliJ IDEA", LineColumn, ["idea"]),
    editor!("aqua", "Aqua", LineColumn, ["aqua"]),
    editor!("clion", "CLion", LineColumn, ["clion"]),
    editor!("datagrip", "DataGrip", LineColumn, ["datagrip"]),
    editor!("dataspell", "DataSpell", LineColumn, ["dataspell"]),
    editor!("goland", "GoLand", LineColumn, ["goland"]),
    editor!("phpstorm", "PhpStorm", LineColumn, ["phpstorm"]),
    editor!("pycharm", "PyCharm", LineColumn, ["pycharm"]),
    editor!("rider", "Rider", LineColumn, ["rider"]),
    editor!("rubymine", "RubyMine", LineColumn, ["rubymine"]),
    editor!("rustrover", "RustRover", LineColumn, ["rustrover"]),
    editor!("webstorm", "WebStorm", LineColumn, ["webstorm"]),
    editor!("file-manager", "Files", FileManager, []),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Desktop {
    Linux,
    Mac,
    Windows,
}

impl Editor {
    pub fn label_for(self, desktop: Desktop) -> &'static str {
        if self.style == Style::FileManager {
            match desktop {
                Desktop::Linux => "Files",
                Desktop::Mac => "Finder",
                Desktop::Windows => "File Explorer",
            }
        } else {
            self.label
        }
    }

    pub fn needs_file_manager_service(self) -> bool {
        self.style == Style::FileManager
    }
}

pub fn menu(available_ids: &[&str]) -> Vec<Editor> {
    EDITORS
        .iter()
        .copied()
        .filter(|editor| available_ids.contains(&editor.id))
        .collect()
}

pub fn preferred(available_ids: &[&str], saved_id: Option<&str>) -> Option<Editor> {
    let available = menu(available_ids);
    saved_id
        .and_then(|id| available.iter().find(|editor| editor.id == id).copied())
        .or_else(|| available.first().copied())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Installation {
    Executable { editor: Editor, path: PathBuf },
    FileManager,
}

impl Installation {
    pub fn editor(&self) -> Editor {
        match self {
            Self::Executable { editor, .. } => *editor,
            Self::FileManager => EDITORS[EDITORS.len() - 1],
        }
    }
}

/// Resolve only the pinned editor definitions with a caller-owned host
/// capability. The caller must supply the validated executable identity,
/// not a shell command. Alias priority and the file-manager special case
/// are independent of filesystem order.
pub fn discover(
    mut resolve: impl FnMut(&str) -> Option<PathBuf>,
    file_manager_available: bool,
) -> Vec<Installation> {
    EDITORS
        .iter()
        .flat_map(|editor| {
            if editor.needs_file_manager_service() {
                return file_manager_available.then_some(Installation::FileManager);
            }
            editor
                .executables
                .iter()
                .find_map(|name| resolve(name).filter(|p| absolute_clean(p)))
                .map(|path| Installation::Executable {
                    editor: *editor,
                    path,
                })
        })
        .collect()
}

fn absolute_clean(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|item| item == Component::ParentDir)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    pub line: NonZeroU32,
    pub column: Option<NonZeroU32>,
}

#[derive(Clone, Copy)]
pub enum Target<'a> {
    Folder(&'a Path),
    File {
        path: &'a Path,
        position: Option<Position>,
    },
}

/// Construct literal argument words for a single discoverable editor. A
/// subsequent launcher must validate workspace and executable identity at
/// action time; this pure function never runs a binary or a shell.
pub fn arguments(editor: Editor, project: &Path, target: Target<'_>) -> Option<Vec<OsString>> {
    let (path, directory, position) = match target {
        Target::Folder(path) => (path, true, None),
        Target::File { path, position } => (path, false, position),
    };
    if !absolute_clean(project)
        || !absolute_clean(path)
        || !path.starts_with(project)
        || editor.needs_file_manager_service()
    {
        return None;
    }

    let mut args: Vec<_> = editor.prefixes.iter().map(OsString::from).collect();
    let positioned = |position: Position| {
        let mut result = path.as_os_str().to_os_string();
        result.push(format!(":{}", position.line));
        if let Some(column) = position.column {
            result.push(format!(":{column}"));
        }
        result
    };
    match (editor.style, directory, position) {
        (Style::Goto, true, _) => {
            args.push("--new-window".into());
            args.push(path.as_os_str().to_owned());
        }
        (Style::Goto, false, Some(position))
            if path
                .to_str()
                .is_some_and(|path| !has_numeric_colon_segment(path)) =>
        {
            args.push("--goto".into());
            args.push(positioned(position));
        }
        (Style::Direct, false, Some(position)) => args.push(positioned(position)),
        (Style::LineColumn, false, Some(position)) => {
            args.push(project.as_os_str().to_owned());
            args.extend([OsString::from("--line"), position.line.to_string().into()]);
            if let Some(column) = position.column {
                args.extend([
                    OsString::from("--column"),
                    (column.get() - 1).to_string().into(),
                ]);
            }
            args.push(path.as_os_str().to_owned());
        }
        _ => args.push(path.as_os_str().to_owned()),
    }
    Some(args)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaunchPlan {
    pub editor: Editor,
    pub executable: PathBuf,
    pub arguments: Vec<OsString>,
}

/// Resolve and authorize the path relative to the exact registered workspace
/// before preparing literal argv. A symlink escaping the project cannot open
/// content on behalf of this project. Installed executables come from the
/// separately trusted discovery service and still need launch-time revalidation.
pub fn plan_local_launch(
    installed: &Installation,
    registered: &Path,
    target: Target<'_>,
) -> Option<LaunchPlan> {
    let Installation::Executable {
        editor,
        path: executable,
    } = installed
    else {
        return None;
    };
    if !absolute_clean(executable)
        || !absolute_clean(registered)
        || !registered.is_dir()
        || registered.real_path().ok()?.as_path() != registered
    {
        return None;
    }
    let (path, is_directory) = match target {
        Target::Folder(path) => (path, true),
        Target::File { path, .. } => (path, false),
    };
    if !absolute_clean(path) || !path.starts_with(registered) {
        return None;
    }
    let canonical = path.real_path().ok()?;
    if !canonical.starts_with(registered)
        || if is_directory {
            !canonical.is_dir()
        } else {
            !canonical.is_file()
        }
    {
        return None;
    }
    Some(LaunchPlan {
        editor: *editor,
        executable: executable.clone(),
        arguments: arguments(*editor, registered, target)?,
    })
}

fn has_numeric_colon_segment(path: &str) -> bool {
    path.split(':').any(|part| {
        let value = part.trim();
        value.is_empty() || value.parse::<f64>().is_ok_and(|number| !number.is_nan())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(id: &str) -> Editor {
        EDITORS
            .iter()
            .copied()
            .find(|editor| editor.id == id)
            .unwrap()
    }

    #[test]
    fn preference_order_and_editor_labels_follow_the_source_contract() {
        let ids = ["files-unknown", "file-manager", "zed", "cursor", "vscode"];
        assert_eq!(
            menu(&ids).iter().map(|item| item.id).collect::<Vec<_>>(),
            ["cursor", "vscode", "zed", "file-manager"]
        );
        assert_eq!(preferred(&ids, Some("zed")).unwrap().id, "zed");
        assert_eq!(preferred(&ids, Some("not-installed")).unwrap().id, "cursor");
        assert!(preferred(&[], None).is_none());
        assert_eq!(lookup("file-manager").label_for(Desktop::Mac), "Finder");
        assert_eq!(
            lookup("file-manager").label_for(Desktop::Windows),
            "File Explorer"
        );
        assert_eq!(lookup("file-manager").label_for(Desktop::Linux), "Files");
    }

    #[cfg(unix)]
    #[test]
    fn detection_honors_verified_aliases_without_inventing_a_files_app() {
        let resolve = |name: &str| match name {
            "code" => Some(PathBuf::from("code")),
            "zed" => Some(PathBuf::from("/opt/editors/../unknown")),
            "zeditor" => Some(PathBuf::from("/usr/local/bin/zeditor")),
            "antigravity-ide" => Some(PathBuf::from("/opt/Antigravity/antigravity-ide")),
            "agy-ide" => panic!("the preferred verified alias already exists"),
            _ => None,
        };
        let without = discover(resolve, false);
        assert_eq!(
            without
                .iter()
                .map(|entry| entry.editor().id)
                .collect::<Vec<_>>(),
            ["zed", "antigravity"]
        );
        assert!(
            matches!(&without[0], Installation::Executable { path, .. } if path == Path::new("/usr/local/bin/zeditor"))
        );
        let including_files = discover(resolve, true);
        assert_eq!(including_files.last(), Some(&Installation::FileManager));
    }

    #[cfg(unix)]
    #[test]
    fn local_plan_requires_the_registered_workspace_and_rejects_a_symlink_escape() {
        use std::{fs, os::unix::fs::symlink};
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-editor-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temporary = Temp(root);
        let project = temporary.0.join("project");
        let other = temporary.0.join("other.txt");
        fs::create_dir(&project).unwrap();
        fs::write(&other, "Outside").unwrap();
        let project = project.real_path().unwrap();
        let target = project.join("keep space.rs");
        fs::write(&target, "Inside").unwrap();
        let escape = project.join("looks local");
        symlink(&other, &escape).unwrap();
        let installed = Installation::Executable {
            editor: lookup("vscode"),
            path: PathBuf::from("/usr/bin/code"),
        };
        let plan = plan_local_launch(
            &installed,
            &project,
            Target::File {
                path: &target,
                position: None,
            },
        )
        .unwrap();
        assert_eq!(plan.executable, Path::new("/usr/bin/code"));
        assert_eq!(plan.arguments, [target.into_os_string()]);
        assert!(
            plan_local_launch(
                &installed,
                &project,
                Target::File {
                    path: &escape,
                    position: None
                }
            )
            .is_none()
        );
        assert!(plan_local_launch(&installed, &project, Target::Folder(&other)).is_none());
        assert!(plan_local_launch(&installed, &project, Target::Folder(&project)).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn folder_and_position_arguments_keep_literal_paths_and_exact_editor_rules() {
        let root = Path::new("/tmp/registered root");
        let project = root.join("build:2026");
        let plain = root.join("some notes.rs");
        let colon = root.join("numeric:2026");
        let position = Position {
            line: NonZeroU32::new(8).unwrap(),
            column: NonZeroU32::new(3),
        };
        let run = |id, t| arguments(lookup(id), root, t).unwrap();
        assert_eq!(
            run("cursor", Target::Folder(&project)),
            [
                "--classic",
                "--new-window",
                "/tmp/registered root/build:2026"
            ]
        );
        assert_eq!(
            run("kiro", Target::Folder(root)),
            ["ide", "--new-window", "/tmp/registered root"]
        );
        let file = Target::File {
            path: &plain,
            position: Some(position),
        };
        assert_eq!(
            run("vscode", file),
            ["--goto", "/tmp/registered root/some notes.rs:8:3"]
        );
        assert_eq!(run("zed", file), ["/tmp/registered root/some notes.rs:8:3"]);
        assert_eq!(
            run("idea", file),
            [
                "/tmp/registered root",
                "--line",
                "8",
                "--column",
                "2",
                "/tmp/registered root/some notes.rs"
            ]
        );
        assert_eq!(
            run(
                "vscode",
                Target::File {
                    path: &colon,
                    position: Some(position)
                }
            ),
            ["/tmp/registered root/numeric:2026"]
        );
        assert!(
            arguments(
                lookup("vscode"),
                root,
                Target::Folder(Path::new("/tmp/registered root/../other"))
            )
            .is_none()
        );
        assert!(arguments(lookup("file-manager"), root, Target::Folder(root)).is_none());
    }
}
