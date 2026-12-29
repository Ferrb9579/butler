use super::*;
use crate::agent::{ModelChoice, Turn, TurnOptions, TurnState};
use crate::profile::Provider;
use serde_json::json;

fn options(runtime: RuntimeMode) -> TurnOptions {
    TurnOptions {
        model: ModelChoice {
            provider: Provider::Claude,
            model: "claude-sonnet-5-5".into(),
            effort: Some(Effort::High),
            fast: false,
            account: None,
        },
        runtime,
        interaction: InteractionMode::Default,
    }
}

fn request(text: &str) -> TurnRequest {
    TurnRequest {
        text: text.into(),
        images: vec![],
        options: options(RuntimeMode::ApprovalRequired),
    }
}

fn feed(claude: &mut Claude, messages: &[Value]) -> Outbox {
    let mut out = Outbox::default();
    for message in messages {
        claude.receive(&message.to_string(), &mut out).unwrap();
    }
    out
}

fn sent(out: &Outbox) -> Vec<Value> {
    out.lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn arguments_follow_the_access_mode_and_resume_the_saved_session() {
    let mut config = SessionConfig {
        thread: None,
        cwd: "/work".into(),
        resume: None,
        options: options(RuntimeMode::FullAccess),
        program: None,
    };
    let args = arguments(&config, "new-id").join(" ");
    assert!(
        args.contains("--permission-mode bypassPermissions --allow-dangerously-skip-permissions")
    );
    assert!(args.contains("--effort high"));
    assert!(args.ends_with("--session-id new-id"));
    config.options.runtime = RuntimeMode::ApprovalRequired;
    config.options.interaction = InteractionMode::Plan;
    config.options.model.effort = Some(Effort::Ultrathink);
    config.resume = Some("old-id".into());
    let args = arguments(&config, "new-id").join(" ");
    assert!(args.contains("--permission-mode plan"));
    assert!(!args.contains("dangerously") && !args.contains("--effort"));
    assert!(args.ends_with("--resume old-id"));
}

#[test]
fn a_streamed_turn_with_a_command_becomes_one_ordered_transcript() {
    let mut claude = Claude::default();
    let mut out = Outbox::default();
    claude.send(request("List files"), &mut out).unwrap();
    assert_eq!(
        sent(&out)[0]["message"]["content"][0],
        json!({ "type": "text", "text": "List files" })
    );
    let stream = |event: Value| json!({ "type": "stream_event", "event": event, "parent_tool_use_id": null });
    let out = feed(
        &mut claude,
        &[
            json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": "m", "tools": [] }),
            stream(json!({ "type": "message_start", "message": { "id": "m1" } })),
            stream(
                json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
            ),
            stream(
                json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Loo" } }),
            ),
            stream(
                json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "king" } }),
            ),
            json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "id": "m1", "content": [{ "type": "text", "text": "Looking." }], "usage": { "input_tokens": 10, "cache_read_input_tokens": 90, "output_tokens": 5 } } }),
            json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }] } }),
            // A subagent's messages must not leak into the reply.
            json!({ "type": "assistant", "parent_tool_use_id": "t9", "message": { "id": "x", "content": [{ "type": "text", "text": "hidden" }] } }),
            json!({ "type": "user", "parent_tool_use_id": null, "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": [{ "type": "text", "text": "src" }], "is_error": false }] } }),
            json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "id": "m2", "content": [{ "type": "text", "text": "One folder." }] } }),
            json!({ "type": "a_future_message", "anything": 1 }),
            json!({ "type": "result", "subtype": "success", "is_error": false, "result": "One folder.", "modelUsage": { "m": { "contextWindow": 200000 } } }),
        ],
    );
    assert!(out.events.contains(&AgentEvent::SessionStarted {
        native_id: "s1".into()
    }));
    assert!(out.events.contains(&AgentEvent::Usage(Usage {
        context_tokens: 105,
        context_window: Some(200_000),
    })));
    let mut turn = Turn::started(0);
    for event in &out.events {
        turn.apply(event, 10);
    }
    assert_eq!(turn.state, TurnState::Completed);
    assert_eq!(turn.items.len(), 3, "{:?}", turn.items);
    assert!(
        matches!(&turn.items[0], crate::agent::Item::Assistant { text, .. } if text == "Looking.")
    );
    assert!(matches!(&turn.items[1], crate::agent::Item::Tool(call)
        if call.kind == ToolKind::Command && call.detail == "ls" && call.output == "src"));
    assert_eq!(turn.answer(), "One folder.");
}

