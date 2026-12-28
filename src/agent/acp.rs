//! Agent Client Protocol, used for Cursor's `cursor-agent acp`. Message types
//! come from the protocol's own schema crate.

use super::{
    AgentError, AgentEvent, Approval, ApprovalKind, Decision, InteractionMode, ItemId, RequestId,
    RuntimeMode, SessionConfig, Todo, TodoState, ToolCall, ToolKind, ToolStatus, TurnOutcome,
    TurnRequest,
    protocol::{Answers, Outbox, Protocol, image_type},
};
use agent_client_protocol_schema::{ProtocolVersion, v1 as acp};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
};

#[derive(Serialize)]
struct Request<'a, P> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct Notification<'a, P> {
    jsonrpc: &'static str,
    method: &'a str,
    params: P,
}

#[derive(Serialize)]
struct Response<'a, R> {
    jsonrpc: &'static str,
    id: &'a RawValue,
    result: R,
}

#[derive(Serialize)]
struct Refusal<'a> {
    jsonrpc: &'static str,
    id: &'a RawValue,
    error: acp::Error,
}

const JSONRPC: &str = "2.0";

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(default, borrow)]
    id: Option<&'a RawValue>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default, borrow)]
    params: Option<&'a RawValue>,
    #[serde(default, borrow)]
    result: Option<&'a RawValue>,
    #[serde(default)]
    error: Option<Fault>,
}

#[derive(Deserialize)]
struct Fault {
    message: String,
}

#[derive(Clone, Copy)]
enum Call {
    Initialize,
    NewSession,
    LoadSession,
    Prompt,
    Mode,
}

struct Ask {
    id: Box<RawValue>,
    options: Vec<acp::PermissionOption>,
}

pub(super) struct Acp {
    cwd: PathBuf,
    runtime: RuntimeMode,
    interaction: InteractionMode,
    resume: Option<String>,
    can_load: bool,
    next_id: u64,
    calls: HashMap<u64, Call>,
    session: Option<acp::SessionId>,
    waiting: Vec<TurnRequest>,
    pending: HashMap<RequestId, Ask>,
    tools: HashSet<String>,
    running: bool,
    /// Chunks carry no message id, so a new one starts after any other item.
    segment: u64,
    segment_open: Option<bool>,
}

impl Acp {
    pub fn new(config: &SessionConfig) -> Self {
        Self {
            cwd: config.cwd.clone(),
            runtime: config.options.runtime,
            interaction: config.options.interaction,
            resume: config.resume.clone(),
            can_load: false,
            next_id: 0,
            calls: HashMap::new(),
            session: None,
            waiting: Vec::new(),
            pending: HashMap::new(),
            tools: HashSet::new(),
            running: false,
            segment: 0,
            segment_open: None,
        }
    }

    fn call(
        &mut self,
        call: Call,
        method: &str,
        params: impl Serialize,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        self.next_id += 1;
        self.calls.insert(self.next_id, call);
        out.line(&Request {
            jsonrpc: JSONRPC,
            id: self.next_id,
            method,
            params,
        })
    }

    fn open_session(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        let methods = acp::AGENT_METHOD_NAMES;
        match self.resume.clone().filter(|_| self.can_load) {
            Some(id) => {
                let params = acp::LoadSessionRequest::new(id, self.cwd.clone());
                self.call(Call::LoadSession, methods.session_load, params, out)
            }
            None => {
                let params = acp::NewSessionRequest::new(self.cwd.clone());
                self.call(Call::NewSession, methods.session_new, params, out)
            }
        }
    }

    fn opened(&mut self, session: acp::SessionId, out: &mut Outbox) -> Result<(), AgentError> {
        out.event(AgentEvent::SessionStarted {
            native_id: session.to_string(),
        });
        self.session = Some(session.clone());
        if self.interaction == InteractionMode::Plan {
            let params = acp::SetSessionModeRequest::new(session, "plan");
            self.call(
                Call::Mode,
                acp::AGENT_METHOD_NAMES.session_set_mode,
                params,
                out,
            )?;
        }
        for turn in std::mem::take(&mut self.waiting) {
            self.prompt(&turn, out)?;
        }
        Ok(())
    }

