use super::*;
use crate::agent::{Item, ModelChoice, Turn, TurnOptions, TurnState};
use crate::profile::Provider;
use serde_json::{Value, json};

fn agent(runtime: RuntimeMode, resume: Option<&str>) -> Acp {
    Acp::new(&SessionConfig {
        thread: None,
        cwd: "/work".into(),
        resume: resume.map(str::to_owned),
        options: options(runtime),
        program: None,
    })
}

fn options(runtime: RuntimeMode) -> TurnOptions {
    TurnOptions {
        model: ModelChoice {
            provider: Provider::Cursor,
            model: "auto".into(),
            effort: None,
            fast: false,
            account: None,
        },
        runtime,
        interaction: InteractionMode::Default,
    }
}

fn feed(agent: &mut Acp, messages: &[Value]) -> Outbox {
    let mut out = Outbox::default();
    for message in messages {
        agent.receive(&message.to_string(), &mut out).unwrap();
    }
    out
}

fn sent(out: &Outbox) -> Vec<Value> {
    out.lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn update(update: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s", "update": update } })
}

fn start(agent: &mut Acp) {
    let mut out = Outbox::default();
    agent.open(&mut out).unwrap();
    assert_eq!(sent(&out)[0]["params"]["protocolVersion"], 1);
    agent
        .send(
            TurnRequest {
                text: "Hi".into(),
                images: vec![],
                options: options(RuntimeMode::ApprovalRequired),
            },
            &mut out,
        )
        .unwrap();
    let ready = json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true } } });
    feed(agent, &[ready]);
}

#[test]
fn a_prompt_streams_thoughts_tools_and_text_then_ends() {
    let mut agent = agent(RuntimeMode::ApprovalRequired, None);
    start(&mut agent);
    let out = feed(
        &mut agent,
        &[json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s" } })],
    );
    let prompt = &sent(&out)[0];
    assert_eq!(prompt["method"], "session/prompt");
    assert_eq!(prompt["params"]["prompt"][0]["text"], "Hi");
    let text = |kind: &str, text: &str| {
        update(json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } }))
    };
    let out = feed(
        &mut agent,
        &[
            text("agent_thought_chunk", "Hmm"),
            text("agent_message_chunk", "Look"),
            text("agent_message_chunk", "ing"),
            update(
                json!({ "sessionUpdate": "tool_call", "toolCallId": "t", "title": "`ls`", "kind": "execute", "status": "pending" }),
            ),
            update(
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "completed", "content": [{ "type": "content", "content": { "type": "text", "text": "src" } }] }),
            ),
            text("agent_message_chunk", "Done"),
            json!({ "jsonrpc": "2.0", "id": 3, "result": { "stopReason": "end_turn" } }),
        ],
    );
    let mut turn = Turn::started(0);
    for event in &out.events {
        turn.apply(event, 1);
    }
    assert_eq!(turn.state, TurnState::Completed);
    assert_eq!(turn.items.len(), 4, "{:?}", turn.items);
    assert!(matches!(&turn.items[1], Item::Assistant { text, .. } if text == "Looking"));
    assert!(
        matches!(&turn.items[2], Item::Tool(call) if call.detail == "ls" && call.output == "src")
    );
    assert_eq!(turn.answer(), "Done");
}

#[test]
fn permissions_follow_the_access_mode_and_stop_cancels_open_ones() {
    let ask = |kind: &str| {
        json!({ "jsonrpc": "2.0", "id": 9, "method": "session/request_permission", "params": {
            "sessionId": "s", "toolCall": { "toolCallId": "t", "title": "Run ls", "kind": kind },
            "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "always", "name": "Always", "kind": "allow_always" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" }
            ]
        }})
    };
    let mut full = agent(RuntimeMode::FullAccess, None);
    let out = feed(&mut full, &[ask("execute")]);
    assert_eq!(sent(&out)[0]["result"]["outcome"]["optionId"], "yes");
    let mut edits = agent(RuntimeMode::AutoAcceptEdits, None);
    assert_eq!(feed(&mut edits, &[ask("edit")]).lines.len(), 1);
    let out = feed(&mut edits, &[ask("execute")]);
    let AgentEvent::ApprovalRequested(approval) = &out.events[0] else {
        panic!("{:?}", out.events)
    };
    assert_eq!(approval.kind, ApprovalKind::Command);
    edits.session = Some(acp::SessionId::new("s"));
    edits.running = true;
    let mut out = Outbox::default();
    edits.interrupt(&mut out).unwrap();
    let messages = sent(&out);
    assert_eq!(messages[0]["result"]["outcome"]["outcome"], "cancelled");
    assert_eq!(messages[1]["method"], "session/cancel");
}

#[test]
fn resuming_loads_the_session_without_repeating_its_history() {
    let mut agent = agent(RuntimeMode::ApprovalRequired, Some("old"));
    start(&mut agent);
    let out = feed(
        &mut agent,
        &[
            update(
                json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "earlier" } }),
            ),
            json!({ "jsonrpc": "2.0", "id": 2, "result": {} }),
        ],
    );
    assert_eq!(
        out.events,
        [AgentEvent::SessionStarted {
            native_id: "old".into()
        }]
    );
    assert_eq!(sent(&out)[0]["params"]["sessionId"], "old");
}
