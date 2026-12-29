//! Stacks: pull requests that build on each other. Pinned T3
//! githubStackActions.ts, githubStackRebase.ts and PullRequestStackMenu.tsx.

use crate::{
    git_actions::{ActionError, Runner},
    pull_requests::{Method, State},
    real_path::RealPath as _,
};
use serde::Deserialize;
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

const MERGE_LIMIT: Duration = Duration::from_mins(5);

/// Pull requests that build on each other, the lowest first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stack {
    pub number: u64,
    /// The branch under the lowest.
    pub base: String,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layer {
    pub number: u64,
    pub title: String,
    pub branch: String,
    pub state: State,
    pub is_draft: bool,
    /// The commit that its branch was at.
    pub head: Option<String>,
}

#[derive(Deserialize)]
struct RawStack {
    number: u64,
    base: Option<Base>,
    #[serde(default)]
    pull_requests: Vec<RawLayer>,
}

#[derive(Deserialize)]
struct RawLayer {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    draft: bool,
    head: Head,
    state: Option<String>,
    merged_at: Option<String>,
}

#[derive(Deserialize)]
struct Head {
    #[serde(rename = "ref")]
    name: String,
    sha: Option<String>,
}

/// The list gives a name, and one stack gives an object.
#[derive(Deserialize)]
#[serde(untagged)]
enum Base {
    Name(String),
    Branch {
        #[serde(rename = "ref")]
        name: String,
    },
}

impl From<RawStack> for Stack {
    fn from(raw: RawStack) -> Self {
        let layers = raw.pull_requests.into_iter().map(|layer| Layer {
            number: layer.number,
            title: if layer.title.is_empty() {
                layer.head.name.clone()
            } else {
                layer.title
            },
            branch: layer.head.name,
            state: if layer.merged_at.is_some() {
                State::Merged
            } else if layer
                .state
                .is_some_and(|state| state.eq_ignore_ascii_case("closed"))
            {
                State::Closed
            } else {
                State::Open
            },
            is_draft: layer.draft,
            head: layer.head.sha,
        });
        Self {
            number: raw.number,
            base: match raw.base {
                Some(Base::Name(name) | Base::Branch { name }) => name,
                None => String::new(),
            },
            layers: layers.collect(),
        }
    }
}

impl Stack {
    /// Where a pull request stands in it, from one.
    pub fn position(&self, number: u64) -> Option<usize> {
        let place = self.layers.iter().position(|layer| layer.number == number);
        place.map(|place| place + 1)
    }

    /// The unmerged layers up to a pull request, when they can be merged
    /// together.
    pub fn mergeable(&self, number: u64) -> Option<Vec<&Layer>> {
        let through = self.layers.get(..self.position(number)?)?;
        let ready =
            |layer: &&Layer| layer.state == State::Open && !layer.is_draft && layer.head.is_some();
        whole(unmerged(through), ready)
    }

    /// The unmerged layers, when their branches can be moved.
    pub fn rebasable(&self) -> Option<Vec<&Layer>> {
        let ready = |layer: &&Layer| layer.state == State::Open && layer.head.is_some();
        whole(unmerged(&self.layers), ready).filter(|_| !self.base.is_empty())
    }
}

fn unmerged(layers: &[Layer]) -> Vec<&Layer> {
    let open = layers.iter().filter(|layer| layer.state != State::Merged);
    open.collect()
}