    fn prompt(&mut self, turn: &TurnRequest, out: &mut Outbox) -> Result<(), AgentError> {
        let Some(session) = self.session.clone() else {
            self.waiting.push(turn.clone());
            return Ok(());
        };
        let mut content = Vec::new();
        for path in &turn.images {
            let kind = image_type(path)?;
            let data = fs::read(path).map_err(|source| AgentError::Image {
                path: path.clone(),
                source,
            })?;
            content.push(acp::ContentBlock::Image(acp::ImageContent::new(
                STANDARD.encode(data),
                kind,
            )));
        }
        content.push(acp::ContentBlock::Text(acp::TextContent::new(
            turn.text.clone(),
        )));
        self.running = true;
        self.call(
            Call::Prompt,
            acp::AGENT_METHOD_NAMES.session_prompt,
            acp::PromptRequest::new(session, content),
            out,
        )
    }

    fn finished(&mut self, outcome: TurnOutcome, out: &mut Outbox) {
        self.segment_open = None;
        self.tools.clear();
        for request in std::mem::take(&mut self.pending).into_keys() {
            out.event(AgentEvent::RequestWithdrawn(request));
        }
        if std::mem::take(&mut self.running) {
            out.event(AgentEvent::TurnFinished(outcome));
        }
    }

    fn response(
        &mut self,
        id: u64,
        result: Option<&RawValue>,
        error: Option<Fault>,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let Some(call) = self.calls.remove(&id) else {
            return Ok(());
        };
        if let Some(error) = error {
            match call {
                Call::LoadSession => {
                    self.resume = None;
                    return self.open_session(out);
                }
                Call::Mode => {}
                Call::Initialize | Call::NewSession | Call::Prompt => {
                    self.waiting.clear();
                    self.running = true;
                    self.finished(TurnOutcome::Failed(error.message), out);
                }
            }
            return Ok(());
        }
        match call {
            Call::Initialize => {
                let ready: acp::InitializeResponse = body(result)?;
                self.can_load = ready.agent_capabilities.load_session;
                self.open_session(out)
            }
            Call::NewSession => {
                let ready: acp::NewSessionResponse = body(result)?;
                self.opened(ready.session_id, out)
            }
            Call::LoadSession => match self.resume.clone() {
                Some(id) => self.opened(acp::SessionId::new(id), out),
                None => Ok(()),
            },
            Call::Prompt => {
                let done: acp::PromptResponse = body(result)?;
                let outcome = match done.stop_reason {
                    acp::StopReason::EndTurn => TurnOutcome::Completed,
                    acp::StopReason::Cancelled => TurnOutcome::Interrupted,
                    acp::StopReason::MaxTokens => {
                        TurnOutcome::Failed("Cursor reached the model's output limit.".into())
                    }
                    acp::StopReason::MaxTurnRequests => TurnOutcome::Failed(
                        "Cursor reached its limit of steps for one turn.".into(),
                    ),
                    acp::StopReason::Refusal => {
                        TurnOutcome::Failed("The model declined this request.".into())
                    }
                    _ => TurnOutcome::Failed("Cursor stopped for an unknown reason.".into()),
                };
                self.finished(outcome, out);
                Ok(())
            }
            Call::Mode => Ok(()),
        }
    }

    fn chunk(&mut self, thought: bool, chunk: acp::ContentChunk, out: &mut Outbox) {
        let acp::ContentBlock::Text(content) = chunk.content else {
            return;
        };
        if self.segment_open != Some(thought) {
            self.segment += 1;
            self.segment_open = Some(thought);
        }
        let id = ItemId::new(format!("segment-{}", self.segment));
        let text = content.text;
        out.event(if thought {
            AgentEvent::ReasoningDelta { id, text }
        } else {
            AgentEvent::AssistantDelta { id, text }
        });
    }

