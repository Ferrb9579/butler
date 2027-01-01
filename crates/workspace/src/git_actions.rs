//! Runs the Git actions that a person picks: commit, push, pull, and opening
//! a pull request, with an optional new branch first. Each step uses the
//! user's own `git` and `gh`, so their hooks, signing and sign-ins apply.
//! Order and wording: T3 Code v0.1.11 GitManager.ts.

use crate::{
    agent::{
        program::Programs,
        writer::{CommitChanges, CommitText, RequestChanges, Writer, WriterError},
    },
    git_action_state::Action,
};
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ActionError {
    #[error("Git is not installed.")]
    NoGit,
    #[error("GitHub CLI (gh) is not installed. Install it and run \"gh auth login\" first.")]
    NoGitHub,
    #[error("Cannot push from detached HEAD.")]
    Detached,
    #[error("There are no changes to commit.")]
    NothingToCommit,
    #[error(
        "Enter a name of letters, digits, dots, dashes and underscores, with or without its owner: name or owner/name."
    )]
    RepositoryName,
    #[error("Cannot push because no git remote is configured for this repository.")]
    NoRemote,
    #[error("Choose another branch before opening a pull request: \"{0}\" is the base branch.")]
    HeadIsBase(String),
    #[error("This works only for projects on this computer.")]
    Elsewhere,
    #[error("{0}")]
    Command(String),
    #[error(transparent)]
    Writer(#[from] WriterError),
    #[error("Could not prepare the commit: {0}")]
    Files(#[from] std::io::Error),
}

/// Who can see a repository that is published.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Visibility {
    #[default]
    Private,
    Public,
}

/// Also keeps a name from reading as an option of `gh`.
pub fn valid_repository_name(name: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && !part.starts_with(['-', '.'])
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    match name.split_once('/') {
        Some((owner, name)) => part(owner) && part(name),
        None => part(name),
    }
}

#[serde_as]
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Request {
    pub action: Action,
    /// Empty means "write one for me".
    pub message: Option<String>,
    /// `None` commits every change.
    #[serde_as(as = "Option<Vec<Base64>>")]
    pub files: Option<Vec<Vec<u8>>>,
    pub on_new_branch: bool,
}

impl Request {
    pub fn new(action: Action) -> Self {
        Self {
            action,
            message: None,
            files: None,
            on_new_branch: false,
        }
    }
}

/// What happened, in the words shown afterwards.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Outcome {
    pub title: String,
    pub detail: Option<String>,
    /// The page of a pull request or repository.
    pub url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
}

#[derive(Clone, Debug)]
pub struct Runner {
    git: PathBuf,
    github: Option<PathBuf>,
    path: OsString,
    root: PathBuf,
    writer: Option<Writer>,
    style: Style,
}

/// How commit messages and pull requests are written.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    /// Like the repository's own recent commits and its notes for agents.
    #[default]
    Repository,
    ConventionalCommits,
    Custom(String),
}

#[derive(Clone, Copy)]
enum Written {
    Commit,
    Request,
}

impl Runner {
    pub fn new(
        programs: &Programs,
        root: &Path,
        writer: Option<Writer>,
    ) -> Result<Self, ActionError> {
        Ok(Self {
            git: programs.locate("git").ok_or(ActionError::NoGit)?,
            github: programs.locate("gh"),
            path: programs.search_path().to_owned(),
            root: root.to_owned(),
            writer,
            style: Style::default(),
        })
    }

