//! Models and their controls, from T3 Code v0.1.11's model-manifest.json.

use crate::profile::Provider;
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    Ultracode,
    Ultrathink,
}

impl Effort {
    pub fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Ultracode => "ultracode",
            Self::Ultrathink => "ultrathink",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Xhigh => "Extra High",
            Self::Max => "Max",
            Self::Ultracode => "Ultracode",
            Self::Ultrathink => "Ultrathink",
        }
    }
}

/// The model a turn runs on and the controls picked for it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelChoice {
    pub provider: Provider,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    #[serde(default)]
    pub fast: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Model {
    pub provider: Provider,
    pub id: &'static str,
    pub name: &'static str,
    /// Older models are listed after the current ones.
    pub legacy: bool,
    pub efforts: &'static [Effort],
    pub default_effort: Option<Effort>,
    pub fast: bool,
}

impl Model {
    pub fn choice(&self) -> ModelChoice {
        ModelChoice {
            provider: self.provider,
            model: self.id.into(),
            effort: self.default_effort,
            fast: false,
        }
    }
}

use Effort::{High, Low, Max, Medium, Ultracode, Ultrathink, Xhigh};

const FULL: &[Effort] = &[Low, Medium, High, Xhigh, Max, Ultracode, Ultrathink];
const NO_ULTRACODE: &[Effort] = &[Low, Medium, High, Xhigh, Max, Ultrathink];
const TO_MAX: &[Effort] = &[Low, Medium, High, Max];
const TO_MAX_THINK: &[Effort] = &[Low, Medium, High, Max, Ultrathink];
const CODEX: &[Effort] = &[Low, Medium, High, Xhigh];

const fn model(
    provider: Provider,
    id: &'static str,
    name: &'static str,
    legacy: bool,
    efforts: &'static [Effort],
    default_effort: Option<Effort>,
    fast: bool,
) -> Model {
    Model {
        provider,
        id,
        name,
        legacy,
        efforts,
        default_effort,
        fast,
    }
}

const fn codex(id: &'static str, name: &'static str, legacy: bool) -> Model {
    model(Provider::Codex, id, name, legacy, CODEX, Some(Medium), true)
}

const fn claude(
    id: &'static str,
    name: &'static str,
    legacy: bool,
    efforts: &'static [Effort],
    default_effort: Option<Effort>,
    fast: bool,
) -> Model {
    model(
        Provider::Claude,
        id,
        name,
        legacy,
        efforts,
        default_effort,
        fast,
    )
}

pub static MODELS: &[Model] = &[
    codex("gpt-6.1-sol", "GPT-6.1 Sol", false),
    codex("gpt-6-astra", "GPT-6 Astra", false),
    codex("gpt-6-luna", "GPT-6 Luna", false),
    codex("gpt-6-sol", "GPT-6 Sol", true),
    codex("gpt-5.6-sol", "GPT-5.6 Sol", true),
    codex("gpt-5.6-terra", "GPT-5.6 Terra", true),
    codex("gpt-5.6-luna", "GPT-5.6 Luna", true),
    codex("gpt-5.5", "GPT-5.5", true),
    codex("gpt-5.4-mini", "GPT-5.4 Mini", true),
    codex("gpt-5.3-codex-spark", "GPT-5.3 Codex Spark", true),
    claude(
        "claude-opus-5-5",
        "Claude Opus 5.5",
        false,
        FULL,
        Some(Medium),
        true,
    ),
    claude(
        "claude-sonnet-5-5",
        "Claude Sonnet 5.5",
        false,
        FULL,
        Some(High),
        false,
    ),
    claude(
        "claude-fable-5-2",
        "Claude Fable 5.2",
        false,
        FULL,
        Some(Medium),
        false,
    ),
    claude(
        "claude-haiku-5-5",
        "Claude Haiku 5.5",
        false,
        FULL,
        Some(Medium),
        false,
    ),
    claude(
        "claude-fable-5-1",
        "Claude Fable 5.1",
        true,
        FULL,
        Some(Medium),
        false,
    ),
    claude(
        "claude-fable-5",
        "Claude Fable 5",
        true,
        FULL,
        Some(Medium),
        false,
    ),
    claude(
        "claude-opus-5",
        "Claude Opus 5",
        true,
        FULL,
        Some(High),
        true,
    ),
    claude(
        "claude-opus-4-8",
        "Claude Opus 4.8",
        true,
        FULL,
        Some(High),
        true,
    ),
    claude(
        "claude-opus-4-7",
        "Claude Opus 4.7",
        true,
        NO_ULTRACODE,
        Some(Xhigh),
        true,
    ),
    claude(
        "claude-opus-4-6",
        "Claude Opus 4.6",
        true,
        TO_MAX_THINK,
        Some(High),
        true,
    ),
    claude(
        "claude-opus-4-5",
        "Claude Opus 4.5",
        true,
        TO_MAX,
        Some(High),
        true,
    ),
    claude(
        "claude-sonnet-5",
        "Claude Sonnet 5",
        true,
        NO_ULTRACODE,
        Some(High),
        false,
    ),
    claude(
        "claude-sonnet-4-6",
        "Claude Sonnet 4.6",
        true,
        TO_MAX_THINK,
        Some(High),
        false,
    ),
    claude(
        "claude-haiku-4-5",
        "Claude Haiku 4.5",
        true,
        &[],
        None,
        false,
    ),
    model(Provider::Cursor, "auto", "Auto", false, &[], None, false),
];

