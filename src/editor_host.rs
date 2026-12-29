//! Authorized local Unix editor discovery and explicit process launch.
//! All discovery is read-only. Command lines are never interpreted by a shell.

use crate::RealPath;
use crate::{
    editor_launch::{self, Editor, Installation, LaunchPlan, Target},
    editor_probe::{self, Identity},
};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug)]
pub struct Host {
    workspace: PathBuf,
    allowed_bases: Vec<PathBuf>,
    ownership: u32,
    found: BTreeMap<&'static str, Identity>,
}

impl Host {
    /// Probe only conventional installation bases. A workspace bin or
    /// relative PATH entry is never an eligible editor.
    pub fn local(workspace: &Path) -> Option<Self> {
        let mut search = std::env::var_os("PATH")
            .map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
            .unwrap_or_default();
        #[cfg(unix)]
        {
            let mut allowed = ["/usr/bin", "/usr/lib", "/usr/share", "/usr/local", "/opt"]
                .map(PathBuf::from)
                .to_vec();
            if cfg!(target_os = "macos") {
                allowed.extend(["/Applications", "/opt/homebrew"].map(PathBuf::from));
            }
            if let Some(home) = std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute())
            {
                allowed.push(home.join(".local"));
                if cfg!(target_os = "macos") {
                    allowed.push(home.join("Applications"));
                }
            }
            search.extend([PathBuf::from("/usr/bin"), PathBuf::from("/usr/local/bin")]);
            let uid = rustix::process::getuid().as_raw();
            Self::discover(workspace, search, allowed, uid)
        }
        #[cfg(windows)]
        {
            let allowed = [
                "ProgramW6432",
                "ProgramFiles",
                "ProgramFiles(x86)",
                "LOCALAPPDATA",
            ]
            .into_iter()
            .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
            .collect::<Vec<_>>();
            search.extend(allowed.iter().flat_map(|base| {
                [
                    base.join("Microsoft VS Code\\bin"),
                    base.join("Programs\\Microsoft VS Code\\bin"),
                    base.join("Programs\\cursor\\resources\\app\\bin"),
                ]
            }));
            Self::discover(workspace, search, allowed, 0)
        }
    }

    fn discover(
        workspace: &Path,
        search: Vec<PathBuf>,
        allowed_bases: Vec<PathBuf>,
        ownership: u32,
    ) -> Option<Self> {
        if !workspace.is_dir() || workspace.real_path().ok()?.as_path() != workspace {
            return None;
        }
        let mut allowed_bases = allowed_bases
            .into_iter()
            .filter(|path| path.is_absolute() && !path.starts_with(workspace))
            .filter_map(|path| path.real_path().ok())
            .filter(|path| path.is_dir() && !path.starts_with(workspace))
            .collect::<Vec<_>>();
        allowed_bases.sort_unstable();
        allowed_bases.dedup();
        let search = search
            .into_iter()
            .filter(|dir| dir.is_absolute() && !dir.starts_with(workspace))
            .filter_map(|dir| dir.real_path().ok())
            .filter(|dir| allowed_bases.iter().any(|base| dir.starts_with(base)))
            .collect::<Vec<_>>();
        let mut found = BTreeMap::new();
        for editor in editor_launch::EDITORS {
            if let Some(identity) = editor.executables.iter().find_map(|command| {
                search.iter().find_map(|dir| {
                    let candidate = dir.join(command);
                    editor_probe::verify(&candidate, &allowed_bases, workspace, ownership)
                        .ok()
                        .flatten()
                })
            }) {
                found.insert(editor.id, identity);
            }
        }
        Some(Self {
            workspace: workspace.to_owned(),
            allowed_bases,
            ownership,
            found,
        })
    }

    pub fn available(&self) -> Vec<Editor> {
        let ids = self.found.keys().copied().collect::<Vec<_>>();
        editor_launch::menu(&ids)
    }

    pub fn preferred(&self, id: Option<&str>) -> Option<Editor> {
        let ids = self.found.keys().copied().collect::<Vec<_>>();
        editor_launch::preferred(&ids, id)
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    fn plan(&self, editor: Editor, target: Target<'_>) -> io::Result<LaunchPlan> {
        let identity = self
            .found
            .get(editor.id)
            .filter(|identity| {
                editor_probe::still_matches(
                    identity,
                    &self.allowed_bases,
                    &self.workspace,
                    self.ownership,
                )
            })
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "The selected editor changed or is unavailable.",
                )
            })?;
        editor_launch::plan_local_launch(
            &Installation::Executable {
                editor,
                path: identity.path.clone(),
            },
            &self.workspace,
            target,
        )
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "The target is no longer in this workspace.",
            )
        })
    }

    pub fn open_folder(&self, editor: Editor) -> io::Result<()> {
        self.open_with(editor, Target::Folder(&self.workspace), launch)
    }

    /// Open a validated file in this registered editor host after an
    /// explicit app action. The filesystem and executable are revalidated
    /// by the same plan as a workspace launch.
    pub fn open_file(&self, editor: Editor, path: &Path) -> io::Result<()> {
        self.open_file_with(editor, path, launch)
    }

    fn open_file_with(
        &self,
        editor: Editor,
        path: &Path,
        run: impl FnOnce(&LaunchPlan, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        if !path.starts_with(&self.workspace)
            || !std::fs::symlink_metadata(path)?.is_file()
            || path.real_path()?.as_path() != path
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The editor target changed.",
            ));
        }
        self.open_with(
            editor,
            Target::File {
                path,
                position: None,
            },
            run,
        )
    }

    fn open_with(
        &self,
        editor: Editor,
        target: Target<'_>,
        run: impl FnOnce(&LaunchPlan, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let plan = self.plan(editor, target)?;
        run(&plan, &self.workspace)
    }
}

