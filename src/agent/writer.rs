//! Short one-off texts from an installed agent: commit messages, pull request
//! descriptions and thread titles. The agent runs without tools, so the text
//! it is shown cannot make it change anything.
//!
//! Prompts and arguments: T3 Code v0.1.11 textGenerationPrompts.ts,
//! ClaudeTextGeneration.ts and CodexTextGeneration.ts.

use super::program::Programs;
use crate::{accounts::Environment, profile::Provider};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use thiserror::Error;

const TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Error)]
pub enum WriterError {
    #[error("No installed agent can write this. Write it yourself, or install Claude or Codex.")]
    NoAgent,
    #[error("{0} could not start: {1}")]
    Start(&'static str, std::io::Error),
    #[error("{0} took too long to answer.")]
    TimedOut(&'static str),
    #[error("{0} could not write this: {1}")]
    Failed(&'static str, String),
    #[error("{0} gave an answer Butler could not read.")]
    Unreadable(&'static str),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct CommitText {
    pub subject: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct RequestText {
    pub title: String,
    #[serde(default)]
    pub body: String,
}

#[derive(Clone, Copy, Debug)]
pub struct CommitChanges<'a> {
    pub branch: Option<&'a str>,
    pub summary: &'a str,
    pub patch: &'a str,
    /// How the user or the repository wants it written.
    pub instructions: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct RequestChanges<'a> {
    pub base: &'a str,
    pub head: &'a str,
    pub commits: &'a str,
    pub summary: &'a str,
    pub patch: &'a str,
    pub template: Option<&'a str>,
    pub instructions: &'a str,
}

/// An installed agent that can write short texts.
#[derive(Clone, Debug)]
pub struct Writer {
    provider: Provider,
    program: PathBuf,
    environment: Environment,
}

impl Writer {
    /// The thread's own agent if it can, else another enabled one.
    pub fn choose(
        programs: &Programs,
        candidates: impl IntoIterator<Item = (Provider, Option<PathBuf>)>,
    ) -> Option<Self> {
        candidates
            .into_iter()
            .filter(|(provider, _)| *provider != Provider::Cursor)
            .find_map(|(provider, chosen)| {
                let program = programs.find(provider, chosen.as_deref()).ok()?;
                Some(Self {
                    provider,
                    program,
                    environment: programs.environment(provider),
                })
            })
    }

    pub fn is_claude(&self) -> bool {
        self.provider == Provider::Claude
    }

    pub fn commit(
        &self,
        root: &Path,
        changes: CommitChanges<'_>,
        with_branch: bool,
    ) -> Result<CommitText, WriterError> {
        let mut keys = vec!["subject", "body"];
        if with_branch {
            keys.push("branch");
        }
        self.ask(root, &commit_prompt(changes, with_branch), &keys)
    }

    pub fn request(
        &self,
        root: &Path,
        changes: RequestChanges<'_>,
    ) -> Result<RequestText, WriterError> {
        self.ask(root, &request_prompt(changes), &["title", "body"])
    }

    pub fn thread_title(
        &self,
        root: &Path,
        message: &str,
        project: Option<&str>,
    ) -> Result<String, WriterError> {
        #[derive(Deserialize)]
        struct Title {
            title: String,
        }
        let title: Title = self.ask(root, &title_prompt(message, project), &["title"])?;
        clean_title(&title.title).ok_or(WriterError::Unreadable(self.provider.label()))
    }

    fn ask<T: for<'de> Deserialize<'de>>(
        &self,
        root: &Path,
        prompt: &str,
        keys: &[&str],
    ) -> Result<T, WriterError> {
        let name = self.provider.label();
        let schema = json!({
            "type": "object",
            "properties": keys.iter()
                .map(|key| ((*key).to_owned(), json!({ "type": "string" })))
                .collect::<serde_json::Map<_, _>>(),
            "required": keys,
            "additionalProperties": false,
        })
        .to_string();
        let answer = match self.provider {
            Provider::Codex => self.codex(root, prompt, &schema)?,
            _ => self.claude(root, prompt, &schema)?,
        };
        serde_json::from_value(answer).map_err(|_| WriterError::Unreadable(name))
    }

    fn claude(&self, root: &Path, prompt: &str, schema: &str) -> Result<Value, WriterError> {
        #[derive(Deserialize)]
        struct Envelope {
            #[serde(default)]
            is_error: bool,
            #[serde(default)]
            result: String,
            structured_output: Option<Value>,
        }
        let name = self.provider.label();
        let mut command = Command::new(&self.program);
        command.current_dir(root).envs(&self.environment).args([
            "-p",
            "--output-format",
            "json",
            "--json-schema",
            schema,
            "--model",
            "claude-haiku-5-5",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--tools",
            "",
            "--disable-slash-commands",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--permission-mode",
            "dontAsk",
        ]);
        let (success, output, errors) = self.run(command, prompt)?;
        let envelope: Option<Envelope> = serde_json::from_str(output.trim()).ok();
        match envelope {
            Some(envelope) if envelope.is_error || !success => {
                Err(WriterError::Failed(name, brief(&envelope.result, &errors)))
            }
            Some(envelope) => envelope
                .structured_output
                .ok_or(WriterError::Unreadable(name)),
            None if !success => Err(WriterError::Failed(name, brief(&errors, &output))),
            None => Err(WriterError::Unreadable(name)),
        }
    }

    fn codex(&self, root: &Path, prompt: &str, schema: &str) -> Result<Value, WriterError> {
        let name = self.provider.label();
        let folder = tempfile::tempdir().map_err(|error| WriterError::Start(name, error))?;
        let (schema_file, answer_file) = (
            folder.path().join("schema.json"),
            folder.path().join("answer.json"),
        );
        fs::write(&schema_file, schema).map_err(|error| WriterError::Start(name, error))?;
        let mut command = Command::new(&self.program);
        command
            .current_dir(root)
            .envs(&self.environment)
            .args([
                "exec",
                "--ephemeral",
                "--skip-git-repo-check",
                "-s",
                "read-only",
                "--model",
                "gpt-6-luna",
                "--config",
                r#"model_reasoning_effort="low""#,
                "--config",
                "features.hooks=false",
                "--output-schema",
            ])
            .arg(&schema_file)
            .arg("--output-last-message")
            .arg(&answer_file)
            .arg("-");
        let (success, output, errors) = self.run(command, prompt)?;
        if !success {
            return Err(WriterError::Failed(name, brief(&errors, &output)));
        }
        fs::read_to_string(&answer_file)
            .ok()
            .and_then(|answer| serde_json::from_str(answer.trim()).ok())
            .ok_or(WriterError::Unreadable(name))
    }

    fn run(
        &self,
        mut command: Command,
        prompt: &str,
    ) -> Result<(bool, String, String), WriterError> {
        let name = self.provider.label();
        let start = |error| WriterError::Start(name, error);
        let mut child = command
            .env_remove("CLAUDECODE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(start)?;
        let input = child.stdin.take();
        let prompt = prompt.to_owned();
        // A program that ends early closes its input; that is not our error.
        let writing = thread::spawn(move || {
            if let Some(mut input) = input {
                let _ = input.write_all(prompt.as_bytes());
            }
        });
        let output = reader(child.stdout.take());
        let errors = reader(child.stderr.take());
        let status = wait(&mut child, TIMEOUT);
        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = writing.join();
        let output = output.join().unwrap_or_default();
        let errors = errors.join().unwrap_or_default();
        match status {
            Some(success) => Ok((success, output, errors)),
            None => Err(WriterError::TimedOut(name)),
        }
    }
}

fn reader(pipe: Option<impl std::io::Read + Send + 'static>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(4 << 20).read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

pub(crate) fn wait(child: &mut Child, limit: Duration) -> Option<bool> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(25)),
            _ => return None,
        }
    }
}

fn brief(first: &str, second: &str) -> String {
    let text = if first.trim().is_empty() {
        second
    } else {
        first
    };
    let text = text.trim();
    if text.is_empty() {
        return "it gave no reason.".into();
    }
    text.chars().take(400).collect()
}

/// Keep a prompt section within a size, on a character boundary.
fn section(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n[truncated]", &text[..end])
}

fn additional(instructions: &str) -> Vec<String> {
    let instructions = instructions.trim();
    if instructions.is_empty() {
        return Vec::new();
    }
    vec![
        String::new(),
        "Additional instructions:".into(),
        section(instructions, 20_000),
    ]
}

fn commit_prompt(changes: CommitChanges<'_>, with_branch: bool) -> String {
    let mut lines = vec![
        "You write concise git commit messages.".to_owned(),
        if with_branch {
            "Return a JSON object with keys: subject, body, branch.".into()
        } else {
            "Return a JSON object with keys: subject, body.".into()
        },
        "Rules:".into(),
        "- subject must be imperative, <= 72 chars, and no trailing period".into(),
        "- body can be empty string or short bullet points".into(),
    ];
    if with_branch {
        lines.push("- branch must be a short semantic git branch fragment for this change".into());
    }
    lines.push("- capture the primary user-visible or developer-visible change".into());
    lines.extend(additional(changes.instructions));
    lines.extend([
        String::new(),
        format!("Branch: {}", changes.branch.unwrap_or("(detached)")),
        String::new(),
        "Staged files:".into(),
        section(changes.summary, 6_000),
        String::new(),
        "Staged patch:".into(),
        section(changes.patch, 40_000),
    ]);
    lines.join("\n")
}

fn request_prompt(changes: RequestChanges<'_>) -> String {
    let mut lines = vec![
        "You write source control change request content.".to_owned(),
        "Return a JSON object with keys: title, body.".into(),
        "Rules:".into(),
        "- title should be concise and specific".into(),
    ];
    let template = changes.template.map(str::trim).filter(|t| !t.is_empty());
    lines.extend(
        if template.is_some() {
            [
                "- body must be markdown and follow the repository change request template structure",
                "- fill in the template sections appropriately for this change",
                "- drop HTML comments from the template in the generated body",
            ]
        } else {
            [
                "- body must be markdown and include headings '## Summary' and '## Testing'",
                "- under Summary, provide short bullet points",
                "- under Testing, include bullet points with concrete checks or 'Not run' where appropriate",
            ]
        }
        .map(str::to_owned),
    );
    if let Some(template) = template {
        lines.extend([
            String::new(),
            "Repository change request template:".into(),
            section(template, 8_000),
        ]);
    }
    lines.extend(additional(changes.instructions));
    lines.extend([
        String::new(),
        format!("Base branch: {}", changes.base),
        format!("Head branch: {}", changes.head),
        String::new(),
        "Commits:".into(),
        section(changes.commits, 12_000),
        String::new(),
        "Diff stat:".into(),
        section(changes.summary, 12_000),
        String::new(),
        "Diff patch:".into(),
        section(changes.patch, 40_000),
        String::new(),
        "Now write the title and body for these code changes.".into(),
    ]);
    lines.join("\n")
}

fn title_prompt(message: &str, project: Option<&str>) -> String {
    let avoid = match project.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!(
            "- Never include the project name ({name:?}); the UI already shows it next to the title. Avoid quotes, labels, filler, and trailing punctuation."
        ),
        None => "- Avoid project names already visible in the UI, quotes, labels, filler, and trailing punctuation.".into(),
    };
    format!(
        "Generate a title that will help the user recognize this thread weeks later.
Return JSON with key title.

Before answering, silently reduce the request to:
- Subject: What system, feature, or problem is this really about?
- Outcome: What does the user ultimately want to understand or change?
- Incidental instructions: What only describes how the agent should do the work?

Title the subject and outcome. Discard incidental instructions.

Editorial rules:
- 3-8 words, fewer than 40 characters.
- Use a compact noun phrase or clear action phrase.
- Capture the umbrella goal when the request lists several symptoms or steps.
- For research, name the question domain rather than the requested research process.
- Do not claim the work is complete.
- Do not copy and truncate the user's message.
{avoid}

User message:
{}",
        section(message, 8_000)
    )
}

/// One line without wrapping quotes, as sanitizeThreadTitle does.
fn clean_title(raw: &str) -> Option<String> {
    let line = raw.trim().lines().next()?.trim();
    let line = ['"', '\'', '`']
        .iter()
        .find_map(|quote| line.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(line);
    let title = line.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then(|| title.chars().take(120).collect())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn agent(folder: &Path, name: &str, script: &str) -> Programs {
        let path = folder.join(name);
        fs::write(&path, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{script}")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Programs::only_in(folder)
    }

    const CHANGES: CommitChanges<'static> = CommitChanges {
        branch: Some("main"),
        summary: "M\tsrc/queue.rs",
        patch: "+    break;",
        instructions: "",
    };

    #[test]
    fn claude_writes_a_commit_without_tools_or_a_saved_session() {
        let folder = tempfile::tempdir().unwrap();
        let programs = agent(
            folder.path(),
            "claude",
            r#"printf '%s\n' "$@" > args; cat > prompt
echo '{"type":"result","is_error":false,"result":"","structured_output":{"subject":"Stop the queue","body":"","branch":"stop-queue"}}'
"#,
        );
        let writer = Writer::choose(
            &programs,
            [(Provider::Cursor, None), (Provider::Claude, None)],
        )
        .unwrap();
        let text = writer.commit(folder.path(), CHANGES, true).unwrap();
        assert_eq!(text.subject, "Stop the queue");
        assert_eq!(text.branch.as_deref(), Some("stop-queue"));
        let args = fs::read_to_string(folder.path().join("args")).unwrap();
        assert!(args.contains("--tools\n\n"), "no tools: {args}");
        assert!(args.contains("--no-session-persistence"));
        let prompt = fs::read_to_string(folder.path().join("prompt")).unwrap();
        assert!(prompt.contains("+    break;") && prompt.contains("keys: subject, body, branch"));
    }

    #[test]
    fn codex_answers_through_its_output_file() {
        let folder = tempfile::tempdir().unwrap();
        let programs = agent(
            folder.path(),
            "codex",
            r#"cat > /dev/null
while [ $# -gt 1 ]; do [ "$1" = --output-last-message ] && out=$2; shift; done
cat > "$out" <<'TITLE'
{"title":"\"Queue Shutdown Failure\""}
TITLE
"#,
        );
        let writer = Writer::choose(&programs, [(Provider::Codex, None)]).unwrap();
        let title = writer
            .thread_title(folder.path(), "why does the queue never stop", None)
            .unwrap();
        assert_eq!(title, "Queue Shutdown Failure");
    }

    #[test]
    fn a_failed_agent_reports_its_own_reason() {
        let folder = tempfile::tempdir().unwrap();
        let programs = agent(
            folder.path(),
            "claude",
            "echo 'Please run /login' >&2; exit 1\n",
        );
        let writer = Writer::choose(&programs, [(Provider::Claude, None)]).unwrap();
        let error = writer.commit(folder.path(), CHANGES, false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Claude could not write this: Please run /login"
        );
        assert!(Writer::choose(&programs, [(Provider::Cursor, None)]).is_none());
    }

    #[test]
    fn long_sections_are_cut_on_a_character() {
        assert_eq!(section("aé", 2), "a\n\n[truncated]");
        assert_eq!(clean_title("  `Fix  it`\nmore").as_deref(), Some("Fix it"));
        assert_eq!(clean_title(" \n"), None);
    }
}
