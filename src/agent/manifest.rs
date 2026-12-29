//! T3 Code's published list of models, which is newer than the one Butler
//! was built with. Pinned T3 ModelManifest.ts.

use super::catalog::{Effort, Listed};
use crate::profile::Provider;
use jiff::Timestamp;
use serde::Deserialize;
use std::collections::HashMap;

/// When the list that Butler was built with was published.
const BUILT_WITH: &str = "2026-11-20T00:34:00Z";

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("the list of models is not readable: {0}")]
    Unreadable(#[from] serde_json::Error),
    #[error("the list of models is version {0}, which this Butler does not know")]
    Version(u32),
    #[error("the list of models is not newer than Butler's own")]
    Old,
    #[error("the list of models contradicts itself")]
    Inconsistent,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version: u32,
    updated_at: Option<Timestamp>,
    #[serde(default)]
    providers: Providers,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Providers {
    codex: Option<Catalog>,
    claude_agent: Option<Catalog>,
}

#[derive(Deserialize)]
struct Catalog {
    #[serde(default)]
    defaults: Defaults,
    #[serde(default)]
    profiles: HashMap<String, Profile>,
    models: Vec<Entry>,
}

#[derive(Default, Deserialize)]
struct Defaults {
    chat: Option<String>,
}

#[derive(Default, Deserialize)]
struct Profile {
    #[serde(default)]
    capabilities: Capabilities,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Capabilities {
    option_descriptors: Vec<Descriptor>,
}

#[derive(Deserialize)]
struct Descriptor {
    id: String,
    #[serde(default)]
    options: Vec<Choice>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Choice {
    id: String,
    #[serde(default)]
    is_default: bool,
}

#[derive(Deserialize)]
struct Entry {
    slug: String,
    name: String,
    status: Status,
    profile: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Current,
    Legacy,
}

/// The models of a list that is newer than Butler's own.
pub fn read(text: &str) -> Result<Vec<Listed>, ManifestError> {
    let manifest = serde_json::from_str::<Manifest>(text)?;
    if manifest.version != 1 {
        return Err(ManifestError::Version(manifest.version));
    }
    let own = BUILT_WITH.parse::<Timestamp>().ok();
    if manifest.updated_at < own {
        return Err(ManifestError::Old);
    }
    let mut listed = Vec::new();
    for (provider, catalog) in [
        (Provider::Codex, manifest.providers.codex),
        (Provider::Claude, manifest.providers.claude_agent),
    ] {
        let Some(catalog) = catalog.filter(|catalog| !catalog.models.is_empty()) else {
            return Err(ManifestError::Inconsistent);
        };
        listed.extend(of(provider, &catalog)?);
    }
    Ok(listed)
}

fn of(provider: Provider, catalog: &Catalog) -> Result<Vec<Listed>, ManifestError> {
    let mut found: Vec<Listed> = Vec::new();
    for entry in &catalog.models {
        let profile = match &entry.profile {
            Some(name) => Some(
                catalog
                    .profiles
                    .get(name)
                    .ok_or(ManifestError::Inconsistent)?,
            ),
            None => None,
        };
        if found.iter().any(|model| model.id == entry.slug) {
            return Err(ManifestError::Inconsistent);
        }
        let mut model = Listed {
            provider,
            id: entry.slug.clone(),
            name: entry.name.clone(),
            legacy: entry.status == Status::Legacy,
            efforts: Vec::new(),
            default_effort: None,
            fast: false,
        };
        match profile {
            Some(profile) => {
                for control in &profile.capabilities.option_descriptors {
                    if control.id == "fastMode" {
                        model.fast = true;
                    }
                    if control.id != "effort" {
                        continue;
                    }
                    for choice in &control.options {
                        // One that this Butler cannot ask for is left out.
                        let Some(effort) = Effort::named(&choice.id) else {
                            continue;
                        };
                        model.efforts.push(effort);
                        if choice.is_default {
                            model.default_effort = Some(effort);
                        }
                    }
                }
                if model.default_effort.is_none() {
                    model.default_effort = model.efforts.first().copied();
                }
            }
            None if provider == Provider::Codex => model.set_codex_controls(),
            None => {}
        }
        found.push(model);
    }
    if let Some(chat) = &catalog.defaults.chat {
        let place = found
            .iter()
            .position(|model| model.id == *chat)
            .ok_or(ManifestError::Inconsistent)?;
        found[..=place].rotate_right(1);
    }
    // The first one is what a new thread starts with.
    if found[0].legacy {
        return Err(ManifestError::Inconsistent);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: &str = r#"{"version":1,"updatedAt":"2027-01-05T00:00:00Z","currentModels":{},"providers":{
 "codex":{"profiles":{},"models":[{"slug":"gpt-7","name":"GPT-7","status":"current"}]},
 "claudeAgent":{"defaults":{"chat":"claude-opus-6"},"profiles":{"six":{"capabilities":{"optionDescriptors":[
   {"id":"effort","options":[{"id":"low"},{"id":"high","isDefault":true},{"id":"beyond"}]},{"id":"fastMode"}]}}},
  "models":[{"slug":"claude-sonnet-6","name":"Claude Sonnet 6","status":"current","profile":"six"},
            {"slug":"claude-opus-6","name":"Claude Opus 6","status":"current","profile":"six"}]},
 "antigravity":{"profiles":{},"models":[]}}}"#;

    #[test]
    fn a_newer_list_is_read_with_its_controls_and_default() {
        let listed = read(NEW).unwrap();
        let ids = listed
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["gpt-7", "claude-opus-6", "claude-sonnet-6"]);
        assert_eq!(listed[1].efforts, [Effort::Low, Effort::High]);
        assert_eq!(listed[1].default_effort, Some(Effort::High));
        assert!(listed[1].fast && !listed[0].efforts.is_empty());
    }

    #[test]
    fn an_old_unknown_or_broken_list_is_left_alone() {
        let changed = |from: &str, to: &str| read(&NEW.replace(from, to)).unwrap_err();
        assert!(matches!(
            changed("2027-01-05", "2026-01-05"),
            ManifestError::Old
        ));
        assert!(matches!(
            changed(r#""version":1"#, r#""version":2"#),
            ManifestError::Version(2)
        ));
        assert!(matches!(
            changed(r#""profile":"six""#, r#""profile":"seven""#),
            ManifestError::Inconsistent
        ));
        assert!(matches!(read("{"), Err(ManifestError::Unreadable(_))));
    }
}
