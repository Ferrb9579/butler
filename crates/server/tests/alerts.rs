//! What a phone hears that is put away.
#![cfg(unix)]

mod common;
#[path = "common/running.rs"]
mod running;

use butler_protocol::{
    Alert, Concern, Refusal, Request, Sequence, ThreadId, TurnId,
    client::{ConnectError, Listener},
};
use common::{approve, asks, ends};
use running::Server;
use std::time::Duration;
use tokio::{net::TcpListener, time::timeout};

struct Phone {
    listener: Listener,
    token: String,
}

impl Phone {
    async fn new(server: &Server) -> Self {
        Self::with(server, server.device("Phone").await.token).await
    }

    async fn with(server: &Server, token: String) -> Self {
        let listener = Listener::open(&server.address, token.clone())
            .await
            .unwrap();
        Self { listener, token }
    }

    async fn hears(&mut self) -> Vec<Alert> {
        timeout(Duration::from_secs(20), self.listener.next())
            .await
            .expect("nothing came")
            .unwrap()
    }

    async fn concerns(&mut self) -> Vec<(ThreadId, Concern)> {
        let alerts = self.hears().await;
        alerts.iter().map(|it| (it.thread, it.concern)).collect()
    }

    async fn is_quiet(&mut self) -> bool {
        timeout(Duration::from_millis(600), self.listener.next())
            .await
            .is_err()
    }
}

#[tokio::test]
async fn a_phone_hears_what_waits_and_what_was_settled_elsewhere() {
    let server = Server::new().await;
    let mut phone = Phone::new(&server).await;
    assert_eq!(phone.hears().await, []);

    let desktop = server.device("Desktop").await;
    let thread = ThreadId::new();
    desktop.follow(thread, Sequence::default());
    desktop
        .connection
        .request(server.start(thread, TurnId::new()));
    desktop.steps(asks).await;
    let asked = phone.hears().await;
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].concern, Concern::Approval);
    assert_eq!(asked[0].title, "Do it");
    assert_eq!(asked[0].project_name, "project");
    assert!(phone.is_quiet().await, "told the same thing twice");

    // One that was away hears the same.
    let mut late = Phone::with(&server, phone.token.clone()).await;
    assert_eq!(late.hears().await, asked);
    // A question of its own shows that the way is still open.
    late.listener.probe().await.unwrap();
    assert!(late.is_quiet().await);

    desktop.connection.request(approve(thread));
    desktop.steps(ends).await;
    // Answered on the desktop, so nothing waits, and then it is done.
    let mut heard = phone.hears().await;
    if heard.is_empty() {
        heard = phone.hears().await;
    }
    assert_eq!(heard[0].concern, Concern::Finished);
    assert!(heard[0].since_millis >= asked[0].since_millis);

    // The next message in it takes that away.
    desktop
        .connection
        .request(server.start(thread, TurnId::new()));
    assert_eq!(phone.hears().await, []);
    assert_eq!(phone.concerns().await, [(thread, Concern::Approval)]);
}

#[tokio::test]
async fn what_the_user_stopped_is_no_news_and_what_a_restart_stopped_is() {
    let server = Server::new().await;
    let desktop = server.device("Desktop").await;
    let (stopped, lost) = (ThreadId::new(), ThreadId::new());
    let turn = TurnId::new();
    desktop.follow(stopped, Sequence::default());
    desktop.connection.request(server.start(stopped, turn));
    desktop.steps(asks).await;
    desktop.connection.request(Request::Interrupt {
        thread: stopped,
        turn,
    });
    desktop.steps(ends).await;
    desktop.follow(lost, Sequence::default());
    desktop
        .connection
        .request(server.start(lost, TurnId::new()));
    desktop.steps(asks).await;

    let mut phone = Phone::new(&server).await;
    assert_eq!(phone.concerns().await, [(lost, Concern::Approval)]);
    let server = server.restart().await;
    assert!(
        timeout(Duration::from_secs(20), phone.listener.next())
            .await
            .unwrap()
            .is_err()
    );
    let mut phone = Phone::with(&server, phone.token).await;
    assert_eq!(phone.concerns().await, [(lost, Concern::Stopped)]);
}

#[tokio::test]
async fn a_device_without_access_hears_nothing_more() {
    let server = Server::new().await;
    let mut phone = Phone::new(&server).await;
    phone.hears().await;
    let device = server.hub.store().devices().unwrap()[0].id;
    let desktop = server.device("Desktop").await;
    desktop.connection.request(Request::Revoke { device });
    let end = timeout(Duration::from_secs(20), phone.listener.next()).await;
    assert!(matches!(
        end.unwrap(),
        Err(ConnectError::Refused(Refusal::Access))
    ));
    let again = Listener::open(&server.address, phone.token).await;
    assert!(matches!(again, Err(ConnectError::Refused(Refusal::Access))));
}

#[tokio::test]
async fn a_server_from_before_alerts_says_so() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let older = axum::Router::new().route("/health", axum::routing::get(|| async { "ok" }));
    tokio::spawn(async move { axum::serve(listener, older).await });
    let address = format!("127.0.0.1:{port}").parse().unwrap();
    let refused = Listener::open(&address, "token".into()).await;
    assert!(matches!(refused, Err(ConnectError::NoAlerts)));
}
