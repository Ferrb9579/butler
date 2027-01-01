//! Apps, the server and a stand-in agent, talking over real connections.
#![cfg(unix)]

mod common;

use butler_agent::{AgentEvent, Turn, TurnOutcome, TurnState, program::Programs};
use butler_protocol::{
    Address, Answered, Overview, ProjectId, Refusal, Request, Sequence, Step, ThreadId, TurnId,
    What,
    client::{ConnectError, News, Status, pair},
};
use butler_server::{Hub, Store, router, store::now};
use common::{AGENT, App, approve, asks, ends, start};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::{net::TcpListener, task::JoinHandle, time::sleep};

struct Server {
    folder: TempDir,
    hub: Arc<Hub>,
    address: Address,
    project: ProjectId,
    task: JoinHandle<()>,
}

impl Server {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("programs")).unwrap();
        fs::create_dir_all(folder.path().join("project")).unwrap();
        let agent = folder.path().join("programs/claude");
        fs::write(&agent, AGENT).unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
        Self::open(folder).await
    }

    async fn open(folder: TempDir) -> Self {
        let data = folder.path().join("data");
        let store = Store::open(&data).unwrap();
        let project = store
            .add_project(&folder.path().join("project"), None)
            .unwrap()
            .id;
        let programs = Programs::only_in(&folder.path().join("programs"));
        let hub = Hub::start(store, programs, &data).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port())
            .parse()
            .unwrap();
        let app = router(hub.clone(), "Test server");
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            folder,
            hub,
            address,
            project,
            task,
        }
    }

    async fn restart(self) -> Self {
        self.task.abort();
        self.hub.stop().await;
        Self::open(self.folder).await
    }

    async fn device(&self, name: &str) -> App {
        let code = self.hub.store().new_code(now()).unwrap();
        let token = pair(&self.address, &code, name)
            .await
            .unwrap()
            .token
            .unwrap();
        App::connect(&self.address, &token)
    }

    fn start(&self, thread: ThreadId, turn: TurnId) -> Request {
        start(self.project, thread, turn)
    }
}

fn unbroken(steps: &[Step], from: u64) {
    let numbers: Vec<_> = steps.iter().map(|step| step.sequence.0).collect();
    let wanted: Vec<_> = (from..from + steps.len() as u64).collect();
    assert_eq!(numbers, wanted);
}

#[tokio::test]
async fn an_app_that_left_gets_the_rest_and_another_device_can_answer() {
    let server = Server::new().await;
    let desktop = server.device("Desktop").await;
    let (thread, turn) = (ThreadId::new(), TurnId::new());
    desktop.follow(thread, Sequence::default());
    desktop.connection.request(server.start(thread, turn));
    // The same message again, as after a lost connection.
    desktop.connection.request(server.start(thread, turn));
    let before = desktop.steps(asks).await;
    unbroken(&before, 1);
    let App { token, .. } = desktop;

    let phone = server.device("Phone").await;
    phone.follow(thread, Sequence::default());
    let same = phone.steps(asks).await;
    assert_eq!(same, before);
    phone.connection.request(approve(thread));
    phone.steps(ends).await;

    let desktop = App::connect(&server.address, &token);
    let seen = before.last().unwrap().sequence;
    desktop.follow(thread, seen);
    let after = desktop.steps(ends).await;
    unbroken(&after, seen.0 + 1);
    assert!(matches!(&after[0].what, What::Settled { request } if request.as_str() == "ask-1"));

    // Both parts together are the whole turn.
    let mut shown = Turn::started(before[0].at_millis);
    for step in before.iter().chain(&after) {
        if let What::Agent { event } = &step.what {
            shown.apply(event, step.at_millis);
        }
    }
    assert_eq!(shown.state, TurnState::Completed);
    assert!(shown.answer().ends_with("All done."), "{}", shown.answer());
    let starts = before
        .iter()
        .filter(|step| matches!(step.what, What::TurnStarted { .. }));
    assert_eq!(starts.count(), 1);
    // A late answer to the same question is turned away.
    desktop.connection.request(approve(thread));
    let problem = desktop
        .until(|news| match news {
            News::Failed(_, problem) => Some(problem),
            _ => None,
        })
        .await;
    assert!(problem.contains("already answered"), "{problem}");
}