    pub fn styled(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// What the writer is told beyond its usual rules, as T3 Code v0.1.11
    /// TextGenerationPresets.ts and GitManager.ts put it.
    fn instructions(&self, written: Written) -> String {
        let (rule, examples) = match (&self.style, written) {
            (Style::Custom(own), _) => (own.as_str(), false),
            (Style::ConventionalCommits, Written::Commit) => (
                "Use Conventional Commits when generating commit subjects. Prefer the narrowest accurate type and include a scope only when it is obvious from the diff. Start the description after the colon with a lowercase word, never a proper noun or acronym, because commitlint rejects a capitalized description.",
                false,
            ),
            (Style::ConventionalCommits, Written::Request) => (
                "Keep the change request title concise. Do not force Conventional Commit syntax into the title unless the repository already uses it.",
                false,
            ),
            (Style::Repository, Written::Commit) => (
                "Follow the repository's established commit message style when examples are available.",
                true,
            ),
            (Style::Repository, Written::Request) => (
                "Follow the repository's established change request title and body style when examples are available.",
                true,
            ),
        };
        let mut parts = vec![rule.to_owned()];
        if examples {
            let subjects = self
                .git(["log", "-20", "--no-merges", "--format=%s"])
                .unwrap_or_default();
            if !subjects.is_empty() {
                parts.push(format!(
                    "Recent commit subjects from this repository:\n{subjects}"
                ));
            }
            let read = |name: &str| {
                let text = fs::read_to_string(self.root.join(name)).unwrap_or_default();
                text.trim().chars().take(8_000).collect::<String>()
            };
            let agents = read("AGENTS.md");
            let claude = if self.writer.as_ref().is_some_and(Writer::is_claude) {
                read("CLAUDE.md")
            } else {
                String::new()
            };
            if !agents.is_empty() {
                parts.push(format!("Local AGENTS.md:\n{agents}"));
            }
            // It is often a copy of the other one.
            if !claude.is_empty() && claude != agents {
                parts.push(format!("Local CLAUDE.md:\n{claude}"));
            }
        }
        parts.join("\n\n")
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Runs on a background thread. `progress` gets the line to show.
    pub fn run(&self, request: &Request, progress: &dyn Fn(&str)) -> Result<Outcome, ActionError> {
        if request.action == Action::Pull {
            progress("Pulling...");
            self.git(["pull", "--ff-only"])?;
            return Ok(Outcome {
                title: "Pulled".into(),
                ..Outcome::default()
            });
        }
        let commits = matches!(
            request.action,
            Action::Commit | Action::CommitPush | Action::CommitPushRequest
        );
        let pushes = matches!(
            request.action,
            Action::Push | Action::CommitPush | Action::CommitPushRequest | Action::CreateRequest
        );
        let requests = matches!(
            request.action,
            Action::CommitPushRequest | Action::CreateRequest
        );
        let mut branch = self.branch();
        if pushes && !request.on_new_branch && branch.is_none() {
            return Err(ActionError::Detached);
        }
        // Checked before anything is committed or pushed.
        if requests && self.github.is_none() {
            return Err(ActionError::NoGitHub);
        }
        if requests && !request.on_new_branch {
            let base = self.base(branch.as_deref());
            if branch == base {
                return Err(ActionError::HeadIsBase(base.unwrap_or_default()));
            }
        }

        let mut text = None;
        if request.on_new_branch {
            progress("Preparing feature branch...");
            let suggested = self
                .commit_text(request, branch.as_deref(), true)?
                .ok_or(ActionError::NothingToCommit)?;
            let wanted = suggested.branch.as_deref().unwrap_or(&suggested.subject);
            let name = free_branch_name(&self.branches()?, wanted);
            self.git(["switch", "-c", name.as_str()])?;
            branch = Some(name);
            text = Some(suggested);
        }

        let mut committed = None;
        if commits {
            if text.is_none() {
                if request.message.is_none() {
                    progress("Generating commit message...");
                }
                text = self.commit_text(request, branch.as_deref(), false)?;
            }
            match text {
                Some(text) => {
                    progress("Committing...");
                    self.commit(request, &text)?;
                    let oid = self.git(["rev-parse", "--short=7", "HEAD"])?;
                    committed = Some((oid, text.subject));
                }
                // Pushing earlier commits still makes sense on a clean tree.
                None if pushes => {}
                None => return Err(ActionError::NothingToCommit),
            }
        }

        let mut outcome = Outcome {
            title: "Done".into(),
            ..Outcome::default()
        };
        if let Some((oid, subject)) = &committed {
            outcome.title = format!("Committed {oid}");
            outcome.detail = Some(subject.clone());
        }
        if pushes {
            progress("Pushing...");
            let branch = branch.as_deref().ok_or(ActionError::Detached)?;
            if let Some(target) = self.push(branch)? {
                let oid = committed
                    .as_ref()
                    .map(|(oid, _)| format!(" {oid}"))
                    .unwrap_or_default();
                outcome.title = format!("Pushed{oid} to {target}");
            }
        }
        if requests {
            progress("Preparing PR...");
            let branch = branch.as_deref().ok_or(ActionError::Detached)?;
            return self.open_request(branch, progress);
        }
        Ok(outcome)
    }

    /// `None` when there is nothing to commit.
    fn commit_text(
        &self,
        request: &Request,
        branch: Option<&str>,
        with_branch: bool,
    ) -> Result<Option<CommitText>, ActionError> {
        let index = Draft::new(self, request.files.as_deref())?;
        let summary = index.git(self, &["diff", "--cached", "--name-status"])?;
        if summary.is_empty() {
            return Ok(None);
        }
        if let Some(message) = &request.message {
            let (subject, body) = message.split_once('\n').unwrap_or((message, ""));
            return Ok(Some(CommitText {
                subject: subject.trim().into(),
                body: body.trim().into(),
                branch: None,
            }));
        }
        let patch = index.git(
            self,
            &[
                "diff",
                "--cached",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--minimal",
            ],
        )?;
        let changes = CommitChanges {
            branch,
            summary: &summary,
            patch: &patch,
            instructions: &self.instructions(Written::Commit),
        };
        let writer = self.writer.as_ref().ok_or(WriterError::NoAgent)?;
        let mut text = writer.commit(&self.root, changes, with_branch)?;
        text.subject = subject_line(&text.subject);
        text.body = text.body.trim().into();
        Ok(Some(text))
    }

    fn commit(&self, request: &Request, text: &CommitText) -> Result<(), ActionError> {
        let mut args = vec!["commit", "-m", text.subject.as_str()];
        if !text.body.is_empty() {
            args.extend(["-m", text.body.as_str()]);
        }
        match &request.files {
            // Naming the files leaves anything else that is staged as it was.
            Some(files) => {
                let list = nul_separated(files);
                let from_list = ["--pathspec-from-file=-", "--pathspec-file-nul"];
                self.git_with(["add", "-A"].iter().chain(&from_list), &[], Some(&list))?;
                self.git_with(args.iter().chain(&from_list), &[], Some(&list))?;
            }
            None => {
                self.git(["add", "-A"])?;
                self.git_with(&args, &[], None)?;
            }
        }
        Ok(())
    }

    /// The remote branch, or `None` when it already had everything.
    fn push(&self, branch: &str) -> Result<Option<String>, ActionError> {
        let upstream = self
            .git([
                "rev-parse",
                "--abbrev-ref",
                "--symbolic-full-name",
                "@{upstream}",
            ])
            .ok();
        if let Some(upstream) = &upstream {
            let ahead = self.git(["rev-list", "--count", "@{upstream}..HEAD"])?;
            if ahead == "0" {
                return Ok(None);
            }
            let remote = self
                .git(["config", "--get", &format!("branch.{branch}.remote")])
                .map_err(|_| ActionError::NoRemote)?;
            let name = upstream
                .strip_prefix(&format!("{remote}/"))
                .unwrap_or(branch);
            self.git(["push", "--", &remote, &format!("HEAD:refs/heads/{name}")])?;
            return Ok(Some(upstream.clone()));
        }
        let remote = self.remote().ok_or(ActionError::NoRemote)?;
        self.git([
            "push",
            "--set-upstream",
            "--",
            &remote,
            &format!("HEAD:refs/heads/{branch}"),
        ])?;
        Ok(Some(format!("{remote}/{branch}")))
    }

    fn open_request(&self, branch: &str, progress: &dyn Fn(&str)) -> Result<Outcome, ActionError> {
        if let Some(found) = self.pull_request() {
            return Ok(Outcome {
                title: format!("Opened PR #{}", found.number),
                detail: Some(found.title),
                url: Some(found.url),
            });
        }
        let base = self.base(Some(branch)).ok_or(ActionError::NoRemote)?;
        progress("Generating PR content...");
        let remote = self.remote().ok_or(ActionError::NoRemote)?;
        let range = [format!("{remote}/{base}"), base.clone()]
            .into_iter()
            .find(|name| {
                self.git([
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{name}^{{commit}}"),
                ])
                .is_ok()
            })
            .map_or_else(|| "HEAD~1..HEAD".to_owned(), |name| format!("{name}..HEAD"));
        let commits = self.git(["log", "--format=%h %s%n%b", &range, "--"])?;
        let summary = self.git(["diff", "--stat", &range, "--"])?;
        let patch = self.git([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--minimal",
            &range,
            "--",
        ])?;
        let template = [
            ".github/pull_request_template.md",
            ".github/PULL_REQUEST_TEMPLATE.md",
            "docs/pull_request_template.md",
            "pull_request_template.md",
            "PULL_REQUEST_TEMPLATE.md",
        ]
        .iter()
        .find_map(|name| fs::read_to_string(self.root.join(name)).ok());
        let writer = self.writer.as_ref().ok_or(WriterError::NoAgent)?;
        let text = writer.request(
            &self.root,
            RequestChanges {
                base: &base,
                head: branch,
                commits: &commits,
                summary: &summary,
                patch: &patch,
                template: template.as_deref(),
                instructions: &self.instructions(Written::Request),
            },
        )?;
        let title = text.title.trim().lines().next().unwrap_or_default().trim();
        let title = if title.is_empty() {
            "Update project changes"
        } else {
            title
        };
        progress("Creating pull request...");
        let made = self.github(
            &[
                "pr",
                "create",
                "--base",
                &base,
                "--head",
                branch,
                "--title",
                title,
                "--body-file",
                "-",
            ],
            Some(text.body.as_bytes()),
        )?;
        let url = made
            .split_whitespace()
            .rev()
            .find(|word| word.starts_with("https://"))
            .map(str::to_owned);
        let number = url
            .as_deref()
            .and_then(|url| url.rsplit('/').next())
            .filter(|number| number.chars().all(|c| c.is_ascii_digit()))
            .map(|number| format!(" #{number}"))
            .unwrap_or_default();
        Ok(Outcome {
            title: format!("Created PR{number}"),
            detail: Some(title.to_owned()),
            url,
        })
    }

    /// The open pull request of the branch that is checked out, if `gh` finds one.
    pub fn pull_request(&self) -> Option<PullRequest> {
        let found = self
            .github(&["pr", "view", "--json", "number,title,url,state"], None)
            .ok()?;
        serde_json::from_str::<PullRequest>(&found)
            .ok()
            .filter(|found| found.state == "OPEN" && found.url.starts_with("https://"))
    }

    /// Whether the branch that is checked out has a merged pull request and
    /// nothing newer than it.
    pub fn is_merged(&self) -> bool {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Found {
            state: String,
            head_ref_oid: String,
        }
        let read = || {
            let found = self
                .github(&["pr", "view", "--json", "state,headRefOid"], None)
                .ok()?;
            let found = serde_json::from_str::<Found>(&found).ok()?;
            let head = self.git(&["rev-parse", "HEAD"]).ok()?;
            Some(found.state == "MERGED" && head.trim() == found.head_ref_oid)
        };
        read().unwrap_or(false)
    }

    /// Makes a GitHub repository of this one, named `origin`, and pushes the
    /// branch to it.
    pub fn publish(&self, name: &str, visibility: Visibility) -> Result<Outcome, ActionError> {
        let name = name.trim();
        if !valid_repository_name(name) {
            return Err(ActionError::RepositoryName);
        }
        let visibility = match visibility {
            Visibility::Private => "--private",
            Visibility::Public => "--public",
        };
        let said = self.github(
            &[
                "repo", "create", name, visibility, "--source", ".", "--remote", "origin", "--push",
            ],
            None,
        )?;
        Ok(Outcome {
            title: "Published repository".into(),
            detail: Some(name.to_owned()),
            url: said
                .split_whitespace()
                .find(|word| word.starts_with("https://"))
                .map(str::to_owned),
        })
    }

    /// Turns a plain folder into a repository.
    pub fn initialize(&self) -> Result<(), ActionError> {
        self.git(["init"]).map(drop)
    }

    pub fn current_branch(&self) -> Option<String> {
        self.branch()
    }

    pub(crate) fn branch(&self) -> Option<String> {
        self.git(["symbolic-ref", "--quiet", "--short", "HEAD"])
            .ok()
            .filter(|name| !name.is_empty())
    }

    pub(crate) fn branches(&self) -> Result<Vec<String>, ActionError> {
        Ok(self
            .git(["for-each-ref", "--format=%(refname:short)", "refs/heads"])?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub(crate) fn remote(&self) -> Option<String> {
        let remotes = self.git(["remote"]).ok()?;
        remotes
            .lines()
            .find(|name| *name == "origin")
            .or_else(|| remotes.lines().next())
            .map(str::to_owned)
    }

    /// The branch a pull request goes into: the one `gh` was told, else the
    /// remote's default, else a branch called main or master.
    fn base(&self, branch: Option<&str>) -> Option<String> {
        if let Some(branch) = branch
            && let Ok(base) =
                self.git(["config", "--get", &format!("branch.{branch}.gh-merge-base")])
        {
            return Some(base);
        }
        let remote = self.remote()?;
        self.git([
            "symbolic-ref",
            "--quiet",
            "--short",
            &format!("refs/remotes/{remote}/HEAD"),
        ])
        .ok()
        .and_then(|full| full.strip_prefix(&format!("{remote}/")).map(str::to_owned))
        .or_else(|| {
            ["main", "master"].into_iter().find_map(|name| {
                self.git([
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/remotes/{remote}/{name}"),
                ])
                .ok()
                .map(|_| name.to_owned())
            })
        })
    }

    pub(crate) fn git<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<String, ActionError> {
        self.git_with(args, &[], None)
    }

    fn git_with<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
        environment: &[(&str, &OsStr)],
        input: Option<&[u8]>,
    ) -> Result<String, ActionError> {
        let mut command = Command::new(&self.git);
        command.args(args).env("GIT_LITERAL_PATHSPECS", "1");
        for (name, value) in environment {
            command.env(name, value);
        }
        self.finish(command, input)
    }

    pub(crate) fn github(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
    ) -> Result<String, ActionError> {
        let program = self.github.as_ref().ok_or(ActionError::NoGitHub)?;
        let mut command = Command::new(program);
        command.args(args).env("GH_PROMPT_DISABLED", "1");
        self.finish(command, input)
    }

    fn finish(&self, mut command: Command, input: Option<&[u8]>) -> Result<String, ActionError> {
        let mut child = command
            .current_dir(&self.root)
            .env("PATH", &self.path)
            // There is no terminal to answer a password question in.
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Small enough for a pipe or read at once by git and gh.
        if let (Some(mut pipe), Some(input)) = (child.stdin.take(), input) {
            let _ = pipe.write_all(input);
        }
        let output = child.wait_with_output()?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_owned());
        }
        let text = [&output.stderr, &output.stdout]
            .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or_else(|| "The command failed without a message.".into());
        Err(ActionError::Command(last_part(&without_secrets(&text))))
    }
}

/// A copy of the index, so that reading what a commit would hold changes
/// nothing if the person cancels or the agent fails.
struct Draft {
    _folder: tempfile::TempDir,
    index: PathBuf,
}

impl Draft {
    fn new(runner: &Runner, files: Option<&[Vec<u8>]>) -> Result<Self, ActionError> {
        let folder = tempfile::tempdir()?;
        let index = folder.path().join("index");
        let real = runner
            .root
            .join(runner.git(["rev-parse", "--git-path", "index"])?);
        let draft = Self {
            _folder: folder,
            index,
        };
        match files {
            // Only the chosen files, whatever else is staged.
            Some(files) => {
                if runner
                    .git(["rev-parse", "--verify", "--quiet", "HEAD"])
                    .is_ok()
                {
                    draft.git(runner, &["read-tree", "HEAD"])?;
                }
                runner.git_with(
                    ["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
                    &[("GIT_INDEX_FILE", draft.index.as_os_str())],
                    Some(&nul_separated(files)),
                )?;
            }
            None => {
                if real.exists() {
                    fs::copy(&real, &draft.index)?;
                }
                draft.git(runner, &["add", "-A"])?;
            }
        }
        Ok(draft)
    }

    fn git(&self, runner: &Runner, args: &[&str]) -> Result<String, ActionError> {
        runner.git_with(args, &[("GIT_INDEX_FILE", self.index.as_os_str())], None)
    }
}

fn nul_separated(files: &[Vec<u8>]) -> Vec<u8> {
    let mut list = files.join(&0);
    list.push(0);
    list
}

/// Remote addresses can carry a token; never show it.
fn without_secrets(text: &str) -> String {
    static ADDRESS: std::sync::LazyLock<Option<regex::Regex>> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(https?://)[^/@\s]+@").ok());
    match &*ADDRESS {
        Some(address) => address.replace_all(text, "$1").into_owned(),
        None => text.to_owned(),
    }
}

/// Hooks can print a lot; the reason is at the end.
fn last_part(text: &str) -> String {
    let lines: Vec<_> = text.lines().collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
}

fn subject_line(raw: &str) -> String {
    let line = raw.trim().lines().next().unwrap_or_default();
    let line: String = line.trim().trim_end_matches('.').chars().take(72).collect();
    match line.trim_end() {
        "" => "Update project files".into(),
        line => line.into(),
    }
}

/// sanitizeFeatureBranchName in packages/shared/src/git.ts.
pub fn branch_name(raw: &str) -> String {
    let mut name = String::new();
    for c in raw.trim().to_lowercase().chars() {
        match c {
            '\'' | '"' | '`' => {}
            'a'..='z' | '0'..='9' | '/' | '_' => {
                if c != '/' || !name.ends_with('/') {
                    name.push(c);
                }
            }
            _ if !name.ends_with('-') => name.push('-'),
            _ => {}
        }
    }
    let edge = ['.', '/', '_', '-'];
    let name: String = name.trim_matches(edge).chars().take(64).collect();
    let name = name.trim_end_matches(edge);
    match name {
        "" => "feature/update".into(),
        name if name.contains('/') => name.into(),
        name => format!("feature/{name}"),
    }
}

/// resolveAutoFeatureBranchName: a taken name gets the next number.
pub fn free_branch_name(existing: &[String], wanted: &str) -> String {
    let existing: Vec<_> = existing.iter().map(|name| name.to_lowercase()).collect();
    let wanted = branch_name(wanted);
    let parts: Vec<_> = wanted.split('/').collect();
    let mut resolved = String::new();
    for (index, part) in parts.iter().enumerate() {
        let base = if resolved.is_empty() {
            (*part).to_owned()
        } else {
            format!("{resolved}/{part}")
        };
        let last = index + 1 == parts.len();
        let taken = |name: &str| {
            existing.iter().any(|other| {
                other == name
                    || last
                        && other
                            .strip_prefix(name)
                            .is_some_and(|rest| rest.starts_with('/'))
            })
        };
        resolved = std::iter::once(base.clone())
            .chain((2_u32..).map(|n| format!("{base}-{n}")))
            .find(|name| !taken(name))
            .unwrap_or(base);
    }
    resolved
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::agent::Provider;
    use std::os::unix::fs::PermissionsExt as _;

    struct Place {
        folder: tempfile::TempDir,
        programs: Programs,
    }

    impl Place {
        /// A clone with one commit, its remote, and stand-ins for an agent and gh.
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let bin = folder.path().join("bin");
            fs::create_dir(&bin).unwrap();
            let git = which::which("git").unwrap();
            for (name, script) in [
                ("git", format!("exec {} \"$@\"\n", git.display())),
                (
                    "claude",
                    r#"cat > "$(dirname "$0")/prompt"
case "$*" in
*title*) echo '{"structured_output":{"title":"Stop the queue","body":"Body text"}}' ;;
*) echo '{"structured_output":{"subject":"Stop the queue.","body":"","branch":"Stop queue"}}' ;;
esac
"#
                    .to_owned(),
                ),
                (
                    "gh",
                    r#"here=$(dirname "$0")
[ "$2" = view ] && exit 1
echo "$@" > "$here/gh-args"; cat > "$here/gh-body"
echo https://example.com/owner/project/pull/12
"#
                    .to_owned(),
                ),
            ] {
                let path = bin.join(name);
                fs::write(&path, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{script}")).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let place = Self {
                programs: Programs::only_in(&bin),
                folder,
            };
            place.git_in(place.folder.path(), &["init", "-q", "--bare", "remote.git"]);
            place.git_in(place.folder.path(), &["init", "-q", "-b", "main", "work"]);
            for (key, value) in [
                ("user.name", "Fixture"),
                ("user.email", "fixture@example.com"),
                ("commit.gpgsign", "false"),
            ] {
                place.git(&["config", key, value]);
            }
            place.git(&["remote", "add", "origin", "../remote.git"]);
            place.write("one.txt", "one\n");
            place.git(&["add", "-A"]);
            place.git(&["commit", "-qm", "Start"]);
            place.git(&["push", "-qu", "origin", "main"]);
            place
        }

        fn root(&self) -> PathBuf {
            self.folder.path().join("work")
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.root().join(name), text).unwrap();
        }

