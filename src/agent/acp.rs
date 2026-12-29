//! Agent Client Protocol, spoken by Cursor, Grok, OpenCode and Kiro. Message
//! types come from the protocol's own schema crate. What Grok and Kiro need
//! beyond it follows T3's provider-grok and provider-kiro acpSupport.ts.

use super::{
    AgentError, AgentEvent, Approval, ApprovalKind, Decision, InteractionMode, ItemId, RequestId,
    RuntimeMode, SessionConfig, Todo, TodoState, ToolCall, ToolKind, ToolStatus, TurnOutcome,
    TurnRequest,
    catalog::{self, ExtraModel},
    protocol::{Answers, Outbox, Protocol, image_type},
};
use crate::profile::Provider;
use agent_client_protocol_schema::{ProtocolVersion, v1 as acp};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    time::Duration,
};

/// Grok can leave the answer to a load out once it has replayed the thread.
const REPLAY_QUIET: Duration = Duration::from_secs(2);
const PLAN: &str = "plan";
const GROK_KEY: &str = "XAI_API_KEY";
/// Grok's other lasting choices are kept for the project, not the thread.
const GROK_EDITS_THIS_SESSION: &str = "allow-edits-session";

/// What starts the program as an agent.
pub(super) fn arguments(provider: Provider, runtime: RuntimeMode) -> &'static [&'static str] {
    match (provider, runtime) {
        // Its own settings must not decide what a thread may do.
        (Provider::Grok, RuntimeMode::FullAccess) => &["agent", "--always-approve", "stdio"],
        (Provider::Grok, RuntimeMode::Auto) => &["--permission-mode", "auto", "agent", "stdio"],
        (Provider::Grok, _) => &["--permission-mode", "default", "agent", "stdio"],
        (Provider::Kiro, _) => &["acp", "--agent-engine=v3", "--auth-method=cli"],
        _ => &["acp"],
    }
}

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
    SignIn,
    /// Turns wait until these are answered.
    Setting,
}

struct Ask {
    id: Box<RawValue>,
    options: Vec<acp::PermissionOption>,
}

/// The part of the answer to a new or loaded session that Butler uses.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opened {
    #[serde(default)]
    session_id: Option<acp::SessionId>,
    #[serde(default)]
    config_options: Option<Vec<acp::SessionConfigOption>>,
    #[serde(default)]
    modes: Option<acp::SessionModeState>,
    /// Grok still answers with this older form.
    #[serde(default)]
    models: Option<OlderModels>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OlderModels {
    current_model_id: String,
    available_models: Vec<OlderModel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OlderModel {
    model_id: String,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetModel<'a> {
    session_id: &'a acp::SessionId,
    model_id: &'a str,
}

/// Grok says that a turn ended in a message of its own, and its answer to the
/// prompt can come late or not at all.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrokEnd {
    #[serde(default, alias = "prompt_id")]
    prompt_id: Option<String>,
    #[serde(default, alias = "stop_reason")]
    stop_reason: Option<String>,
}

#[derive(Deserialize)]
struct GrokUpdate {
    update: GrokStep,
}

#[derive(Deserialize)]
struct GrokStep {
    #[serde(rename = "sessionUpdate")]
    kind: String,
    #[serde(flatten)]
    end: GrokEnd,
}

/// The choices of an option, its groups taken apart.
fn choices(select: &acp::SessionConfigSelect) -> Vec<&acp::SessionConfigSelectOption> {
    match &select.options {
        acp::SessionConfigSelectOptions::Ungrouped(options) => options.iter().collect(),
        acp::SessionConfigSelectOptions::Grouped(groups) => {
            groups.iter().flat_map(|group| &group.options).collect()
        }
        _ => Vec::new(),
    }
}