fn whole<'a>(layers: Vec<&'a Layer>, ready: impl Fn(&&'a Layer) -> bool) -> Option<Vec<&'a Layer>> {
    (!layers.is_empty() && layers.iter().all(ready)).then_some(layers)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Progress {
    Pending,
    Merged,
    Enqueued,
    Failed,
}

#[derive(Default, Deserialize)]
struct Details {
    uuid: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Merge {
    status: Progress,
    #[serde(default)]
    details: Details,
}

fn refused(words: impl Into<String>) -> ActionError {
    ActionError::Command(words.into())
}

impl Runner {
    /// The stack that holds a pull request. Many repositories have none, and
    /// many hosts do not know stacks, so an error means the same.
    pub fn pull_request_stack(&self, number: u64) -> Option<Stack> {
        let place = format!("repos/{}/stacks", self.repository()?.slug());
        let ask = |path: &str| self.github(&["api", path], None).ok();
        let found = ask(&format!("{place}?pull_request={number}"))?;
        let found = serde_json::from_str::<Vec<RawStack>>(&found).ok()?;
        let brief = found.into_iter().next()?;
        // The list leaves out titles.
        let full = ask(&format!("{place}/{}", brief.number))
            .and_then(|said| serde_json::from_str::<RawStack>(&said).ok());
        Some(full.unwrap_or(brief).into())
    }

    /// The stack as it is now, if nothing that `layers` picks has changed
    /// since `seen` was shown.
    fn same_stack<'a>(
        &self,
        seen: &'a Stack,
        number: u64,
        layers: impl for<'b> Fn(&'b Stack) -> Option<Vec<&'b Layer>>,
    ) -> Result<Vec<&'a Layer>, ActionError> {
        let now = self
            .pull_request_stack(number)
            .filter(|now| (now.number, &now.base) == (seen.number, &seen.base));
        let wanted = layers(seen);
        let heads = |layers: &[&Layer]| {
            let heads = layers
                .iter()
                .map(|layer| (layer.number, layer.head.clone()));
            heads.collect::<Vec<_>>()
        };
        match (now.as_ref().and_then(&layers), wanted) {
            (Some(now), Some(wanted)) if heads(&now) == heads(&wanted) => Ok(wanted),
            _ => Err(refused(
                "The stack changed. Refresh the page before trying again.",
            )),
        }
    }

    /// Merges a pull request with the unmerged ones under it. GitHub checks
    /// their rules, then merges or queues them.
    pub(crate) fn merge_stack(
        &self,
        seen: &Stack,
        number: u64,
        method: Method,
    ) -> Result<(), ActionError> {
        let layers = self.same_stack(seen, number, |stack| stack.mergeable(number))?;
        let head = layers.last().and_then(|layer| layer.head.as_deref());
        let repository = self.repository().ok_or(ActionError::NoGitHub)?;
        let place = format!("repos/{}/pulls/{number}/merge-async", repository.slug());
        let body = serde_json::json!({
            "merge_method": match method {
                Method::Squash => "squash",
                Method::Merge => "merge",
                Method::Rebase => "rebase",
            },
            "merge_action": "default",
            "sha": head,
        });
        let read = |said: &str| {
            serde_json::from_str::<Merge>(said)
                .map_err(|_| refused("GitHub's answer about the stack could not be read."))
        };
        let mut merge = read(&self.github(
            &["api", &place, "--method", "PUT", "--input", "-"],
            Some(body.to_string().as_bytes()),
        )?)?;
        let started = Instant::now();
        let mut pause = Duration::from_secs(1);
        while merge.status == Progress::Pending {
            let Some(id) = merge.details.uuid.take() else {
                return Err(refused(
                    "GitHub's answer about the stack could not be read.",
                ));
            };
            if started.elapsed() > MERGE_LIMIT {
                return Err(refused(
                    "The merge is still running on GitHub. Look there before trying again.",
                ));
            }
            thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(10));
            merge = read(&self.github(&["api", &format!("{place}/{id}")], None)?)?;
        }
        if merge.status == Progress::Failed {
            let reason = merge.details.message.unwrap_or_default();
            return Err(refused(
                format!("GitHub refused to merge the stack. {reason}").trim(),
            ));
        }
        Ok(())
    }

    /// Moves each unmerged branch onto the one under it, the lowest onto the
    /// base, and pushes them. This happens in a folder of its own, so the
    /// project's files stay as they are.
    pub(crate) fn rebase_stack(&self, seen: &Stack, number: u64) -> Result<(), ActionError> {
        let layers = self.same_stack(seen, number, Stack::rebasable)?;
        let remote = self.remote().ok_or(ActionError::NoRemote)?;
        let mut fetch = vec!["fetch".into(), "--quiet".into(), "--no-tags".into()];
        fetch.push(remote.clone());
        let branches = layers.iter().map(|layer| &layer.branch);
        fetch.extend(
            std::iter::once(&seen.base)
                .chain(branches)
                .map(|branch| format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}")),
        );
        self.git(&fetch)?;
        // The last layer that was merged, whose commits the base may hold in
        // another form.
        let merged = seen
            .layers
            .iter()
            .take_while(|layer| layer.state == State::Merged)
            .last()
            .and_then(|layer| layer.head.clone());
        let home = tempfile::Builder::new().prefix("butler-stack-").tempdir()?;
        let tree = home.path().real_path()?.join("tree");
        let hooks = home.path().join("hooks");
        std::fs::create_dir(&hooks)?;
        let base = format!("refs/remotes/{remote}/{}", seen.base);
        self.git([
            "worktree".as_ref(),
            "add".as_ref(),
            "--quiet".as_ref(),
            "--detach".as_ref(),
            tree.as_os_str(),
            base.as_ref(),
        ])?;
        let done = self.cascade(&layers, &remote, &base, merged, &tree, &hooks);
        let cleared = self.git([
            "worktree".as_ref(),
            "remove".as_ref(),
            "--force".as_ref(),
            tree.as_os_str(),
        ]);
        done.and(cleared.map(drop))
    }

    fn cascade(
        &self,
        layers: &[&Layer],
        remote: &str,
        base: &str,
        merged: Option<String>,
        tree: &Path,
        hooks: &Path,
    ) -> Result<(), ActionError> {
        let hooks = format!("core.hooksPath={}", hooks.display());
        let git = |args: &[&str]| {
            let mut words = vec![
                "-C".as_ref(),
                tree.as_os_str(),
                "-c".as_ref(),
                hooks.as_ref(),
            ];
            words.extend(args.iter().map(std::ffi::OsStr::new));
            self.git(words)
        };
        let mut under: Option<String> = None;
        let mut onto = base.to_owned();
        for (count, layer) in layers.iter().enumerate() {
            let Some(head) = layer.head.as_deref() else {
                return Err(refused(
                    "The stack changed. Refresh the page before trying again.",
                ));
            };
            let from = match under.take() {
                Some(under) => under,
                None => match &merged {
                    Some(merged) if git(&["merge-base", "--is-ancestor", merged, head]).is_ok() => {
                        merged.clone()
                    }
                    _ => git(&["merge-base", base, head])?,
                },
            };
            git(&["checkout", "--quiet", "--detach", head])?;
            if let Err(cause) = git(&["rebase", "--quiet", "--onto", &onto, &from]) {
                // Fails when no rebase began, and then nothing is left over.
                let _ = git(&["rebase", "--abort"]);
                return Err(refused(format!(
                    "#{} does not apply on the layer below it. {count} of {} were rebased and stay so on GitHub.\n{cause}",
                    layer.number,
                    layers.len(),
                )));
            }
            let moved = git(&["rev-parse", "HEAD"])?;
            if moved != head {
                let branch = &layer.branch;
                git(&[
                    "push",
                    "--quiet",
                    &format!("--force-with-lease=refs/heads/{branch}:{head}"),
                    remote,
                    &format!("{moved}:refs/heads/{branch}"),
                ])
                .map_err(|cause| {
                    refused(format!(
                        "#{} could not be pushed. {count} of {} were rebased and stay so on GitHub.\n{cause}",
                        layer.number,
                        layers.len(),
                    ))
                })?;
            }
            under = Some(head.to_owned());
            onto = moved;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent::program::Programs;
    use std::{fs, os::unix::fs::PermissionsExt as _, process::Command};

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(["-c", "user.name=Fixture", "-c", "user.email=f@example.com"])
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(root: &Path, file: &str, text: &str) -> String {
        fs::write(root.join(file), text).unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", file]);
        git(root, &["rev-parse", "HEAD"])
    }

    /// `one` was merged into main as another commit; `two` and `three` stand
    /// on it. `gh` reads the stack from a file.
    #[test]
    fn a_stack_is_rebased_and_merged_only_as_it_was_shown() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().real_path().unwrap();
        let (hosted, root, bin) = (place.join("o/r.git"), place.join("work"), place.join("bin"));
        fs::create_dir_all(&hosted).unwrap();
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&root).unwrap();
        git(&hosted, &["init", "-q", "--bare"]);
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["config", "user.name", "Fixture"]);
        git(&root, &["config", "user.email", "f@example.com"]);
        git(
            &root,
            &["remote", "add", "origin", hosted.to_str().unwrap()],
        );
        commit(&root, "ground", "0");
        git(&root, &["checkout", "-q", "-b", "one"]);
        let one = commit(&root, "one", "1");
        git(&root, &["checkout", "-q", "-b", "two"]);
        let two = commit(&root, "two", "2");
        git(&root, &["checkout", "-q", "-b", "three"]);
        let three = commit(&root, "three", "3");
        git(&root, &["checkout", "-q", "main"]);
        fs::write(root.join("other"), "x").unwrap();
        commit(&root, "one", "1");
        git(
            &root,
            &["push", "-q", "origin", "main", "one", "two", "three"],
        );

        let write = |two: &str, three: &str| {
            let layer = |number: u64, name: &str, sha: &str, rest: &str| {
                format!(
                    r#"{{"number":{number},"title":"{name}","head":{{"ref":"{name}","sha":"{sha}"}},"state":"open"{rest}}}"#
                )
            };
            let layers = [
                layer(1, "one", &one, r#","merged_at":"2026-12-01T00:00:00Z""#),
                layer(2, "two", two, ""),
                layer(3, "three", three, ""),
            ]
            .join(",");
            let stack =
                format!(r#"{{"number":9,"base":{{"ref":"main"}},"pull_requests":[{layers}]}}"#);
            fs::write(bin.join("stack"), stack).unwrap();
        };
        write(&two, &three);
        let script = r#"#!/bin/sh
PATH=/usr/bin:/bin
here=$(dirname "$0")
case "$*" in
*"stacks?pull_request="*) echo "[$(cat "$here/stack")]" ;;
*"stacks/9") cat "$here/stack" ;;
*"merge-async --method PUT"*) cat > "$here/asked"; echo '{"status":"pending","details":{"uuid":"u1"}}' ;;
*"merge-async/u1") cat "$here/answer" ;;
esac
"#;
        let program = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|folder| folder.join("git"))
            .find(|path| path.is_file())
            .unwrap();
        // Its folder stands in for the address on GitHub.
        let named = format!(
            "#!/bin/sh\ncase \"$*\" in *get-url*) echo https://github.com/o/r.git ;; *) exec '{}' \"$@\" ;; esac\n",
            program.display()
        );
        for (name, script) in [("gh", script), ("git", named.as_str())] {
            fs::write(bin.join(name), script).unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let runner = Runner::new(&Programs::only_in(&bin), &root, None).unwrap();

        let seen = runner.pull_request_stack(3).unwrap();
        assert_eq!((seen.base.as_str(), seen.layers.len()), ("main", 3));
        assert_eq!(seen.mergeable(1), None, "it is merged already");
        assert_eq!(seen.mergeable(3).unwrap().len(), 2);

        runner.rebase_stack(&seen, 3).unwrap();
        let on_host = |name: &str| git(&hosted, &["rev-parse", &format!("refs/heads/{name}")]);
        let log = git(&hosted, &["log", "--format=%s", "three"]);
        assert_eq!(log, "three\ntwo\none\nground", "no commit twice");
        assert_eq!(git(&hosted, &["rev-parse", "three~2"]), on_host("main"));
        assert_eq!(on_host("one"), one);
        assert_eq!(git(&root, &["worktree", "list"]).lines().count(), 1);
        assert_eq!(git(&root, &["branch", "--show-current"]), "main");

        // What was shown is out of date now.
        write(&on_host("two"), &on_host("three"));
        let stale = runner.rebase_stack(&seen, 3).unwrap_err();
        assert!(stale.to_string().starts_with("The stack changed."));
        assert!(runner.merge_stack(&seen, 3, Method::Squash).is_err());
        assert!(!bin.join("asked").exists());

        let seen = runner.pull_request_stack(3).unwrap();
        fs::write(bin.join("answer"), r#"{"status":"merged","details":{}}"#).unwrap();
        runner.merge_stack(&seen, 3, Method::Squash).unwrap();
        let asked = fs::read_to_string(bin.join("asked")).unwrap();
        let asked: serde_json::Value = serde_json::from_str(&asked).unwrap();
        assert_eq!(
            asked,
            serde_json::json!({
                "merge_method": "squash",
                "merge_action": "default",
                "sha": on_host("three"),
            })
        );
        let answer = r#"{"status":"failed","details":{"message":"A check failed."}}"#;
        fs::write(bin.join("answer"), answer).unwrap();
        let no = runner.merge_stack(&seen, 3, Method::Merge).unwrap_err();
        assert_eq!(
            no.to_string(),
            "GitHub refused to merge the stack. A check failed."
        );

        // A layer that no longer applies stops it, and nothing is left behind.
        git(&root, &["pull", "-q", "origin", "main"]);
        commit(&root, "two", "another");
        git(&root, &["push", "-q", "origin", "main"]);
        let before = on_host("two");
        let clash = runner.rebase_stack(&seen, 3).unwrap_err();
        assert!(
            clash.to_string().starts_with("#2 does not apply"),
            "{clash}"
        );
        assert_eq!(on_host("two"), before);
        assert_eq!(git(&root, &["worktree", "list"]).lines().count(), 1);
    }
}