        fn git(&self, args: &[&str]) -> String {
            self.git_in(&self.root(), args)
        }

        fn git_in(&self, root: &Path, args: &[&str]) -> String {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        }

        fn run(&self, request: &Request) -> (Result<Outcome, ActionError>, Vec<String>) {
            let writer = Writer::choose(&self.programs, [(Provider::Claude, None)]);
            let runner = Runner::new(&self.programs, &self.root(), writer).unwrap();
            let steps = std::cell::RefCell::new(Vec::new());
            let result = runner.run(request, &|step| steps.borrow_mut().push(step.to_owned()));
            (result, steps.into_inner())
        }
    }

    #[test]
    fn a_partial_commit_leaves_other_staged_work_alone() {
        let place = Place::new();
        place.write("one.txt", "changed\n");
        place.write("two.txt", "staged by hand\n");
        place.git(&["add", "two.txt"]);
        let (result, steps) = place.run(&Request {
            message: Some("Change one\n\nBecause".into()),
            files: Some(vec![b"one.txt".to_vec()]),
            ..Request::new(Action::Commit)
        });
        let outcome = result.unwrap();
        assert!(outcome.title.starts_with("Committed "), "{outcome:?}");
        assert_eq!(outcome.detail.as_deref(), Some("Change one"));
        assert_eq!(steps, ["Committing..."]);
        assert_eq!(
            place.git(&["log", "-1", "--format=%B"]),
            "Change one\n\nBecause"
        );
        assert_eq!(place.git(&["show", "--format=", "--name-only"]), "one.txt");
        assert_eq!(place.git(&["diff", "--cached", "--name-only"]), "two.txt");
    }