    fn update(&mut self, update: acp::SessionUpdate, out: &mut Outbox) {
        match update {
            acp::SessionUpdate::AgentMessageChunk(chunk) => self.chunk(false, chunk, out),
            acp::SessionUpdate::AgentThoughtChunk(chunk) => self.chunk(true, chunk, out),
            acp::SessionUpdate::ToolCall(call) => {
                self.segment_open = None;
                self.tools.insert(call.tool_call_id.to_string());
                let id = ItemId::new(call.tool_call_id.to_string());
                out.event(AgentEvent::ToolStarted(tool(
                    id.clone(),
                    call.kind,
                    call.title,
                    &call.content,
                )));
                settle(id, Some(call.status), &call.content, out);
            }
            acp::SessionUpdate::ToolCallUpdate(update) => {
                self.segment_open = None;
                let raw = update.tool_call_id.to_string();
                let id = ItemId::new(raw.clone());
                let content = update.fields.content.unwrap_or_default();
                if let Some(title) = update.fields.title
                    && self.tools.insert(raw)
                {
                    let kind = update.fields.kind.unwrap_or_default();
                    out.event(AgentEvent::ToolStarted(tool(
                        id.clone(),
                        kind,
                        title,
                        &content,
                    )));
                }
                settle(id, update.fields.status, &content, out);
            }
            acp::SessionUpdate::Plan(plan) => out.event(AgentEvent::Todos(
                plan.entries
                    .into_iter()
                    .map(|entry| Todo {
                        text: entry.content,
                        state: match entry.status {
                            acp::PlanEntryStatus::InProgress => TodoState::InProgress,
                            acp::PlanEntryStatus::Completed => TodoState::Completed,
                            _ => TodoState::Pending,
                        },
                    })
                    .collect(),
            )),
            _ => {}
        }
    }

    fn permission(
        &mut self,
        id: &RawValue,
        ask: acp::RequestPermissionRequest,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let kind = ask.tool_call.fields.kind.unwrap_or_default();
        let request = RequestId::new(id.get());
        let ask_kind = match tool_kind(kind) {
            ToolKind::Command => ApprovalKind::Command,
            ToolKind::Edit => ApprovalKind::FileChange,
            ToolKind::Read | ToolKind::CodeSearch => ApprovalKind::FileRead,
            _ => ApprovalKind::Permission,
        };
        let pending = Ask {
            id: id.to_owned(),
            options: ask.options,
        };
        // Cursor always asks; the thread's access mode answers what it covers.
        let allowed = match self.runtime {
            RuntimeMode::FullAccess => true,
            RuntimeMode::AutoAcceptEdits => ask_kind == ApprovalKind::FileChange,
            RuntimeMode::Auto | RuntimeMode::ApprovalRequired => false,
        };
        if allowed {
            return Self::choose(&pending, Decision::Approve, out);
        }
        out.event(AgentEvent::ApprovalRequested(Approval {
            request: request.clone(),
            kind: ask_kind,
            detail: ask.tool_call.fields.title.unwrap_or_default(),
            reason: None,
        }));
        self.pending.insert(request, pending);
        Ok(())
    }

    fn choose(ask: &Ask, decision: Decision, out: &mut Outbox) -> Result<(), AgentError> {
        use acp::PermissionOptionKind as Kind;
        let order: &[Kind] = match decision {
            Decision::Approve => &[Kind::AllowOnce, Kind::AllowAlways],
            Decision::ApproveForSession => &[Kind::AllowAlways, Kind::AllowOnce],
            Decision::Decline => &[Kind::RejectOnce, Kind::RejectAlways],
            Decision::Cancel => &[],
        };
        let option = order
            .iter()
            .find_map(|kind| ask.options.iter().find(|option| &option.kind == kind));
        let outcome = option.map_or(acp::RequestPermissionOutcome::Cancelled, |option| {
            acp::RequestPermissionOutcome::Selected(acp::SelectedPermissionOutcome::new(
                option.option_id.clone(),
            ))
        });
        out.line(&Response {
            jsonrpc: JSONRPC,
            id: &ask.id,
            result: acp::RequestPermissionResponse::new(outcome),
        })
    }
}

impl Protocol for Acp {
    fn open(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        self.call(
            Call::Initialize,
            acp::AGENT_METHOD_NAMES.initialize,
            acp::InitializeRequest::new(ProtocolVersion::V1).client_info(
                acp::Implementation::new("butler", env!("CARGO_PKG_VERSION"))
                    .title("Butler".to_owned()),
            ),
            out,
        )
    }

