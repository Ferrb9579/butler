//! What a device hears that is put away: which threads have something for the
//! user. It is the whole list each time and not what changed, so a device that
//! was out of reach is right again with the first message.
//!
//! This is a connection of its own, at [`PATH`]. Nothing can be asked on it, a
//! server from before it says so, and it may be quiet for minutes.

use crate::{ProjectId, ThreadId};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const PATH: &str = "/v1/alerts";
/// The server sends a ping after this long. Each one wakes a sleeping phone for
/// a moment, and keeps the way to it open.
pub const QUIET: Duration = Duration::from_secs(4 * 60);

/// What a thread has for the user.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Concern {
    /// The agent waits for a yes or a no.
    Approval,
    /// The agent waits for an answer.
    Question,
    Finished,
    Failed,
    /// The server was restarted while the agent worked. What the user stopped
    /// is not told.
    Stopped,
}

impl Concern {
    /// The agent cannot go on without the user.
    pub fn waits(self) -> bool {
        matches!(self, Self::Approval | Self::Question)
    }
}

/// What the agent said or wants to run is not part of it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Alert {
    pub thread: ThreadId,
    pub project: ProjectId,
    pub project_name: String,
    /// The thread's.
    pub title: String,
    pub concern: Concern,
    /// By the server's clock. A later one in the same thread is something new.
    pub since_millis: u64,
}
