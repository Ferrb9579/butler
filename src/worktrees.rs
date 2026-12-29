//! Threads that work in a Git worktree of their own, so several agents can
//! change one project at a time. Naming and defaults: T3 Code v0.1.11
//! ThreadLaunchService.ts, GitVcsDriverCore.ts and git.ts.

use crate::RealPath;
use crate::git_actions::{ActionError, Runner, branch_name, free_branch_name};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// How to make a thread's worktree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewWorktree {
    pub base: String,
    /// Start from the remote's latest commit of the base, where it has one.
    pub from_remote: bool,
    /// Goes before the branch name, as in `butler/fix-login`.
    pub prefix: String,
    /// Holds one folder for each project.
    pub home: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
}

/// The branch prefix as typed in settings: `t3`, `t3/` and `t3-` all work.
fn prefixed(prefix: &str, name: &str) -> String {
    let prefix = prefix.trim().trim_matches('/');
    if prefix.is_empty() {
        name.into()
    } else if prefix.ends_with(['-', '_']) {
        format!("{prefix}{name}")
    } else {
        format!("{prefix}/{name}")
    }
}

impl Runner {
    /// Make a folder with a new branch. The branch gets a random name until
    /// the thread has a title.
    pub fn create_worktree(&self, new: &NewWorktree) -> Result<Worktree, ActionError> {
        let id = Uuid::new_v4().simple().to_string();
        let short = &id[..8];
        let branch = prefixed(&new.prefix, short);
        self.git(["check-ref-format", "--branch", &branch])
            .map_err(|_| {
                ActionError::Command(format!(
                    "\"{}\" cannot begin a branch name. Change it in Settings, Worktrees.",
                    new.prefix
                ))
            })?;
        let project = self
            .root()
            .file_name()
            .map_or_else(|| "project".into(), |name| name.to_os_string());
        let folder = new.home.join(project);
        std::fs::create_dir_all(&folder)?;
        let path = folder.real_path()?.join(branch.replace('/', "-"));
        let start = if new.from_remote {
            self.remote_start(&new.base)
        } else {
            None
        };
        let start = start.unwrap_or_else(|| new.base.clone());
        self.git([
            "worktree".as_ref(),
            "add".as_ref(),
            "--no-track".as_ref(),
            "-b".as_ref(),
            branch.as_ref(),
            "--".as_ref(),
            path.as_os_str(),
            start.as_ref(),
        ])?;
        Ok(Worktree { path, branch })
    }

    /// `origin/main` for `main`, brought up to date when the remote answers.
    fn remote_start(&self, base: &str) -> Option<String> {
        let remote = self
            .git(["config", "--get", &format!("branch.{base}.remote")])
            .ok()
            .filter(|remote| !remote.is_empty() && remote != ".")
            .unwrap_or_else(|| "origin".into());
        // Offline, the copy from the last fetch is still the remote's.
        let _ = self.git(["fetch", "--quiet", "--no-tags", &remote, base]);
        let tracked = format!("{remote}/{base}");
        self.git([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/remotes/{tracked}^{{commit}}"),
        ])
        .ok()
        .map(|_| tracked)
    }

    /// Name the worktree's branch after the thread, once it has a title.
    /// Leaves a branch alone that was pushed or renamed since.
    pub fn name_worktree_branch(&self, prefix: &str, title: &str) -> Result<String, ActionError> {
        let current = self.branch().unwrap_or_default();
        let temporary = current.as_str();
        let random = temporary
            .strip_prefix(&prefixed(prefix, ""))
            .is_some_and(|end| end.len() == 8 && end.bytes().all(|byte| byte.is_ascii_hexdigit()));
        if !random
            || self
                .git(["config", "--get", &format!("branch.{temporary}.remote")])
                .is_ok()
        {
            return Ok(current);
        }
        let slug = branch_name(title);
        let slug = slug.rsplit('/').next().unwrap_or(&slug);
        let wanted = prefixed(prefix, slug);
        let taken = self.branches()?;
        let name = if taken.contains(&wanted) || wanted == temporary {
            free_branch_name(&taken, &wanted)
        } else {
            wanted
        };
        self.git(["branch", "-m", temporary, &name])?;
        Ok(name)
    }