pub(super) struct Acp {
    provider: Provider,
    /// The model to use, unless the agent's own setting is to stay.
    model: Option<String>,
    settings: usize,
    /// Marks the open prompt, for Grok.
    prompt_id: String,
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
        let choice = &config.options.model;
        let usual = catalog::MODELS
            .iter()
            .any(|model| model.provider == choice.provider && model.id == choice.model);
        Self {
            provider: choice.provider,
            model: (!usual).then(|| choice.model.clone()),
            settings: 0,
            prompt_id: String::new(),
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

    fn opened(
        &mut self,
        session: acp::SessionId,
        ready: Opened,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        out.event(AgentEvent::SessionStarted {
            native_id: session.to_string(),
        });
        self.session = Some(session.clone());
        if self.interaction == InteractionMode::Plan {
            self.plan(&session, &ready, out)?;
        }
        self.settle_options(&session, &ready, out)?;
        self.start_waiting(out)
    }

    /// OpenCode has its modes among the options, and Cursor names none.
    fn plan(
        &mut self,
        session: &acp::SessionId,
        ready: &Opened,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let methods = acp::AGENT_METHOD_NAMES;
        let mut options = ready.config_options.iter().flatten();
        let mode = options.find(|option| {
            option.category == Some(acp::SessionConfigOptionCategory::Mode)
                && matches!(&option.kind, acp::SessionConfigKind::Select(select)
                    if choices(select).iter().any(|choice| choice.value.to_string() == PLAN))
        });
        if let Some(option) = mode {
            let value = acp::SessionConfigValueId::new(PLAN);
            let id = option.id.clone();
            let params = acp::SetSessionConfigOptionRequest::new(session.clone(), id, value);
            self.settings += 1;
            return self.call(
                Call::Setting,
                methods.session_set_config_option,
                params,
                out,
            );
        }
        let modes = ready.modes.iter().flat_map(|modes| &modes.available_modes);
        let named = modes.into_iter().any(|mode| mode.id.to_string() == PLAN);
        if named || self.provider == Provider::Cursor {
            let params = acp::SetSessionModeRequest::new(session.clone(), PLAN);
            self.call(Call::Mode, methods.session_set_mode, params, out)?;
        }
        Ok(())
    }

    /// Tells which models there are, then sets the thread's choices.
    fn settle_options(
        &mut self,
        session: &acp::SessionId,
        ready: &Opened,
        out: &mut Outbox,
    ) -> Result<(), AgentError> {
        let options = ready.config_options.as_deref().unwrap_or_default();
        let select = |option: &'_ acp::SessionConfigOption| match &option.kind {
            acp::SessionConfigKind::Select(select) => Some(select.clone()),
            _ => None,
        };
        let model = options.iter().find_map(|option| {
            let is = option.category == Some(acp::SessionConfigOptionCategory::Model)
                || option.category.is_none() && option.id.to_string() == "model";
            Some((option.id.clone(), select(option).filter(|_| is)?))
        });
        let mut named = Vec::new();
        if let Some((_, select)) = &model {
            named.extend(
                choices(select)
                    .into_iter()
                    .map(|choice| (choice.value.to_string(), choice.name.clone())),
            );
        } else if let Some(models) = &ready.models {
            let models = models.available_models.iter();
            named.extend(models.map(|model| (model.model_id.clone(), model.name.clone())));
        }
        if !named.is_empty() {
            let offered = named.into_iter().map(|(id, name)| ExtraModel {
                provider: self.provider,
                id,
                name,
                efforts: Vec::new(),
                fast: false,
            });
            out.event(AgentEvent::Models(offered.collect()));
        }
        let set = acp::AGENT_METHOD_NAMES.session_set_config_option;
        if let Some(wanted) = self.model.clone() {
            let current = match (&model, &ready.models) {
                (Some((_, select)), _) => Some(select.current_value.to_string()),
                (None, Some(models)) => Some(models.current_model_id.clone()),
                (None, None) => None,
            };
            if current.as_ref() != Some(&wanted) {
                self.settings += 1;
                if let Some((id, _)) = model {
                    let value = acp::SessionConfigValueId::new(wanted);
                    let params =
                        acp::SetSessionConfigOptionRequest::new(session.clone(), id, value);
                    self.call(Call::Setting, set, params, out)?;
                } else {
                    let params = SetModel {
                        session_id: session,
                        model_id: &wanted,
                    };
                    self.call(Call::Setting, "session/set_model", params, out)?;
                }
            }
        }
        // Kiro starts out changing things without asking.
        let autopilot = options
            .iter()
            .find(|option| self.provider == Provider::Kiro && option.id.to_string() == "autopilot");
        if let Some(option) = autopilot {
            let on = self.runtime == RuntimeMode::FullAccess;
            let value = match &option.kind {
                acp::SessionConfigKind::Boolean(_) => {
                    acp::SessionConfigOptionValue::Boolean { value: on }
                }
                _ => acp::SessionConfigOptionValue::ValueId {
                    value: acp::SessionConfigValueId::new(if on { "on" } else { "off" }),
                },
            };
            let id = option.id.clone();
            let params = acp::SetSessionConfigOptionRequest::new(session.clone(), id, value);
            self.settings += 1;
            self.call(Call::Setting, set, params, out)?;
        }
        Ok(())
    }