#[test]
fn approvals_are_answered_with_the_original_input() {
    let ask = |id: &str| {
        json!({ "type": "control_request", "request_id": id, "request": {
            "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t1",
            "input": { "command": "rm notes.txt" }, "decision_reason": "Not allowed yet"
        }})
    };
    let mut claude = Claude {
        running: true,
        ..Claude::default()
    };
    let out = feed(&mut claude, &[ask("r1"), ask("r2"), ask("r3")]);
    let AgentEvent::ApprovalRequested(approval) = &out.events[0] else {
        panic!("{:?}", out.events)
    };
    assert_eq!(approval.kind, ApprovalKind::Command);
    assert_eq!(approval.detail, "rm notes.txt");
    assert_eq!(approval.reason.as_deref(), Some("Not allowed yet"));
    let mut out = Outbox::default();
    for (id, decision) in [
        ("r1", Decision::Approve),
        ("r2", Decision::ApproveForSession),
        ("r3", Decision::Decline),
        ("r3", Decision::Approve),
    ] {
        claude
            .decide(&RequestId::new(id), decision, &mut out)
            .unwrap();
    }
    let sent = sent(&out);
    assert_eq!(sent.len(), 3, "an answered request is not answered twice");
    assert_eq!(
        sent[0]["response"],
        json!({ "subtype": "success", "request_id": "r1", "response": {
            "behavior": "allow", "updatedInput": { "command": "rm notes.txt" }, "toolUseID": "t1"
        }})
    );
    let rule = &sent[1]["response"]["response"]["updatedPermissions"][0];
    assert_eq!(rule["destination"], "session");
    assert_eq!(rule["rules"][0]["toolName"], "Bash");
    assert_eq!(sent[2]["response"]["response"]["behavior"], "deny");
    assert_eq!(sent[2]["response"]["response"]["interrupt"], false);
}

#[test]
fn a_question_returns_the_picked_labels_and_a_plan_is_captured() {
    let mut claude = Claude::default();
    let out = feed(
        &mut claude,
        &[
            json!({ "type": "control_request", "request_id": "q", "request": {
                "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "tool_use_id": "t",
                "input": { "questions": [{ "question": "Which?", "header": "Pick", "multiSelect": true,
                    "options": [{ "label": "A", "description": "first" }, { "label": "B" }] }] }
            }}),
            json!({ "type": "control_request", "request_id": "p", "request": {
                "subtype": "can_use_tool", "tool_name": "ExitPlanMode", "tool_use_id": "t2",
                "input": { "plan": "# Plan\n1. Do it" }
            }}),
        ],
    );
    assert!(matches!(&out.events[0], AgentEvent::QuestionsAsked(asked)
        if asked.questions[0].multiple && asked.questions[0].options.len() == 2));
    assert!(
        matches!(&out.events[1], AgentEvent::Plan { markdown, .. } if markdown.starts_with("# Plan"))
    );
    assert_eq!(
        sent(&out)[0]["response"]["response"]["message"],
        PLAN_CAPTURED
    );
    let mut out = Outbox::default();
    let answers = Answers::from([("Which?".into(), vec!["A".into(), "B".into()])]);
    claude
        .answer(&RequestId::new("q"), answers, &mut out)
        .unwrap();
    let input = &sent(&out)[0]["response"]["response"]["updatedInput"];
    assert_eq!(input["answers"], json!({ "Which?": "A, B" }));
    assert_eq!(input["questions"][0]["header"], "Pick");
}

#[test]
fn stop_is_sent_once_and_reported_as_an_interruption() {
    let mut claude = Claude::default();
    let mut out = Outbox::default();
    claude.interrupt(&mut out).unwrap();
    assert!(out.lines.is_empty(), "nothing is running yet");
    claude.send(request("go"), &mut out).unwrap();
    claude.interrupt(&mut out).unwrap();
    claude.interrupt(&mut out).unwrap();
    assert_eq!(out.lines.len(), 2);
    assert_eq!(sent(&out)[1]["request"]["subtype"], "interrupt");
    let failed = json!({ "type": "result", "subtype": "error_during_execution", "is_error": true });
    let out = feed(&mut claude, std::slice::from_ref(&failed));
    assert_eq!(
        out.events,
        [AgentEvent::TurnFinished(TurnOutcome::Interrupted)]
    );
    let out = feed(&mut claude, &[failed]);
    assert!(matches!(
        &out.events[0],
        AgentEvent::TurnFinished(TurnOutcome::Failed(_))
    ));
}

#[test]
fn a_sign_in_error_keeps_the_provider_wording() {
    let mut claude = Claude::default();
    let out = feed(
        &mut claude,
        &[
            json!({ "type": "result", "subtype": "success", "is_error": true,
            "result": "Not logged in · Please run /login" }),
        ],
    );
    assert_eq!(
        out.events,
        [AgentEvent::TurnFinished(TurnOutcome::Failed(
            "Not logged in · Please run /login".into()
        ))]
    );
}

#[test]
fn models_that_the_picker_lacks_are_reported_with_their_controls() {
    let out = feed(
        &mut Claude::default(),
        &[
            json!({ "type": "control_response", "response": {
                "subtype": "success", "request_id": "1", "response": { "commands": [], "models": [
                    { "value": "default", "displayName": "Default", "description": "" },
                    { "value": "opus", "resolvedModel": "claude-opus-5-5[1m]", "displayName": "Opus", "description": "" },
                    { "value": "claude-fresh-1", "displayName": "Claude Fresh 1", "description": "",
                      "supportsEffort": true, "supportedEffortLevels": ["low", "high", "new"], "supportsFastMode": true },
                ]}
            }}),
            json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "2" }}),
        ],
    );
    assert_eq!(
        out.events,
        [AgentEvent::Models(vec![ExtraModel {
            provider: Provider::Claude,
            id: "claude-fresh-1".into(),
            name: "Claude Fresh 1".into(),
            efforts: vec![Effort::Low, Effort::High],
            fast: true,
        }])]
    );
}
