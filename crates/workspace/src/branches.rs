//! The branches a checkout can move to, for the branch menu. Listing and
//! labels: T3 Code v0.1.11 GitVcsDriverCore.ts listRefs and
//! BranchToolbarBranchSelector.tsx.

use crate::git_actions::{ActionError, Runner};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Branch {
    /// `main`, or `origin/main` for one that only a remote has.
    pub name: String,
    pub remote: Option<String>,
    pub current: bool,
    pub default: bool,
    /// A remote has a branch of the same name.
    pub tracked: bool,
    /// Another folder that has it checked out.
    pub elsewhere: Option<PathBuf>,
}

impl Branch {
    pub fn badge(&self) -> Option<&'static str> {
        if self.current {
            Some("current")
        } else if self.elsewhere.is_some() {
            Some("worktree")
        } else if self.remote.is_some() {
            Some("remote")
        } else if self.default {
            Some("default")
        } else {
            None
        }
    }
}

/// Typed text as a branch name: spaces become dashes.
pub fn typed_name(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join("-")
}

impl Runner {
    /// The current branch, the default one, then the others by latest commit.
    /// A remote branch is left out when a local one has its name.
    pub fn list_branches(&self, root: &Path) -> Result<Vec<Branch>, ActionError> {
        let current = self
            .git(["symbolic-ref", "--quiet", "--short", "HEAD"])
            .ok();
        let mut elsewhere = Vec::new();
        let mut folder = None;
        for line in self
            .git(["worktree", "list", "--porcelain"])
            .unwrap_or_default()
            .lines()
        {
            if let Some(path) = line.strip_prefix("worktree ") {
                folder = Some(PathBuf::from(path));
            } else if let Some(name) = line.strip_prefix("branch refs/heads/")
                && let Some(path) = folder.take()
                && path != root
            {
                elsewhere.push((name.to_owned(), path));
            }
        }
        let remotes = self.git(["remote"])?;
        let listed = self.git([
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ])?;
        let defaults: Vec<String> = remotes
            .lines()
            .filter_map(|remote| {
                self.git([
                    "symbolic-ref",
                    "--quiet",
                    &format!("refs/remotes/{remote}/HEAD"),
                ])
                .ok()?
                .strip_prefix(&format!("refs/remotes/{remote}/"))
                .map(str::to_owned)
            })
            .collect();
        let is_default = |name: &str| {
            if defaults.is_empty() {
                matches!(name, "main" | "master")
            } else {
                defaults.iter().any(|default| default == name)
            }
        };
        let mut branches = Vec::new();
        for line in listed.lines() {
            let (full, link) = line.split_once('\t').unwrap_or((line, ""));
            if !link.is_empty() {
                continue;
            }
            if let Some(name) = full.strip_prefix("refs/heads/") {
                branches.push(Branch {
                    name: name.into(),
                    remote: None,
                    current: current.as_deref() == Some(name),
                    default: is_default(name),
                    tracked: listed.lines().any(|line| {
                        line.split('\t').next().is_some_and(|full| {
                            remotes
                                .lines()
                                .any(|remote| full == format!("refs/remotes/{remote}/{name}"))
                        })
                    }),
                    elsewhere: elsewhere
                        .iter()
                        .find(|(other, _)| other == name)
                        .map(|(_, path)| path.clone()),
                });
            } else if let Some(name) = full.strip_prefix("refs/remotes/")
                && let Some(remote) = remotes.lines().find(|remote| {
                    name.strip_prefix(remote)
                        .is_some_and(|r| r.starts_with('/'))
                })
            {
                branches.push(Branch {
                    name: name.into(),
                    remote: Some(remote.into()),
                    current: false,
                    default: false,
                    tracked: false,
                    elsewhere: None,
                });
            }
        }
        let local: Vec<_> = branches
            .iter()
            .filter(|branch| branch.remote.is_none())
            .map(|branch| branch.name.clone())
            .collect();
        branches.retain(|branch| {
            branch.remote.as_ref().is_none_or(|remote| {
                branch
                    .name
                    .strip_prefix(&format!("{remote}/"))
                    .is_none_or(|name| !local.iter().any(|other| other == name))
            })
        });
        branches.sort_by_key(|branch| {
            (
                !branch.current,
                !(branch.default && branch.remote.is_none()),
                branch.remote.is_some(),
            )
        });
        Ok(branches)
    }

    /// Git itself refuses when the switch would lose changes.
    pub fn switch_branch(&self, branch: &Branch) -> Result<(), ActionError> {
        match &branch.remote {
            Some(remote) => {
                let name = branch
                    .name
                    .strip_prefix(&format!("{remote}/"))
                    .unwrap_or(&branch.name);
                self.git(["switch", "-c", name, "--track", &branch.name])
            }
            None => self.git(["switch", "--no-guess", &branch.name]),
        }
        .map(drop)
    }

    pub fn create_branch(&self, name: &str) -> Result<(), ActionError> {
        self.git(["check-ref-format", "--branch", name])
            .map_err(|_| ActionError::Command(format!("\"{name}\" is not a valid branch name.")))?;
        self.git(["switch", "-c", name]).map(drop)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::RealPath;
    use crate::agent::program::Programs;
    use std::{fs, process::Command};

    #[test]
    fn branches_are_listed_switched_and_created() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().real_path().unwrap();
        let git = |root: &Path, args: &[&str]| {
            let output = Command::new("git")
                .args(["-c", "user.name=Fixture", "-c", "user.email=f@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&place, &["init", "-q", "-b", "main", "there"]);
        let there = place.join("there");
        fs::write(there.join("one.txt"), "one\n").unwrap();
        git(&there, &["add", "-A"]);
        git(&there, &["commit", "-qm", "Start"]);
        git(&there, &["branch", "shared"]);
        git(&there, &["branch", "only-there"]);
        git(&place, &["clone", "-q", "there", "here"]);
        let here = place.join("here");
        git(&here, &["branch", "shared"]);
        git(&here, &["worktree", "add", "-q", "../side", "-b", "busy"]);

        let bin = which::which("git").unwrap();
        let programs = Programs::only_in(bin.parent().unwrap());
        let runner = Runner::new(&programs, &here, None).unwrap();
        let rows = |runner: &Runner| {
            runner
                .list_branches(&here)
                .unwrap()
                .into_iter()
                .map(|branch| (branch.name.clone(), branch.badge()))
                .collect::<Vec<_>>()
        };
        let listed = rows(&runner);
        assert_eq!(listed[0], ("main".into(), Some("current")));
        for row in [
            ("shared", None),
            ("busy", Some("worktree")),
            ("origin/only-there", Some("remote")),
        ] {
            assert!(listed.contains(&(row.0.into(), row.1)), "{listed:?}");
        }
        assert_eq!(listed.len(), 4, "{listed:?}");

        let remote = runner
            .list_branches(&here)
            .unwrap()
            .into_iter()
            .find(|branch| branch.remote.is_some())
            .unwrap();
        runner.switch_branch(&remote).unwrap();
        assert_eq!(rows(&runner)[0], ("only-there".into(), Some("current")));
        assert_eq!(rows(&runner)[1], ("main".into(), Some("default")));
        runner.create_branch(&typed_name(" my new  idea ")).unwrap();
        assert_eq!(rows(&runner)[0].0, "my-new-idea");
        let error = runner.create_branch("bad..name").unwrap_err();
        assert_eq!(
            error.to_string(),
            "\"bad..name\" is not a valid branch name."
        );
    }
}