    fn start_waiting(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        if self.settings > 0 {
            return Ok(());
        }
        for turn in std::mem::take(&mut self.waiting) {
            self.prompt(&turn, out)?;
        }
        Ok(())
    }

    fn end(&mut self, reason: acp::StopReason, out: &mut Outbox) {
        let name = self.provider.label();
        let outcome = match reason {
            acp::StopReason::EndTurn => TurnOutcome::Completed,
            acp::StopReason::Cancelled => TurnOutcome::Interrupted,
            acp::StopReason::MaxTokens => {
                TurnOutcome::Failed(format!("{name} reached the model's output limit."))
            }
            acp::StopReason::MaxTurnRequests => {
                TurnOutcome::Failed(format!("{name} reached its limit of steps for one turn."))
            }
            acp::StopReason::Refusal => {
                TurnOutcome::Failed("The model declined this request.".into())
            }
            _ => TurnOutcome::Failed(format!("{name} stopped for an unknown reason.")),
        };
        self.finished(outcome, out);
    }

    /// Ends the turn if this is about the open prompt. Its late answer then
    /// finds no call.
    fn grok_ended(&mut self, end: GrokEnd, out: &mut Outbox) {
        if !self.running || end.prompt_id.as_deref() != Some(&self.prompt_id) {
            return;
        }
        self.calls.retain(|_, call| !matches!(call, Call::Prompt));
        let reason = end.stop_reason.unwrap_or_else(|| "end_turn".into());
        let reason = serde_json::from_value(reason.into()).unwrap_or(acp::StopReason::EndTurn);
        self.end(reason, out);
    }

