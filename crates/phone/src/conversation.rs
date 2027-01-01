//! A thread as the phone shows it, built from the server's numbered steps.

use butler_agent::{Item, UserQuestions, catalog};
use butler_protocol::{AgentEvent, Approval, RequestId, Sequence, Step, TurnId, TurnOptions, What};
use std::rc::Rc;

pub use butler_agent::Turn;

/// One message of the user with everything the agent did for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Exchange {
    pub id: TurnId,
    pub prompt: String,
    pub pictures: usize,
    pub options: TurnOptions,
    pub turn: Turn,
}

/// What the agent waits for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Ask {
    Approval(Approval),
    Questions(UserQuestions),
}

impl Ask {
    pub fn request(&self) -> &RequestId {
        match self {
            Self::Approval(approval) => &approval.request,
            Self::Questions(questions) => &questions.request,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Conversation {
    pub last: Sequence,
    /// Shared with what is on the screen, so a long chat is not copied for
    /// every word that arrives.
    pub exchanges: Vec<Rc<Exchange>>,
    /// The oldest first.
    pub asks: Vec<Ask>,
}

impl Conversation {
    /// Steps come in order, but after a lost connection some come again.
    pub fn apply(&mut self, step: &Step) {
        if step.sequence <= self.last {
            return;
        }
        self.last = step.sequence;
        match &step.what {
            What::TurnStarted {
                turn,
                text,
                options,
                pictures,
            } => self.exchanges.push(Rc::new(Exchange {
                id: *turn,
                prompt: text.clone(),
                pictures: *pictures,
                options: options.clone(),
                turn: Turn::started(step.at_millis),
            })),
            What::Steered { text, .. } => {
                if let Some(exchange) = self.exchanges.last_mut() {
                    let items = &mut Rc::make_mut(exchange).turn.items;
                    items.push(Item::Steer { text: text.clone() });
                }
            }
            What::Settled { request } => self.settle(request),
            What::Agent { event } => self.hear(event, step.at_millis),
        }
    }

    fn hear(&mut self, event: &AgentEvent, at_millis: u64) {
        match event {
            AgentEvent::ApprovalRequested(approval) => {
                self.asks.push(Ask::Approval(approval.clone()));
            }
            AgentEvent::QuestionsAsked(questions) => {
                self.asks.push(Ask::Questions(questions.clone()));
            }
            AgentEvent::RequestWithdrawn(request) => self.settle(request),
            AgentEvent::TurnFinished(_) => self.asks.clear(),
            AgentEvent::Models(models) => {
                for model in models {
                    catalog::offer(model);
                }
            }
            _ => {}
        }
        if let Some(exchange) = self.exchanges.last_mut() {
            Rc::make_mut(exchange).turn.apply(event, at_millis);
        }
    }

    /// Also called as soon as the user has answered, before the server says so.
    pub fn settle(&mut self, request: &RequestId) {
        self.asks.retain(|ask| ask.request() != request);
    }

    pub fn running(&self) -> Option<&Exchange> {
        let last = self.exchanges.last()?;
        last.turn.is_running().then_some(last)
    }

    pub fn has(&self, turn: TurnId) -> bool {
        self.exchanges.iter().any(|exchange| exchange.id == turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use butler_agent::{ApprovalKind, ItemId, TurnOutcome, TurnState};
    use butler_protocol::Provider;

    fn told(steps: impl IntoIterator<Item = What>) -> Conversation {
        let mut conversation = Conversation::default();
        for (index, what) in steps.into_iter().enumerate() {
            conversation.apply(&Step {
                sequence: Sequence(index as u64 + 1),
                at_millis: index as u64 * 1000,
                what,
            });
        }
        conversation
    }

    fn started(text: &str) -> What {
        What::TurnStarted {
            turn: TurnId::new(),
            text: text.into(),
            options: TurnOptions {
                model: catalog::default_choice(Provider::Claude),
                runtime: Default::default(),
                interaction: Default::default(),
            },
            pictures: 0,
        }
    }

    fn agent(event: AgentEvent) -> What {
        What::Agent { event }
    }

    fn says(text: &str) -> What {
        agent(AgentEvent::AssistantDelta {
            id: ItemId::new("a"),
            text: text.into(),
        })
    }

    fn asks(id: &str) -> What {
        agent(AgentEvent::ApprovalRequested(Approval {
            request: RequestId::new(id),
            kind: ApprovalKind::Command,
            detail: "ls".into(),
            reason: None,
        }))
    }

    #[test]
    fn a_step_that_comes_twice_counts_once() {
        let mut conversation = told([started("Hi"), says("Hel"), says("lo")]);
        conversation.apply(&Step {
            sequence: Sequence(3),
            at_millis: 9,
            what: says("lo"),
        });
        assert_eq!(conversation.exchanges[0].turn.answer(), "Hello");
        assert_eq!(conversation.last, Sequence(3));
    }

    #[test]
    fn an_ask_goes_away_when_any_device_settles_it_or_the_turn_ends() {
        let settled = What::Settled {
            request: RequestId::new("1"),
        };
        let conversation = told([started("Hi"), asks("1"), asks("2"), settled]);
        let left: Vec<_> = conversation.asks.iter().map(Ask::request).collect();
        assert_eq!(left, [&RequestId::new("2")]);
        assert!(conversation.running().is_some());

        let ended = agent(AgentEvent::TurnFinished(TurnOutcome::Interrupted));
        let conversation = told([started("Hi"), asks("1"), ended]);
        assert!(conversation.asks.is_empty() && conversation.running().is_none());
        let turn = &conversation.exchanges[0].turn;
        assert_eq!(turn.state, TurnState::Interrupted);
        assert_eq!(turn.elapsed_millis(0), 2000);
    }
}