    #[test]
    fn an_empty_message_is_written_by_the_agent_and_pushed() {
        let place = Place::new();
        place.write("one.txt", "changed\n");
        let (result, steps) = place.run(&Request::new(Action::CommitPush));
        let outcome = result.unwrap();
        assert!(outcome.title.ends_with(" to origin/main"), "{outcome:?}");
        assert_eq!(
            steps,
            [
                "Generating commit message...",
                "Committing...",
                "Pushing..."
            ]
        );
        assert_eq!(place.git(&["log", "-1", "--format=%s"]), "Stop the queue");
        assert_eq!(
            place.git(&["rev-parse", "HEAD"]),
            place.git(&["ls-remote", "origin", "refs/heads/main"])[..40]
        );
        let (result, _) = place.run(&Request::new(Action::Commit));
        assert!(matches!(result, Err(ActionError::NothingToCommit)));
    }

    #[test]
    fn the_writer_is_told_how_to_write() {
        let place = Place::new();
        place.write("AGENTS.md", "Say why, not what.");
        place.write("one.txt", "two\n");
        let writer = Writer::choose(&place.programs, [(Provider::Claude, None)]);
        let runner = Runner::new(&place.programs, &place.root(), writer).unwrap();
        let told = |style: Style| {
            let runner = runner.clone().styled(style);
            runner
                .commit_text(&Request::new(Action::Commit), Some("main"), false)
                .unwrap();
            fs::read_to_string(place.folder.path().join("bin/prompt")).unwrap()
        };
        let prompt = told(Style::Repository);
        assert!(prompt.contains("from this repository:\nStart"), "{prompt}");
        assert!(prompt.contains("Local AGENTS.md:\nSay why, not what."));
        assert!(told(Style::ConventionalCommits).contains("Use Conventional Commits"));
        let prompt = told(Style::Custom("Write like a pirate".into()));
        assert!(prompt.contains("Additional instructions:\nWrite like a pirate"));
        assert!(!prompt.contains("from this repository"));
        assert!(!told(Style::Custom(String::new())).contains("Additional"));
    }

