//! The agents that Butler can drive.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Codex,
    Claude,
    Cursor,
    Grok,
    OpenCode,
    Kiro,
}

impl Provider {
    pub const COUNT: usize = 6;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Codex,
        Self::Claude,
        Self::Cursor,
        Self::Grok,
        Self::OpenCode,
        Self::Kiro,
    ];

    /// Agents that Butler talks to over the Agent Client Protocol.
    pub fn speaks_acp(self) -> bool {
        !matches!(self, Self::Codex | Self::Claude)
    }

    pub fn enabled_by_default(self) -> bool {
        !self.speaks_acp()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Cursor => "Cursor",
            Self::Grok => "Grok",
            Self::OpenCode => "OpenCode",
            Self::Kiro => "Kiro",
        }
    }
}
