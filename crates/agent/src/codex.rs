//! `codex app-server`: JSON-RPC over stdio, one message per line.
//! Mapping reference: T3 Code v0.1.11 CodexAdapterV2.ts.

use super::{
    AgentError, AgentEvent, Approval, ApprovalKind, Decision, InteractionMode, ItemId, NoticeLevel,
    Question, QuestionOption, RequestId, RuntimeMode, SessionConfig, Todo, TodoState, ToolCall,
    ToolKind, ToolStatus, TurnOutcome, TurnRequest, Usage, UserQuestions,
    catalog::Effort,
    protocol::{Answers, Outbox, Protocol, image_type},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

#[derive(Serialize)]
struct Request<P> {
    id: u64,
    method: &'static str,
    params: P,
}

#[derive(Serialize)]
struct Notification {
    method: &'static str,
}

#[derive(Serialize)]
struct Response<'a, R> {
    id: &'a RpcId,
    result: R,
}

#[derive(Serialize)]
struct Refusal<'a> {
    id: &'a RpcId,
    error: RpcErrorOut,
}

#[derive(Serialize)]
struct RpcErrorOut {
    code: i32,
    message: &'static str,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum RpcId {
    Number(i64),
    Text(String),
}

impl RpcId {
    fn request(&self) -> RequestId {
        RequestId::new(match self {
            Self::Number(id) => format!("#{id}"),
            Self::Text(id) => id.clone(),
        })
    }
}

/// The union of every message shape. Which fields are present decides
/// whether it is a response, a notification or a request from Codex.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(default)]
    id: Option<RpcId>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default, borrow)]
    params: Option<&'a RawValue>,
    #[serde(default, borrow)]
    result: Option<&'a RawValue>,
    #[serde(default)]
    error: Option<RpcErrorIn>,
}

