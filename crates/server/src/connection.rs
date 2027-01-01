//! One app's connection. The app says who it is, then sends requests. Steps
//! are always read from the store after the last one sent, never passed on
//! from memory, so nothing is skipped or sent twice.

use crate::{
    Hub, StoreError,
    hub::{HubError, Notice},
    store::now,
    terminals::{Sent, Viewer},
};
use axum::{
    Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::Response,
    routing::{any, get},
};
use butler_protocol::{
    Access, Answered, Call, ClientMessage, DeviceId, MESSAGE_LIMIT, PATH, ProjectId, Refusal,
    Request, Sequence, ServerMessage, TerminalId, TerminalNews, ThreadId, VERSION, Welcome, alerts,
};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Semaphore, broadcast::error::RecvError, mpsc},
    time::{Instant, sleep_until, timeout},
};

/// How long a stranger may take to say who it is.
const HELLO: Duration = Duration::from_secs(10);
/// Apps send something at least every 20 seconds.
const SILENCE: Duration = Duration::from_secs(60);
/// How long a device that only listens for alerts may take to answer a ping. A
/// phone that sleeps can need a while.
const ANSWER: Duration = Duration::from_secs(90);
const SEND: Duration = Duration::from_secs(30);
/// How many may be connected without having said who they are.
const STRANGERS: usize = 16;
/// How much one app can have done in projects at the same time.
const WORKERS: usize = 8;

#[derive(Clone)]
struct Door {
    hub: Arc<Hub>,
    name: Arc<str>,
    strangers: Arc<Semaphore>,
}

pub fn router(hub: Arc<Hub>, name: &str) -> Router {
    Router::new()
        .route(PATH, any(connect))
        .route(alerts::PATH, any(connect_for_alerts))
        .route("/health", get(|| async { "ok" }))
        .with_state(Door {
            hub,
            name: name.into(),
            strangers: Arc::new(Semaphore::new(STRANGERS)),
        })
}

async fn connect(State(door): State<Door>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(MESSAGE_LIMIT)
        .max_frame_size(MESSAGE_LIMIT)
        .on_upgrade(|socket| async move {
            if let Err(End::Problem(problem)) = serve(door, socket).await {
                tracing::error!(%problem, "a connection ended");
            }
        })
}

async fn connect_for_alerts(State(door): State<Door>, upgrade: WebSocketUpgrade) -> Response {
    // All that is said here is who it is.
    upgrade
        .max_message_size(4096)
        .on_upgrade(|socket| async move {
            if let Err(End::Problem(problem)) = tell_alerts(door, socket).await {
                tracing::error!(%problem, "a connection for alerts ended");
            }
        })
}

/// Each thing that is sent wakes a phone, so only what is new goes out.
async fn tell_alerts(door: Door, mut socket: WebSocket) -> Result<(), End> {
    let device = greet(&door, &mut socket).await?;
    let hub = &door.hub;
    let mut notices = hub.notices();
    let mut told = hub.alerts()?;
    let alerts = told.clone();
    send(&mut socket, &ServerMessage::Alerts { alerts }).await?;
    let mut due = Instant::now() + alerts::QUIET;
    let mut asked = false;
    loop {
        tokio::select! {
            received = socket.recv() => match received {
                // Any word will do, and pings are answered on the way.
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(End::Gone),
                Some(Ok(_)) => {
                    asked = false;
                    due = Instant::now() + alerts::QUIET;
                }
            },
            notice = notices.recv() => {
                match notice {
                    Ok(Notice::Overview | Notice::Access) | Err(RecvError::Lagged(_)) => {}
                    Ok(Notice::Steps(_) | Notice::Terminal(_)) => continue,
                    Ok(Notice::Stopping) | Err(RecvError::Closed) => return Ok(()),
                }
                if !hub.store().has_access(device)? {
                    return refuse(&mut socket, Refusal::Access).await;
                }
                let alerts = hub.alerts()?;
                if alerts != told {
                    told.clone_from(&alerts);
                    send(&mut socket, &ServerMessage::Alerts { alerts }).await?;
                }
            }
            () = sleep_until(due) => {
                let ping = socket.send(Message::Ping(Default::default()));
                if asked || !matches!(timeout(SEND, ping).await, Ok(Ok(()))) {
                    return Err(End::Gone);
                }
                asked = true;
                due = Instant::now() + ANSWER;
            }
        }
    }
}

enum End {
    Gone,
    Problem(StoreError),
}

