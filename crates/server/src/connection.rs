//! One app's connection. The app says who it is, then sends requests. Steps
//! are always read from the store after the last one sent, never passed on
//! from memory, so nothing is skipped or sent twice.

use crate::{
    Hub, StoreError,
    hub::{HubError, Notice},
    store::now,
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
    Access, ClientMessage, DeviceId, MESSAGE_LIMIT, PATH, Refusal, Request, Sequence,
    ServerMessage, ThreadId, VERSION, Welcome,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::{Semaphore, broadcast::error::RecvError},
    time::{Instant, sleep_until, timeout},
};

/// How long a stranger may take to say who it is.
const HELLO: Duration = Duration::from_secs(10);
/// Apps send something at least every 20 seconds.
const SILENCE: Duration = Duration::from_secs(60);
const SEND: Duration = Duration::from_secs(30);
/// How many may be connected without having said who they are.
const STRANGERS: usize = 16;

#[derive(Clone)]
struct Door {
    hub: Arc<Hub>,
    name: Arc<str>,
    strangers: Arc<Semaphore>,
}

pub fn router(hub: Arc<Hub>, name: &str) -> Router {
    Router::new()
        .route(PATH, any(connect))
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
    let hub = &door.hub;
    let mut notices = hub.notices();
    let mut sent: HashMap<ThreadId, Sequence> = HashMap::new();
    send(&mut socket, &ServerMessage::Overview(hub.overview()?)).await?;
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
                    return refuse(&mut socket, Refusal::Access).await;
                }
                let Ok(ClientMessage::Request { id, request }) = serde_json::from_str(&text) else {
                    return Err(End::Gone);
                };
                if let Request::Follow { thread, after } = &request {
                    sent.insert(*thread, *after);
                    catch_up(hub, &mut socket, *thread, &mut sent).await?;
                }
                let answer = match hub.handle(request) {
                    Ok(answer) => ServerMessage::Answered { id, answer },
                    Err(HubError::Stopping) => return Err(End::Gone),
                    Err(problem) => ServerMessage::Failed { id, problem: problem.to_string() },
                };
                send(&mut socket, &answer).await?;
            }
            notice = notices.recv() => match notice {
                Ok(Notice::Steps(thread)) => {
                    catch_up(hub, &mut socket, thread, &mut sent).await?;
                }
                Ok(Notice::Overview) => {
                    send(&mut socket, &ServerMessage::Overview(hub.overview()?)).await?;
                }
                Ok(Notice::Access) => {
                    if !hub.store().has_access(device)? {
                        return refuse(&mut socket, Refusal::Access).await;
                    }
                }
                Ok(Notice::Stopping) => return Ok(()),
                // Some notices were missed, so look at everything.
                Err(RecvError::Lagged(_)) => {
                    if !hub.store().has_access(device)? {
                        return refuse(&mut socket, Refusal::Access).await;
                    }
                    for thread in sent.keys().copied().collect::<Vec<_>>() {
                        catch_up(hub, &mut socket, thread, &mut sent).await?;
                    }
                    send(&mut socket, &ServerMessage::Overview(hub.overview()?)).await?;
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
