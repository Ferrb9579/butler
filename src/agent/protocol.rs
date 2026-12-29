//! The part every provider shares: a pure state machine that turns lines from
//! the agent into events, and user actions into lines for the agent.

use super::{AgentError, AgentEvent, Decision, RequestId, TurnRequest};
use serde::Serialize;
use std::{collections::BTreeMap, time::Duration};

/// Lines for the agent's stdin and events for the app, in order.
#[derive(Debug, Default)]
pub(crate) struct Outbox {
    pub lines: Vec<String>,
    pub events: Vec<AgentEvent>,
}

impl Outbox {
    pub fn line(&mut self, message: &impl Serialize) -> Result<(), AgentError> {
        self.lines.push(serde_json::to_string(message)?);
        Ok(())
    }

    pub fn event(&mut self, event: AgentEvent) {
        self.events.push(event);
    }
}

pub(crate) type Answers = BTreeMap<String, Vec<String>>;

pub(crate) trait Protocol: Send {
    /// Messages that open the connection, before the first turn.
    fn open(&mut self, out: &mut Outbox) -> Result<(), AgentError>;
    fn send(&mut self, turn: TurnRequest, out: &mut Outbox) -> Result<(), AgentError>;
    fn interrupt(&mut self, out: &mut Outbox) -> Result<(), AgentError>;
    fn decide(
        &mut self,
        request: &RequestId,
        decision: Decision,
        out: &mut Outbox,
    ) -> Result<(), AgentError>;
    fn answer(
        &mut self,
        request: &RequestId,
        answers: Answers,
        out: &mut Outbox,
    ) -> Result<(), AgentError>;
    fn receive(&mut self, line: &str, out: &mut Outbox) -> Result<(), AgentError>;

    /// How long a silence counts as an answer, while one is waited for.
    fn quiet_limit(&self) -> Option<Duration> {
        None
    }

    fn went_quiet(&mut self, _: &mut Outbox) -> Result<(), AgentError> {
        Ok(())
    }
}

/// Both providers take only these still formats.
pub(crate) fn image_type(path: &std::path::Path) -> Result<&'static str, AgentError> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("png") => Ok("image/png"),
        Some("jpg" | "jpeg") => Ok("image/jpeg"),
        Some("gif") => Ok("image/gif"),
        Some("webp") => Ok("image/webp"),
        _ => Err(AgentError::ImageFormat(path.to_owned())),
    }
}
