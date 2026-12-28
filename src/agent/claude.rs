//! Claude Code's stream-json protocol, as used by its Agent SDK.
//! Mapping reference: T3 Code v0.1.11 ClaudeAdapterV2.ts.

use super::{
    AgentError, AgentEvent, Approval, ApprovalKind, Decision, ItemId, NoticeLevel, Question,
    QuestionOption, RequestId, Todo, TodoState, ToolCall, ToolKind, ToolStatus, TurnOutcome,
    TurnRequest, Usage, UserQuestions,
    catalog::{self, Effort, ExtraModel},
    protocol::{Answers, Outbox, Protocol, image_type},
};
use crate::agent::{InteractionMode, RuntimeMode, SessionConfig};
use crate::profile::Provider;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

const PLAN_CAPTURED: &str = "The client captured your proposed plan. Stop here and wait for the user's feedback or implementation request in a later turn.";

/// Command-line arguments for one long-lived session process.
pub(super) fn arguments(config: &SessionConfig, new_id: &str) -> Vec<String> {
    let options = &config.options;
    let mut args: Vec<String> = [
        "--print",
        "--output-format",
        "stream-json",
        "--input-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
        "--setting-sources",
        "user,project,local",
        "--model",
        options.model.model.as_str(),
        "--permission-mode",
        permission_mode(options.runtime, options.interaction),
    ]
    .map(str::to_owned)
    .into();
    if options.runtime == RuntimeMode::FullAccess && options.interaction == InteractionMode::Default
    {
        args.push("--allow-dangerously-skip-permissions".into());
    }
    if let Some(effort) = options.model.effort.and_then(effort_flag) {
        args.extend(["--effort".into(), effort.into()]);
    }
    let settings = Settings {
        fast_mode: options.model.fast.then_some(true),
        ultracode: (options.model.effort == Some(Effort::Ultracode)).then_some(true),
        show_thinking_summaries: true,
    };
    if let Ok(settings) = serde_json::to_string(&settings) {
        args.extend(["--settings".into(), settings]);
    }
    match &config.resume {
        Some(id) => args.extend(["--resume".into(), id.clone()]),
        None => args.extend(["--session-id".into(), new_id.to_owned()]),
    }
    args
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    fast_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ultracode: Option<bool>,
    show_thinking_summaries: bool,
}

fn permission_mode(runtime: RuntimeMode, interaction: InteractionMode) -> &'static str {
    if interaction == InteractionMode::Plan {
        return "plan";
    }
    match runtime {
        RuntimeMode::ApprovalRequired => "default",
        RuntimeMode::AutoAcceptEdits => "acceptEdits",
        RuntimeMode::Auto => "auto",
        RuntimeMode::FullAccess => "bypassPermissions",
    }
}

