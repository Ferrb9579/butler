//! What apps and a Butler server say to each other: JSON messages over one
//! WebSocket at `/v1/connect`. PROTOCOL.md describes them for an app that is
//! not written in Rust.
//!
//! The server keeps every step of a thread, numbered from 1. An app says which
//! step it saw last and gets everything after it, so a lost connection never
//! loses work. Every request can be sent twice without harm, so an app repeats
//! what was not answered when it is connected again.

mod address;
#[cfg(feature = "client")]
pub mod client;

pub use address::{Address, AddressError};
pub use butler_agent::{
    AgentEvent, Answers, Approval, Decision, Provider, RequestId, TurnOptions, TurnOutcome,
};

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Raised when an older app or server could no longer understand a message.
pub const VERSION: u32 = 1;
pub const PATH: &str = "/v1/connect";
/// Pictures travel inside messages.
pub const MESSAGE_LIMIT: usize = 48 * 1024 * 1024;

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            #[expect(clippy::new_without_default, reason = "every one is different")]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

id!(ServerId);
id!(DeviceId);
id!(
    /// A folder that the server offers to work in. Apps never name a path.
    ProjectId
);
id!(
    /// Chosen by the app that starts the thread.
    ThreadId
);
id!(
    /// Chosen by the app that sends the message, so that a message sent again
    /// after a lost connection is not given to the agent twice.
    TurnId
);

/// A place in a thread's steps. Zero is before the first one.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(transparent)]
pub struct Sequence(pub u64);

impl Sequence {
    #[must_use]
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

/// How a device shows that it may connect.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Access {
    /// Kept from an earlier pairing.
    Token { token: String },
    /// Made by `butler-server pair`, used once.
    Code { code: String, device: String },
}

// A token must not reach a log.
impl fmt::Debug for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Token { .. } => "Access::Token",
            Self::Code { .. } => "Access::Code",
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ClientMessage {
    /// Always first.
    Hello {
        version: u32,
        access: Access,
    },
    Request {
        id: u64,
        request: Request,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Picture {
    /// Its last part tells the format, for example `screen.png`.
    pub name: String,
    pub base64: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NewTurn {
    pub turn: TurnId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    pub options: TurnOptions,
    /// Told to the agent before the message, but not part of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Start over with an agent that knows nothing of the thread.
    #[serde(default)]
    pub fresh: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Request {
    /// Get this thread's steps after the given one, now and as they come.
    Follow {
        thread: ThreadId,
        after: Sequence,
    },
    /// `project` is needed for a thread's first turn.
    StartTurn {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        new: NewTurn,
    },
    /// Give the working agent another message. Only Codex takes one.
    Steer {
        thread: ThreadId,
        new: NewTurn,
    },
    /// Does nothing once that turn has ended.
    Interrupt {
        thread: ThreadId,
        turn: TurnId,
    },
    Decide {
        thread: ThreadId,
        request: RequestId,
        decision: Decision,
    },
    Answer {
        thread: ThreadId,
        request: RequestId,
        answers: Answers,
    },
    Devices,
    /// Takes a device's access away and disconnects it.
    Revoke {
        device: DeviceId,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ServerMessage {
    Welcome(Welcome),
    /// The connection ends after this.
    Refused {
        reason: Refusal,
    },
    /// Sent after the welcome and whenever something in it changes.
    Overview(Overview),
    Step {
        thread: ThreadId,
        step: Step,
    },
    Answered {
        id: u64,
        answer: Answered,
    },
    Failed {
        id: u64,
        problem: String,
    },
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
pub struct Welcome {
    pub version: u32,
    pub server: ServerId,
    pub name: String,
    pub device: DeviceId,
    /// Only after pairing. The server does not keep it and cannot show it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

impl fmt::Debug for Welcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Welcome")
            .field("version", &self.version)
            .field("server", &self.server)
            .field("name", &self.name)
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, thiserror::Error)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    #[error("This app and the server have different versions. Update the older one.")]
    Version,
    #[error("This device no longer has access. Pair it again.")]
    Access,
    #[error("That code is wrong, used or too old. Make a new one on the server.")]
    Code,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Answered {
    Done,
    Devices { devices: Vec<Device> },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub paired_at_millis: u64,
    pub seen_at_millis: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Overview {
    pub projects: Vec<Project>,
    /// The newest first.
    pub threads: Vec<ThreadSummary>,
    /// The agents installed on the server.
    pub providers: Vec<Provider>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadSummary {
    pub id: ThreadId,
    pub project: ProjectId,
    /// The first line of its first message.
    pub title: String,
    pub last: Sequence,
    pub running: bool,
}

/// One thing that happened in a thread. Steps are never changed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Step {
    pub sequence: Sequence,
    pub at_millis: u64,
    pub what: What,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum What {
    TurnStarted {
        turn: TurnId,
        text: String,
        options: TurnOptions,
        /// How many pictures came with it.
        #[serde(default)]
        pictures: usize,
    },
    Steered {
        turn: TurnId,
        text: String,
    },
    /// What the agent did.
    Agent {
        event: AgentEvent,
    },
    /// Someone settled what the agent asked for, on this device or another.
    Settled {
        request: RequestId,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler_agent::{ItemId, Todo, TodoState, Usage, catalog};

    /// Every shape that is sent must come back as it was.
    #[test]
    fn messages_survive_the_trip() {
        let options = TurnOptions {
            model: catalog::default_choice(Provider::Claude),
            runtime: Default::default(),
            interaction: Default::default(),
        };
        let events = [
            AgentEvent::SessionStarted {
                native_id: "n".into(),
            },
            AgentEvent::AssistantDelta {
                id: ItemId::new("a"),
                text: "é".into(),
            },
            AgentEvent::Todos(vec![Todo {
                text: "Read".into(),
                state: TodoState::Pending,
            }]),
            AgentEvent::Models(vec![]),
            AgentEvent::Usage(Usage::default()),
            AgentEvent::RequestWithdrawn(RequestId::new("r")),
            AgentEvent::TurnFinished(TurnOutcome::Failed("no".into())),
            AgentEvent::TurnFinished(TurnOutcome::Completed),
        ];
        let mut steps: Vec<_> = events
            .into_iter()
            .map(|event| What::Agent { event })
            .collect();
        steps.push(What::TurnStarted {
            turn: TurnId::new(),
            text: "Hi".into(),
            options,
            pictures: 1,
        });
        for what in steps {
            let message = ServerMessage::Step {
                thread: ThreadId::new(),
                step: Step {
                    sequence: Sequence(3),
                    at_millis: 5,
                    what,
                },
            };
            let text = serde_json::to_string(&message).unwrap();
            assert_eq!(
                serde_json::from_str::<ServerMessage>(&text).unwrap(),
                message
            );
        }
        let hello = ClientMessage::Hello {
            version: VERSION,
            access: Access::Token {
                token: "secret".into(),
            },
        };
        assert!(!format!("{hello:?}").contains("secret"));
        assert_eq!(
            serde_json::to_string(&hello).unwrap(),
            r#"{"type":"hello","version":1,"access":{"type":"token","token":"secret"}}"#
        );
    }
}
