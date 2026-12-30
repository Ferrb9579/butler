//! What an agent did during a turn, as typed items that are streamed, shown
//! and stored in the same shape.

use serde::{Deserialize, Serialize};

macro_rules! text_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

text_id!(
    /// Identifies one item within a turn.
    ItemId
);
text_id!(
    /// Identifies a question or approval the agent is blocked on.
    RequestId
);

/// The largest tool output Butler keeps for one call. The tail is what a
/// failing command prints last, so the middle is dropped.
pub const MAX_TOOL_OUTPUT: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolKind {
    Command,
    Edit,
    Read,
    CodeSearch,
    WebSearch,
    Agent,
    Mcp,
    Other,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolStatus {
    Running,
    Completed,
    Failed,
    Declined,
    Stopped,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ToolCall {
    pub id: ItemId,
    pub kind: ToolKind,
    /// The tool's own name, for example `Bash` or `linear: list_issues`.
    pub name: String,
    /// The command, path, pattern or query the call is about.
    #[serde(default)]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
    pub status: ToolStatus,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TodoState {
    Pending,
    InProgress,
    Completed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Todo {
    pub text: String,
    pub state: TodoState,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Item {
    Assistant {
        id: ItemId,
        text: String,
    },
    Reasoning {
        id: ItemId,
        text: String,
    },
    Tool(ToolCall),
    Plan {
        id: ItemId,
        markdown: String,
    },
    Todos {
        steps: Vec<Todo>,
    },
    /// A message the user sent while the turn was already running.
    Steer {
        text: String,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum TurnState {
    Running,
    Completed,
    Interrupted,
    Failed { message: String },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Usage {
    /// Tokens that occupied the model's context window after the last call.
    pub context_tokens: u64,
    pub context_window: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalKind {
    Command,
    FileChange,
    FileRead,
    Permission,
}

impl ApprovalKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Command => "Command approval",
            Self::FileChange => "File change approval",
            Self::FileRead => "File read approval",
            Self::Permission => "App permission approval",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    Approve,
    ApproveForSession,
    Decline,
    Cancel,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Approval {
    pub request: RequestId,
    pub kind: ApprovalKind,
    pub detail: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub multiple: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct UserQuestions {
    pub request: RequestId,
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum TurnOutcome {
    Completed,
    Interrupted,
    Failed(String),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub enum AgentEvent {
    /// The provider's own conversation id, needed to resume after a restart.
    SessionStarted {
        native_id: String,
    },
    AssistantDelta {
        id: ItemId,
        text: String,
    },
    AssistantText {
        id: ItemId,
        text: String,
    },
    ReasoningDelta {
        id: ItemId,
        text: String,
    },
    ReasoningText {
        id: ItemId,
        text: String,
    },
    ToolStarted(ToolCall),
    ToolOutput {
        id: ItemId,
        text: String,
    },
    ToolFinished {
        id: ItemId,
        status: ToolStatus,
        /// Replaces streamed output when the provider reports the whole text.
        output: Option<String>,
    },
    Plan {
        id: ItemId,
        markdown: String,
    },
    Todos(Vec<Todo>),
    /// The models that the installed agent offers.
    Models(Vec<super::catalog::ExtraModel>),
    Notice {
        level: NoticeLevel,
        text: String,
    },
    Usage(Usage),
    ApprovalRequested(Approval),
    QuestionsAsked(UserQuestions),
    RequestWithdrawn(RequestId),
    TurnFinished(TurnOutcome),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Turn {
    /// Pictures that the user sent with this turn's message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<std::path::PathBuf>,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(flatten)]
    pub state: TurnState,
    pub started_at_millis: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_millis: Option<u64>,
}

impl Turn {
    pub fn started(at_millis: u64) -> Self {
        Self {
            images: Vec::new(),
            items: Vec::new(),
            state: TurnState::Running,
            started_at_millis: at_millis,
            finished_at_millis: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == TurnState::Running
    }

    pub fn elapsed_millis(&self, now: u64) -> u64 {
        self.finished_at_millis
            .unwrap_or(now)
            .saturating_sub(self.started_at_millis)
    }

    /// Fold one event into the turn. Session-level events are ignored.
    pub fn apply(&mut self, event: &AgentEvent, now: u64) {
        match event {
            AgentEvent::AssistantDelta { id, text } => {
                self.message(id, false).push_str(text);
            }
            AgentEvent::AssistantText { id, text } => {
                self.message(id, false).clone_from(text);
            }
            AgentEvent::ReasoningDelta { id, text } => {
                self.message(id, true).push_str(text);
            }
            AgentEvent::ReasoningText { id, text } => {
                self.message(id, true).clone_from(text);
            }
            AgentEvent::ToolStarted(call) => match self.tool(&call.id) {
                Some(known) => {
                    known.kind = call.kind;
                    known.name.clone_from(&call.name);
                    known.detail.clone_from(&call.detail);
                    known.files.clone_from(&call.files);
                }
                None => self.items.push(Item::Tool(call.clone())),
            },
            AgentEvent::ToolOutput { id, text } => {
                if let Some(call) = self.tool(id) {
                    call.output.push_str(text);
                    bound_output(&mut call.output);
                }
            }
            AgentEvent::ToolFinished { id, status, output } => {
                if let Some(call) = self.tool(id) {
                    call.status = *status;
                    if let Some(output) = output {
                        call.output.clone_from(output);
                        bound_output(&mut call.output);
                    }
                }
            }
            AgentEvent::Plan { id, markdown } => {
                let known = self.items.iter_mut().find_map(|item| match item {
                    Item::Plan {
                        id: other,
                        markdown,
                    } if other == id => Some(markdown),
                    _ => None,
                });
                match known {
                    Some(known) => known.clone_from(markdown),
                    None => self.items.push(Item::Plan {
                        id: id.clone(),
                        markdown: markdown.clone(),
                    }),
                }
            }
            AgentEvent::Todos(steps) => {
                // The list is one live card, not a new row per update.
                self.items
                    .retain(|item| !matches!(item, Item::Todos { .. }));
                if !steps.is_empty() {
                    self.items.push(Item::Todos {
                        steps: steps.clone(),
                    });
                }
            }
            AgentEvent::Notice { level, text } => self.items.push(Item::Notice {
                level: *level,
                text: text.clone(),
            }),
            AgentEvent::TurnFinished(outcome) => self.finish(outcome, now),
            AgentEvent::SessionStarted { .. }
            | AgentEvent::Models(_)
            | AgentEvent::Usage(_)
            | AgentEvent::ApprovalRequested(_)
            | AgentEvent::QuestionsAsked(_)
            | AgentEvent::RequestWithdrawn(_) => {}
        }
    }

    pub fn finish(&mut self, outcome: &TurnOutcome, now: u64) {
        if !self.is_running() {
            return;
        }
        self.state = match outcome {
            TurnOutcome::Completed => TurnState::Completed,
            TurnOutcome::Interrupted => TurnState::Interrupted,
            TurnOutcome::Failed(message) => TurnState::Failed {
                message: message.clone(),
            },
        };
        self.finished_at_millis = Some(now.max(self.started_at_millis));
        for item in &mut self.items {
            if let Item::Tool(call) = item
                && call.status == ToolStatus::Running
            {
                call.status = ToolStatus::Stopped;
            }
        }
        self.items.retain(|item| {
            !matches!(item, Item::Assistant { text, .. } | Item::Reasoning { text, .. }
                if text.trim().is_empty())
        });
    }

    /// Where the closing answer begins: the assistant messages after the last
    /// piece of work. Everything earlier folds under "Worked for".
    pub fn answer_start(&self) -> usize {
        self.items
            .iter()
            .rposition(|item| {
                !matches!(
                    item,
                    Item::Assistant { .. } | Item::Plan { .. } | Item::Notice { .. }
                )
            })
            .map_or(0, |index| index + 1)
    }

    /// The closing answer, which is what search, Find and copy work on.
    pub fn answer(&self) -> String {
        let text = |items: &[Item]| {
            items
                .iter()
                .filter_map(|item| match item {
                    Item::Assistant { text, .. } if !text.trim().is_empty() => Some(text.trim()),
                    Item::Plan { markdown, .. } => Some(markdown.trim()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let answer = text(&self.items[self.answer_start()..]);
        if answer.is_empty() {
            text(&self.items)
        } else {
            answer
        }
    }

    fn message(&mut self, id: &ItemId, reasoning: bool) -> &mut String {
        let position = self.items.iter().position(|item| match item {
            Item::Assistant { id: other, .. } => !reasoning && other == id,
            Item::Reasoning { id: other, .. } => reasoning && other == id,
            _ => false,
        });
        let index = position.unwrap_or_else(|| {
            let (id, text) = (id.clone(), String::new());
            self.items.push(if reasoning {
                Item::Reasoning { id, text }
            } else {
                Item::Assistant { id, text }
            });
            self.items.len() - 1
        });
        match &mut self.items[index] {
            Item::Assistant { text, .. } | Item::Reasoning { text, .. } => text,
            _ => unreachable!("the index points at a message"),
        }
    }

    fn tool(&mut self, id: &ItemId) -> Option<&mut ToolCall> {
        self.items.iter_mut().find_map(|item| match item {
            Item::Tool(call) if &call.id == id => Some(call),
            _ => None,
        })
    }
}

fn bound_output(output: &mut String) {
    const MARK: &str = "\n… output shortened …\n";
    if output.len() <= MAX_TOOL_OUTPUT {
        return;
    }
    let half = (MAX_TOOL_OUTPUT - MARK.len()) / 2;
    let head = output.floor_char_boundary(half);
    let tail = output.ceil_char_boundary(output.len() - half);
    *output = format!("{}{MARK}{}", &output[..head], &output[tail..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str) -> ToolCall {
        ToolCall {
            id: ItemId::new(id),
            kind: ToolKind::Command,
            name: "Bash".into(),
            detail: "ls".into(),
            files: vec![],
            output: String::new(),
            status: ToolStatus::Running,
        }
    }

    #[test]
    fn streamed_text_is_replaced_by_the_final_text_and_work_folds_before_the_answer() {
        let mut turn = Turn::started(1_000);
        let id = ItemId::new("a");
        for text in ["Look", "ing"] {
            let delta = AgentEvent::AssistantDelta {
                id: id.clone(),
                text: text.into(),
            };
            turn.apply(&delta, 1_100);
        }
        assert_eq!(turn.answer(), "Looking");
        turn.apply(
            &AgentEvent::AssistantText {
                id,
                text: "Looking around.".into(),
            },
            1_200,
        );
        turn.apply(&AgentEvent::ToolStarted(tool("t")), 1_300);
        turn.apply(
            &AgentEvent::ToolOutput {
                id: ItemId::new("t"),
                text: "src\n".into(),
            },
            1_400,
        );
        turn.apply(
            &AgentEvent::ToolFinished {
                id: ItemId::new("t"),
                status: ToolStatus::Completed,
                output: None,
            },
            1_500,
        );
        turn.apply(
            &AgentEvent::AssistantDelta {
                id: ItemId::new("b"),
                text: "One folder.".into(),
            },
            1_600,
        );
        turn.apply(&AgentEvent::TurnFinished(TurnOutcome::Completed), 3_000);
        assert_eq!(turn.state, TurnState::Completed);
        assert_eq!(turn.elapsed_millis(99_999), 2_000);
        assert_eq!(turn.answer_start(), 2);
        assert_eq!(turn.answer(), "One folder.");
        let copy: Turn = serde_json::from_str(&serde_json::to_string(&turn).unwrap()).unwrap();
        assert_eq!(copy, turn);
    }

    #[test]
    fn stopping_a_turn_stops_its_tools_and_later_events_cannot_reopen_it() {
        let mut turn = Turn::started(0);
        turn.apply(&AgentEvent::ToolStarted(tool("t")), 1);
        turn.apply(&AgentEvent::TurnFinished(TurnOutcome::Interrupted), 5);
        turn.apply(&AgentEvent::TurnFinished(TurnOutcome::Completed), 9);
        assert_eq!(turn.state, TurnState::Interrupted);
        assert_eq!(turn.finished_at_millis, Some(5));
        assert!(matches!(&turn.items[0], Item::Tool(call) if call.status == ToolStatus::Stopped));
    }

    #[test]
    fn long_output_keeps_both_ends_on_character_boundaries() {
        let mut output = format!("start{}end", "é".repeat(MAX_TOOL_OUTPUT));
        bound_output(&mut output);
        assert!(output.len() <= MAX_TOOL_OUTPUT);
        assert!(output.starts_with("start") && output.ends_with("end"));
        assert!(output.contains("output shortened"));
    }

    #[test]
    fn a_new_todo_list_replaces_the_previous_card() {
        let mut turn = Turn::started(0);
        let step = |state| Todo {
            text: "Read".into(),
            state,
        };
        turn.apply(&AgentEvent::Todos(vec![step(TodoState::Pending)]), 1);
        turn.apply(&AgentEvent::Todos(vec![step(TodoState::Completed)]), 2);
        assert_eq!(turn.items.len(), 1);
    }
}
