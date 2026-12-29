//! Data shared by the connected Keybindings views. Mirrors the pinned
//! T3 KeybindingsSettings.logic.ts row identities and editable targets.

use crate::keybindings::{Rule, Shortcut, When, conflicts, record_input};
use crate::{keybinding_config::Entry, profile::Profile};
use incular::core::{KeyboardEvent, KeyboardKey, NamedKey};
use std::{
    collections::{BTreeSet, HashMap},
    io,
};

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowAction {
    Reset,
    Unassign,
    Remove,
}

impl RowAction {
    pub fn title(self) -> &'static str {
        match self {
            Self::Reset => "Reset to default",
            Self::Unassign => "Unassign",
            Self::Remove => "Remove",
        }
    }
}

impl Row {
    pub fn actions(&self) -> impl Iterator<Item = RowAction> {
        [
            (
                self.source == Source::Custom && self.default.is_some(),
                RowAction::Reset,
            ),
            (self.source == Source::Default, RowAction::Unassign),
            (
                self.source != Source::Default && !self.unassigned,
                RowAction::Remove,
            ),
        ]
        .into_iter()
        .filter_map(|(shown, action)| shown.then_some(action))
    }

    pub fn action_mutation(&self, action: RowAction) -> Option<Mutation> {
        if !self.actions().any(|candidate| candidate == action) {
            return None;
        }
        let replace = self.identity.target();
        match action {
            RowAction::Remove => Some(Mutation::Remove(self.identity.clone())),
            RowAction::Reset => Some(Mutation::Save(SaveRequest {
                entry: self.default.as_ref()?.target(),
                replaces: Some(replace),
            })),
            RowAction::Unassign => {
                let mut entry = replace.clone();
                entry.when = Some("false".into());
                Some(Mutation::Save(SaveRequest {
                    entry,
                    replaces: Some(replace),
                }))
            }
        }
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SaveRequest {
    pub entry: Entry,
    pub replaces: Option<Entry>,
}

impl Identity {
    fn target(&self) -> Entry {
        Entry {
            command: self.command.clone(),
            key: self.key.clone(),
            when: (!self.when.is_empty()).then(|| self.when.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordResult {
    Ignored,
    Consumed,
    Recorded,
    Cancelled { return_to_pill: bool },
}

/// Draft and focused recorder state shared by the Add and replacement forms.
/// Escape restores an existing row's chord without undoing a separate condition edit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Draft {
    original: Option<Row>,
    command: Option<String>,
    key: String,
    condition: Option<When>,
    condition_valid: bool,
    recording: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            original: None,
            command: None,
            key: String::new(),
            condition: None,
            condition_valid: true,
            recording: false,
        }
    }
}

impl Draft {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn for_row(row: Row) -> Self {
        Self {
            command: Some(row.identity.command.clone()),
            key: row.identity.key.clone(),
            condition: When::parse(&row.identity.when),
            condition_valid: true,
            original: Some(row),
            recording: false,
        }
    }

    pub fn select_command(&mut self, command: impl Into<String>) {
        if self.original.is_none() {
            self.command = Some(command.into());
        }
    }

    pub fn command(&self) -> Option<&str> {
        self.command.as_deref()
    }

    pub fn condition_node(&self) -> Option<When> {
        self.condition.clone()
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn condition(&self) -> String {
        self.condition
            .as_ref()
            .map(When::input_expression)
            .unwrap_or_default()
    }

    pub fn set_key(&mut self, key: String) {
        self.key = key;
        if let Some(row) = self.original.as_ref()
            && row.unassigned
            && self.condition() == "false"
        {
            self.condition = row
                .default
                .as_ref()
                .and_then(|default| When::parse(&default.when));
        }
    }

    pub fn set_condition(&mut self, input: &str) {
        if input.trim().is_empty() {
            self.condition = None;
            self.condition_valid = true;
        } else if let Some(parsed) = When::parse(input) {
            self.condition = Some(parsed);
            self.condition_valid = true;
        } else {
            self.condition_valid = false;
        }
    }

    pub fn close_condition_editor(&mut self) {
        self.condition_valid = true;
    }

    pub fn set_recording(&mut self, value: bool) {
        self.recording = value;
    }

    pub fn recording(&self) -> bool {
        self.recording
    }

    pub fn capture(&mut self, event: &KeyboardEvent, mac: bool) -> RecordResult {
        if !event.state.is_down()
            || event.is_composing
            || (event.key == KeyboardKey::Named(NamedKey::Tab) && !self.recording)
        {
            return RecordResult::Ignored;
        }
        if event.key == KeyboardKey::Named(NamedKey::Escape) {
            let mut return_to_pill = false;
            if let Some(row) = self.original.as_ref() {
                self.key.clone_from(&row.identity.key);
                if row.unassigned
                    && row
                        .default
                        .as_ref()
                        .is_some_and(|d| self.condition() == d.when)
                {
                    self.condition = When::parse(&row.identity.when);
                }
                return_to_pill = self.condition() == row.identity.when;
            } else {
                self.key.clear();
            }
            self.recording = false;
            return RecordResult::Cancelled { return_to_pill };
        }
        let Some(input) = record_input(event, mac, true) else {
            return RecordResult::Consumed;
        };
        self.set_key(input);
        self.recording = false;
        RecordResult::Recorded
    }

    pub fn save_request(&self) -> Option<SaveRequest> {
        let condition = self.condition();
        let key = self.key.trim();
        if key.is_empty()
            || !self.condition_valid
            || self
                .original
                .as_ref()
                .is_some_and(|row| row.identity.key == key && row.identity.when == condition)
        {
            return None;
        }
        Some(SaveRequest {
            entry: Entry {
                command: self.command.clone().filter(|command| !command.is_empty())?,
                key: key.to_owned(),
                when: (!condition.is_empty()).then_some(condition),
            },
            replaces: self.original.as_ref().map(|row| row.identity.target()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(command: &str, key: &str, when: Option<&str>) -> Rule {
        Rule::compile(command, key, when).unwrap()
    }

    #[test]
    fn row_menus_match_default_custom_unassigned_and_extra_command_permissions() {
        let default = rule("chat.new", "mod+n", Some("!terminalFocus"));
        let unset = rule("chat.new", "mod+n", Some("false"));
        let custom = rule("chat.new", "mod+f9", None);
        let extra = rule("rightPanel.toggleMaximized", "mod+f12", None);
        let defaults = std::slice::from_ref(&default);

        let rows = build(&[default.clone(), custom, unset, extra], defaults);
        assert_eq!(rows[0].actions().collect::<Vec<_>>(), [RowAction::Unassign]);
        assert_eq!(
            rows[1].actions().collect::<Vec<_>>(),
            [RowAction::Reset, RowAction::Remove]
        );
        assert_eq!(rows[2].actions().collect::<Vec<_>>(), [RowAction::Reset]);
        assert_eq!(rows[3].actions().collect::<Vec<_>>(), [RowAction::Remove]);
        assert_eq!(rows[0].action_mutation(RowAction::Remove), None);
        assert_eq!(rows[2].action_mutation(RowAction::Remove), None);
        let Some(Mutation::Save(change)) = rows[0].action_mutation(RowAction::Unassign) else {
            panic!("expected unassign save")
        };
        assert_eq!(change.entry.when.as_deref(), Some("false"));
        assert_eq!(
            change.replaces.unwrap().when.as_deref(),
            Some("!terminalFocus")
        );
        let Some(Mutation::Save(change)) = rows[2].action_mutation(RowAction::Reset) else {
            panic!("expected reset save")
        };
        assert_eq!(change.entry.when.as_deref(), Some("!terminalFocus"));
        assert_eq!(change.replaces.unwrap().when.as_deref(), Some("false"));
    }

    #[test]
    fn replacement_recording_restores_assignment_conditions_and_escape_goes_back_to_pill() {
        use incular::core::Code;
        let defaults = [rule("chat.new", "mod+n", Some("!terminalFocus"))];
        let row = build(&[rule("chat.new", "mod+n", Some("false"))], &defaults)
            .pop()
            .unwrap();
        let mut draft = Draft::for_row(row);
        assert!(draft.save_request().is_none());
        draft.set_recording(true);
        let event = KeyboardEvent::key_down(KeyboardKey::Character("m".into()), Code::KeyM);
        assert_eq!(draft.capture(&event, false), RecordResult::Recorded);
        assert_eq!(draft.key(), "m");
        let saved = draft.save_request().unwrap();
        assert_eq!(saved.entry.when.as_deref(), Some("!terminalFocus"));
        assert_eq!(saved.replaces.unwrap().when.as_deref(), Some("false"));
        draft.set_recording(true);
        assert_eq!(
            draft.capture(
                &KeyboardEvent::key_down(NamedKey::Escape, Code::Escape),
                false
            ),
            RecordResult::Cancelled {
                return_to_pill: true
            }
        );
        assert_eq!(draft.key(), "mod+n");
        assert_eq!(draft.condition(), "false");
        assert!(draft.save_request().is_none());
    }

    #[test]
    fn tab_and_escape_in_a_new_shortcut_dont_escape_the_wrong_parent() {
        use incular::core::Code;
        let tab = KeyboardEvent::key_down(NamedKey::Tab, Code::Tab);
        let mut draft = Draft::new();
        draft.select_command("chat.find");
        draft.set_condition("previewFocus");
        draft.set_condition("&&");
        assert_eq!(draft.capture(&tab, false), RecordResult::Ignored);
        draft.set_recording(true);
        assert_eq!(draft.capture(&tab, false), RecordResult::Recorded);
        assert!(
            draft.save_request().is_none(),
            "invalid When must block save"
        );
        draft.close_condition_editor();
        assert_eq!(
            draft.save_request().unwrap().entry.when.as_deref(),
            Some("previewFocus")
        );
        assert_eq!(
            draft.capture(
                &KeyboardEvent::key_down(NamedKey::Escape, Code::Escape),
                false
            ),
            RecordResult::Cancelled {
                return_to_pill: false
            }
        );
        assert!(draft.key().is_empty());
        assert!(draft.save_request().is_none());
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Mutation {
    Save(SaveRequest),
    Remove(Identity),
}

#[derive(Clone, Copy)]
pub struct LocalTarget<'a> {
    pub id: &'a str,
    pub profile: &'a Profile,
    pub grant: EnvironmentAccess,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditDenied {
    MissingPrimary,
    ReadOnly(ReadOnlyReason),
    InvalidRule,
}

/// Returns one Env-local outcome per target without making a different
/// environment's failed save destructive to another successful save.
pub fn edit_local_scope<'a>(
    primary: Option<&str>,
    targets: &[LocalTarget<'a>],
    mutation: &Mutation,
    defaults: &[Entry],
    known: &impl Fn(&str) -> bool,
) -> Result<Vec<(&'a str, io::Result<()>)>, EditDenied> {
    let Some(primary) = primary else {
        return Err(EditDenied::MissingPrimary);
    };
    let grants: Vec<_> = targets.iter().map(|target| target.grant).collect();
    let access = ScopeAccess {
        primary: targets
            .iter()
            .find(|target| target.id == primary)
            .map(|target| target.grant),
        connected: &grants,
    };
    if let Some(reason) = access.read_only() {
        return Err(EditDenied::ReadOnly(reason));
    }
    if !access.can_save_or_remove() {
        return Err(EditDenied::MissingPrimary);
    }
    let valid = |entry: &Entry| {
        known(entry.command.trim())
            && Rule::compile(entry.command.trim(), &entry.key, entry.when.as_deref()).is_some()
    };
    let valid_mutation = match mutation {
        Mutation::Save(request) => {
            valid(&request.entry) && request.replaces.as_ref().is_none_or(valid)
        }
        Mutation::Remove(row) => valid(&row.target()),
    };
    if !valid_mutation {
        return Err(EditDenied::InvalidRule);
    }

    Ok(targets
        .iter()
        .map(|target| {
            let outcome = target.profile.edit_keybinding_config(known, |document| {
                let result = match mutation {
                    Mutation::Save(request) => document
                        .upsert(
                            request.entry.clone(),
                            request.replaces.clone(),
                            defaults,
                            known,
                        )
                        .map(|_| ()),
                    Mutation::Remove(row) => document.remove(row.target(), known).map(|_| ()),
                };
                result.map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "Invalid keybinding rule")
                })
            });
            (target.id, outcome)
        })
        .collect())
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use crate::RealPath;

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

    #[test]
    fn scope_checks_every_permission_before_writing_and_partial_failure_does_not_rollback() {
        use std::{fs, path::PathBuf};
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let fixture = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-key-scope-{}", uuid::Uuid::new_v4())),
        );
        let first = Profile::new(fixture.0.join("first"));
        let second_path = fixture.0.join("second");
        fs::create_dir_all(&second_path).unwrap();
        let second = Profile::new(&second_path);
        let malformed = second_path.join("keybindings.json");
        let original = "[broken";
        fs::write(&malformed, original).unwrap();
        let denied = EnvironmentAccess {
            keybindings_write: false,
            editor_operate: false,
            keybindings_path_known: true,
        };
        let grant = EnvironmentAccess {
            keybindings_write: true,
            ..denied
        };
        let mut targets = [
            LocalTarget {
                id: "first",
                profile: &first,
                grant,
            },
            LocalTarget {
                id: "second",
                profile: &second,
                grant: denied,
            },
        ];
        let req = Mutation::Save(SaveRequest {
            entry: Entry {
                command: "chat.find".into(),
                key: "mod+f8".into(),
                when: None,
            },
            replaces: None,
        });
        let known = |name: &str| name == "chat.find";
        assert!(matches!(
            edit_local_scope(Some("first"), &targets, &req, &[], &known),
            Err(EditDenied::ReadOnly(ReadOnlyReason::InsufficientScope))
        ));
        assert!(!fixture.0.join("first").exists(), "no writes started");
        targets[1].grant = grant;
        let outcome = edit_local_scope(Some("first"), &targets, &req, &[], &known).unwrap();
        assert_eq!(outcome[0].0, "first");
        assert!(outcome[0].1.is_ok());
        assert_eq!(outcome[1].0, "second");
        assert_eq!(
            outcome[1].1.as_ref().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read_to_string(&malformed).unwrap(), original);
        assert_eq!(
            first
                .keybinding_config(&known)
                .unwrap()
                .custom_rules()
                .next()
                .unwrap()
                .shortcut
                .input(),
            "mod+f8",
        );
        let remove = Mutation::Remove(Identity {
            command: "chat.find".into(),
            key: "mod+f8".into(),
            when: String::new(),
        });
        let outcomes =
            edit_local_scope(Some("first"), &targets[..1], &remove, &[], &known).unwrap();
        assert!(outcomes[0].1.is_ok());
        assert_eq!(
            first
                .keybinding_config(&known)
                .unwrap()
                .custom_rules()
                .count(),
            0
        );
    }
}