#[tokio::test]
async fn a_phone_that_is_put_away_lets_go_and_catches_up() {
    let server = Server::new().await;
    let phone = server.device("Phone").await;
    let (thread, turn) = (ThreadId::new(), TurnId::new());
    phone.follow(thread, Sequence::default());
    phone.connection.request(server.start(thread, turn));
    let seen = phone.steps(asks).await;
    let waits = |overview: &Overview| {
        let summary = overview.threads.iter().find(|it| it.id == thread);
        summary.map(|it| (it.asking, it.changed_at_millis > 0))
    };
    phone
        .until(|news| match news {
            News::Overview(overview) => (waits(&overview) == Some((true, true))).then_some(()),
            _ => None,
        })
        .await;

    // What was asked for just before still arrives, and then it is quiet.
    let desktop = server.device("Desktop").await;
    desktop.follow(thread, seen.last().unwrap().sequence);
    phone.connection.request(approve(thread));
    phone.connection.rest();
    let after = desktop.steps(ends).await;
    sleep(Duration::from_millis(500)).await;
    while let Ok((_, news)) = phone.news.try_recv() {
        assert!(!matches!(news, News::Status(_)), "{news:?}");
    }
    desktop
        .connection
        .request(server.start(thread, TurnId::new()));
    let second = desktop.steps(asks).await;
    sleep(Duration::from_millis(500)).await;
    assert!(phone.news.is_empty(), "the phone is still connected");

    // It gets what it missed, whatever part of the first turn it had seen.
    phone.connection.wake();
    let missed = phone.steps(asks).await;
    assert_eq!(missed.last(), second.last());
    unbroken(&missed, missed[0].sequence.0);
    assert!(missed[0].sequence <= after.last().unwrap().sequence.next());
}

#[tokio::test]
async fn work_survives_a_restart_of_the_server() {
    let server = Server::new().await;
    let app = server.device("Desktop").await;
    let (thread, turn) = (ThreadId::new(), TurnId::new());
    app.follow(thread, Sequence::default());
    app.connection.request(server.start(thread, turn));
    let before = app.steps(asks).await;
    let App { token, .. } = app;

    let server = server.restart().await;
    let app = App::connect(&server.address, &token);
    app.follow(thread, before.last().unwrap().sequence);
    let closed = app.steps(ends).await;
    assert_eq!(
        closed.last().unwrap().what,
        What::Agent {
            event: AgentEvent::TurnFinished(TurnOutcome::Interrupted)
        }
    );
    // The message was saved before the restart, so it is not run again.
    app.connection.request(server.start(thread, turn));
    app.connection.request(server.start(thread, TurnId::new()));
    let next = app.steps(asks).await;
    assert!(
        next.iter().any(|step| matches!(&step.what,
            What::Agent { event: AgentEvent::AssistantText { text, .. } } if text == "Resumed: native-1")),
        "{next:#?}"
    );
    let starts = next
        .iter()
        .filter(|step| matches!(step.what, What::TurnStarted { .. }));
    assert_eq!(starts.count(), 1);
}

#[tokio::test]
async fn a_code_lets_one_device_in_until_its_access_is_taken() {
    let server = Server::new().await;
    let store = server.hub.store();
    let code = store.new_code(now()).unwrap();
    let typed = code.to_lowercase().replace('-', " ");
    let first = pair(&server.address, &typed, "Laptop").await.unwrap();
    let again = pair(&server.address, &code, "Stranger").await;
    assert!(matches!(again, Err(ConnectError::Refused(Refusal::Code))));

    let laptop = App::connect(&server.address, &first.token.unwrap());
    laptop
        .until(|news| matches!(news, News::Status(Status::Connected)).then_some(()))
        .await;
    let phone = server.device("Phone").await;
    phone.connection.request(Request::Devices);
    let names: Vec<_> = phone
        .until(|news| match news {
            News::Answered(_, Answered::Devices { devices }) => Some(devices),
            _ => None,
        })
        .await
        .into_iter()
        .map(|device| device.name)
        .collect();
    assert_eq!(names, ["Laptop", "Phone"]);
    phone.connection.request(Request::Revoke {
        device: first.device,
    });
    laptop
        .until(|news| matches!(news, News::Status(Status::Refused(Refusal::Access))).then_some(()))
        .await;

    // Taken away by the command line, which is another program.
    let other = Store::open(&server.folder.path().join("data")).unwrap();
    let phone_id = other.devices().unwrap()[0].id;
    other.revoke(phone_id).unwrap();
    phone
        .until(|news| matches!(news, News::Status(Status::Refused(Refusal::Access))).then_some(()))
        .await;
}

#[test]
fn codes_end_and_guessing_throws_them_away() {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path()).unwrap();
    let old = store.new_code(0).unwrap();
    assert!(store.pair(&old, "", 10 * 60 * 1000 + 1).unwrap().is_none());
    let code = store.new_code(1000).unwrap();
    for _ in 0..5 {
        assert!(store.pair("AAAA-AAAA", "", 1000).unwrap().is_none());
    }
    assert!(store.pair(&code, "", 1000).unwrap().is_none());
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(folder.path()), 0o700);
}
