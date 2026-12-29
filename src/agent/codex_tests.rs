use super::*;
use crate::agent::{ModelChoice, Turn, TurnOptions};
use crate::profile::Provider;

fn options(runtime: RuntimeMode) -> TurnOptions {
    TurnOptions {
        model: ModelChoice {
            provider: Provider::Codex,
            model: "gpt-6.1-sol".into(),
            effort: Some(Effort::High),
            fast: false,
            account: None,
        },
        runtime,
        interaction: InteractionMode::Default,
    }
}

fn codex(resume: Option<&str>) -> Codex {
    Codex::new(&SessionConfig {
        thread: None,
        cwd: "/work".into(),
        resume: resume.map(str::to_owned),
        options: options(RuntimeMode::ApprovalRequired),
        program: None,
    })
}

fn request(text: &str) -> TurnRequest {
    TurnRequest {
        text: text.into(),
        images: vec![],
        options: options(RuntimeMode::ApprovalRequired),
    }
}

fn feed(codex: &mut Codex, messages: &[Value]) -> Outbox {
    let mut out = Outbox::default();
    for message in messages {
        codex.receive(&message.to_string(), &mut out).unwrap();
    }
    out
}

fn sent(out: &Outbox) -> Vec<Value> {
    out.lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Opens the connection and starts one turn.
fn started() -> Codex {
    let mut codex = codex(None);
    let mut out = Outbox::default();
    codex.open(&mut out).unwrap();
    codex.send(request("Hello"), &mut out).unwrap();
    assert_eq!(out.lines.len(), 1, "the turn waits for the thread");
    let out = feed(
        &mut codex,
        &[json!({ "id": 1, "result": { "userAgent": "codex/0.159.0" } })],
    );
    let messages = sent(&out);
    assert_eq!(messages[0], json!({ "method": "initialized" }));
    assert_eq!(messages[1]["method"], "thread/start");
    let out = feed(
        &mut codex,
        &[json!({ "id": 2, "result": { "thread": { "id": "th" } } })],
    );
    assert_eq!(
        out.events,
        [AgentEvent::SessionStarted {
            native_id: "th".into()
        }]
    );
    let start = &sent(&out)[0];
    assert_eq!(start["method"], "turn/start");
    assert_eq!(start["params"]["approvalPolicy"], "untrusted");
    assert_eq!(
        start["params"]["sandboxPolicy"],
        json!({ "type": "readOnly" })
    );
    assert_eq!(start["params"]["effort"], "high");
    assert_eq!(
        start["params"]["input"],
        json!([{ "type": "text", "text": "Hello" }])
    );
    feed(
        &mut codex,
        &[
            json!({ "id": 3, "result": { "turn": { "id": "tu" } } }),
            json!({ "method": "turn/started", "params": { "threadId": "th", "turn": { "id": "tu" } } }),
        ],
    );
    codex
}

#[test]
fn a_turn_streams_commands_edits_and_the_answer() {
    let mut codex = started();
    let item = |method: &str, item: Value| json!({ "method": method, "params": { "threadId": "th", "turnId": "tu", "item": item } });
    let out = feed(
        &mut codex,
        &[
            item(
                "item/started",
                json!({ "type": "commandExecution", "id": "c", "command": "/bin/bash -lc 'cargo test'", "commandActions": [{ "type": "unknown", "command": "cargo test" }], "cwd": "/work", "status": "inProgress" }),
            ),
            json!({ "method": "item/commandExecution/outputDelta", "params": { "threadId": "th", "itemId": "c", "delta": "ok" } }),
            item(
                "item/completed",
                json!({ "type": "commandExecution", "id": "c", "command": "/bin/bash -lc 'cargo test'", "commandActions": [], "status": "completed", "aggregatedOutput": "ok\n" }),
            ),
            item(
                "item/completed",
                json!({ "type": "fileChange", "id": "f", "status": "completed", "changes": [{ "path": "a.rs", "kind": { "type": "add" }, "diff": "+x" }] }),
            ),
            item("item/started", json!({ "type": "somethingNew", "id": "n" })),
            json!({ "method": "item/agentMessage/delta", "params": { "threadId": "other", "itemId": "z", "delta": "hidden" } }),
            json!({ "method": "item/agentMessage/delta", "params": { "threadId": "th", "itemId": "a", "delta": "Do" } }),
            item(
                "item/completed",
                json!({ "type": "agentMessage", "id": "a", "text": "Done." }),
            ),
            json!({ "method": "turn/completed", "params": { "threadId": "th", "turn": { "id": "tu", "items": [], "status": "completed", "error": null } } }),
        ],
    );
    let mut turn = Turn::started(0);
    for event in &out.events {
        turn.apply(event, 1);
    }
    assert_eq!(turn.items.len(), 3, "{:?}", turn.items);
    assert!(matches!(&turn.items[0], crate::agent::Item::Tool(call)
        if call.detail == "cargo test" && call.output == "ok\n" && call.status == ToolStatus::Completed));
    assert!(matches!(&turn.items[1], crate::agent::Item::Tool(call) if call.files == ["a.rs"]));
    assert_eq!(turn.answer(), "Done.");
    assert!(!turn.is_running());
}

#[test]
fn approvals_reply_to_the_id_codex_used() {
    let mut codex = started();
    let out = feed(
        &mut codex,
        &[
            json!({ "id": 7, "method": "item/commandExecution/requestApproval", "params": { "threadId": "th", "turnId": "tu", "itemId": "c", "command": "git push", "reason": "Needs network" } }),
            json!({ "id": "abc", "method": "item/fileChange/requestApproval", "params": { "threadId": "th", "turnId": "tu", "itemId": "f" } }),
            json!({ "id": 9, "method": "account/chatgptAuthTokens/refresh", "params": {} }),
        ],
    );
    assert_eq!(sent(&out)[0]["error"]["code"], -32601);
    let AgentEvent::ApprovalRequested(approval) = &out.events[0] else {
        panic!("{:?}", out.events)
    };
    assert_eq!(approval.detail, "git push");
    let mut out = Outbox::default();
    codex
        .decide(&approval.request, Decision::ApproveForSession, &mut out)
        .unwrap();
    codex
        .decide(&RequestId::new("abc"), Decision::Decline, &mut out)
        .unwrap();
    assert_eq!(
        sent(&out),
        [
            json!({ "id": 7, "result": { "decision": "acceptForSession" } }),
            json!({ "id": "abc", "result": { "decision": "decline" } }),
        ]
    );
}

#[test]
fn a_message_during_a_turn_steers_it_and_stop_names_the_turn() {
    let mut codex = started();
    let mut out = Outbox::default();
    codex.send(request("Also this"), &mut out).unwrap();
    codex.interrupt(&mut out).unwrap();
    let messages = sent(&out);
    assert_eq!(messages[0]["method"], "turn/steer");
    assert_eq!(messages[0]["params"]["expectedTurnId"], "tu");
    assert_eq!(messages[1]["method"], "turn/interrupt");
    assert_eq!(
        messages[1]["params"],
        json!({ "threadId": "th", "turnId": "tu" })
    );
}

#[test]
fn stopping_before_the_thread_opens_drops_the_message() {
    let mut codex = codex(None);
    let mut out = Outbox::default();
    codex.open(&mut out).unwrap();
    codex.send(request("Hello"), &mut out).unwrap();
    codex.interrupt(&mut out).unwrap();
    assert_eq!(
        out.events,
        [AgentEvent::TurnFinished(TurnOutcome::Interrupted)]
    );
    let out = feed(
        &mut codex,
        &[
            json!({ "id": 1, "result": {} }),
            json!({ "id": 2, "result": { "thread": { "id": "th" } } }),
        ],
    );
    assert!(
        !sent(&out)
            .iter()
            .any(|message| message["method"] == "turn/start")
    );
}

#[test]
fn a_lost_session_continues_in_a_new_thread_and_says_so() {
    let mut codex = codex(Some("gone"));
    let mut out = Outbox::default();
    codex.open(&mut out).unwrap();
    codex.send(request("Hello"), &mut out).unwrap();
    let out = feed(
        &mut codex,
        &[
            json!({ "id": 1, "result": {} }),
            json!({ "id": 2, "error": { "code": -1, "message": "no rollout found" } }),
        ],
    );
    let messages = sent(&out);
    assert_eq!(messages[1]["method"], "thread/resume");
    assert_eq!(messages[1]["params"]["threadId"], "gone");
    assert_eq!(messages[2]["method"], "thread/start");
    assert!(
        matches!(&out.events[0], AgentEvent::Notice { text, .. } if text.contains("no rollout found"))
    );
}

#[test]
fn shell_wrappers_are_removed_only_when_the_quoting_is_simple() {
    assert_eq!(unwrap_shell("/bin/bash -lc 'ls -a'"), "ls -a");
    assert_eq!(unwrap_shell("zsh -lc ls"), "ls");
    assert_eq!(
        unwrap_shell("bash -lc 'echo '\\''x'\\'''"),
        "'echo '\\''x'\\'''"
    );
    assert_eq!(unwrap_shell("python -lc 'x'"), "python -lc 'x'");
}
