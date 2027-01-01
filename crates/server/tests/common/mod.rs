//! A stand-in agent, and an app that talks to a server.

use butler_agent::{
    AgentEvent, Decision, InteractionMode, RequestId, RuntimeMode, TurnOptions, catalog,
};
use butler_protocol::{
    Address, NewTurn, ProjectId, Provider, Request, Sequence, Step, ThreadId, TurnId, What,
    client::{Connection, News},
};
use std::time::Duration;
use tokio::time::timeout;

/// Stops after each part until it is allowed on, and says which conversation
/// it was asked to resume.
pub const AGENT: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
resumed=no
previous=
for argument in "$@"; do
  [ "$previous" = --resume ] && resumed=$argument
  previous=$argument
done
while read -r line; do
  case "$line" in
    *'"type":"user"'*)
      echo '{"type":"system","subtype":"init","session_id":"native-1"}'
      echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"Resumed: '$resumed'"}]}}'
      echo '{"type":"control_request","request_id":"ask-1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t1","input":{"command":"ls"}}}'
      ;;
    *'"control_response"'*'"behavior"'*)
      echo '{"type":"assistant","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"All done."}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"result":"All done."}'
      ;;
  esac
done
"#;

pub struct App {
    pub token: String,
    pub connection: Connection,
    pub news: async_channel::Receiver<((), News)>,
}

impl App {
    pub fn connect(address: &Address, token: &str) -> Self {
        let (send, news) = async_channel::unbounded();
        Self {
            token: token.into(),
            connection: Connection::keep(address.clone(), token.into(), (), send),
            news,
        }
    }

    pub async fn until<T>(&self, mut wanted: impl FnMut(News) -> Option<T>) -> T {
        timeout(Duration::from_secs(20), async {
            loop {
                if let Some(found) = wanted(self.news.recv().await.unwrap().1) {
                    return found;
                }
            }
        })
        .await
        .expect("the news did not come")
    }

    /// The steps up to and including the one that is wanted.
    pub async fn steps(&self, last: impl Fn(&What) -> bool) -> Vec<Step> {
        let mut steps = Vec::new();
        self.until(|news| {
            let News::Step(_, step) = news else {
                return None;
            };
            let found = last(&step.what);
            steps.push(step);
            found.then_some(())
        })
        .await;
        steps
    }

    pub fn follow(&self, thread: ThreadId, after: Sequence) {
        self.connection.request(Request::Follow { thread, after });
    }
}

pub fn asks(what: &What) -> bool {
    matches!(
        what,
        What::Agent {
            event: AgentEvent::ApprovalRequested(_)
        }
    )
}

pub fn ends(what: &What) -> bool {
    matches!(
        what,
        What::Agent {
            event: AgentEvent::TurnFinished(_)
        }
    )
}

pub fn approve(thread: ThreadId) -> Request {
    Request::Decide {
        thread,
        request: RequestId::new("ask-1"),
        decision: Decision::Approve,
    }
}

pub fn start(project: ProjectId, thread: ThreadId, turn: TurnId) -> Request {
    Request::StartTurn {
        thread,
        project: Some(project),
        new: NewTurn {
            turn,
            text: "Do it".into(),
            pictures: vec![],
            options: TurnOptions {
                model: catalog::default_choice(Provider::Claude),
                runtime: RuntimeMode::ApprovalRequired,
                interaction: InteractionMode::Default,
            },
            context: None,
            fresh: false,
        },
    }
}
