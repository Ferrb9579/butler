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

fn other(provider: Provider, model: &str, runtime: RuntimeMode, resume: Option<&str>) -> Acp {
    let mut options = options(runtime);
    options.model.provider = provider;
    options.model.model = model.into();
    Acp::new(&SessionConfig {
        thread: None,
        cwd: "/work".into(),
        resume: resume.map(str::to_owned),
        options,
        program: None,
    })
}

fn answer(id: u64, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

#[test]
fn the_model_and_kiros_autopilot_are_set_before_the_first_message() {
    let mut agent = other(Provider::Kiro, "fast", RuntimeMode::ApprovalRequired, None);
    start(&mut agent);
    let out = feed(
        &mut agent,
        &[answer(
            2,
            json!({ "sessionId": "s", "configOptions": [
                { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "slow",
                  "options": [{ "group": "all", "name": "All", "options": [
                      { "value": "slow", "name": "Slow" }, { "value": "fast", "name": "Fast" }] }] },
                { "id": "autopilot", "name": "Autopilot", "type": "select", "currentValue": "on",
                  "options": [{ "value": "on", "name": "On" }, { "value": "off", "name": "Off" }] },
            ] }),
        )],
    );
    let Some(AgentEvent::Models(models)) = out.events.get(1) else {
        panic!("{:?}", out.events);
    };
    let names = models
        .iter()
        .map(|model| (model.id.as_str(), model.name.as_str()));
    assert_eq!(
        names.collect::<Vec<_>>(),
        [("slow", "Slow"), ("fast", "Fast")]
    );
    let lines = sent(&out);
    let set = lines
        .iter()
        .map(|line| {
            assert_eq!(line["method"], "session/set_config_option");
            (
                line["params"]["configId"].as_str().unwrap(),
                line["params"]["value"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(set, [("model", "fast"), ("autopilot", "off")]);

    let nothing = json!({ "configOptions": [] });
    assert!(
        feed(&mut agent, &[answer(3, nothing.clone())])
            .lines
            .is_empty()
    );
    let out = feed(&mut agent, &[answer(4, nothing)]);
    assert_eq!(sent(&out)[0]["method"], "session/prompt");

    // Its lasting yes would hold for the whole workspace.
    let ask = json!({ "jsonrpc": "2.0", "id": 90, "method": "session/request_permission", "params": {
        "sessionId": "s", "toolCall": { "toolCallId": "t", "title": "rm x", "kind": "execute" },
        "options": [{ "optionId": "always", "name": "Always", "kind": "allow_always" }, { "optionId": "once", "name": "Once", "kind": "allow_once" }] } });
    feed(&mut agent, &[ask]);
    let mut out = Outbox::default();
    agent
        .decide(&RequestId::new("90"), Decision::ApproveForSession, &mut out)
        .unwrap();
    assert_eq!(sent(&out)[0]["result"]["outcome"]["optionId"], "once");
}

#[test]
fn a_model_that_cannot_be_set_ends_the_turn_and_says_so() {
    let mut agent = other(Provider::OpenCode, "gone", RuntimeMode::FullAccess, None);
    start(&mut agent);
    let models = json!({ "sessionId": "s", "models": { "currentModelId": "a", "availableModels": [{ "modelId": "a", "name": "A" }] } });
    let out = feed(&mut agent, &[answer(2, models)]);
    assert_eq!(sent(&out)[0]["method"], "session/set_model");
    assert_eq!(sent(&out)[0]["params"]["modelId"], "gone");
    let no =
        json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": 1, "message": "No such model" } });
    let out = feed(&mut agent, &[no]);
    let failed = AgentEvent::TurnFinished(TurnOutcome::Failed("No such model".into()));
    assert_eq!((out.events, out.lines.len()), (vec![failed], 0));
}

#[test]
fn grok_signs_in_resumes_after_a_silence_and_ends_a_turn_in_its_own_way() {
    let full = arguments(Provider::Grok, RuntimeMode::FullAccess);
    assert_eq!(full, ["agent", "--always-approve", "stdio"]);
    let mut agent = other(Provider::Grok, "grok-build", RuntimeMode::Auto, Some("old"));
    let mut out = Outbox::default();
    agent.open(&mut out).unwrap();
    assert_eq!(sent(&out)[0]["params"]["_meta"]["clientType"], "extension");
    let turn = TurnRequest {
        text: "Hi".into(),
        images: vec![],
        options: options(RuntimeMode::Auto),
    };
    agent.send(turn, &mut out).unwrap();
    let ready = json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": true } });
    let out = feed(&mut agent, &[answer(1, ready)]);
    assert_eq!(sent(&out)[0]["method"], "authenticate");
    assert_eq!(agent.quiet_limit(), None);
    let out = feed(&mut agent, &[answer(2, json!({}))]);
    assert_eq!(sent(&out)[0]["method"], "session/load");
    let old = update(
        json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Old" } }),
    );
    assert!(feed(&mut agent, &[old]).events.is_empty());
    assert!(agent.quiet_limit().is_some());

    let mut out = Outbox::default();
    agent.went_quiet(&mut out).unwrap();
    assert_eq!(agent.quiet_limit(), None);
    let prompt = sent(&out).remove(0);
    assert_eq!(prompt["params"]["sessionId"], "old");
    let id = prompt["params"]["_meta"]["promptId"].clone();
    let ended = |id: Value| {
        json!({ "jsonrpc": "2.0", "method": "_x.ai/session/update", "params": { "sessionId": "old",
            "update": { "sessionUpdate": "turn_completed", "prompt_id": id, "stop_reason": "end_turn" } } })
    };
    assert!(
        feed(&mut agent, &[ended("task-completed-1".into())])
            .events
            .is_empty()
    );
    let late = answer(4, json!({ "stopReason": "end_turn" }));
    let out = feed(&mut agent, &[ended(id), late]);
    assert_eq!(
        out.events,
        [AgentEvent::TurnFinished(TurnOutcome::Completed)]
    );
}

/// The answer is what OpenCode 1.19.6 says without a sign-in, with fewer
/// models.
#[test]
fn opencode_plans_through_its_mode_option() {
    let mut agent = other(Provider::OpenCode, "default", RuntimeMode::FullAccess, None);
    agent.interaction = InteractionMode::Plan;
    start(&mut agent);
    let ready = r#"{"sessionId":"ses_1","configOptions":[{"id":"model","name":"Model","category":"model","type":"select","currentValue":"opencode/big-pickle","options":[{"value":"opencode/beam-free","name":"OpenCode/Beam Free"},{"value":"opencode/big-pickle","name":"OpenCode/Big Pickle"}]},{"id":"mode","name":"Session Mode","category":"mode","type":"select","currentValue":"build","options":[{"value":"build","name":"build","description":"The default agent. Executes tools based on configured permissions."},{"value":"plan","name":"plan","description":"Plan mode. Disallows all edit tools."}]}]}"#;
    let out = feed(
        &mut agent,
        &[answer(2, serde_json::from_str(ready).unwrap())],
    );
    assert!(matches!(&out.events[1], AgentEvent::Models(models) if models.len() == 2));
    let lines = sent(&out);
    assert_eq!(lines.len(), 1, "its own model stays");
    assert_eq!(lines[0]["params"]["configId"], "mode");
    assert_eq!(lines[0]["params"]["value"], "plan");
}
