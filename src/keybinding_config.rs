//! Pure editing rules for the environment's keybindings.json. Based on
//! T3 v0.1.11 apps/server/src/keybindings.ts (59651c1761f6c63e9b6056839067066968e6a406).
//! A caller still owns permission checks, lenient JSON decoding, file locks,
//! atomic replacement, and broadcasting the committed configuration.

use crate::keybindings::{MAX_RULES, Rule};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Entry {
    pub command: String,
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

impl Entry {
    fn validate(mut self, known: &impl Fn(&str) -> bool) -> Result<(Self, Rule), InvalidEntry> {
        self.command = self.command.trim().into();
        self.key = self.key.trim().into();
        if let Some(when) = self.when.as_mut() {
            *when = when.trim().into();
        }
        if !known(&self.command) {
            return Err(InvalidEntry);
        }
        let rule = Rule::compile(self.command.as_str(), &self.key, self.when.as_deref())
            .ok_or(InvalidEntry)?;
        Ok((self, rule))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidEntry;

#[derive(Clone, Debug)]
enum DocumentEntry {
    Rule(Entry, Rule),
    Opaque(Value),
}

/// Settings mutations must preserve unrecognized entries from hand edits or a
/// newer environment version. They are excluded from the running shortcuts.
#[derive(Clone, Debug)]
pub struct Document(Vec<DocumentEntry>);

impl Document {
    /// Reference lenient JSON accepts comments and trailing commas, without
    /// altering the content of string literals (including URLs).
    pub fn parse(input: &str, known: &impl Fn(&str) -> bool) -> Result<Self, serde_json::Error> {
        static COMMENTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"("(?:[^"\\]|\\.)*")|//[^\r\n]*|/\*[\s\S]*?\*/"#).unwrap()
        });
        static TRAILING: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"("(?:[^"\\]|\\.)*")|,(\s*[}\]])"#).unwrap());
        let input = COMMENTS.replace_all(input, |captured: &Captures<'_>| {
            captured
                .get(1)
                .map_or(" ", |literal| literal.as_str())
                .to_owned()
        });
        let input = TRAILING.replace_all(&input, |captured: &Captures<'_>| {
            captured
                .get(1)
                .or_else(|| captured.get(2))
                .map_or("", |matched| matched.as_str())
                .to_owned()
        });
        Ok(Self::from_array(serde_json::from_str(&input)?, known))
    }

    pub fn from_array(values: Vec<Value>, known: &impl Fn(&str) -> bool) -> Self {
        Self(
            values
                .into_iter()
                .map(|value| {
                    // An omitted condition is allowed, but JSON null is not
                    // an optional string in the pinned reference contract.
                    let decoded = (!value.get("when").is_some_and(Value::is_null))
                        .then(|| serde_json::from_value::<Entry>(value.clone()).ok())
                        .flatten()
                        .and_then(|entry| entry.validate(known).ok());
                    match decoded {
                        Some((entry, rule)) => DocumentEntry::Rule(entry, rule),
                        None => DocumentEntry::Opaque(value),
                    }
                })
                .collect(),
        )
    }

    pub fn custom_rules(&self) -> impl Iterator<Item = &Rule> {
        self.0.iter().filter_map(|entry| match entry {
            DocumentEntry::Rule(_, rule) => Some(rule),
            DocumentEntry::Opaque(_) => None,
        })
    }

    pub fn unrecognized_indices(&self) -> impl Iterator<Item = usize> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| matches!(entry, DocumentEntry::Opaque(_)).then_some(index))
    }

    pub fn into_array(self) -> Result<Vec<Value>, serde_json::Error> {
        self.0
            .into_iter()
            .map(|entry| match entry {
                DocumentEntry::Rule(entry, _) => serde_json::to_value(entry),
                DocumentEntry::Opaque(value) => Ok(value),
            })
            .collect()
    }

    pub fn upsert(
        &mut self,
        entry: Entry,
        replaces: Option<Entry>,
        defaults: &[Entry],
        known: &impl Fn(&str) -> bool,
    ) -> Result<usize, InvalidEntry> {
        let (entry, rule) = entry.validate(known)?;
        let replaces = replaces
            .map(|replaces| replaces.validate(known).map(|(_, rule)| rule))
            .transpose()?;

        // The first unassignment of a built-in rule keeps its other default
        // chords explicitly, since a custom command otherwise replaces all.
        let mut siblings = if entry.when.as_deref() == Some("false")
            && let Some(replaces) = &replaces
            && !self.custom_rules().any(|old| old.command == rule.command)
        {
            defaults
                .iter()
                .filter(|default| default.command == rule.command)
                .cloned()
                .filter_map(|default| default.validate(known).ok())
                .filter(|(_, default)| default != replaces)
                .map(|(entry, rule)| DocumentEntry::Rule(entry, rule))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        siblings.truncate(MAX_RULES - 1);
        self.0.retain(|existing| match existing {
            DocumentEntry::Rule(_, old) => old != &rule && replaces.as_ref() != Some(old),
            DocumentEntry::Opaque(_) => true,
        });
        let slots = MAX_RULES - siblings.len() - 1;
        let dropped = self.0.len().saturating_sub(slots);
        siblings.extend(self.0.drain(dropped..));
        siblings.push(DocumentEntry::Rule(entry, rule));
        self.0 = siblings;
        Ok(dropped)
    }

    pub fn remove(
        &mut self,
        target: Entry,
        known: &impl Fn(&str) -> bool,
    ) -> Result<bool, InvalidEntry> {
        let (_, target) = target.validate(known)?;
        let before = self.0.len();
        self.0.retain(|retained| match retained {
            DocumentEntry::Rule(_, rule) => rule != &target,
            DocumentEntry::Opaque(_) => true,
        });
        Ok(before != self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(command: &str, key: &str, when: Option<&str>) -> Entry {
        Entry {
            command: command.into(),
            key: key.into(),
            when: when.map(str::to_owned),
        }
    }

    fn known(command: &str) -> bool {
        matches!(command, "chat.new" | "chat.find" | "threadPanel.toggle")
    }

    #[test]
    fn editing_and_removing_match_parsed_keys_and_conditions_and_preserve_unknown_values() {
        let unknown = json!({"command":"next.version.foo","key":"mod+x","future":true});
        let invalid = json!({"command":"chat.find","key":"mod++x","when":"terminalFocus"});
        let mut profile = Document::from_array(
            vec![
                unknown.clone(),
                json!({"command":"chat.new","key":"CMD+n","when":"!terminalFocus&&isDesktop"}),
                invalid.clone(),
                json!({"command":"chat.find","key":"mod+f"}),
            ],
            &known,
        );
        assert_eq!(profile.unrecognized_indices().collect::<Vec<_>>(), [0, 2]);
        let initial = entry("chat.new", "meta+n", Some("(!terminalFocus) && isDesktop"));
        let replacement = entry("chat.new", "mod+shift+n", None);
        assert_eq!(
            profile.upsert(replacement.clone(), Some(initial), &[], &known),
            Ok(0)
        );
        assert_eq!(
            profile
                .custom_rules()
                .map(|rule| rule.command.as_str())
                .collect::<Vec<_>>(),
            ["chat.find", "chat.new"]
        );
        assert_eq!(
            profile.clone().into_array().unwrap()[..2],
            [unknown, invalid]
        );
        assert_eq!(profile.remove(replacement, &known), Ok(true));
    }

    #[test]
    fn explicit_null_is_not_an_omitted_condition() {
        let raw = json!({"command":"chat.find","key":"alt+f","when":null});
        let doc = Document::from_array(vec![raw.clone()], &known);
        assert_eq!(doc.unrecognized_indices().collect::<Vec<_>>(), [0]);
        assert_eq!(doc.custom_rules().count(), 0);
        assert_eq!(doc.into_array().unwrap(), [raw]);
    }

    #[test]
    fn unassigning_one_default_keeps_its_siblings_resolvable() {
        let first = entry("chat.new", "mod+n", None);
        let second = entry("chat.new", "mod+shift+o", None);
        let mut profile = Document::from_array(Vec::new(), &known);
        profile
            .upsert(
                entry("chat.new", "mod+n", Some("false")),
                Some(first.clone()),
                &[first, second],
                &known,
            )
            .unwrap();
        let rules: Vec<_> = profile.custom_rules().collect();
        assert_eq!(
            rules
                .iter()
                .map(|rule| rule.shortcut.input())
                .collect::<Vec<_>>(),
            ["mod+shift+o", "mod+n"]
        );
        assert!(!rules[1].when.as_ref().unwrap().matches(&|_| true));
    }

    #[test]
    fn invalid_replacement_changes_nothing_and_overflow_drops_the_oldest() {
        let raw: Vec<_> = (0..MAX_RULES).map(|i| json!({"future":i})).collect();
        let mut profile = Document::from_array(raw.clone(), &known);
        let invalid = entry("chat.find", "mod+f", Some("&&"));
        let next = entry("chat.find", "alt+f", None);
        assert_eq!(
            profile.upsert(next.clone(), Some(invalid), &[], &known),
            Err(InvalidEntry)
        );
        assert_eq!(profile.clone().into_array().unwrap(), raw);
        assert_eq!(profile.upsert(next, None, &[], &known), Ok(1));
        let values = profile.into_array().unwrap();
        assert_eq!(values.len(), MAX_RULES);
        assert_eq!(values[0], json!({"future":1}));
        assert_eq!(
            values[MAX_RULES - 1],
            json!({"command":"chat.find","key":"alt+f"})
        );
    }
}
