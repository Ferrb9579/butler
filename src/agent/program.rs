//! Finds the agents' own command-line programs. A desktop app started from a
//! launcher often has a shorter PATH than the user's shell, so the usual
//! per-user install folders are searched as well.

use super::AgentError;
use crate::{accounts::Environment, profile::Provider};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const VERSION_TIMEOUT: Duration = Duration::from_secs(8);

impl Provider {
    /// The command a provider installs.
    pub fn program(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Cursor => "cursor-agent",
            Self::Grok => "grok",
            Self::OpenCode => "opencode",
            Self::Kiro => "kiro-cli",
        }
    }
}

/// Where to look for agents. Tests point this at their own folder.
#[derive(Clone, Debug)]
pub struct Programs {
    search: OsString,
    /// What each provider's program is started with, besides Butler's own.
    environments: BTreeMap<Provider, Environment>,
}

impl Default for Programs {
    fn default() -> Self {
        let mut folders = env::var_os("PATH")
            .map(|path| env::split_paths(&path).collect::<Vec<_>>())
            .unwrap_or_default();
        if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
            folders.extend(
                [
                    ".local/bin",
                    ".claude/local",
                    ".bun/bin",
                    ".npm-global/bin",
                    ".volta/bin",
                    ".cargo/bin",
                    ".grok/bin",
                    ".opencode/bin",
                    "bin",
                ]
                .map(|folder| home.join(folder)),
            );
        }
        folders.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
        Self {
            search: env::join_paths(folders)
                .unwrap_or_else(|_| env::var_os("PATH").unwrap_or_default()),
            environments: BTreeMap::new(),
        }
    }
}

impl Programs {
    pub fn only_in(folder: &Path) -> Self {
        Self {
            search: folder.as_os_str().to_owned(),
            environments: BTreeMap::new(),
        }
    }

    /// The same programs, with this provider's run in one account.
    #[must_use]
    pub fn in_account(mut self, provider: Provider, environment: Environment) -> Self {
        self.environments.insert(provider, environment);
        self
    }

    pub(crate) fn environment(&self, provider: Provider) -> Environment {
        self.environments
            .get(&provider)
            .cloned()
            .unwrap_or_default()
    }

    /// Any other program on the same search path, such as `git` or `gh`.
    pub fn locate(&self, name: &str) -> Option<PathBuf> {
        which::which_in_global(name, Some(&self.search))
            .ok()?
            .next()
    }

    /// `configured` is the binary path from provider settings, if any.
    pub fn find(
        &self,
        provider: Provider,
        configured: Option<&Path>,
    ) -> Result<PathBuf, AgentError> {
        let name = configured.map_or_else(
            || provider.program().into(),
            |path| path.as_os_str().to_owned(),
        );
        which::which_in_global(name, Some(&self.search))
            .ok()
            .and_then(|mut found| found.next())
            .ok_or(AgentError::NotInstalled {
                provider,
                program: provider.program(),
            })
    }

    /// The first version-looking word of `--version`. Never signs in.
    pub fn version(&self, program: &Path) -> Option<String> {
        let mut child = Command::new(program)
            .arg("--version")
            .env("PATH", &self.search)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(None) if started.elapsed() < VERSION_TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        let output = child.wait_with_output().ok()?;
        version_word(&String::from_utf8_lossy(&output.stdout))
    }

    pub(crate) fn search_path(&self) -> &OsString {
        &self.search
    }
}

fn version_word(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|word| word.trim_start_matches('v'))
        .find(|word| word.contains('.') && word.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_each_agent_banner() {
        assert_eq!(
            version_word("2.1.301 (Claude Code)\n").as_deref(),
            Some("2.1.301")
        );
        assert_eq!(
            version_word("codex-cli 0.159.0").as_deref(),
            Some("0.159.0")
        );
        assert_eq!(version_word("no version"), None);
    }

    #[test]
    fn a_missing_program_names_the_command_to_install() {
        let programs = Programs::only_in(Path::new("/nonexistent-butler-folder"));
        let error = programs.find(Provider::Codex, None).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Codex is not installed. Install the codex command, then try again."
        );
    }
}
