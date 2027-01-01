//! The Git actions of a checkout, here or on a server.

use crate::{
    agent::Provider,
    branches::Branch,
    calls,
    git_actions::{ActionError, Outcome, PullRequest, Request, Runner, Style, Visibility},
    remote::{self, Ask, Reach},
};
use std::path::{Path, PathBuf};

pub enum Repository {
    Here(Runner),
    There {
        root: PathBuf,
        style: Style,
        /// Preferred for what has to be written. The server uses what it has.
        writer: Option<Provider>,
    },
}

impl From<Runner> for Repository {
    fn from(runner: Runner) -> Self {
        Self::Here(runner)
    }
}

fn ask<A: Ask>(root: &Path, call: A, progress: &dyn Fn(&str)) -> Result<A::Answer, ActionError> {
    match remote::reach(root) {
        Reach::There(host) => Ok(remote::ask_host(&*host, call, progress)?),
        Reach::Here => Err(ActionError::Elsewhere),
    }
}

impl Repository {
    pub fn run(&self, request: &Request, progress: &dyn Fn(&str)) -> Result<Outcome, ActionError> {
        match self {
            Self::Here(runner) => runner.run(request, progress),
            Self::There {
                root,
                style,
                writer,
            } => {
                let call = calls::RunGit {
                    request: request.clone(),
                    style: style.clone(),
                    writer: *writer,
                };
                ask(root, call, progress)
            }
        }
    }

    pub fn pull_request(&self) -> Option<PullRequest> {
        match self {
            Self::Here(runner) => runner.pull_request(),
            Self::There { root, .. } => ask(root, calls::FindPullRequest {}, &|_| ()).ok()?,
        }
    }

    pub fn publish(&self, name: &str, visibility: Visibility) -> Result<Outcome, ActionError> {
        match self {
            Self::Here(runner) => runner.publish(name, visibility),
            Self::There { root, .. } => {
                let name = name.to_owned();
                ask(root, calls::Publish { name, visibility }, &|_| ())
            }
        }
    }

    pub fn initialize(&self) -> Result<(), ActionError> {
        match self {
            Self::Here(runner) => runner.initialize(),
            Self::There { root, .. } => ask(root, calls::Initialize {}, &|_| ()),
        }
    }

    pub fn list_branches(&self) -> Result<Vec<Branch>, ActionError> {
        match self {
            Self::Here(runner) => runner.list_branches(runner.root()),
            Self::There { root, .. } => ask(root, calls::Branches {}, &|_| ()),
        }
    }

    pub fn switch_branch(&self, branch: &Branch) -> Result<(), ActionError> {
        match self {
            Self::Here(runner) => runner.switch_branch(branch),
            Self::There { root, .. } => {
                let call = calls::SwitchBranch {
                    name: branch.name.clone(),
                    remote: branch.remote.clone(),
                };
                ask(root, call, &|_| ())
            }
        }
    }

    pub fn create_branch(&self, name: &str) -> Result<(), ActionError> {
        match self {
            Self::Here(runner) => runner.create_branch(name),
            Self::There { root, .. } => {
                let name = name.to_owned();
                ask(root, calls::CreateBranch { name }, &|_| ())
            }
        }
    }
}
