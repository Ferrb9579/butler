//! Models and their controls, from T3 Code v0.1.11's model-manifest.json.

use crate::profile::Provider;
use serde::{Deserialize, Serialize};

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

pub fn models(provider: Provider) -> impl Iterator<Item = &'static Model> {
    MODELS
        .iter()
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