    fn prompt(&mut self, turn: &TurnRequest, out: &mut Outbox) -> Result<(), AgentError> {
        let Some(session) = self.session.clone().filter(|_| self.settings == 0) else {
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
        let mut params = acp::PromptRequest::new(session, content);
        if self.provider == Provider::Grok {
            self.prompt_id = format!("butler-{}", uuid::Uuid::new_v4());
            params = params.meta(meta("promptId", &self.prompt_id));
        }
        self.call(
            Call::Prompt,
            acp::AGENT_METHOD_NAMES.session_prompt,
            params,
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
                Call::Initialize
                | Call::NewSession
                | Call::Prompt
                | Call::SignIn
                | Call::Setting => {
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
                if self.provider != Provider::Grok {
                    return self.open_session(out);
                }
                let key = std::env::var_os(GROK_KEY).is_some_and(|key| !key.is_empty());
                let method = if key { "xai.api_key" } else { "cached_token" };
                let params = acp::AuthenticateRequest::new(method);
                self.call(
                    Call::SignIn,
                    acp::AGENT_METHOD_NAMES.authenticate,
                    params,
                    out,
                )
            }
            Call::SignIn => self.open_session(out),
            Call::NewSession => {
                let mut ready: Opened = body(result)?;
                match ready.session_id.take() {
                    Some(id) => self.opened(id, ready, out),
                    None => {
                        let nothing = "The agent opened no session.".into();
                        self.running = true;
                        self.finished(TurnOutcome::Failed(nothing), out);
                        Ok(())
                    }
                }
            }
            Call::LoadSession => self.loaded(body(result).unwrap_or_default(), out),
            Call::Prompt => {
                let done: acp::PromptResponse = body(result)?;
                self.end(done.stop_reason, out);
                Ok(())
            }
            Call::Mode => Ok(()),
            Call::Setting => {
                self.settings = self.settings.saturating_sub(1);
                self.start_waiting(out)
            }
        }
    }

    fn loaded(&mut self, ready: Opened, out: &mut Outbox) -> Result<(), AgentError> {
        match self.resume.clone() {
            Some(id) => self.opened(acp::SessionId::new(id), ready, out),
            None => Ok(()),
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
        // These agents ask; the thread's access mode answers what it covers.
        let allowed = match self.runtime {
            RuntimeMode::FullAccess => true,
            RuntimeMode::AutoAcceptEdits => ask_kind == ApprovalKind::FileChange,
            RuntimeMode::Auto | RuntimeMode::ApprovalRequired => false,
        };
        if allowed && self.pick(&pending, Decision::Approve).is_some() {
            return self.choose(&pending, Decision::Approve, out);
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

    /// The option that means this and lasts no longer than it says.
    fn pick(&self, ask: &Ask, decision: Decision) -> Option<acp::PermissionOptionId> {
        use acp::PermissionOptionKind as Kind;
        // A lasting yes is kept for the whole project there.
        let lasting = !matches!(self.provider, Provider::Grok | Provider::Kiro);
        let order: &[Kind] = match decision {
            Decision::Approve if lasting => &[Kind::AllowOnce, Kind::AllowAlways],
            Decision::ApproveForSession if lasting => &[Kind::AllowAlways, Kind::AllowOnce],
            Decision::Approve | Decision::ApproveForSession => &[Kind::AllowOnce],
            Decision::Decline => &[Kind::RejectOnce, Kind::RejectAlways],
            Decision::Cancel => &[],
        };
        let edits = ask.options.iter().find(|option| {
            decision == Decision::ApproveForSession
                && option.option_id.to_string() == GROK_EDITS_THIS_SESSION
        });
        edits
            .or_else(|| {
                order
                    .iter()
                    .find_map(|kind| ask.options.iter().find(|option| &option.kind == kind))
            })
            .map(|option| option.option_id.clone())
    }

    fn choose(&self, ask: &Ask, decision: Decision, out: &mut Outbox) -> Result<(), AgentError> {
        let option = self.pick(ask, decision);
        let outcome = option.map_or(acp::RequestPermissionOutcome::Cancelled, |option| {
            acp::RequestPermissionOutcome::Selected(acp::SelectedPermissionOutcome::new(option))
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
        let mut params = acp::InitializeRequest::new(ProtocolVersion::V1).client_info(
            acp::Implementation::new("butler", env!("CARGO_PKG_VERSION"))
                .title("Butler".to_owned()),
        );
        if self.provider == Provider::Grok {
            // Without it, what Grok would ask about is refused in silence.
            params = params.meta(meta("clientType", "extension"));
        }
        self.call(
            Call::Initialize,
            acp::AGENT_METHOD_NAMES.initialize,
            params,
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
            self.choose(&ask, Decision::Cancel, out)?;
        }
        let mut params = acp::CancelNotification::new(session);
        if self.provider == Provider::Grok {
            params = params.meta(meta("cancelTrigger", "ctrl_c"));
        }
        out.line(&Notification {
            jsonrpc: JSONRPC,
            method: acp::AGENT_METHOD_NAMES.session_cancel,
            params,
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
        self.choose(&ask, decision, out)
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
            (None, Some(method)) if self.provider == Provider::Grok => {
                match method.trim_start_matches('_') {
                    "x.ai/session/prompt_complete" => {
                        self.grok_ended(body(message.params)?, out);
                    }
                    "x.ai/session_notification" | "x.ai/session/update" => {
                        let step = body::<GrokUpdate>(message.params)?.update;
                        if step.kind == "turn_completed" {
                            self.grok_ended(step.end, out);
                        }
                    }
                    _ => {}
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

    fn quiet_limit(&self) -> Option<Duration> {
        let loading = || {
            self.calls
                .values()
                .any(|call| matches!(call, Call::LoadSession))
        };
        (self.provider == Provider::Grok && loading()).then_some(REPLAY_QUIET)
    }

    fn went_quiet(&mut self, out: &mut Outbox) -> Result<(), AgentError> {
        self.calls
            .retain(|_, call| !matches!(call, Call::LoadSession));
        self.loaded(Opened::default(), out)
    }
}

fn meta(name: &str, value: &str) -> acp::Meta {
    acp::Meta::from_iter([(name.to_owned(), value.into())])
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
