//! What apps and a Butler server say to each other: JSON messages over one
//! WebSocket at `/v1/connect`. PROTOCOL.md describes them for an app that is
//! not written in Rust.
//!
//! The server keeps every step of a thread, numbered from 1. An app says which
//! step it saw last and gets everything after it, so a lost connection never
//! loses work. Requests can be sent twice without harm, so an app repeats what
//! was not answered when it is connected again. Two kinds are never repeated:
//! work in a project, which may have been done, and what is typed in a terminal.

mod address;
pub mod alerts;
#[cfg(feature = "client")]
pub mod client;

pub use address::{Address, AddressError};
pub use alerts::{Alert, Concern};
pub use butler_agent::{
    AgentEvent, Answers, Approval, Decision, Provider, RequestId, TurnOptions, TurnOutcome,
};

pub use butler_workspace::{
    calls::{Bytes, Call},
    remote::{FaultKind, TerminalPlace},
};

use butler_workspace::terminal_worker::PtySize;
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Raised when an older app or server could no longer understand a message.
pub const VERSION: u32 = 2;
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

id!(
    /// Chosen by the app that opens the terminal.
    TerminalId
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

#[derive(Clone, Debug, Deserialize, Serialize)]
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TerminalSize {
    pub rows: u16,
    pub cols: u16,
}

impl From<TerminalSize> for PtySize {
    fn from(size: TerminalSize) -> Self {
        Self {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl From<PtySize> for TerminalSize {
    fn from(size: PtySize) -> Self {
        Self {
            rows: size.rows,
            cols: size.cols,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NewTerminal {
    pub terminal: TerminalId,
    pub project: ProjectId,
    /// The thread it is shown with.
    pub thread: ThreadId,
    pub place: TerminalPlace,
    pub size: TerminalSize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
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
    /// Something to do in a project's folder. Never sent again by itself: the
    /// app cannot know whether it was done.
    Work {
        project: ProjectId,
        call: Call,
    },
    /// Starts the server's own shell in the project's folder.
    OpenTerminal(NewTerminal),
    /// Get a terminal's output after this many bytes, now and as it comes.
    FollowTerminal {
        terminal: TerminalId,
        after: u64,
    },
    LeaveTerminal {
        terminal: TerminalId,
    },
    /// So much of its output was drawn. The server stays at most 256 KiB
    /// ahead of this, and the shell waits with it.
    DrewTerminal {
        terminal: TerminalId,
        bytes: u64,
    },
    /// Never sent again either.
    TypeInTerminal {
        terminal: TerminalId,
        input: Bytes,
    },
    ResizeTerminal {
        terminal: TerminalId,
        size: TerminalSize,
    },
    /// Ends what runs in it. Apps that only leave do not send this.
    CloseTerminal {
        terminal: TerminalId,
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
    /// Only on the connection for alerts: everything that waits for the user
    /// now.
    Alerts {
        alerts: Vec<Alert>,
    },
    Step {
        thread: ThreadId,
        step: Step,
    },
    /// A line to show while work in a project goes on.
    Progress {
        id: u64,
        line: String,
    },
    Terminal {
        terminal: TerminalId,
        news: TerminalNews,
    },
    Answered {
        id: u64,
        answer: Answered,
    },
    Failed {
        id: u64,
        /// Only for work in a project.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<FaultKind>,
        problem: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TerminalNews {
    Output {
        /// How many bytes came before these. More than the app has seen when
        /// the server no longer keeps what is in between.
        from: u64,
        bytes: Bytes,
    },
    Resized {
        size: TerminalSize,
    },
    /// Nothing more comes.
    Ended {
        /// What the shell answered, if it ended by itself.
        code: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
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
    Devices {
        devices: Vec<Device>,
    },
    /// What the call names as its answer.
    Work {
        answer: serde_json::Value,
    },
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
    /// The oldest first.
    #[serde(default)]
    pub terminals: Vec<Terminal>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Terminal {
    pub id: TerminalId,
    pub project: ProjectId,
    pub thread: ThreadId,
    pub place: TerminalPlace,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    /// Where it is on the server, to show.
    pub folder: String,
    /// Whether it is a Git repository.
    pub repository: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ThreadSummary {
    pub id: ThreadId,
    pub project: ProjectId,
    /// The first line of its first message.
    pub title: String,
    pub last: Sequence,
    pub running: bool,
    /// The agent waits for an approval or an answer. Servers from before this
    /// was told leave it out.
    #[serde(default)]
    pub asking: bool,
    /// When something last happened in it, or 0 from an older server.
    #[serde(default)]
    pub changed_at_millis: u64,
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
            r#"{"type":"hello","version":2,"access":{"type":"token","token":"secret"}}"#
        );
    }
}
