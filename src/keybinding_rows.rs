//! Data shared by the connected Keybindings views. Mirrors the pinned
//! T3 KeybindingsSettings.logic.ts row identities and editable targets.

use crate::keybindings::{Rule, Shortcut, When, conflicts};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Default,
    Custom,
    Project,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Custom => "Custom",
            Self::Project => "Project",
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Identity {
    pub command: String,
    pub key: String,
    pub when: String,
}

impl Identity {
    fn from_rule(rule: &Rule) -> Self {
        Self {
            command: rule.command.clone(),
            key: rule.shortcut.input(),
            when: rule
                .when
                .as_ref()
                .map(When::input_expression)
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub identity: Identity,
    pub source: Source,
    pub unassigned: bool,
    /// Which pinned default this row can restore; not all rules have one.
    pub default: Option<Identity>,
    shortcut: Shortcut,
}

impl Row {
    pub fn matches(&self, query: &str, label: &str) -> bool {
        let query = query.trim().to_lowercase();
        [
            self.identity.command.as_str(),
            self.identity.key.as_str(),
            self.identity.when.as_str(),
            self.source.label(),
            label,
        ]
        .into_iter()
        .any(|value| value.to_lowercase().contains(&query))
    }
}

pub fn build(rules: &[Rule], defaults: &[Rule]) -> Vec<Row> {
    let defaults: Vec<_> = defaults.iter().map(Identity::from_rule).collect();
    let mut positions = HashMap::new();
    let mut rows = Vec::new();

    for rule in rules {
        let identity = Identity::from_rule(rule);
        let candidate = || defaults.iter().filter(|d| d.command == identity.command);
        let exact = candidate().find(|d| **d == identity);
        let default = exact
            .or_else(|| {
                (identity.when == "false")
                    .then(|| candidate().find(|d| d.key == identity.key))
                    .flatten()
            })
            .or_else(|| candidate().find(|d| d.when == identity.when))
            .or_else(|| candidate().next());
        let row = Row {
            source: if identity.command.starts_with("script.") {
                Source::Project
            } else if exact.is_some() {
                Source::Default
            } else {
                Source::Custom
            },
            unassigned: identity.when == "false" && default.is_some_and(|d| d.key == identity.key),
            default: default.cloned(),
            identity,
            shortcut: rule.shortcut.clone(),
        };
        // A normalized identity can occur more than once in a hand-edited
        // file. Preserve first insertion order and keep the last row value.
        let index = positions.entry(row.identity.clone()).or_insert(rows.len());
        if *index == rows.len() {
            rows.push(row);
        } else {
            rows[*index] = row;
        }
    }

    rows
}

pub fn conflict_labels(
    rows: &[Row],
    ignore: Option<&Identity>,
    key: &str,
    when: &str,
    mac: bool,
    label: impl Fn(&str) -> String,
) -> Vec<String> {
    let Some(shortcut) = Shortcut::parse(key) else {
        return Vec::new();
    };
    rows.iter()
        .filter(|row| {
            ignore != Some(&row.identity)
                && conflicts(&shortcut, when, &row.shortcut, &row.identity.when, mac)
        })
        .map(|row| label(&row.identity.command))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(command: &str, key: &str, when: Option<&str>) -> Rule {
        Rule::compile(command, key, when).unwrap()
    }

    #[test]
    fn normalized_identity_distinguishes_default_custom_and_project_rows() {
        let defaults = [
            rule("chat.new", "mod+n", Some("!terminalFocus")),
            rule("chat.new", "mod+shift+o", Some("!terminalFocus")),
        ];
        let rows = build(
            &[
                rule("chat.new", " Mod + N ", Some("!(terminalFocus)")),
                rule("chat.new", "mod+n", Some("!terminalFocus")),
                rule("chat.new", "mod+shift+o", Some("false")),
                rule("script.fixture.run", "alt+r", None),
            ],
            &defaults,
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].source, Source::Default);
        assert!(rows[0].matches(" !TERMINALFOCUS ", "Unrelated"));
        assert_eq!(rows[1].source, Source::Custom);
        assert!(rows[1].unassigned);
        assert_eq!(rows[1].default.as_ref().unwrap().key, "mod+shift+o");
        assert_eq!(rows[1].default.as_ref().unwrap().when, "!terminalFocus");
        assert_eq!(rows[2].source, Source::Project);
        assert!(rows[2].default.is_none());
        assert!(rows[2].matches(" Fixture title ", "Fixture title"));
    }

    #[test]
    fn canonical_conditions_group_operations_and_ignore_the_edited_row_for_conflicts() {
        let when = When::parse(" ! (isDesktop || isWeb) && previewFocus ").unwrap();
        assert_eq!(
            when.input_expression(),
            "!(isDesktop || isWeb) && previewFocus"
        );
        let rows = build(
            &[
                rule("chat.find", "mod+f", Some("!terminalFocus")),
                rule("preview.find", "ctrl+f", Some("!terminalFocus")),
                rule("preview.find", "control+f", Some("( !terminalFocus )")),
                rule("terminal.find", "ctrl+f", Some("terminalFocus")),
            ],
            &[],
        );
        let label = |command: &str| command.to_owned();
        assert_eq!(
            conflict_labels(
                &rows,
                Some(&rows[0].identity),
                "mod+f",
                "!terminalFocus",
                false,
                label
            ),
            ["preview.find"]
        );
        assert!(
            conflict_labels(
                &rows,
                Some(&rows[0].identity),
                "mod+f",
                "!terminalFocus",
                true,
                label
            )
            .is_empty()
        );
    }
}

/// Settings scope gates from the pinned KeybindingsSettingsPanel. The
/// renderer and mutation boundary can both consume this decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnvironmentAccess {
    pub keybindings_write: bool,
    pub editor_operate: bool,
    pub keybindings_path_known: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadOnlyReason {
    Disconnected,
    InsufficientScope,
}

impl ReadOnlyReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::Disconnected => "Connect an environment to change keybindings.",
            Self::InsufficientScope => {
                "This connection can view keybindings but cannot change them."
            }
        }
    }
}

