//! A connection that an app keeps to its server. It comes back by itself, and
//! then asks for what it missed and repeats what was not answered, except for
//! work in a project: whoever waits for that is told that it got lost.

use crate::{
    Access, Address, Alert, Answered, Bytes, Call, ClientMessage, FaultKind, MESSAGE_LIMIT,
    NewTerminal, Overview, ProjectId, Refusal, Request, Sequence, ServerMessage, Step, TerminalId,
    TerminalNews, TerminalPlace, TerminalSize, ThreadId, VERSION, Welcome,
};
use butler_workspace::{
    remote::{Fault, Host},
    terminal_worker::{Feed, Line, LineInput, RejectedInput, SessionStatus, TerminalWorker},
};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::mpsc,
    time::{Instant, sleep, sleep_until, timeout, timeout_at},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{self, Message, protocol::WebSocketConfig},
};

const PATIENCE: Duration = Duration::from_secs(15);
const PING: Duration = Duration::from_secs(20);
/// Without a word for this long, the connection is taken as lost.
const SILENCE: Duration = Duration::from_secs(50);
/// The same, right after the app was away.
const WOKEN: Duration = Duration::from_secs(4);
/// A server that cannot be reached is not waited for when nobody looks.
const LAST_TRY: Duration = Duration::from_secs(10);
const SHORTEST_PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Could not reach the server: {0}")]
    Unreachable(#[from] Box<tungstenite::Error>),
    #[error("The server did not answer.")]
    Silent,
    #[error("That address answered, but not as a Butler server.")]
    Stranger,
    #[error("The server is too old for alerts. Update it.")]
    NoAlerts,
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

#[derive(Clone, Debug)]
pub enum News {
    Status(Status),
    Overview(Overview),
    /// In order. After a second `Follow`, earlier ones can come again.
    Step(ThreadId, Step),
    Answered(Request, Answered),
    Failed(Request, String),
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn greet(address: &str, access: Access) -> Result<(Socket, Welcome), ConnectError> {
    // Only the first call does something; another provider in place is as good.
    #[expect(deprecated, reason = "the app's other requests use ring too")]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let config = WebSocketConfig::default()
        .max_message_size(Some(MESSAGE_LIMIT))
        .max_frame_size(Some(MESSAGE_LIMIT));
    let talk = async {
        let (mut socket, _) = connect_async_with_config(address, Some(config), true).await?;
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
    let (mut socket, welcome) = greet(address.as_str(), access).await?;
    let _ = socket.close(None).await;
    Ok(welcome)
}

/// A connection that only tells which threads have something for the user. The
/// caller keeps it, since when to try again depends on what the phone allows.
#[derive(Debug)]
pub struct Listener {
    socket: Socket,
    /// When an answer to `probe` has to be there.
    answer_by: Option<Instant>,
}

impl Listener {
    pub async fn open(address: &Address, token: String) -> Result<Self, ConnectError> {
        let access = Access::Token { token };
        match greet(address.for_alerts().as_str(), access).await {
            Ok((socket, _)) => Ok(Self {
                socket,
                answer_by: None,
            }),
            Err(ConnectError::Unreachable(problem)) => Err(match *problem {
                tungstenite::Error::Http(ref answer) if answer.status() == 404 => {
                    ConnectError::NoAlerts
                }
                _ => ConnectError::Unreachable(problem),
            }),
            Err(problem) => Err(problem),
        }
    }

    /// Waits for the next list, for as long as it takes. Can be dropped and
    /// called again without losing one.
    pub async fn next(&mut self) -> Result<Vec<Alert>, ConnectError> {
        loop {
            let received = match self.answer_by {
                Some(by) => timeout_at(by, self.socket.next())
                    .await
                    .map_err(|_| ConnectError::Silent)?,
                None => self.socket.next().await,
            };
            self.answer_by = None;
            match read(received)? {
                Some(ServerMessage::Alerts { alerts }) => return Ok(alerts),
                Some(ServerMessage::Refused { reason }) => return Err(reason.into()),
                Some(_) => return Err(ConnectError::Stranger),
                None => {}
            }
        }
    }

    /// A connection can die unnoticed, above all while a phone sleeps. After
    /// this, `next` fails unless the server is heard soon.
    pub async fn probe(&mut self) -> Result<(), ConnectError> {
        self.answer_by
            .get_or_insert_with(|| Instant::now() + PATIENCE);
        timeout(
            PATIENCE,
            self.socket.send(Message::Ping(Default::default())),
        )
        .await
        .map_err(|_| ConnectError::Silent)??;
        Ok(())
    }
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

/// What the keeper is asked for.
enum Wish {
    /// Nobody looks at the app. Close the connection once all is answered.
    Rest,
    /// Somebody looks again. Be connected soon.
    Wake,
    /// Repeated until it is answered.
    Request(Request),
    Work {
        project: ProjectId,
        call: Call,
        reply: async_channel::Sender<Reply>,
    },
    Show {
        terminal: TerminalId,
        feed: Feed,
    },
    Terminal(TerminalId, LineInput),
}

enum Reply {
    Progress(String),
    Done(Result<serde_json::Value, Fault>),
}

/// Dropping it ends the connection. The server carries on with its work.
#[derive(Debug)]
pub struct Connection {
    wishes: mpsc::UnboundedSender<Wish>,
    connected: Arc<AtomicBool>,
}

impl Connection {
    /// Must be called inside a Tokio runtime. News comes with `tag`.
    pub fn keep<T: Clone + Send + Sync + 'static>(
        address: Address,
        token: String,
        tag: T,
        news: async_channel::Sender<(T, News)>,
    ) -> Self {
        let (wishes, inbox) = mpsc::unbounded_channel();
        let connected = Arc::new(AtomicBool::new(false));
        tokio::spawn(
            Keeper {
                address,
                token,
                tag,
                news,
                connected: connected.clone(),
                following: HashMap::new(),
                unanswered: BTreeMap::new(),
                working: BTreeMap::new(),
                terminals: HashMap::new(),
                resting: None,
                next: 0,
            }
            .run(inbox),
        );
        Self { wishes, connected }
    }

    /// Sent now, or once the server can be reached.
    pub fn request(&self, request: Request) {
        // The keeper ends only when this is dropped or access is refused.
        let _ = self.wishes.send(Wish::Request(request));
    }

    /// For a phone whose app is no longer on the screen. What was asked for is
    /// still seen to, then the connection closes until `wake`.
    pub fn rest(&self) {
        let _ = self.wishes.send(Wish::Rest);
    }

    /// Connects at once. One that looks open may have died unnoticed while the
    /// device slept, so the server has to answer soon to keep it.
    pub fn wake(&self) {
        let _ = self.wishes.send(Wish::Wake);
    }

    /// The way to one of the server's projects, as long as this lives.
    pub fn project(&self, project: ProjectId) -> RemoteProject {
        RemoteProject {
            wishes: self.wishes.downgrade(),
            connected: self.connected.clone(),
            project,
        }
    }
}

#[derive(Clone)]
pub struct RemoteProject {
    wishes: mpsc::WeakUnboundedSender<Wish>,
    connected: Arc<AtomicBool>,
    project: ProjectId,
}

impl fmt::Debug for RemoteProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("RemoteProject").field(&self.project).finish()
    }
}

fn unreachable(message: impl Into<String>) -> Fault {
    Fault::new(FaultKind::Unreachable, message)
}

impl RemoteProject {
    fn wish(&self, wish: Wish) -> Result<(), Fault> {
        self.wishes
            .upgrade()
            .and_then(|wishes| wishes.send(wish).ok())
            .ok_or_else(|| unreachable("This computer is not connected to that server any more."))
    }

    /// Waits for the answer.
    pub fn ask(&self, call: Call, progress: &dyn Fn(&str)) -> Result<serde_json::Value, Fault> {
        let (reply, answers) = async_channel::unbounded();
        self.wish(Wish::Work {
            project: self.project,
            call,
            reply,
        })?;
        loop {
            match answers.recv_blocking() {
                Ok(Reply::Progress(line)) => progress(&line),
                Ok(Reply::Done(result)) => return result,
                Err(_) => return Err(unreachable("The connection to the server has ended.")),
            }
        }
    }

    pub fn open_terminal(
        &self,
        terminal: TerminalId,
        thread: ThreadId,
        place: TerminalPlace,
        size: TerminalSize,
    ) -> Result<TerminalWorker, Fault> {
        self.wish(Wish::Request(Request::OpenTerminal(NewTerminal {
            terminal,
            project: self.project,
            thread,
            place,
            size,
        })))?;
        self.show_terminal(terminal, size)
    }

    /// One that is already open, with what the server still has of it.
    pub fn show_terminal(
        &self,
        terminal: TerminalId,
        size: TerminalSize,
    ) -> Result<TerminalWorker, Fault> {
        let line = RemoteLine {
            wishes: self.wishes.clone(),
            connected: self.connected.clone(),
            terminal,
        };
        let (worker, feed) = TerminalWorker::elsewhere(size.into(), Box::new(line));
        self.wish(Wish::Show { terminal, feed })?;
        Ok(worker)
    }
}

impl Host for RemoteProject {
    fn ask(&self, call: Call, progress: &dyn Fn(&str)) -> Result<serde_json::Value, Fault> {
        Self::ask(self, call, progress)
    }
}

struct RemoteLine {
    wishes: mpsc::WeakUnboundedSender<Wish>,
    connected: Arc<AtomicBool>,
    terminal: TerminalId,
}

impl Line for RemoteLine {
    fn send(&self, input: LineInput) -> Result<(), RejectedInput> {
        // What is typed is not kept for later, when it may no longer fit.
        if matches!(input, LineInput::Data(_)) && !self.connected.load(Ordering::Acquire) {
            return Err(RejectedInput::Full);
        }
        self.wishes
            .upgrade()
            .and_then(|wishes| wishes.send(Wish::Terminal(self.terminal, input)).ok())
            .ok_or(RejectedInput::Closed)
    }
}

enum Ended {
    Dropped,
    Asleep,
}

/// A terminal that this app shows.
struct Shown {
    feed: Feed,
    /// How many bytes came so far.
    seen: u64,
    /// How many of them still wait to be drawn.
    waiting: u64,
}

/// Work that somebody waits for.
struct Waiting {
    writes: bool,
    reply: async_channel::Sender<Reply>,
}

struct Keeper<T> {
    address: Address,
    token: String,
    tag: T,
    news: async_channel::Sender<(T, News)>,
    following: HashMap<ThreadId, Sequence>,
    connected: Arc<AtomicBool>,
    unanswered: BTreeMap<u64, Request>,
    /// What was sent, or waits for the first connection, and is not repeated.
    working: BTreeMap<u64, (Waiting, Option<Request>)>,
    terminals: HashMap<TerminalId, Shown>,
    /// Since when nobody looks.
    resting: Option<Instant>,
    next: u64,
}

impl<T: Clone + Send + Sync> Keeper<T> {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Wish>) {
        let mut pause = SHORTEST_PAUSE;
        loop {
            while self.may_sleep() {
                match inbox.recv().await {
                    // Connecting starts with what was noted.
                    Some(wish) => drop(self.take(wish)),
                    None => return,
                }
            }
            self.tell(News::Status(Status::Connecting)).await;
            let access = Access::Token {
                token: self.token.clone(),
            };
            let problem = match greet(self.address.as_str(), access).await {
                Ok((socket, _)) => {
                    self.connected.store(true, Ordering::Release);
                    self.tell(News::Status(Status::Connected)).await;
                    pause = SHORTEST_PAUSE;
                    let ended = self.talk(socket, &mut inbox).await;
                    self.connected.store(false, Ordering::Release);
                    match ended {
                        Ok(Ended::Dropped) => return,
                        Ok(Ended::Asleep) => continue,
                        Err(problem) => problem,
                    }
                }
                Err(problem) => problem,
            };
            self.give_up(&problem);
            if let ConnectError::Refused(refusal) = problem {
                for shown in self.terminals.values() {
                    shown.feed.status(SessionStatus::Lost);
                }
                self.tell(News::Status(Status::Refused(refusal))).await;
                return;
            }
            let problem = problem.to_string();
            self.tell(News::Status(Status::Lost { problem })).await;
            let mut again = Instant::now() + pause;
            pause = (pause * 2).min(LONGEST_PAUSE);
            loop {
                tokio::select! {
                    () = sleep_until(again) => break,
                    wish = inbox.recv() => match wish {
                        Some(wish) => {
                            if matches!(wish, Wish::Work { .. }) {
                                // Somebody waits for this.
                                again = again.min(Instant::now() + SHORTEST_PAUSE);
                            }
                            if matches!(wish, Wish::Wake) {
                                again = Instant::now();
                                pause = SHORTEST_PAUSE;
                            }
                            self.take(wish);
                        }
                        None => return,
                    }
                }
            }
        }
    }

    fn may_sleep(&self) -> bool {
        self.resting.is_some_and(|since| {
            let idle = self.unanswered.is_empty() && self.working.is_empty();
            idle || since.elapsed() > LAST_TRY
        })
    }

    async fn tell(&self, news: News) {
        let _ = self.news.send((self.tag.clone(), news)).await;
    }

    /// Tell those who wait that their work got lost.
    fn give_up(&mut self, problem: &ConnectError) {
        for (waiting, unsent) in std::mem::take(&mut self.working).into_values() {
            let message = if unsent.is_some() {
                problem.to_string()
            } else if waiting.writes {
                "The connection to the server was lost. It may still have done this.".into()
            } else {
                "The connection to the server was lost.".into()
            };
            let _ = waiting
                .reply
                .try_send(Reply::Done(Err(unreachable(message))));
        }
    }

    /// Notes what has to happen with it. While connected, the returned
    /// messages go out at once; otherwise the next connection starts with
    /// what was noted.
    fn take(&mut self, wish: Wish) -> Option<Message> {
        let request = match wish {
            Wish::Rest => {
                self.resting.get_or_insert_with(Instant::now);
                return None;
            }
            Wish::Wake => {
                self.resting = None;
                return None;
            }
            Wish::Request(request) => request,
            Wish::Work {
                project,
                call,
                reply,
            } => {
                let waiting = Waiting {
                    writes: call.writes(),
                    reply,
                };
                let request = Request::Work { project, call };
                let id = self.number();
                if self.connected.load(Ordering::Acquire) {
                    self.working.insert(id, (waiting, None));
                    return Some(message(&ClientMessage::Request { id, request }));
                }
                self.working.insert(id, (waiting, Some(request)));
                return None;
            }
            Wish::Show { terminal, feed } => {
                self.terminals.insert(
                    terminal,
                    Shown {
                        feed,
                        seen: 0,
                        waiting: 0,
                    },
                );
                return Some(self.once(Request::FollowTerminal { terminal, after: 0 }));
            }
            Wish::Terminal(terminal, LineInput::Data(data)) => {
                let input = Bytes(data);
                return Some(self.once(Request::TypeInTerminal { terminal, input }));
            }
            Wish::Terminal(terminal, LineInput::Resize(size)) => Request::ResizeTerminal {
                terminal,
                size: size.into(),
            },
            Wish::Terminal(terminal, LineInput::Drawn(drawn)) => {
                let shown = self.terminals.get_mut(&terminal)?;
                shown.waiting = shown.waiting.saturating_sub(drawn as u64);
                let bytes = shown.seen - shown.waiting.min(shown.seen);
                return Some(self.once(Request::DrewTerminal { terminal, bytes }));
            }
            Wish::Terminal(terminal, LineInput::Close) => {
                self.terminals.remove(&terminal);
                Request::CloseTerminal { terminal }
            }
            Wish::Terminal(terminal, LineInput::Leave) => {
                self.terminals.remove(&terminal);
                return Some(self.once(Request::LeaveTerminal { terminal }));
            }
        };
        if let Request::Follow { thread, after } = request {
            // The app may ask again for what it did not keep.
            self.following.insert(thread, after);
            return Some(self.once(Request::Follow { thread, after }));
        }
        let id = self.number();
        self.unanswered.insert(id, request.clone());
        Some(message(&ClientMessage::Request { id, request }))
    }

    fn number(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn once(&mut self, request: Request) -> Message {
        let id = self.number();
        message(&ClientMessage::Request { id, request })
    }

    /// Ends well when the app no longer wants the connection, or not now.
    async fn talk(
        &mut self,
        mut socket: Socket,
        inbox: &mut mpsc::UnboundedReceiver<Wish>,
    ) -> Result<Ended, ConnectError> {
        for (id, request) in &self.unanswered {
            let request = request.clone();
            let again = ClientMessage::Request { id: *id, request };
            socket.send(message(&again)).await?;
        }
        for (id, (_, unsent)) in &mut self.working {
            if let Some(request) = unsent.take() {
                let first = ClientMessage::Request { id: *id, request };
                socket.send(message(&first)).await?;
            }
        }
        for (thread, after) in self.following.clone() {
            let follow = self.once(Request::Follow { thread, after });
            socket.send(follow).await?;
        }
        let shown = self.terminals.iter().map(|(id, shown)| (*id, shown.seen));
        for (terminal, after) in shown.collect::<Vec<_>>() {
            let follow = self.once(Request::FollowTerminal { terminal, after });
            socket.send(follow).await?;
        }
        let mut deadline = Instant::now() + SILENCE;
        loop {
            if self.may_sleep() {
                let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
                return Ok(Ended::Asleep);
            }
            tokio::select! {
                received = socket.next() => {
                    deadline = Instant::now() + SILENCE;
                    if let Some(message) = read(received)? {
                        self.hear(message).await?;
                    }
                }
                wish = inbox.recv() => match wish {
                    Some(wish) => {
                        if matches!(wish, Wish::Wake) {
                            deadline = deadline.min(Instant::now() + WOKEN);
                            socket.send(Message::Ping(Default::default())).await?;
                        }
                        if let Some(sent) = self.take(wish) {
                            socket.send(sent).await?;
                        }
                    }
                    None => {
                        let _ = timeout(Duration::from_secs(1), socket.close(None)).await;
                        return Ok(Ended::Dropped);
                    }
                },
                () = sleep(PING) => socket.send(Message::Ping(Default::default())).await?,
                () = sleep_until(deadline) => return Err(ConnectError::Silent),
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
            ServerMessage::Progress { id, line } => {
                if let Some((waiting, _)) = self.working.get(&id) {
                    let _ = waiting.reply.try_send(Reply::Progress(line));
                }
                return Ok(());
            }
            ServerMessage::Terminal { terminal, news } => {
                self.show(terminal, news);
                return Ok(());
            }
            ServerMessage::Answered {
                id,
                answer: Answered::Work { answer },
            } => {
                self.finish(id, Ok(answer));
                return Ok(());
            }
            ServerMessage::Answered { id, answer } => match self.unanswered.remove(&id) {
                Some(request) => News::Answered(request, answer),
                None => return Ok(()),
            },
            ServerMessage::Failed { id, kind, problem } => match self.unanswered.remove(&id) {
                Some(Request::OpenTerminal(new)) => {
                    if let Some(shown) = self.terminals.remove(&new.terminal) {
                        shown.feed.status(SessionStatus::Failed(problem));
                    }
                    return Ok(());
                }
                Some(request) => News::Failed(request, problem),
                None => {
                    let kind = kind.unwrap_or(FaultKind::Other);
                    self.finish(id, Err(Fault::new(kind, problem)));
                    return Ok(());
                }
            },
            ServerMessage::Refused { reason } => return Err(reason.into()),
            ServerMessage::Welcome(_) | ServerMessage::Alerts { .. } => {
                return Err(ConnectError::Stranger);
            }
        };
        self.tell(news).await;
        Ok(())
    }

    fn finish(&mut self, id: u64, result: Result<serde_json::Value, Fault>) {
        if let Some((waiting, _)) = self.working.remove(&id) {
            let _ = waiting.reply.try_send(Reply::Done(result));
        }
    }

    fn show(&mut self, terminal: TerminalId, news: TerminalNews) {
        let Some(shown) = self.terminals.get_mut(&terminal) else {
            return;
        };
        match news {
            TerminalNews::Output {
                from,
                bytes: Bytes(bytes),
            } => {
                let end = from + bytes.len() as u64;
                if end <= shown.seen {
                    return;
                }
                if from > shown.seen {
                    shown.feed.reset();
                }
                let known = usize::try_from(shown.seen.saturating_sub(from)).unwrap_or(0);
                shown.feed.status(SessionStatus::Running);
                shown.waiting += (bytes.len() - known) as u64;
                shown.feed.output(bytes[known..].to_vec());
                shown.seen = end;
            }
            TerminalNews::Resized { size } => shown.feed.resized(size.into()),
            TerminalNews::Ended { code, problem } => {
                shown.feed.status(match code {
                    Some(code) => SessionStatus::Exited(code),
                    None => problem.map_or(SessionStatus::Lost, SessionStatus::Failed),
                });
                self.terminals.remove(&terminal);
            }
        }
    }
}