    #[test]
    fn a_new_branch_is_committed_pushed_and_proposed() {
        let place = Place::new();
        place.git(&["branch", "feature/stop-queue"]);
        place.write("one.txt", "changed\n");
        let (result, _) = place.run(&Request::new(Action::CommitPushRequest));
        assert!(
            matches!(&result, Err(ActionError::HeadIsBase(base)) if base == "main"),
            "{result:?}"
        );
        assert_eq!(place.git(&["status", "--porcelain"]), "M one.txt");

        let (result, _) = place.run(&Request {
            on_new_branch: true,
            ..Request::new(Action::CommitPushRequest)
        });
        let outcome = result.unwrap();
        assert_eq!(outcome.title, "Created PR #12");
        assert_eq!(
            outcome.url.as_deref(),
            Some("https://example.com/owner/project/pull/12")
        );
        assert_eq!(
            place.git(&["branch", "--show-current"]),
            "feature/stop-queue-2"
        );
        let bin = place.folder.path().join("bin");
        let args = fs::read_to_string(bin.join("gh-args")).unwrap();
        assert!(args.contains("--base main --head feature/stop-queue-2 --title Stop the queue"));
        assert_eq!(
            fs::read_to_string(bin.join("gh-body")).unwrap(),
            "Body text"
        );
    }

