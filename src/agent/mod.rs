//! Local coding-agent sessions. Butler drives the command-line agents that
//! are already installed and signed in on this machine: Claude Code over its
//! stream-json protocol, Codex over `codex app-server`, and Cursor over the
//! Agent Client Protocol. Behaviour follows the T3 Code v0.1.11 adapters in
//! apps/server/src/orchestration-v2/Adapters.

mod acp;
pub mod catalog;
mod claude;
mod codex;
pub mod commands;
pub mod error;
pub mod manifest;
pub mod program;
mod protocol;
pub mod session;
pub mod store;
pub mod timeline;
pub mod writer;

pub use catalog::{Effort, Model, ModelChoice};
pub use error::AgentError;
pub use session::{AgentSession, Command, SessionConfig};
pub use timeline::{
    AgentEvent, Approval, ApprovalKind, Decision, Item, ItemId, NoticeLevel, Question,
    QuestionOption, RequestId, Todo, TodoState, ToolCall, ToolKind, ToolStatus, Turn, TurnOutcome,
    TurnState, Usage, UserQuestions,
};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How much an agent may do without asking (runtimeModeConfig.ts).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeMode {
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    #[default]
    FullAccess,
}

impl RuntimeMode {
    pub const ALL: [Self; 4] = [
        Self::ApprovalRequired,
        Self::AutoAcceptEdits,
        Self::Auto,
        Self::FullAccess,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "Supervised",
            Self::AutoAcceptEdits => "Auto-accept edits",
            Self::Auto => "Auto",
            Self::FullAccess => "Full access",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "Ask before commands and file changes.",
            Self::AutoAcceptEdits => "Auto-approve edits, ask before other actions.",
            Self::Auto => "Supported providers approve routine actions; others still ask.",
            Self::FullAccess => "Allow commands and edits without prompts.",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "lock",
            Self::AutoAcceptEdits => "pen-line",
            Self::Auto => "shield-check",
            Self::FullAccess => "shield-off",
        }
    }
}

/// Whether a turn edits the workspace or only proposes a plan.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum InteractionMode {
    #[default]
    Default,
    Plan,
}

/// One user message together with the controls it was sent with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnRequest {
    pub text: String,
    pub images: Vec<PathBuf>,
    pub options: TurnOptions,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TurnOptions {
    pub model: ModelChoice,
    pub runtime: RuntimeMode,
    #[serde(default)]
    pub interaction: InteractionMode,
}