/// A model that this list does not know: one that the installed agent
/// reported, or an id that the user typed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExtraModel {
    pub provider: Provider,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub efforts: Vec<Effort>,
    #[serde(default)]
    pub fast: bool,
}

impl ExtraModel {
    /// An id the user typed. The agent picks the effort until they do.
    pub fn typed(provider: Provider, id: &str) -> Self {
        Self {
            provider,
            id: id.into(),
            name: id.into(),
            efforts: match provider {
                Provider::Codex => CODEX,
                Provider::Claude => &[Low, Medium, High, Xhigh, Max],
                Provider::Cursor => &[],
            }
            .to_vec(),
            fast: false,
        }
    }
}

/// Kept for the life of the app, as the listed models are. An agent reports
/// a handful, so nothing is ever dropped.
static EXTRA: RwLock<Vec<&'static Model>> = RwLock::new(Vec::new());

fn same_id(left: &str, right: &str) -> bool {
    // "[1m]" only asks for a longer context.
    let plain = |id: &str| id.trim_end_matches("[1m]").to_ascii_lowercase();
    plain(left) == plain(right)
}

pub fn known(provider: Provider, id: &str) -> bool {
    models(provider).any(|model| same_id(model.id, id))
}

/// Offer another model. Returns whether it was new.
pub fn offer(extra: &ExtraModel) -> bool {
    let mut offered = EXTRA.write().unwrap_or_else(|lock| lock.into_inner());
    if MODELS
        .iter()
        .chain(offered.iter().copied())
        .any(|model| model.provider == extra.provider && same_id(model.id, &extra.id))
    {
        return false;
    }
    offered.push(Box::leak(Box::new(Model {
        provider: extra.provider,
        id: String::leak(extra.id.clone()),
        name: String::leak(extra.name.clone()),
        legacy: false,
        efforts: Vec::leak(extra.efforts.clone()),
        default_effort: None,
        fast: extra.fast,
    })));
    true
}

pub fn models(provider: Provider) -> impl Iterator<Item = &'static Model> {
    let offered = EXTRA
        .read()
        .unwrap_or_else(|lock| lock.into_inner())
        .clone();
    MODELS
        .iter()
        .chain(offered)
        .filter(move |model| model.provider == provider)
}

pub fn find(choice: &ModelChoice) -> Option<&'static Model> {
    models(choice.provider).find(|model| model.id == choice.model)
}

/// The first listed model is each provider's default.
pub fn default_choice(provider: Provider) -> ModelChoice {
    models(provider)
        .next()
        .expect("every provider lists a model")
        .choice()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offered_model_is_listed_once_and_known_ones_are_left_out() {
        let extra = ExtraModel::typed(Provider::Claude, "claude-test-9");
        assert!(offer(&extra));
        assert!(!offer(&ExtraModel::typed(
            Provider::Claude,
            "Claude-Test-9[1m]"
        )));
        assert!(!offer(&ExtraModel::typed(Provider::Claude, MODELS[10].id)));
        let listed = find(&ModelChoice {
            provider: Provider::Claude,
            model: "claude-test-9".into(),
            effort: None,
            fast: false,
        })
        .unwrap();
        assert_eq!(listed.choice().effort, None);
        assert!(models(Provider::Codex).all(|model| model.id != "claude-test-9"));
    }

    #[test]
    fn every_default_is_offered_and_every_provider_has_a_current_model() {
        for model in MODELS {
            assert_eq!(model.default_effort.is_none(), model.efforts.is_empty());
            if let Some(effort) = model.default_effort {
                assert!(model.efforts.contains(&effort), "{}", model.id);
            }
        }
        for provider in Provider::ALL {
            let choice = default_choice(provider);
            assert!(!find(&choice).unwrap().legacy);
        }
    }
}