pub struct ScopeAccess<'a> {
    pub primary: Option<EnvironmentAccess>,
    pub connected: &'a [EnvironmentAccess],
}

impl ScopeAccess<'_> {
    pub fn read_only(&self) -> Option<ReadOnlyReason> {
        if self.connected.is_empty() {
            Some(ReadOnlyReason::Disconnected)
        } else if self.connected.iter().any(|env| !env.keybindings_write) {
            Some(ReadOnlyReason::InsufficientScope)
        } else {
            None
        }
    }

    pub fn can_save_or_remove(&self) -> bool {
        self.primary.is_some() && self.read_only().is_none()
    }

    pub fn can_open_config(&self) -> bool {
        self.primary
            .is_some_and(|env| env.editor_operate && env.keybindings_path_known)
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn all_connected_targets_must_grant_write_and_open_has_separate_scope() {
        let allowed = EnvironmentAccess {
            keybindings_write: true,
            editor_operate: false,
            keybindings_path_known: true,
        };
        let denied = EnvironmentAccess {
            keybindings_write: false,
            editor_operate: true,
            ..allowed
        };
        let disconnected = ScopeAccess {
            primary: None,
            connected: &[],
        };
        assert_eq!(disconnected.read_only(), Some(ReadOnlyReason::Disconnected));
        assert!(!disconnected.can_save_or_remove());
        assert!(!disconnected.can_open_config());

        let mixed = ScopeAccess {
            primary: Some(denied),
            connected: &[denied, allowed],
        };
        assert_eq!(mixed.read_only(), Some(ReadOnlyReason::InsufficientScope));
        assert!(!mixed.can_save_or_remove());
        assert!(
            mixed.can_open_config(),
            "open is not the settings write capability"
        );

        let write_only = ScopeAccess {
            primary: Some(allowed),
            connected: &[allowed, allowed],
        };
        assert_eq!(write_only.read_only(), None);
        assert!(write_only.can_save_or_remove());
        assert!(!write_only.can_open_config());
        assert!(
            !ScopeAccess {
                primary: None,
                ..write_only
            }
            .can_save_or_remove()
        );
    }
}