#[derive(Deserialize)]
struct RpcErrorIn {
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThreadStart<'a> {
    cwd: &'a PathBuf,
    model: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThreadResume<'a> {
    thread_id: &'a str,
    cwd: &'a PathBuf,
    model: &'a str,
    exclude_turns: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnStart<'a> {
    thread_id: &'a str,
    input: Vec<UserInput<'a>>,
    cwd: &'a PathBuf,
    model: &'a str,
    summary: &'static str,
    approval_policy: Value,
    approvals_reviewer: &'static str,
    sandbox_policy: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_tier: Option<&'static str>,
    collaboration_mode: Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnSteer<'a> {
    thread_id: &'a str,
    expected_turn_id: &'a str,
    input: Vec<UserInput<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnInterrupt<'a> {
    thread_id: &'a str,
    turn_id: &'a str,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum UserInput<'a> {
    Text { text: &'a str },
    LocalImage { path: &'a PathBuf },
}

#[derive(Deserialize)]
struct ThreadOpened {
    thread: Identified,
}

#[derive(Deserialize)]
struct TurnOpened {
    turn: Identified,
}

#[derive(Deserialize)]
struct Identified {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemNotice {
    item: ThreadItem,
    #[serde(default)]
    thread_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextDelta {
    item_id: String,
    delta: String,
    #[serde(default)]
    thread_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PartAdded {
    item_id: String,
    summary_index: u32,
    #[serde(default)]
    thread_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnDone {
    turn: FinishedTurn,
    #[serde(default)]
    thread_id: Option<String>,
}

#[derive(Deserialize)]
struct FinishedTurn {
    status: TurnStatus,
    #[serde(default)]
    error: Option<TurnError>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum TurnStatus {
    Completed,
    Interrupted,
    Failed,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct TurnError {
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ErrorNotice {
    error: TurnError,
    #[serde(default)]
    will_retry: bool,
}

#[derive(Deserialize)]
struct PlanUpdate {
    plan: Vec<PlanStep>,
}

#[derive(Deserialize)]
struct PlanStep {
    step: String,
    status: PlanStatus,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenNotice {
    token_usage: ThreadTokens,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadTokens {
    last: Tokens,
    #[serde(default)]
    model_context_window: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    total_tokens: u64,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum ThreadItem {
    AgentMessage {
        id: String,
        text: String,
    },
    Plan {
        id: String,
        text: String,
    },
    Reasoning {
        id: String,
        #[serde(default)]
        summary: Vec<String>,
        #[serde(default)]
        content: Vec<String>,
    },
    CommandExecution {
        id: String,
        command: String,
        #[serde(default)]
        command_actions: Vec<CommandAction>,
        status: WorkStatus,
        #[serde(default)]
        aggregated_output: Option<String>,
    },
    FileChange {
        id: String,
        changes: Vec<FileUpdate>,
        status: WorkStatus,
    },
    McpToolCall {
        id: String,
        server: String,
        tool: String,
        status: WorkStatus,
        #[serde(default)]
        error: Option<TurnError>,
    },
    DynamicToolCall {
        id: String,
        tool: String,
        status: WorkStatus,
    },
    WebSearch {
        id: String,
        query: String,
    },
    ImageView {
        id: String,
        path: String,
    },
    ContextCompaction {},
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum CommandAction {
    Read {
        path: Option<String>,
    },
    ListFiles {
        #[serde(default)]
        path: Option<String>,
    },
    Search {
        #[serde(default)]
        query: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct FileUpdate {
    path: String,
    #[serde(default)]
    diff: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum WorkStatus {
    InProgress,
    Completed,
    Failed,
    Declined,
}

impl From<WorkStatus> for ToolStatus {
    fn from(status: WorkStatus) -> Self {
        match status {
            WorkStatus::InProgress => Self::Running,
            WorkStatus::Completed => Self::Completed,
            WorkStatus::Failed => Self::Failed,
            WorkStatus::Declined => Self::Declined,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandApproval {
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileApproval {
    item_id: String,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct PermissionsApproval {
    #[serde(default)]
    permissions: Value,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct InputRequest {
    questions: Vec<InputQuestion>,
}

#[derive(Deserialize)]
struct InputQuestion {
    id: String,
    #[serde(default)]
    header: String,
    question: String,
    #[serde(default)]
    options: Option<Vec<InputOption>>,
}

#[derive(Deserialize)]
struct InputOption {
    label: String,
    #[serde(default)]
    description: String,
}

#[derive(Serialize)]
struct InputAnswers {
    answers: BTreeMap<String, InputAnswer>,
}

#[derive(Serialize)]
struct InputAnswer {
    answers: Vec<String>,
}

#[derive(Clone, Copy)]
enum Call {
    Initialize,
    OpenThread,
    StartTurn,
    Other,
}

enum Pending {
    /// Commands and file changes share one set of decisions.
    Change,
    Permissions(Value),
    Questions,
}

pub(super) struct Codex {
    cwd: PathBuf,
    model: String,
    resume: Option<String>,
    next_id: u64,
    calls: HashMap<u64, Call>,
    thread: Option<String>,
    turn: Option<String>,
    /// Turns sent before Codex has opened the thread.
    waiting: Vec<TurnRequest>,
    running: bool,
    interrupt_when_started: bool,
    pending: HashMap<RequestId, (RpcId, Pending)>,
    edits: HashMap<String, Vec<String>>,
}

impl Codex {
    pub fn new(config: &SessionConfig) -> Self {
        Self {
            cwd: config.cwd.clone(),
            model: config.options.model.model.clone(),
            resume: config.resume.clone(),
            next_id: 0,
            calls: HashMap::new(),
            thread: None,
            turn: None,
            waiting: Vec::new(),
            running: false,
            interrupt_when_started: false,
            pending: HashMap::new(),
            edits: HashMap::new(),
        }
    }

    fn call(
        &mut self,
        call: Call,
        method: &'static str,
        params: impl Serialize,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        self.next_id += 1;
        self.calls.insert(self.next_id, call);
        out.line(&Request {
            id: self.next_id,
            method,
            params,
        })
    }

    fn start_turn(&mut self, turn: &TurnRequest, out: &mut Outbox) -> Result<(), AgentError> {
        let Some(thread) = self.thread.clone() else {
            self.waiting.push(turn.clone());
            return Ok(());
        };
        for path in &turn.images {
            image_type(path)?;
        }
        let input = turn
            .images
            .iter()
            .map(|path| UserInput::LocalImage { path })
            .chain([UserInput::Text { text: &turn.text }])
            .collect::<Vec<_>>();
        self.running = true;
        // A message sent during a turn steers it instead of starting another.
        if let Some(active) = self.turn.clone() {
            return self.call(
                Call::Other,
                "turn/steer",
                TurnSteer {
                    thread_id: &thread,
                    expected_turn_id: &active,
                    input,
                },
                out,
            );
        }
        let options = &turn.options;
        let policy = Policy::new(options.runtime);
        let effort = options.model.effort.and_then(effort);
        let cwd = self.cwd.clone();
        self.call(
            Call::StartTurn,
            "turn/start",
            TurnStart {
                thread_id: &thread,
                input,
                cwd: &cwd,
                model: &options.model.model,
                summary: "auto",
                approval_policy: policy.approval,
                approvals_reviewer: policy.reviewer,
                sandbox_policy: policy.sandbox,
                effort,
                service_tier: options.model.fast.then_some("fast"),
                collaboration_mode: json!({
                    "mode": match options.interaction {
                        InteractionMode::Default => "default",
                        InteractionMode::Plan => "plan",
                    },
                    "settings": { "model": options.model.model, "reasoning_effort": effort },
                }),
            },
            out,
        )
    }

    fn stop_turn(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        let (Some(thread_id), Some(turn_id)) = (self.thread.clone(), self.turn.clone()) else {
            self.interrupt_when_started = true;
            return Ok(());
        };
        self.interrupt_when_started = false;
        self.call(
            Call::Other,
            "turn/interrupt",
            TurnInterrupt {
                thread_id: &thread_id,
                turn_id: &turn_id,
            },
            out,
        )
    }

    fn begun(&mut self, turn: String, out: &mut Outbox) -> Result<(), AgentError> {
        self.turn = Some(turn);
        if self.interrupt_when_started {
            self.stop_turn(out)?;
        }
        Ok(())
    }

    fn finished(&mut self, outcome: TurnOutcome, out: &mut Outbox) {
        self.turn = None;
        self.interrupt_when_started = false;
        self.edits.clear();
        for request in std::mem::take(&mut self.pending).into_keys() {
            out.event(AgentEvent::RequestWithdrawn(request));
        }
        if std::mem::take(&mut self.running) {
            out.event(AgentEvent::TurnFinished(outcome));
        }
    }

    /// Subagent threads share the connection; only this thread is shown.
    fn ours(&self, thread: Option<&String>) -> bool {
        thread.is_none() || self.thread.is_none() || thread == self.thread.as_ref()
    }

    fn response(
        &mut self,
        id: u64,
        result: Option<&RawValue>,
        error: Option<RpcErrorIn>,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let Some(call) = self.calls.remove(&id) else {
            return Ok(());
        };
        if let Some(error) = error {
            match call {
                // Codex forgets threads whose files were removed. Continue in
                // a new one instead of leaving the conversation stuck.
                Call::OpenThread if self.resume.take().is_some() => {
                    out.event(AgentEvent::Notice {
                        level: NoticeLevel::Warning,
                        text: format!(
                            "Codex could not reopen the earlier session ({}), so this continues in a new one.",
                            error.message
                        ),
                    });
                    return self.open_thread(out);
                }
                Call::Initialize | Call::OpenThread | Call::StartTurn => {
                    self.waiting.clear();
                    self.running = true;
                    self.finished(TurnOutcome::Failed(error.message), out);
                }
                Call::Other => out.event(AgentEvent::Notice {
                    level: NoticeLevel::Error,
                    text: error.message,
                }),
            }
            return Ok(());
        }
        let result = result.map_or("null", RawValue::get);
        match call {
            Call::Initialize => {
                out.line(&Notification {
                    method: "initialized",
                })?;
                self.open_thread(out)?;
            }
            Call::OpenThread => {
                let opened: ThreadOpened = serde_json::from_str(result)?;
                self.thread = Some(opened.thread.id.clone());
                out.event(AgentEvent::SessionStarted {
                    native_id: opened.thread.id,
                });
                for turn in std::mem::take(&mut self.waiting) {
                    self.start_turn(&turn, out)?;
                }
            }
            Call::StartTurn => {
                let opened: TurnOpened = serde_json::from_str(result)?;
                if self.running && self.turn.is_none() {
                    self.begun(opened.turn.id, out)?;
                }
            }
            Call::Other => {}
        }
        Ok(())
    }

    fn open_thread(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        let (cwd, model) = (self.cwd.clone(), self.model.clone());
        match self.resume.clone() {
            Some(thread) => self.call(
                Call::OpenThread,
                "thread/resume",
                ThreadResume {
                    thread_id: &thread,
                    cwd: &cwd,
                    model: &model,
                    exclude_turns: true,
                },
                out,
            ),
            None => self.call(
                Call::OpenThread,
                "thread/start",
                ThreadStart {
                    cwd: &cwd,
                    model: &model,
                },
                out,
            ),
        }
    }

    fn item(&mut self, item: ThreadItem, done: bool, out: &mut Outbox) {
        let mut tool = |id: String, kind, name: String, detail, files, status, output| {
            let id = ItemId::new(id);
            out.event(AgentEvent::ToolStarted(ToolCall {
                id: id.clone(),
                kind,
                name,
                detail,
                files,
                output: String::new(),
                status: ToolStatus::Running,
            }));
            if done {
                out.event(AgentEvent::ToolFinished { id, status, output });
            }
        };
        match item {
            ThreadItem::AgentMessage { id, text } => {
                if done || !text.is_empty() {
                    out.event(AgentEvent::AssistantText {
                        id: ItemId::new(id),
                        text,
                    });
                }
            }
            ThreadItem::Plan { id, text } => {
                if done {
                    out.event(AgentEvent::Plan {
                        id: ItemId::new(id),
                        markdown: text,
                    });
                }
            }
            ThreadItem::Reasoning {
                id,
                summary,
                content,
            } => {
                let parts = if summary.is_empty() { content } else { summary };
                if !parts.is_empty() {
                    out.event(AgentEvent::ReasoningText {
                        id: ItemId::new(id),
                        text: parts.join("\n\n"),
                    });
                }
            }
            ThreadItem::CommandExecution {
                id,
                command,
                command_actions,
                status,
                aggregated_output,
            } => {
                let (kind, detail) = classify(&command, &command_actions);
                tool(
                    id,
                    kind,
                    "Shell".into(),
                    detail,
                    vec![],
                    status.into(),
                    aggregated_output,
                );
            }
            ThreadItem::FileChange {
                id,
                changes,
                status,
            } => {
                let files = changes
                    .iter()
                    .map(|change| change.path.clone())
                    .collect::<Vec<_>>();
                let diff = changes
                    .iter()
                    .map(|change| change.diff.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.edits.insert(id.clone(), files.clone());
                tool(
                    id,
                    ToolKind::Edit,
                    "Edit".into(),
                    files.join(", "),
                    files,
                    status.into(),
                    Some(diff),
                );
            }
            ThreadItem::McpToolCall {
                id,
                server,
                tool: name,
                status,
                error,
            } => tool(
                id,
                ToolKind::Mcp,
                format!("{server}: {name}"),
                String::new(),
                vec![],
                status.into(),
                error.map(|error| error.message),
            ),
            ThreadItem::DynamicToolCall {
                id,
                tool: name,
                status,
            } => tool(
                id,
                ToolKind::Other,
                name,
                String::new(),
                vec![],
                status.into(),
                None,
            ),
            ThreadItem::WebSearch { id, query } => tool(
                id,
                ToolKind::WebSearch,
                "Web search".into(),
                query,
                vec![],
                ToolStatus::Completed,
                None,
            ),
            ThreadItem::ImageView { id, path } => tool(
                id,
                ToolKind::Read,
                "View image".into(),
                path,
                vec![],
                ToolStatus::Completed,
                None,
            ),
            ThreadItem::ContextCompaction {} => {
                if done {
                    out.event(AgentEvent::Notice {
                        level: NoticeLevel::Info,
                        text: "Context compacted".into(),
                    });
                }
            }
            ThreadItem::Other => {}
        }
    }

    fn notified(&mut self, method: &str, params: &str, out: &mut Outbox) -> Result<(), AgentError> {
        match method {
            "turn/started" => {
                let started: TurnOpened = serde_json::from_str(params)?;
                if self.running && self.turn.is_none() {
                    self.begun(started.turn.id, out)?;
                }
            }
            "turn/completed" => {
                let done: TurnDone = serde_json::from_str(params)?;
                if self.ours(done.thread_id.as_ref()) {
                    let outcome = match done.turn.status {
                        TurnStatus::Completed => TurnOutcome::Completed,
                        TurnStatus::Interrupted => TurnOutcome::Interrupted,
                        TurnStatus::Failed | TurnStatus::Other => {
                            TurnOutcome::Failed(done.turn.error.map_or_else(
                                || "Codex stopped because of an error.".into(),
                                |error| error.message,
                            ))
                        }
                    };
                    self.finished(outcome, out);
                }
            }
            "item/started" | "item/completed" => {
                let notice: ItemNotice = serde_json::from_str(params)?;
                if self.ours(notice.thread_id.as_ref()) {
                    self.item(notice.item, method == "item/completed", out);
                }
            }
            "item/agentMessage/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/commandExecution/outputDelta" => {
                let delta: TextDelta = serde_json::from_str(params)?;
                if self.ours(delta.thread_id.as_ref()) {
                    let (id, text) = (ItemId::new(delta.item_id), delta.delta);
                    out.event(match method {
                        "item/agentMessage/delta" => AgentEvent::AssistantDelta { id, text },
                        "item/reasoning/summaryTextDelta" => {
                            AgentEvent::ReasoningDelta { id, text }
                        }
                        _ => AgentEvent::ToolOutput { id, text },
                    });
                }
            }
            "item/reasoning/summaryPartAdded" => {
                let part: PartAdded = serde_json::from_str(params)?;
                if part.summary_index > 0 && self.ours(part.thread_id.as_ref()) {
                    out.event(AgentEvent::ReasoningDelta {
                        id: ItemId::new(part.item_id),
                        text: "\n\n".into(),
                    });
                }
            }
            "turn/plan/updated" => {
                let update: PlanUpdate = serde_json::from_str(params)?;
                out.event(AgentEvent::Todos(
                    update
                        .plan
                        .into_iter()
                        .map(|step| Todo {
                            text: step.step,
                            state: match step.status {
                                PlanStatus::Pending => TodoState::Pending,
                                PlanStatus::InProgress => TodoState::InProgress,
                                PlanStatus::Completed => TodoState::Completed,
                            },
                        })
                        .collect(),
                ));
            }
            "thread/tokenUsage/updated" => {
                let notice: TokenNotice = serde_json::from_str(params)?;
                out.event(AgentEvent::Usage(Usage {
                    context_tokens: notice.token_usage.last.total_tokens,
                    context_window: notice.token_usage.model_context_window,
                }));
            }
            "error" => {
                let notice: ErrorNotice = serde_json::from_str(params)?;
                // A final error is repeated by turn/completed.
                if notice.will_retry {
                    out.event(AgentEvent::Notice {
                        level: NoticeLevel::Warning,
                        text: notice.error.message,
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn asked(
        &mut self,
        id: RpcId,
        method: &str,
        params: &str,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let request = id.request();
        let (approval, pending) = match method {
            "item/commandExecution/requestApproval" => {
                let ask: CommandApproval = serde_json::from_str(params)?;
                (
                    Approval {
                        request: request.clone(),
                        kind: ApprovalKind::Command,
                        detail: ask
                            .command
                            .unwrap_or_else(|| "Network access for a command".into()),
                        reason: ask.reason,
                    },
                    Pending::Change,
                )
            }
            "item/fileChange/requestApproval" => {
                let ask: FileApproval = serde_json::from_str(params)?;
                (
                    Approval {
                        request: request.clone(),
                        kind: ApprovalKind::FileChange,
                        detail: self
                            .edits
                            .get(&ask.item_id)
                            .map(|files| files.join("\n"))
                            .unwrap_or_default(),
                        reason: ask.reason,
                    },
                    Pending::Change,
                )
            }
            "item/permissions/requestApproval" => {
                let ask: PermissionsApproval = serde_json::from_str(params)?;
                (
                    Approval {
                        request: request.clone(),
                        kind: ApprovalKind::Permission,
                        detail: serde_json::to_string_pretty(&ask.permissions)?,
                        reason: ask.reason,
                    },
                    Pending::Permissions(ask.permissions),
                )
            }
            "item/tool/requestUserInput" => {
                let ask: InputRequest = serde_json::from_str(params)?;
                out.event(AgentEvent::QuestionsAsked(UserQuestions {
                    request: request.clone(),
                    questions: ask
                        .questions
                        .into_iter()
                        .map(|question| Question {
                            id: question.id,
                            header: question.header,
                            text: question.question,
                            options: question
                                .options
                                .unwrap_or_default()
                                .into_iter()
                                .map(|option| QuestionOption {
                                    label: option.label,
                                    description: option.description,
                                })
                                .collect(),
                            multiple: false,
                        })
                        .collect(),
                }));
                self.pending.insert(request, (id, Pending::Questions));
                return Ok(());
            }
            _ => {
                return out.line(&Refusal {
                    id: &id,
                    error: RpcErrorOut {
                        code: -32601,
                        message: "Butler does not support this request.",
                    },
                });
            }
        };
        out.event(AgentEvent::ApprovalRequested(approval));
        self.pending.insert(request, (id, pending));
        Ok(())
    }
}

impl Protocol for Codex {
    fn open(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        self.call(
            Call::Initialize,
            "initialize",
            json!({
                "clientInfo": {
                    "name": "butler",
                    "title": "Butler",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": { "experimentalApi": true },
            }),
            out,
        )
    }

    fn send(&mut self, turn: TurnRequest, out: &mut Outbox) -> Result<(), AgentError> {
        self.start_turn(&turn, out)
    }

    fn interrupt(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        if self.waiting.is_empty() {
            return if self.running {
                self.stop_turn(out)
            } else {
                Ok(())
            };
        }
        self.waiting.clear();
        self.running = true;
        self.finished(TurnOutcome::Interrupted, out);
        Ok(())
    }

    fn decide(
        &mut self,
        request: &RequestId,
        decision: Decision,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let Some((id, pending)) = self.pending.remove(request) else {
            return Ok(());
        };
        out.event(AgentEvent::RequestWithdrawn(request.clone()));
        let result = match pending {
            Pending::Change => json!({
                "decision": match decision {
                    Decision::Approve => "accept",
                    Decision::ApproveForSession => "acceptForSession",
                    Decision::Decline => "decline",
                    Decision::Cancel => "cancel",
                }
            }),
            Pending::Permissions(asked) => match decision {
                Decision::Approve => json!({ "permissions": asked, "scope": "turn" }),
                Decision::ApproveForSession => json!({ "permissions": asked, "scope": "session" }),
                Decision::Decline | Decision::Cancel => json!({ "permissions": {} }),
            },
            Pending::Questions => json!({ "answers": {} }),
        };
        out.line(&Response { id: &id, result })
    }

    fn answer(
        &mut self,
        request: &RequestId,
        answers: Answers,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let Some((id, _)) = self.pending.remove(request) else {
            return Ok(());
        };
        out.event(AgentEvent::RequestWithdrawn(request.clone()));
        out.line(&Response {
            id: &id,
            result: InputAnswers {
                answers: answers
                    .into_iter()
                    .map(|(question, answers)| (question, InputAnswer { answers }))
                    .collect(),
            },
        })
    }

    fn receive(&mut self, line: &str, out: &mut Outbox) -> Result<(), AgentError> {
        let message: Envelope = serde_json::from_str(line)?;
        let params = message.params.map_or("null", RawValue::get);
        match (message.id, message.method) {
            (Some(id), Some(method)) => self.asked(id, &method, params, out),
            (None, Some(method)) => self.notified(&method, params, out),
            (Some(RpcId::Number(id)), None) => match u64::try_from(id) {
                Ok(id) => self.response(id, message.result, message.error, out),
                Err(_) => Ok(()),
            },
            _ => Ok(()),
        }
    }
}

struct Policy {
    approval: Value,
    reviewer: &'static str,
    sandbox: Value,
}

impl Policy {
    fn new(mode: RuntimeMode) -> Self {
        let (approval, reviewer, sandbox) = match mode {
            RuntimeMode::ApprovalRequired => (json!("untrusted"), "user", "readOnly"),
            RuntimeMode::AutoAcceptEdits => (json!("on-request"), "user", "workspaceWrite"),
            RuntimeMode::Auto => (json!("on-request"), "auto_review", "workspaceWrite"),
            // `never` would also reject browser and app prompts unseen.
            RuntimeMode::FullAccess => (
                json!({ "granular": {
                    "mcp_elicitations": true,
                    "request_permissions": false,
                    "rules": false,
                    "sandbox_approval": false,
                    "skill_approval": false,
                }}),
                "user",
                "dangerFullAccess",
            ),
        };
        Self {
            approval,
            reviewer,
            sandbox: json!({ "type": sandbox }),
        }
    }
}

fn effort(effort: Effort) -> Option<&'static str> {
    match effort {
        Effort::Ultracode | Effort::Ultrathink => None,
        other => Some(other.id()),
    }
}

/// A command Codex has parsed as only reading or searching is shown as that.
fn classify(command: &str, actions: &[CommandAction]) -> (ToolKind, String) {
    match actions {
        [CommandAction::Read { path: Some(path) }] => (ToolKind::Read, path.clone()),
        [CommandAction::Search { query: Some(query) }] => (ToolKind::CodeSearch, query.clone()),
        [CommandAction::ListFiles { path }] => (
            ToolKind::CodeSearch,
            path.clone().unwrap_or_else(|| command.to_owned()),
        ),
        _ => (ToolKind::Command, unwrap_shell(command).to_owned()),
    }
}

/// Codex reports `/bin/bash -lc '…'`; people recognise the inner command.
fn unwrap_shell(command: &str) -> &str {
    let Some((shell, script)) = command.split_once(" -lc ") else {
        return command;
    };
    if !["bash", "zsh", "sh"]
        .iter()
        .any(|name| shell.rsplit('/').next() == Some(name))
    {
        return command;
    }
    ['\'', '"']
        .iter()
        .find_map(|quote| {
            script
                .strip_prefix(*quote)?
                .strip_suffix(*quote)
                .filter(|inner| !inner.contains(*quote))
        })
        .unwrap_or(script)
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