// Ultrathink is a prompt keyword and Ultracode is xhigh plus a setting.
fn effort_flag(effort: Effort) -> Option<&'static str> {
    match effort {
        Effort::Ultrathink => None,
        Effort::Ultracode => Some("xhigh"),
        other => Some(other.id()),
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Incoming {
    System(System),
    StreamEvent {
        event: StreamEvent,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    Assistant {
        message: Message,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    User {
        message: Message,
        #[serde(default)]
        parent_tool_use_id: Option<String>,
    },
    Result(TurnResult),
    ControlRequest {
        request_id: String,
        request: ControlRequest,
    },
    ControlCancelRequest {
        request_id: String,
    },
    ControlResponse {
        response: ControlOutcome,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum System {
    Init {
        session_id: String,
    },
    CompactBoundary,
    ApiRetry {
        #[serde(default)]
        attempt: u32,
        #[serde(default)]
        max_retries: u32,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    MessageStart {
        message: MessageStart,
    },
    ContentBlockStart {
        index: usize,
        content_block: Block,
    },
    ContentBlockDelta {
        index: usize,
        delta: Delta,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct MessageStart {
    id: String,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Delta {
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        thinking: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    id: Option<String>,
    content: Content,
    #[serde(default)]
    usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(#[allow(dead_code, reason = "names the wire shape")] String),
    Blocks(Vec<Block>),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block {
    Text {
        text: String,
    },
    Thinking {
        #[serde(default)]
        thinking: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Map<String, Value>,
    },
    ToolResult {
        tool_use_id: String,
        #[serde(default)]
        content: Option<ResultContent>,
        #[serde(default)]
        is_error: Option<bool>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ResultContent {
    Text(String),
    Blocks(Vec<Block>),
}

impl ResultContent {
    fn into_text(self) -> String {
        match self {
            Self::Text(text) => text,
            Self::Blocks(blocks) => blocks
                .into_iter()
                .filter_map(|block| match block {
                    Block::Text { text } => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
struct TokenUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

impl TokenUsage {
    fn context(self) -> u64 {
        self.input_tokens
            + self.cache_creation_input_tokens
            + self.cache_read_input_tokens
            + self.output_tokens
    }
}

#[derive(Deserialize)]
struct TurnResult {
    subtype: String,
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    errors: Vec<String>,
    #[serde(default, rename = "modelUsage")]
    model_usage: BTreeMap<String, ModelUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelUsage {
    #[serde(default)]
    context_window: Option<u64>,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum ControlRequest {
    CanUseTool(ToolPermission),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct ToolPermission {
    tool_name: String,
    #[serde(default)]
    input: Map<String, Value>,
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    permission_suggestions: Vec<Map<String, Value>>,
    #[serde(default)]
    decision_reason: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum ControlOutcome {
    Success {
        #[serde(default)]
        response: Option<Answer>,
    },
    Error {
        #[serde(default)]
        error: String,
    },
}

/// What Butler reads from an answer; only the first one lists models.
#[derive(Default, Deserialize)]
struct Answer {
    #[serde(default)]
    models: Vec<ReportedModel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportedModel {
    value: String,
    #[serde(default)]
    resolved_model: Option<String>,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    supports_effort: bool,
    #[serde(default)]
    supported_effort_levels: Vec<String>,
    #[serde(default)]
    supports_fast_mode: bool,
}

impl ReportedModel {
    /// `None` for one that the picker already has under any of its names.
    fn unknown(self) -> Option<ExtraModel> {
        let known = |id: &str| catalog::known(Provider::Claude, id);
        // "default" points at another entry.
        if self.value.is_empty()
            || self.value == "default"
            || known(&self.value)
            || self.resolved_model.as_deref().is_some_and(known)
        {
            return None;
        }
        let levels = [
            Effort::Low,
            Effort::Medium,
            Effort::High,
            Effort::Xhigh,
            Effort::Max,
        ];
        Some(ExtraModel {
            provider: Provider::Claude,
            name: match self.display_name.trim() {
                "" => self.value.clone(),
                name => name.to_owned(),
            },
            id: self.value,
            efforts: levels
                .into_iter()
                .filter(|level| {
                    self.supports_effort
                        && self
                            .supported_effort_levels
                            .iter()
                            .any(|id| id == level.id())
                })
                .collect(),
            fast: self.supports_fast_mode,
        })
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Outgoing<'a> {
    User {
        message: UserMessage<'a>,
        parent_tool_use_id: Option<()>,
        session_id: &'a str,
    },
    ControlRequest {
        request_id: String,
        request: Control,
    },
    ControlResponse {
        response: Reply<'a>,
    },
}

#[derive(Serialize)]
struct UserMessage<'a> {
    role: &'static str,
    content: Vec<InputBlock<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum InputBlock<'a> {
    Text { text: &'a str },
    Image { source: ImageSource },
}

#[derive(Serialize)]
struct ImageSource {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'static str,
    data: String,
}

#[derive(Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum Control {
    Initialize { hooks: Option<()> },
    Interrupt,
}

#[derive(Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
enum Reply<'a> {
    Success {
        request_id: &'a str,
        response: Permission,
    },
    Error {
        request_id: &'a str,
        error: &'static str,
    },
}

#[derive(Serialize)]
#[serde(tag = "behavior", rename_all = "camelCase")]
enum Permission {
    #[serde(rename_all = "camelCase")]
    Allow {
        updated_input: Map<String, Value>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        updated_permissions: Vec<Map<String, Value>>,
        #[serde(rename = "toolUseID", skip_serializing_if = "Option::is_none")]
        tool_use_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Deny {
        message: String,
        interrupt: bool,
        #[serde(rename = "toolUseID", skip_serializing_if = "Option::is_none")]
        tool_use_id: Option<String>,
    },
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum BlockKind {
    Text,
    Thinking,
}

struct StreamedBlock {
    message: String,
    index: usize,
    kind: BlockKind,
}

impl StreamedBlock {
    fn id(&self) -> ItemId {
        ItemId::new(format!("{}:{}", self.message, self.index))
    }
}

#[derive(Default)]
pub(super) struct Claude {
    next_control: u64,
    message: String,
    /// Blocks shown from deltas, waiting for their final text.
    streamed: Vec<StreamedBlock>,
    /// Finished messages that had no deltas still need distinct ids.
    unstreamed: u64,
    pending: HashMap<RequestId, ToolPermission>,
    running: bool,
    interrupting: bool,
    usage: Usage,
}

impl Claude {
    fn control(&mut self, request: Control, out: &mut Outbox) -> Result<(), AgentError> {
        self.next_control += 1;
        out.line(&Outgoing::ControlRequest {
            request_id: format!("butler-{}", self.next_control),
            request,
        })
    }

    fn reply(id: &str, response: Permission, out: &mut Outbox) -> Result<(), AgentError> {
        out.line(&Outgoing::ControlResponse {
            response: Reply::Success {
                request_id: id,
                response,
            },
        })
    }

    fn stream(&mut self, event: StreamEvent, out: &mut Outbox) {
        match event {
            StreamEvent::MessageStart { message } => self.message = message.id,
            StreamEvent::ContentBlockStart {
                index,
                content_block,
            } => {
                let kind = match content_block {
                    Block::Text { .. } => BlockKind::Text,
                    Block::Thinking { .. } => BlockKind::Thinking,
                    _ => return,
                };
                self.streamed.push(StreamedBlock {
                    message: self.message.clone(),
                    index,
                    kind,
                });
            }
            StreamEvent::ContentBlockDelta { index, delta } => {
                let Some(id) = self
                    .streamed
                    .iter()
                    .find(|block| block.index == index && block.message == self.message)
                    .map(StreamedBlock::id)
                else {
                    return;
                };
                match delta {
                    Delta::TextDelta { text } => {
                        out.event(AgentEvent::AssistantDelta { id, text });
                    }
                    Delta::ThinkingDelta { thinking } => {
                        out.event(AgentEvent::ReasoningDelta { id, text: thinking });
                    }
                    Delta::Other => {}
                }
            }
            StreamEvent::Other => {}
        }
    }

    fn final_id(&mut self, message: &str, kind: BlockKind) -> ItemId {
        if let Some(position) = self
            .streamed
            .iter()
            .position(|block| block.kind == kind && block.message == message)
        {
            return self.streamed.remove(position).id();
        }
        self.unstreamed += 1;
        ItemId::new(format!("{message}:final-{}", self.unstreamed))
    }

    fn assistant(&mut self, message: Message, out: &mut Outbox) {
        if let Some(usage) = message.usage {
            self.usage.context_tokens = usage.context();
        }
        let Content::Blocks(blocks) = message.content else {
            return;
        };
        let message = message.id.unwrap_or_default();
        for block in blocks {
            match block {
                Block::Text { text } => {
                    let id = self.final_id(&message, BlockKind::Text);
                    out.event(AgentEvent::AssistantText { id, text });
                }
                Block::Thinking { thinking } => {
                    let id = self.final_id(&message, BlockKind::Thinking);
                    // Redacted thinking arrives empty. Keep any streamed summary.
                    if !thinking.is_empty() {
                        out.event(AgentEvent::ReasoningText { id, text: thinking });
                    }
                }
                Block::ToolUse { id, name, input } => started(&id, &name, &input, out),
                Block::ToolResult { .. } | Block::Other => {}
            }
        }
    }

    fn permission(
        &mut self,
        request: String,
        ask: ToolPermission,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let id = RequestId::new(request);
        match ask.tool_name.as_str() {
            "ExitPlanMode" => {
                if let Some(plan) = ask.input.get("plan").and_then(Value::as_str) {
                    out.event(AgentEvent::Plan {
                        id: ItemId::new(ask.tool_use_id.as_deref().unwrap_or(id.as_str())),
                        markdown: plan.to_owned(),
                    });
                }
                return Self::reply(
                    id.as_str(),
                    Permission::Deny {
                        message: PLAN_CAPTURED.into(),
                        interrupt: false,
                        tool_use_id: ask.tool_use_id,
                    },
                    out,
                );
            }
            "AskUserQuestion" => {
                let questions = questions(&ask.input);
                if !questions.is_empty() {
                    out.event(AgentEvent::QuestionsAsked(UserQuestions {
                        request: id.clone(),
                        questions,
                    }));
                    self.pending.insert(id, ask);
                    return Ok(());
                }
            }
            _ => {}
        }
        let described = describe(&ask.tool_name, &ask.input);
        let detail = if described.detail.is_empty() {
            ask.title
                .clone()
                .or_else(|| ask.description.clone())
                .unwrap_or_else(|| described.name.clone())
        } else {
            described.detail
        };
        out.event(AgentEvent::ApprovalRequested(Approval {
            request: id.clone(),
            kind: match described.kind {
                ToolKind::Command => ApprovalKind::Command,
                ToolKind::Edit => ApprovalKind::FileChange,
                ToolKind::Read | ToolKind::CodeSearch => ApprovalKind::FileRead,
                _ => ApprovalKind::Permission,
            },
            detail,
            reason: ask
                .decision_reason
                .clone()
                .filter(|reason| !reason.trim().is_empty()),
        }));
        self.pending.insert(id, ask);
        Ok(())
    }

    fn finish(&mut self, result: TurnResult, out: &mut Outbox) {
        self.usage.context_window = result
            .model_usage
            .values()
            .filter_map(|usage| usage.context_window)
            .max()
            .or(self.usage.context_window);
        if self.usage.context_tokens > 0 {
            out.event(AgentEvent::Usage(self.usage));
        }
        for request in std::mem::take(&mut self.pending).into_keys() {
            out.event(AgentEvent::RequestWithdrawn(request));
        }
        let outcome = if self.interrupting {
            TurnOutcome::Interrupted
        } else if result.is_error || result.subtype != "success" {
            TurnOutcome::Failed(
                result
                    .result
                    .into_iter()
                    .chain(result.errors)
                    .find(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| match result.subtype.as_str() {
                        "error_max_turns" => {
                            "Claude reached its limit of steps for one turn.".into()
                        }
                        "error_max_budget_usd" => "Claude reached its spending limit.".into(),
                        _ => "Claude stopped because of an error.".into(),
                    }),
            )
        } else {
            TurnOutcome::Completed
        };
        self.running = false;
        self.interrupting = false;
        self.streamed.clear();
        out.event(AgentEvent::TurnFinished(outcome));
    }
}

impl Protocol for Claude {
    fn open(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        self.control(Control::Initialize { hooks: None }, out)
    }

    fn send(&mut self, turn: TurnRequest, out: &mut Outbox) -> Result<(), AgentError> {
        let text = if turn.options.model.effort == Some(Effort::Ultrathink) {
            format!("Ultrathink:\n{}", turn.text)
        } else {
            turn.text
        };
        let mut content = turn
            .images
            .iter()
            .map(|path| image(path))
            .collect::<Result<Vec<_>, _>>()?;
        content.push(InputBlock::Text { text: &text });
        self.running = true;
        out.line(&Outgoing::User {
            message: UserMessage {
                role: "user",
                content,
            },
            parent_tool_use_id: None,
            session_id: "",
        })
    }

    fn interrupt(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        if !self.running || self.interrupting {
            return Ok(());
        }
        self.interrupting = true;
        self.control(Control::Interrupt, out)
    }

    fn decide(
        &mut self,
        request: &RequestId,
        decision: Decision,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let Some(ask) = self.pending.remove(request) else {
            return Ok(());
        };
        let tool_use_id = ask.tool_use_id;
        let response = match decision {
            Decision::Approve | Decision::ApproveForSession => Permission::Allow {
                updated_input: ask.input,
                updated_permissions: if decision == Decision::ApproveForSession {
                    session_rules(&ask.tool_name, ask.permission_suggestions)
                } else {
                    Vec::new()
                },
                tool_use_id,
            },
            Decision::Decline | Decision::Cancel => {
                if decision == Decision::Cancel {
                    self.interrupting = true;
                }
                Permission::Deny {
                    message: "User declined tool execution.".into(),
                    interrupt: decision == Decision::Cancel,
                    tool_use_id,
                }
            }
        };
        out.event(AgentEvent::RequestWithdrawn(request.clone()));
        Self::reply(request.as_str(), response, out)
    }

    fn answer(
        &mut self,
        request: &RequestId,
        answers: Answers,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let Some(mut ask) = self.pending.remove(request) else {
            return Ok(());
        };
        let answers = answers
            .into_iter()
            .map(|(question, picks)| (question, Value::String(picks.join(", "))))
            .collect::<Map<_, _>>();
        ask.input.insert("answers".into(), Value::Object(answers));
        out.event(AgentEvent::RequestWithdrawn(request.clone()));
        Self::reply(
            request.as_str(),
            Permission::Allow {
                updated_input: ask.input,
                updated_permissions: Vec::new(),
                tool_use_id: ask.tool_use_id,
            },
            out,
        )
    }

    fn receive(&mut self, line: &str, out: &mut Outbox) -> Result<(), AgentError> {
        match serde_json::from_str(line)? {
            Incoming::System(System::Init { session_id }) => {
                out.event(AgentEvent::SessionStarted {
                    native_id: session_id,
                });
            }
            Incoming::System(System::CompactBoundary) => out.event(AgentEvent::Notice {
                level: NoticeLevel::Info,
                text: "Context compacted".into(),
            }),
            Incoming::System(System::ApiRetry {
                attempt,
                max_retries,
            }) => out.event(AgentEvent::Notice {
                level: NoticeLevel::Warning,
                text: format!("Claude is retrying ({attempt} of {max_retries})"),
            }),
            // A subagent's own chatter belongs to its Agent row, not the reply.
            Incoming::StreamEvent {
                event,
                parent_tool_use_id: None,
            } => self.stream(event, out),
            Incoming::Assistant {
                message,
                parent_tool_use_id: None,
            } => self.assistant(message, out),
            Incoming::User {
                message:
                    Message {
                        content: Content::Blocks(blocks),
                        ..
                    },
                parent_tool_use_id: None,
            } => {
                for block in blocks {
                    if let Block::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } = block
                    {
                        out.event(AgentEvent::ToolFinished {
                            id: ItemId::new(tool_use_id),
                            status: if is_error == Some(true) {
                                ToolStatus::Failed
                            } else {
                                ToolStatus::Completed
                            },
                            output: Some(content.map(ResultContent::into_text).unwrap_or_default()),
                        });
                    }
                }
            }
            Incoming::Result(result) => self.finish(result, out),
            Incoming::ControlRequest {
                request_id,
                request: ControlRequest::CanUseTool(ask),
            } => self.permission(request_id, ask, out)?,
            Incoming::ControlRequest {
                request_id,
                request: ControlRequest::Other,
            } => out.line(&Outgoing::ControlResponse {
                response: Reply::Error {
                    request_id: &request_id,
                    error: "Butler does not support this request.",
                },
            })?,
            Incoming::ControlCancelRequest { request_id } => {
                let id = RequestId::new(request_id);
                if self.pending.remove(&id).is_some() {
                    out.event(AgentEvent::RequestWithdrawn(id));
                }
            }
            Incoming::ControlResponse {
                response: ControlOutcome::Error { error },
            } => out.event(AgentEvent::Notice {
                level: NoticeLevel::Error,
                text: error,
            }),
            Incoming::ControlResponse {
                response:
                    ControlOutcome::Success {
                        response: Some(Answer { models }),
                    },
            } if !models.is_empty() => out.event(AgentEvent::Models(
                models
                    .into_iter()
                    .filter_map(ReportedModel::unknown)
                    .collect(),
            )),
            Incoming::System(System::Other)
            | Incoming::StreamEvent { .. }
            | Incoming::Assistant { .. }
            | Incoming::User { .. }
            | Incoming::ControlResponse { .. }
            | Incoming::Other => {}
        }
        Ok(())
    }
}

fn image(path: &Path) -> Result<InputBlock<'static>, AgentError> {
    let media_type = image_type(path)?;
    let data = fs::read(path).map_err(|source| AgentError::Image {
        path: path.to_owned(),
        source,
    })?;
    Ok(InputBlock::Image {
        source: ImageSource {
            kind: "base64",
            media_type,
            data: STANDARD.encode(data),
        },
    })
}

/// "Always allow this session" never writes to the user's settings files.
fn session_rules(tool: &str, suggestions: Vec<Map<String, Value>>) -> Vec<Map<String, Value>> {
    let mut rules = suggestions;
    if rules.is_empty() {
        rules.push(Map::from_iter([
            ("type".into(), "addRules".into()),
            (
                "rules".into(),
                Value::Array(vec![Value::Object(Map::from_iter([(
                    "toolName".into(),
                    tool.into(),
                )]))]),
            ),
            ("behavior".into(), "allow".into()),
        ]));
    }
    for rule in &mut rules {
        rule.insert("destination".into(), "session".into());
    }
    rules
}

fn started(id: &str, name: &str, input: &Map<String, Value>, out: &mut Outbox) {
    match name {
        // These have their own cards and are answered through the permission
        // channel, so a tool row would only repeat them.
        "ExitPlanMode" | "EnterPlanMode" | "AskUserQuestion" => {}
        "TodoWrite" => out.event(AgentEvent::Todos(todos(input))),
        _ => {
            let described = describe(name, input);
            out.event(AgentEvent::ToolStarted(ToolCall {
                id: ItemId::new(id),
                kind: described.kind,
                name: described.name,
                detail: described.detail,
                files: described.files,
                output: String::new(),
                status: ToolStatus::Running,
            }));
        }
    }
}

struct Described {
    kind: ToolKind,
    name: String,
    detail: String,
    files: Vec<String>,
}

fn describe(name: &str, input: &Map<String, Value>) -> Described {
    let field = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (kind, detail) = match name {
        "Bash" | "BashOutput" | "KillShell" | "PowerShell" => (ToolKind::Command, field("command")),
        "Edit" | "Write" | "MultiEdit" => (ToolKind::Edit, field("file_path")),
        "NotebookEdit" => (ToolKind::Edit, field("notebook_path")),
        "Read" => (ToolKind::Read, field("file_path")),
        "Grep" | "Glob" | "LS" => (ToolKind::CodeSearch, {
            let pattern = field("pattern");
            if pattern.is_empty() {
                field("path")
            } else {
                pattern
            }
        }),
        "WebSearch" => (ToolKind::WebSearch, field("query")),
        "WebFetch" => (ToolKind::WebSearch, field("url")),
        "Agent" | "Task" => (ToolKind::Agent, field("description")),
        "Skill" => (ToolKind::Other, field("skill")),
        _ if name.starts_with("mcp__") => (ToolKind::Mcp, String::new()),
        _ => (ToolKind::Other, String::new()),
    };
    let shown = name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .map_or_else(
            || name.to_owned(),
            |(server, tool)| format!("{server}: {tool}"),
        );
    Described {
        kind,
        name: shown,
        files: if kind == ToolKind::Edit && !detail.is_empty() {
            vec![detail.clone()]
        } else {
            Vec::new()
        },
        detail,
    }
}

fn todos(input: &Map<String, Value>) -> Vec<Todo> {
    #[derive(Deserialize)]
    struct Entry {
        content: String,
        status: String,
    }
    input
        .get("todos")
        .and_then(|todos| Vec::<Entry>::deserialize(todos).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| Todo {
            text: entry.content,
            state: match entry.status.as_str() {
                "completed" => TodoState::Completed,
                "in_progress" => TodoState::InProgress,
                _ => TodoState::Pending,
            },
        })
        .collect()
}

fn questions(input: &Map<String, Value>) -> Vec<Question> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        question: String,
        #[serde(default)]
        header: String,
        #[serde(default)]
        options: Vec<Choice>,
        #[serde(default)]
        multi_select: bool,
    }
    #[derive(Deserialize)]
    struct Choice {
        label: String,
        #[serde(default)]
        description: String,
    }
    input
        .get("questions")
        .and_then(|questions| Vec::<Entry>::deserialize(questions).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| Question {
            // Claude matches answers by the question's own text.
            id: entry.question.clone(),
            header: entry.header,
            text: entry.question,
            options: entry
                .options
                .into_iter()
                .map(|choice| QuestionOption {
                    label: choice.label,
                    description: choice.description,
                })
                .collect(),
            multiple: entry.multi_select,
        })
        .collect()
}

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;
