use crate::profile::Provider;
use std::{io, path::PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AgentError {
    #[error("{} is not installed. Install the {program} command, then try again.", .provider.label())]
    NotInstalled {
        provider: Provider,
        program: &'static str,
    },
    #[error("The project folder {} is no longer available.", .0.display())]
    WorkspaceMissing(PathBuf),
    #[error("Could not start {}: {source}", .provider.label())]
    Spawn {
        provider: Provider,
        #[source]
        source: io::Error,
    },
    #[error("Could not write to {}: {source}", .provider.label())]
    Write {
        provider: Provider,
        #[source]
        source: io::Error,
    },
    #[error("Could not read the image {}: {source}", .path.display())]
    Image {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("Unsupported image format: {}", .0.display())]
    ImageFormat(PathBuf),
    #[error("The agent sent a message Butler could not read: {0}")]
    Protocol(#[from] serde_json::Error),
    #[error("{0}")]
    Rejected(String),
}
