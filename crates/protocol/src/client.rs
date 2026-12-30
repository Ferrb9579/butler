//! A connection that an app keeps to its server. It comes back by itself, and
//! then asks for the steps it missed and repeats what was not answered.

use crate::{
    Access, Address, Answered, ClientMessage, MESSAGE_LIMIT, Overview, Refusal, Request, Sequence,
    ServerMessage, Step, ThreadId, VERSION, Welcome,
};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::mpsc,
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{self, Message, protocol::WebSocketConfig},
};

const PATIENCE: Duration = Duration::from_secs(15);
const PING: Duration = Duration::from_secs(20);
/// Without a word for this long, the connection is taken as lost.
const SILENCE: Duration = Duration::from_secs(50);
const LONGEST_PAUSE: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Could not reach the server: {0}")]
    Unreachable(#[from] Box<tungstenite::Error>),
    #[error("The server did not answer.")]
    Silent,
    #[error("That address answered, but not as a Butler server.")]
    Stranger,
    #[error(transparent)]
    Refused(#[from] Refusal),
}

impl From<tungstenite::Error> for ConnectError {
    fn from(error: tungstenite::Error) -> Self {
        Box::new(error).into()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    Connecting,
    Connected,
    /// It keeps trying.
    Lost {
        problem: String,
    },
    /// Trying again would not help.
    Refused(Refusal),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum News {
    Status(Status),
    Overview(Overview),
    /// In order, each step once.
    Step(ThreadId, Step),
    Answered(Request, Answered),
    Failed(Request, String),
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn greet(address: &Address, access: Access) -> Result<(Socket, Welcome), ConnectError> {
    // Only the first call does something; another provider in place is as good.
    #[expect(deprecated, reason = "the app's other requests use ring too")]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = WebSocketConfig::default()
        .max_message_size(Some(MESSAGE_LIMIT))
        .max_frame_size(Some(MESSAGE_LIMIT));
    let talk = async {
        let (mut socket, _) =
            connect_async_with_config(address.as_str(), Some(config), true).await?;
        let hello = ClientMessage::Hello {
            version: VERSION,
            access,
        };
        socket.send(message(&hello)).await?;
        loop {
            match read(socket.next().await)? {
                Some(ServerMessage::Welcome(welcome)) => return Ok((socket, welcome)),
                Some(ServerMessage::Refused { reason }) => return Err(reason.into()),
                Some(_) => return Err(ConnectError::Stranger),
                None => {}
            }
        }
    };
    timeout(PATIENCE, talk)
        .await
        .map_err(|_| ConnectError::Silent)?
}

/// Trade a code for this device's own access.
pub async fn pair(address: &Address, code: &str, device: &str) -> Result<Welcome, ConnectError> {
    let access = Access::Code {
        code: code.to_owned(),
        device: device.to_owned(),
    };
    let (mut socket, welcome) = greet(address, access).await?;
    let _ = socket.close(None).await;
    Ok(welcome)
}

fn message(message: &ClientMessage) -> Message {
    let text = serde_json::to_string(message).expect("messages have only text keys");
    Message::text(text)
}

/// None for what carries no news, such as a pong.
fn read(
    received: Option<Result<Message, tungstenite::Error>>,
) -> Result<Option<ServerMessage>, ConnectError> {
    match received {
        None | Some(Ok(Message::Close(_))) => Err(tungstenite::Error::ConnectionClosed.into()),
        Some(Err(error)) => Err(error.into()),
        Some(Ok(Message::Text(text))) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| ConnectError::Stranger),
        Some(Ok(_)) => Ok(None),
    }
}

/// Dropping it ends the connection. The server carries on with its work.
#[derive(Debug)]
pub struct Connection {
    requests: mpsc::UnboundedSender<Request>,
}

impl Connection {
    /// Must be called inside a Tokio runtime. News comes with `tag`.
    pub fn keep<T: Clone + Send + Sync + 'static>(
        address: Address,
        token: String,
        tag: T,
        news: async_channel::Sender<(T, News)>,
    ) -> Self {
        let (requests, inbox) = mpsc::unbounded_channel();
        tokio::spawn(
            Keeper {
                address,
                token,
                tag,
                news,
                following: HashMap::new(),
                unanswered: BTreeMap::new(),
                next: 0,
            }
            .run(inbox),
        );
        Self { requests }
    }

    /// Sent now, or once the server can be reached.
    pub fn request(&self, request: Request) {
        // The keeper ends only when this is dropped or access is refused.
        let _ = self.requests.send(request);
    }
}

struct Keeper<T> {
    address: Address,
    token: String,
    tag: T,
    news: async_channel::Sender<(T, News)>,
    following: HashMap<ThreadId, Sequence>,
    unanswered: BTreeMap<u64, Request>,
    next: u64,
}

impl<T: Clone + Send + Sync> Keeper<T> {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Request>) {
        let mut pause = Duration::from_millis(500);
        loop {
            self.tell(News::Status(Status::Connecting)).await;
            let access = Access::Token {
                token: self.token.clone(),
            };
            let problem = match greet(&self.address, access).await {
                Ok((socket, _)) => {
                    self.tell(News::Status(Status::Connected)).await;
                    pause = Duration::from_millis(500);
                    match self.talk(socket, &mut inbox).await {
                        Ok(()) => return,
                        Err(problem) => problem,
                    }
                }
                Err(problem) => problem,
            };
            if let ConnectError::Refused(refusal) = problem {
                self.tell(News::Status(Status::Refused(refusal))).await;
                return;
            }
            let problem = problem.to_string();
            self.tell(News::Status(Status::Lost { problem })).await;
            let again = Instant::now() + pause;
            pause = (pause * 2).min(LONGEST_PAUSE);
            loop {
                tokio::select! {
                    () = sleep_until(again) => break,
                    request = inbox.recv() => match request {
                        Some(request) => { self.take(request); }
                        None => return,
                    }
                }
            }
        }
    }

    async fn tell(&self, news: News) {
        let _ = self.news.send((self.tag.clone(), news)).await;
    }

    /// Keep it until it is answered, and say how to send it.
    fn take(&mut self, request: Request) -> Message {
        if let Request::Follow { thread, after } = request {
            // Never go back over what was delivered.
            let seen = self.following.entry(thread).or_insert(after);
            *seen = (*seen).max(after);
        }
        self.next += 1;
        let id = self.next;
        let sent = message(&ClientMessage::Request {
            id,
            request: request.clone(),
        });
        if !matches!(request, Request::Follow { .. }) {
            self.unanswered.insert(id, request);
        }
        sent
    }

    /// Ends well when the app no longer wants the connection.
    async fn talk(
        &mut self,
        mut socket: Socket,
        inbox: &mut mpsc::UnboundedReceiver<Request>,
    ) -> Result<(), ConnectError> {
        for (id, request) in &self.unanswered {
            let request = request.clone();
            let again = ClientMessage::Request { id: *id, request };
            socket.send(message(&again)).await?;
        }
        for (thread, after) in self.following.clone() {
            let follow = self.take(Request::Follow { thread, after });
            socket.send(follow).await?;
        }
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                received = socket.next() => {
                    heard = Instant::now();
                    if let Some(message) = read(received)? {
                        self.hear(message).await?;
                    }
                }
                request = inbox.recv() => match request {
                    Some(request) => {
                        let sent = self.take(request);
                        socket.send(sent).await?;
                    }
                    None => {
                        let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
                        return Ok(());
                    }
                },
                () = sleep(PING) => socket.send(Message::Ping(Default::default())).await?,
                () = sleep_until(heard + SILENCE) => return Err(ConnectError::Silent),
            }
        }
    }

    async fn hear(&mut self, message: ServerMessage) -> Result<(), ConnectError> {
        let news = match message {
            ServerMessage::Overview(overview) => News::Overview(overview),
            ServerMessage::Step { thread, step } => {
                let Some(seen) = self.following.get_mut(&thread) else {
                    return Ok(());
                };
                if step.sequence <= *seen {
                    return Ok(());
                }
                *seen = step.sequence;
                News::Step(thread, step)
            }
            ServerMessage::Answered { id, answer } => match self.unanswered.remove(&id) {
                Some(request) => News::Answered(request, answer),
                None => return Ok(()),
            },
            ServerMessage::Failed { id, problem } => match self.unanswered.remove(&id) {
                Some(request) => News::Failed(request, problem),
                None => return Ok(()),
            },
            ServerMessage::Refused { reason } => return Err(reason.into()),
            ServerMessage::Welcome(_) => return Err(ConnectError::Stranger),
        };
        self.tell(news).await;
        Ok(())
    }
}