    fn send(&mut self, turn: TurnRequest, out: &mut Outbox) -> Result<(), AgentError> {
        self.prompt(&turn, out)
    }

    fn interrupt(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        if !self.waiting.is_empty() {
            self.waiting.clear();
            self.running = true;
            self.finished(TurnOutcome::Interrupted, out);
            return Ok(());
        }
        let Some(session) = self.session.clone().filter(|_| self.running) else {
            return Ok(());
        };
        // The protocol requires open permission requests to be cancelled too.
        for (request, ask) in std::mem::take(&mut self.pending) {
            out.event(AgentEvent::RequestWithdrawn(request));
            Self::choose(&ask, Decision::Cancel, out)?;
        }
        out.line(&Notification {
            jsonrpc: JSONRPC,
            method: acp::AGENT_METHOD_NAMES.session_cancel,
            params: acp::CancelNotification::new(session),
        })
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
        out.event(AgentEvent::RequestWithdrawn(request.clone()));
        Self::choose(&ask, decision, out)
    }

    fn answer(&mut self, _: &RequestId, _: Answers, _: &mut Outbox) -> Result<(), AgentError> {
        Ok(())
    }

    fn receive(&mut self, line: &str, out: &mut Outbox) -> Result<(), AgentError> {
        let message: Envelope = serde_json::from_str(line)?;
        match (message.id, message.method.as_deref()) {
            (Some(id), Some(method))
                if method == acp::CLIENT_METHOD_NAMES.session_request_permission =>
            {
                self.permission(id, body(message.params)?, out)
            }
            (Some(id), Some(_)) => out.line(&Refusal {
                jsonrpc: JSONRPC,
                id,
                error: acp::Error::method_not_found(),
            }),
            (None, Some(method)) if method == acp::CLIENT_METHOD_NAMES.session_update => {
                // Loading a session replays its history, which is already saved.
                if self.session.is_some() {
                    let notice: acp::SessionNotification = body(message.params)?;
                    self.update(notice.update, out);
                }
                Ok(())
            }
            (Some(id), None) => match id.get().parse() {
                Ok(id) => self.response(id, message.result, message.error, out),
                Err(_) => Ok(()),
            },
            _ => Ok(()),
        }
    }
}

fn body<T: DeserializeOwned>(value: Option<&RawValue>) -> Result<T, AgentError> {
    Ok(serde_json::from_str(value.map_or("null", RawValue::get))?)
}

fn tool_kind(kind: acp::ToolKind) -> ToolKind {
    match kind {
        acp::ToolKind::Read => ToolKind::Read,
        acp::ToolKind::Edit | acp::ToolKind::Delete | acp::ToolKind::Move => ToolKind::Edit,
        acp::ToolKind::Search => ToolKind::CodeSearch,
        acp::ToolKind::Execute => ToolKind::Command,
        acp::ToolKind::Fetch => ToolKind::WebSearch,
        _ => ToolKind::Other,
    }
}

fn tool(
    id: ItemId,
    kind: acp::ToolKind,
    title: String,
    content: &[acp::ToolCallContent],
) -> ToolCall {
    ToolCall {
        id,
        kind: tool_kind(kind),
        detail: title.trim_matches('`').to_owned(),
        name: title,
        files: content
            .iter()
            .filter_map(|content| match content {
                acp::ToolCallContent::Diff(diff) => Some(diff.path.display().to_string()),
                _ => None,
            })
            .collect(),
        output: String::new(),
        status: ToolStatus::Running,
    }
}

fn settle(
    id: ItemId,
    status: Option<acp::ToolCallStatus>,
    content: &[acp::ToolCallContent],
    out: &mut Outbox,
) {
    let status = match status {
        Some(acp::ToolCallStatus::Completed) => ToolStatus::Completed,
        Some(acp::ToolCallStatus::Failed) => ToolStatus::Failed,
        _ => return,
    };
    let text = content
        .iter()
        .filter_map(|content| match content {
            acp::ToolCallContent::Content(content) => match &content.content {
                acp::ContentBlock::Text(text) => Some(text.text.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.event(AgentEvent::ToolFinished {
        id,
        status,
        output: (!text.is_empty()).then_some(text),
    });
}

#[cfg(test)]
#[path = "acp_tests.rs"]
mod tests;