impl From<StoreError> for End {
    fn from(problem: StoreError) -> Self {
        Self::Problem(problem)
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMessage) -> Result<(), End> {
    let text = serde_json::to_string(message).map_err(StoreError::from)?;
    match timeout(SEND, socket.send(Message::text(text))).await {
        Ok(Ok(())) => Ok(()),
        _ => Err(End::Gone),
    }
}

async fn refuse(socket: &mut WebSocket, reason: Refusal) -> Result<(), End> {
    send(socket, &ServerMessage::Refused { reason }).await?;
    let _ = timeout(SEND, socket.send(Message::Close(None))).await;
    Err(End::Gone)
}

async fn greet(door: &Door, socket: &mut WebSocket) -> Result<DeviceId, End> {
    let Ok(_waiting) = door.strangers.try_acquire() else {
        return Err(End::Gone);
    };
    let Ok(Some(Ok(Message::Text(text)))) = timeout(HELLO, socket.recv()).await else {
        return Err(End::Gone);
    };
    let store = door.hub.store();
    let (device, token) = match serde_json::from_str(&text) {
        Ok(ClientMessage::Hello { version, .. }) if version != VERSION => {
            refuse(socket, Refusal::Version).await?;
            return Err(End::Gone);
        }
        Ok(ClientMessage::Hello {
            access: Access::Token { token },
            ..
        }) => match store.device_with(&token, now())? {
            Some(device) => (device, None),
            None => {
                refuse(socket, Refusal::Access).await?;
                return Err(End::Gone);
            }
        },
        Ok(ClientMessage::Hello {
            access: Access::Code { code, device },
            ..
        }) => match store.pair(&code, &device, now())? {
            Some((device, token)) => {
                tracing::info!(%device, "paired a device");
                (device, Some(token))
            }
            None => {
                refuse(socket, Refusal::Code).await?;
                return Err(End::Gone);
            }
        },
        _ => return Err(End::Gone),
    };
    let welcome = Welcome {
        version: VERSION,
        server: store.id()?,
        name: door.name.to_string(),
        device,
        token,
    };
    send(socket, &ServerMessage::Welcome(welcome)).await?;
    Ok(device)
}

async fn serve(door: Door, mut socket: WebSocket) -> Result<(), End> {
    let device = greet(&door, &mut socket).await?;
    let viewing = Viewing {
        hub: door.hub.clone(),
        viewer: Viewer::new(),
        sent: HashMap::new(),
        behind: BTreeSet::new(),
    };
    talk(&door, &mut socket, device, viewing).await
}

/// The terminals that this app looks at.
struct Viewing {
    hub: Arc<Hub>,
    viewer: Viewer,
    sent: HashMap<TerminalId, Sent>,
    /// Those that may have more to send.
    behind: BTreeSet<TerminalId>,
}

impl Viewing {
    fn leave(&mut self, terminal: TerminalId) {
        if self.sent.remove(&terminal).is_some() {
            self.hub.terminals().leave(terminal, self.viewer);
        }
    }

    /// Sends one piece. A terminal that writes without end must not keep
    /// everything else waiting, least of all the key that stops it.
    async fn catch_up(&mut self, socket: &mut WebSocket, terminal: TerminalId) -> Result<(), End> {
        self.behind.remove(&terminal);
        let Some(sent) = self.sent.get_mut(&terminal) else {
            return Ok(());
        };
        let Some(news) = self.hub.terminals().next(terminal, self.viewer, sent) else {
            return Ok(());
        };
        if matches!(news, TerminalNews::Ended { .. }) {
            self.leave(terminal);
        } else {
            self.behind.insert(terminal);
        }
        send(socket, &ServerMessage::Terminal { terminal, news }).await
    }
}

impl Drop for Viewing {
    fn drop(&mut self) {
        for terminal in self.sent.keys().copied().collect::<Vec<_>>() {
            self.leave(terminal);
        }
    }
}

fn start_work(
    hub: &Arc<Hub>,
    permits: &Arc<Semaphore>,
    done: &mpsc::UnboundedSender<ServerMessage>,
    id: u64,
    project: ProjectId,
    call: Call,
) {
    let (hub, permits, done) = (hub.clone(), permits.clone(), done.clone());
    tokio::spawn(async move {
        let Ok(permit) = permits.acquire_owned().await else {
            return;
        };
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            // Nobody waits for it any more.
            if done.is_closed() {
                return;
            }
            let name = call.name();
            let progress = |line: &str| {
                let line = line.to_owned();
                let _ = done.send(ServerMessage::Progress { id, line });
            };
            let message = match hub.work(project, call, &progress) {
                Ok(answer) => ServerMessage::Answered {
                    id,
                    answer: Answered::Work { answer },
                },
                Err(fault) => {
                    tracing::debug!(call = name, problem = %fault, "could not do what an app asked");
                    ServerMessage::Failed {
                        id,
                        kind: Some(fault.kind),
                        problem: fault.message,
                    }
                }
            };
            let _ = done.send(message);
        });
    });
}