fn launch(plan: &LaunchPlan, workdir: &Path) -> io::Result<()> {
    let mut command = Command::new(&plan.executable);
    command
        .args(&plan.arguments)
        .current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    command
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env_remove("LD_PRELOAD")
        .env_remove("DYLD_INSERT_LIBRARIES")
        .env_remove("BASH_ENV")
        .env_remove("ENV");
    // The editors' own commands are batch files, which would show a console.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let mut child = command.spawn()?;
    // Reap a detached editor without blocking the UI or the runtime's pool.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn explicit_folder_launch_uses_the_verified_editor_and_exact_argv_only() {
        let path = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-editor-host-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Temp(path);
        let base = temp.0.real_path().unwrap();
        let bin = base.join("trusted-bin");
        let workspace = base.join("Literal project; name");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&workspace).unwrap();
        let fake = bin.join("code");
        fs::write(&fake, "synthetic fixture, never executed").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(workspace.join("cursor"), "workspace lookalike").unwrap();
        let host = Host::discover(
            &workspace,
            vec![workspace.clone(), bin.clone()],
            vec![bin],
            rustix::process::getuid().as_raw(),
        )
        .unwrap();
        let selected = host.preferred(None).unwrap();
        assert_eq!(selected.id, "vscode");
        assert_eq!(host.available(), [selected]);
        host.open_with(selected, Target::Folder(&workspace), |plan, workdir| {
            assert_eq!(plan.executable, fake);
            assert_eq!(
                plan.arguments,
                ["--new-window".into(), workspace.as_os_str().to_owned()]
            );
            assert_eq!(workdir, workspace);
            Ok(())
        })
        .unwrap();
        let file = workspace.join("keybindings.json");
        fs::write(&file, "[]").unwrap();
        host.open_file_with(selected, &file, |plan, workdir| {
            assert_eq!(plan.executable, fake);
            assert_eq!(plan.arguments, [file.as_os_str().to_owned()]);
            assert_eq!(workdir, workspace);
            Ok(())
        })
        .unwrap();
        fs::remove_file(&file).unwrap();
        let moved = workspace.join("unrelated.json");
        fs::write(&moved, "[]").unwrap();
        std::os::unix::fs::symlink(&moved, &file).unwrap();
        assert!(
            host.open_file_with(selected, &file, |_, _| panic!("symlink cannot launch"))
                .is_err()
        );
        fs::remove_file(&fake).unwrap();
        assert!(
            host.open_with(selected, Target::Folder(&workspace), |_, _| panic!(
                "unavailable editor ran"
            ))
            .is_err()
        );
    }
}