    #[test]
    fn a_failing_hook_keeps_the_changes_and_shows_its_reason() {
        let place = Place::new();
        place.write("one.txt", "changed\n");
        let hook = place.root().join(".git/hooks/pre-commit");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, "#!/bin/sh\necho 'Format your code' >&2\nexit 1\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
        let (result, _) = place.run(&Request {
            message: Some("Change one".into()),
            ..Request::new(Action::Commit)
        });
        assert_eq!(result.unwrap_err().to_string(), "Format your code");
        assert_eq!(
            fs::read_to_string(place.root().join("one.txt")).unwrap(),
            "changed\n"
        );
        assert_eq!(place.git(&["log", "--format=%s"]), "Start");
    }

    #[test]
    fn pulling_only_moves_forward() {
        let place = Place::new();
        place.git_in(place.folder.path(), &["clone", "-q", "remote.git", "other"]);
        let other = place.folder.path().join("other");
        fs::write(other.join("two.txt"), "two\n").unwrap();
        place.git_in(&other, &["checkout", "-q", "-B", "main", "origin/main"]);
        place.git_in(&other, &["add", "-A"]);
        place.git_in(
            &other,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.com",
                "commit",
                "-qm",
                "Two",
            ],
        );
        place.git_in(&other, &["push", "-q", "origin", "main"]);
        assert_eq!(
            place.run(&Request::new(Action::Pull)).0.unwrap().title,
            "Pulled"
        );
        assert!(place.root().join("two.txt").exists());
    }

    #[test]
    fn branch_names_are_safe_and_free() {
        assert_eq!(
            branch_name("Fix: the \"login\" page!"),
            "feature/fix-the-login-page"
        );
        assert_eq!(branch_name("fix/Login Error"), "fix/login-error");
        assert_eq!(branch_name("..."), "feature/update");
        let taken = ["feature/a".to_owned(), "feature/a-2".to_owned()];
        assert_eq!(free_branch_name(&taken, "a"), "feature/a-3");
        assert_eq!(free_branch_name(&["fix".to_owned()], "fix/b"), "fix-2/b");
        assert_eq!(
            without_secrets("fatal: https://user:token@example.com/x"),
            "fatal: https://example.com/x"
        );
    }

    #[test]
    fn publishing_creates_the_repository_with_the_chosen_name_and_visibility() {
        for name in ["app", "me/my_app.rs"] {
            assert!(valid_repository_name(name), "{name}");
        }
        for name in ["", "--push", "a/b/c", "my app", "me/", ".git"] {
            assert!(!valid_repository_name(name), "{name}");
        }
        let place = Place::new();
        let runner = Runner::new(&place.programs, &place.root(), None).unwrap();
        let outcome = runner.publish(" me/app ", Visibility::Private).unwrap();
        assert_eq!(outcome.detail.as_deref(), Some("me/app"));
        assert!(outcome.url.unwrap().starts_with("https://"));
        assert_eq!(
            fs::read_to_string(place.folder.path().join("bin/gh-args"))
                .unwrap()
                .trim(),
            "repo create me/app --private --source . --remote origin --push"
        );
        assert!(matches!(
            runner.publish("--public", Visibility::Private),
            Err(ActionError::RepositoryName)
        ));
    }
}
