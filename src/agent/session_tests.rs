use super::*;
use crate::RealPath;
use crate::agent::{InteractionMode, RuntimeMode, catalog};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

/// A stand-in for an installed agent: a shell script on a private PATH.
struct Fake {
    folder: PathBuf,
}

impl Fake {
    fn new(program: &str, script: &str) -> Self {
        let folder = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-agent-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join(program);
        fs::write(&path, format!("#!/bin/sh\nPATH=/usr/bin:/bin\n{script}")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Self { folder }
    }

    fn start(&self) -> (AgentSession, async_channel::Receiver<((), AgentEvent)>) {
        let (send, receive) = async_channel::unbounded();
        let session = AgentSession::start(
            &Programs::only_in(&self.folder),
            SessionConfig {
                thread: None,
                cwd: self.folder.clone(),
                resume: None,
                options: options(),
                program: None,
            },
            (),
            send,
        )
        .unwrap();
        (session, receive)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn options() -> TurnOptions {
    TurnOptions {
        model: catalog::default_choice(Provider::Claude),
        runtime: RuntimeMode::FullAccess,
        interaction: InteractionMode::Default,
    }
}

fn send(session: &AgentSession) {
    assert!(session.send(Command::Send(TurnRequest {
        text: "Hello".into(),
        images: vec![],
        options: options(),
    })));
}

fn next(events: &async_channel::Receiver<((), AgentEvent)>) -> AgentEvent {
    runtime().unwrap().block_on(async {
        tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .expect("the agent answers in time")
            .expect("events stay open")
            .1
    })
}

const REPLY: &str = r#"echo '{"type":"assistant","message":{"id":"m","content":[{"type":"text","text":"Hi"}]}}'
echo '{"type":"result","subtype":"success","is_error":false,"result":"Hi"}'"#;

#[test]
fn one_process_serves_several_turns_and_ends_with_its_session() {
    let fake = Fake::new(
        "claude",
        &format!("echo $$ > pid\nread open\nwhile read line; do\necho 'not json'\n{REPLY}\ndone"),
    );
    let (session, events) = fake.start();
    for _ in 0..2 {
        send(&session);
        assert!(matches!(next(&events), AgentEvent::AssistantText { text, .. } if text == "Hi"));
        assert_eq!(
            next(&events),
            AgentEvent::TurnFinished(TurnOutcome::Completed)
        );
    }
    let pid = fs::read_to_string(fake.folder.join("pid")).unwrap();
    let process = Path::new("/proc").join(pid.trim());
    drop(session);
    assert!(events.recv_blocking().is_err());
    #[cfg(target_os = "linux")]
    assert!(!process.exists());
    let _ = process;
}

#[test]
fn an_agent_that_dies_mid_turn_fails_with_its_own_error() {
    let fake = Fake::new(
        "claude",
        "read open\nread turn\necho 'bad settings file' >&2\nexit 3",
    );
    let (session, events) = fake.start();
    send(&session);
    let AgentEvent::TurnFinished(TurnOutcome::Failed(message)) = next(&events) else {
        panic!("the turn must fail")
    };
    assert!(
        message.contains("Claude exited") && message.contains("bad settings file"),
        "{message}"
    );
    assert!(events.recv_blocking().is_err());
    assert!(!session.is_open());
}

#[test]
fn a_missing_folder_or_program_is_reported_before_anything_starts() {
    let fake = Fake::new("claude", "");
    let (send, _events) = async_channel::unbounded();
    let mut config = SessionConfig {
        thread: None,
        cwd: fake.folder.join("missing"),
        resume: None,
        options: options(),
        program: None,
    };
    let programs = Programs::only_in(&fake.folder);
    let error = AgentSession::start(&programs, config.clone(), (), send.clone()).unwrap_err();
    assert!(matches!(error, AgentError::WorkspaceMissing(_)));
    config.options.model = catalog::default_choice(Provider::Codex);
    let error = AgentSession::start(&programs, config, (), send).unwrap_err();
    assert!(matches!(
        error,
        AgentError::NotInstalled {
            provider: Provider::Codex,
            ..
        }
    ));
}