async fn talk(
    door: &Door,
    socket: &mut WebSocket,
    device: DeviceId,
    mut viewing: Viewing,
) -> Result<(), End> {
    let hub = &door.hub;
    let permits = Arc::new(Semaphore::new(WORKERS));
    let (done, mut finished) = mpsc::unbounded_channel();
    let mut notices = hub.notices();
    let mut sent: HashMap<ThreadId, Sequence> = HashMap::new();
    send(socket, &ServerMessage::Overview(hub.overview()?)).await?;
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            received = socket.recv() => {
                heard = Instant::now();
                let text = match received {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => return Err(End::Gone),
                };
                if !hub.store().has_access(device)? {
                    return refuse(socket, Refusal::Access).await;
                }
                let Ok(ClientMessage::Request { id, request }) = serde_json::from_str(&text) else {
                    return Err(End::Gone);
                };
                match &request {
                    Request::Follow { thread, after } => {
                        sent.insert(*thread, *after);
                        catch_up(hub, socket, *thread, &mut sent).await?;
                    }
                    Request::FollowTerminal { terminal, after } => {
                        let bytes = *after;
                        viewing.sent.insert(*terminal, Sent { bytes, size: None });
                        viewing.behind.insert(*terminal);
                    }
                    Request::DrewTerminal { terminal, bytes } => {
                        hub.terminals().drew(*terminal, viewing.viewer, *bytes);
                        viewing.behind.insert(*terminal);
                    }
                    Request::LeaveTerminal { terminal } => viewing.leave(*terminal),
                    _ => {}
                }
                if let Request::Work { project, call } = request {
                    start_work(hub, &permits, &done, id, project, call);
                    continue;
                }
                let answer = match hub.handle(request, device) {
                    Ok(answer) => ServerMessage::Answered { id, answer },
                    Err(HubError::Stopping) => return Err(End::Gone),
                    Err(problem) => ServerMessage::Failed {
                        id,
                        kind: None,
                        problem: problem.to_string(),
                    },
                };
                send(socket, &answer).await?;
            }
            () = std::future::ready(()), if !viewing.behind.is_empty() => {
                if let Some(terminal) = viewing.behind.pop_first() {
                    viewing.catch_up(socket, terminal).await?;
                }
            }
            Some(message) = finished.recv() => send(socket, &message).await?,
            notice = notices.recv() => match notice {
                Ok(Notice::Terminal(terminal)) => {
                    viewing.behind.insert(terminal);
                }
                Ok(Notice::Steps(thread)) => {
                    catch_up(hub, socket, thread, &mut sent).await?;
                }
                Ok(Notice::Overview) => {
                    send(socket, &ServerMessage::Overview(hub.overview()?)).await?;
                }
                Ok(Notice::Access) => {
                    if !hub.store().has_access(device)? {
                        return refuse(socket, Refusal::Access).await;
                    }
                }
                Ok(Notice::Stopping) => return Ok(()),
                // Some notices were missed, so look at everything.
                Err(RecvError::Lagged(_)) => {
                    if !hub.store().has_access(device)? {
                        return refuse(socket, Refusal::Access).await;
                    }
                    for thread in sent.keys().copied().collect::<Vec<_>>() {
                        catch_up(hub, socket, thread, &mut sent).await?;
                    }
                    viewing.behind.extend(viewing.sent.keys());
                    send(socket, &ServerMessage::Overview(hub.overview()?)).await?;
                }
                Err(RecvError::Closed) => return Ok(()),
            },
            () = sleep_until(heard + SILENCE) => return Err(End::Gone),
        }
    }
}

async fn catch_up(
    hub: &Hub,
    socket: &mut WebSocket,
    thread: ThreadId,
    sent: &mut HashMap<ThreadId, Sequence>,
) -> Result<(), End> {
    let Some(last) = sent.get_mut(&thread) else {
        return Ok(());
    };
    loop {
        let steps = hub.steps(thread, *last)?;
        if steps.is_empty() {
            return Ok(());
        }
        for step in steps {
            *last = step.sequence;
            send(socket, &ServerMessage::Step { thread, step }).await?;
        }
    }
}