    /// Remove a worktree's folder and keep its branch. Git refuses when that
    /// would lose changes, unless `discard` is set.
    pub fn remove_worktree(&self, path: &Path, discard: bool) -> Result<(), ActionError> {
        if !path.exists() {
            return self.git(["worktree", "prune"]).map(drop);
        }
        let mut words = vec!["worktree".as_ref(), "remove".as_ref()];
        if discard {
            words.push("--force".as_ref());
        }
        words.extend(["--".as_ref(), path.as_os_str()]);
        self.git(words).map(drop)
    }
}

/// The folder for new worktrees: the setting, or one beside Butler's data.
pub fn home(setting: &str, state: &Path) -> PathBuf {
    let setting = setting.trim();
    let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match (setting.strip_prefix("~"), user) {
        _ if setting.is_empty() => state.join("worktrees"),
        (Some(rest), Some(user)) => Path::new(&user).join(rest.trim_start_matches(['/', '\\'])),
        _ => setting.into(),
    }
}

/// The worktree of a deleted thread that no other thread uses.
pub fn unused(
    store: &crate::threads::ThreadStore,
    deleted: &crate::threads::Conversation,
) -> std::io::Result<Option<PathBuf>> {
    let Some(path) = deleted.worktree.clone() else {
        return Ok(None);
    };
    Ok((!store.uses_worktree(&path)?).then_some(path))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent::program::Programs;
    use std::{fs, process::Command};

    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(["-c", "user.name=Fixture", "-c", "user.email=f@example.com"])
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    #[test]
    fn a_worktree_starts_from_the_remote_gets_a_name_and_is_kept_while_dirty() {
        let place = tempfile::tempdir().unwrap();
        let place = place.path().real_path().unwrap();
        let (origin, repo) = (place.join("origin"), place.join("app"));
        fs::create_dir(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        git(&origin, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&place, &["clone", "-q", "origin", "app"]);
        fs::write(origin.join("new.txt"), "new").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-q", "-m", "second"]);

        let bin = which::which("git").unwrap();
        let programs = Programs::only_in(bin.parent().unwrap());
        let runner = |root: &Path| Runner::new(&programs, root, None).unwrap();
        let new = NewWorktree {
            base: "main".into(),
            from_remote: true,
            prefix: "butler".into(),
            home: place.join("trees"),
        };
        let made = runner(&repo).create_worktree(&new).unwrap();
        assert!(made.path.starts_with(place.join("trees/app")));
        assert!(made.path.join("new.txt").exists(), "the remote's latest");
        assert!(made.branch.starts_with("butler/"));

        let inside = runner(&made.path);
        assert_eq!(
            inside
                .name_worktree_branch("butler", "Fix the login page")
                .unwrap(),
            "butler/fix-the-login-page"
        );
        // A branch that no longer has its temporary name is left alone.
        assert_eq!(
            inside.name_worktree_branch("butler", "Other").unwrap(),
            "butler/fix-the-login-page"
        );

        fs::write(made.path.join("mine.txt"), "unsaved").unwrap();
        assert!(runner(&repo).remove_worktree(&made.path, false).is_err());
        assert!(made.path.exists());
        runner(&repo).remove_worktree(&made.path, true).unwrap();
        assert!(!made.path.exists());
        assert!(
            runner(&repo)
                .list_branches(&repo)
                .unwrap()
                .iter()
                .any(|branch| branch.name == "butler/fix-the-login-page"),
            "the branch stays"
        );

        let local = NewWorktree {
            from_remote: false,
            ..new
        };
        let made = runner(&repo).create_worktree(&local).unwrap();
        assert!(!made.path.join("new.txt").exists(), "the local commit");
    }

    #[test]
    fn prefixes_join_with_a_slash_or_their_own_dash() {
        assert_eq!(prefixed("t3", "a"), "t3/a");
        assert_eq!(prefixed("t3/", "a"), "t3/a");
        assert_eq!(prefixed("me-", "a"), "me-a");
        assert_eq!(prefixed(" ", "a"), "a");
    }
}
