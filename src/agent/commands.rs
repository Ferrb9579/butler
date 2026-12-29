//! The user's own commands and skills, as the agents themselves find them:
//! Markdown files in fixed folders of the home folder and the project.

use crate::profile::Provider;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const HEAD: u64 = 16 * 1024;
const LIMIT: usize = 500;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandKind {
    Command,
    Skill,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentCommand {
    pub kind: CommandKind,
    pub name: String,
    pub description: String,
}

impl AgentCommand {
    /// How the agent expects the command at the start of a message.
    pub fn invocation(&self, provider: Provider) -> String {
        match (provider, self.kind) {
            (Provider::Codex, CommandKind::Skill) => format!("${} ", self.name),
            _ => format!("/{} ", self.name),
        }
    }
}

/// Commands that the agent has built in and that work without its own screen.
fn built_in(provider: Provider) -> &'static [(&'static str, &'static str)] {
    match provider {
        Provider::Claude => &[
            ("compact", "Summarize the conversation to free up context"),
            ("init", "Create a CLAUDE.md file for this project"),
            ("review", "Review a pull request"),
            (
                "security-review",
                "Review the pending changes for security problems",
            ),
        ],
        _ => &[],
    }
}

/// A project's own entry wins over the user's one with the same name.
pub fn find(provider: Provider, home: Option<&Path>, project: Option<&Path>) -> Vec<AgentCommand> {
    let mut found = BTreeMap::new();
    for (name, description) in built_in(provider) {
        found.insert(
            (*name).to_owned(),
            AgentCommand {
                kind: CommandKind::Command,
                name: (*name).into(),
                description: (*description).into(),
            },
        );
    }
    let (commands, skills): (&[&str], &[&str]) = match provider {
        Provider::Claude => (&[".claude/commands"], &[".claude/skills"]),
        Provider::Codex => (&[], &[".codex/skills", ".agents/skills"]),
        Provider::Cursor => (&[".cursor/commands"], &[".cursor/skills", ".agents/skills"]),
        Provider::Grok => (&[], &[".grok/skills", ".agents/skills"]),
        Provider::OpenCode => (
            &[".opencode/command", ".opencode/commands"],
            &[".opencode/skills", ".agents/skills"],
        ),
        Provider::Kiro => (&[], &[".kiro/skills"]),
    };
    for base in [home, project].into_iter().flatten() {
        for folder in commands {
            read_commands(&base.join(folder), "", &mut found);
        }
        for folder in skills {
            read_skills(&base.join(folder), &mut found);
        }
    }
    found.into_values().collect()
}

type Found = BTreeMap<String, AgentCommand>;

fn entries(folder: &Path) -> Vec<PathBuf> {
    let Ok(listing) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths = listing
        .filter_map(|entry| Some(entry.ok()?.path()))
        .take(LIMIT)
        .collect::<Vec<_>>();
    paths.sort_unstable();
    paths
}

/// `deploy/prod.md` is the command `deploy:prod`.
fn read_commands(folder: &Path, prefix: &str, found: &mut Found) {
    for path in entries(folder) {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let name = format!("{prefix}{stem}");
        if path.is_dir() {
            if prefix.is_empty() {
                read_commands(&path, &format!("{name}:"), found);
            }
        } else if path.extension().is_some_and(|extension| extension == "md") {
            let text = head(&path);
            let description = field(&text, "description").unwrap_or_else(|| first_line(&text));
            found.insert(
                name.clone(),
                AgentCommand {
                    kind: CommandKind::Command,
                    name,
                    description,
                },
            );
        }
    }
}

fn read_skills(folder: &Path, found: &mut Found) {
    for path in entries(folder) {
        let file = path.join("SKILL.md");
        let Some(folder_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !file.is_file() {
            continue;
        }
        let text = head(&file);
        let name = field(&text, "name").unwrap_or_else(|| folder_name.to_owned());
        found.insert(
            name.clone(),
            AgentCommand {
                kind: CommandKind::Skill,
                name,
                description: field(&text, "description").unwrap_or_default(),
            },
        );
    }
}

fn head(path: &Path) -> String {
    let mut data = Vec::new();
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(HEAD).read_to_end(&mut data);
    }
    String::from_utf8_lossy(&data).into_owned()
}

/// One plain `key: value` line of the YAML header. A folded value (`>`)
/// continues on the indented lines below it.
fn field(text: &str, key: &str) -> Option<String> {
    let header = text.strip_prefix("---")?.split("\n---").next()?;
    let mut lines = header.lines();
    let value = lines.find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?;
    let value = value.trim();
    let value = if value.is_empty() || value.starts_with(['>', '|']) {
        lines
            .take_while(|line| line.starts_with([' ', '\t']))
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        value.trim_matches(['"', '\'']).to_owned()
    };
    (!value.is_empty()).then_some(value)
}

fn first_line(text: &str) -> String {
    let body = text
        .strip_prefix("---")
        .and_then(|rest| rest.split_once("\n---"))
        .map_or(text, |(_, body)| body);
    body.lines()
        .map(|line| line.trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;

    #[test]
    fn commands_and_skills_come_from_home_and_project() {
        let root = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-commands-{}", uuid::Uuid::new_v4()));
        let (home, project) = (root.join("home"), root.join("project"));
        for (path, text) in [
            (
                home.join(".claude/commands/deploy/prod.md"),
                "# Ship it\nDo things",
            ),
            (
                home.join(".claude/commands/note.md"),
                "---\ndescription: \"Home note\"\n---\nx",
            ),
            (
                project.join(".claude/commands/note.md"),
                "---\ndescription: Project note\n---\nx",
            ),
            (
                project.join(".claude/skills/pdf/SKILL.md"),
                "---\nname: pdf-tools\ndescription: >\n  Read and\n  write PDFs\n---\n",
            ),
            (
                project.join(".claude/skills/empty/readme.txt"),
                "no skill here",
            ),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let found = find(Provider::Claude, Some(&home), Some(&project));
        let get = |name: &str| found.iter().find(|command| command.name == name);
        assert_eq!(get("deploy:prod").unwrap().description, "Ship it");
        assert_eq!(get("note").unwrap().description, "Project note");
        let skill = get("pdf-tools").unwrap();
        assert_eq!(
            (skill.kind, skill.description.as_str()),
            (CommandKind::Skill, "Read and write PDFs")
        );
        assert_eq!(skill.invocation(Provider::Codex), "$pdf-tools ");
        assert!(get("compact").is_some() && get("empty").is_none());
        assert!(find(Provider::Codex, Some(&home), None).is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
