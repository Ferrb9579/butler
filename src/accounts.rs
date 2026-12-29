//! More than one sign-in for a provider, and the environment variables each
//! runs with. A sign-in lives in a folder of its own, where the agent's own
//! program puts it; Butler never sees it. Pinned T3 ProviderInstanceRegistry.ts.

use crate::profile::Provider;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

const FILE: &str = "provider-accounts.json";
/// The account that needs no folder: the agent's usual sign-in.
pub const USUAL: &str = "";

pub type Environment = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Account {
    /// `USUAL` for the first one. Threads keep it.
    pub id: String,
    pub name: String,
    /// Where the agent keeps this sign-in and its own records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Environment::is_empty")]
    pub variables: Environment,
}

#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    #[error("Could not save the accounts: {0}")]
    Io(#[from] io::Error),
    #[error("Could not read the accounts: {0}")]
    Unreadable(#[from] serde_json::Error),
    #[error("Write it as NAME=value. A name has letters, digits and _.")]
    Variable,
    #[error("Give the account a name that no other one has.")]
    Name,
    #[error("This account was removed. Choose another one in a new thread.")]
    Removed,
}

/// The variable that moves an agent's sign-in to another folder.
fn folder_variable(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::Claude => Some("CLAUDE_CONFIG_DIR"),
        Provider::Codex => Some("CODEX_HOME"),
        Provider::Cursor | Provider::Grok | Provider::OpenCode | Provider::Kiro => None,
    }
}

/// Whether this provider's program can keep several sign-ins apart.
pub fn separable(provider: Provider) -> bool {
    folder_variable(provider).is_some()
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Accounts {
    directory: Option<PathBuf>,
    all: BTreeMap<Provider, Vec<Account>>,
}

impl Accounts {
    pub fn load(directory: Option<&Path>) -> Result<Self, AccountError> {
        let mut accounts = Self {
            directory: directory.map(Path::to_owned),
            all: BTreeMap::new(),
        };
        if let Some(directory) = directory {
            match fs::read_to_string(directory.join(FILE)) {
                Ok(text) => accounts.all = serde_json::from_str(&text)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(accounts)
    }

    /// The usual one first, whether or not anything was saved for it.
    pub fn of(&self, provider: Provider) -> Vec<Account> {
        let saved = self.all.get(&provider).cloned().unwrap_or_default();
        let (mut usual, others): (Vec<_>, Vec<_>) =
            saved.into_iter().partition(|account| account.id == USUAL);
        let mut first = usual.pop().unwrap_or_default();
        first.name = "Default".into();
        std::iter::once(first).chain(others).collect()
    }

    pub fn find(&self, provider: Provider, id: &str) -> Result<Account, AccountError> {
        self.of(provider)
            .into_iter()
            .find(|account| account.id == id)
            .ok_or(AccountError::Removed)
    }

    /// What the agent's program is started with.
    pub fn environment(&self, provider: Provider, id: &str) -> Result<Environment, AccountError> {
        let account = self.find(provider, id)?;
        let mut environment = account.variables;
        if let (Some(folder), Some(variable)) = (account.folder, folder_variable(provider)) {
            environment.insert(variable.into(), folder.to_string_lossy().into_owned());
        }
        Ok(environment)
    }

    /// Every folder besides the usual one that holds records.
    pub fn folders(&self, provider: Provider) -> impl Iterator<Item = PathBuf> {
        self.of(provider)
            .into_iter()
            .filter_map(|account| account.folder)
    }

    pub fn add(&mut self, provider: Provider, name: &str) -> Result<Account, AccountError> {
        let name = name.trim();
        if name.is_empty() || self.of(provider).iter().any(|other| other.name == name) {
            return Err(AccountError::Name);
        }
        let directory = self.directory.as_ref().ok_or_else(no_profile)?;
        let id = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        let account = Account {
            folder: Some(
                directory
                    .join("accounts")
                    .join(format!("{}-{id}", provider.program())),
            ),
            id,
            name: name.into(),
            variables: Environment::new(),
        };
        let kept = account.clone();
        self.change(provider, move |all| all.push(kept))?;
        Ok(account)
    }

    /// Its folder stays on disk: it may hold sessions the user still wants.
    pub fn remove(&mut self, provider: Provider, id: &str) -> Result<(), AccountError> {
        self.change(provider, |all| {
            all.retain(|account| account.id == USUAL || account.id != id);
        })
    }

    /// `typed` is "NAME=value".
    pub fn set_variable(
        &mut self,
        provider: Provider,
        id: &str,
        typed: &str,
    ) -> Result<(), AccountError> {
        let (name, value) = typed.trim().split_once('=').ok_or(AccountError::Variable)?;
        let name = name.trim();
        let word = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
        if name.is_empty()
            || name.starts_with(|letter: char| letter.is_ascii_digit())
            || !name.chars().all(word)
            || value.contains('\0')
        {
            return Err(AccountError::Variable);
        }
        self.edit(provider, id, |account| {
            account.variables.insert(name.into(), value.into());
        })
    }

    pub fn remove_variable(
        &mut self,
        provider: Provider,
        id: &str,
        name: &str,
    ) -> Result<(), AccountError> {
        self.edit(provider, id, |account| {
            account.variables.remove(name);
        })
    }

    fn edit(
        &mut self,
        provider: Provider,
        id: &str,
        change: impl FnOnce(&mut Account),
    ) -> Result<(), AccountError> {
        let mut account = self.find(provider, id)?;
        change(&mut account);
        self.change(provider, move |all| {
            match all.iter_mut().find(|other| other.id == account.id) {
                Some(place) => *place = account,
                None => all.push(account),
            }
        })
    }

    /// On disk first, readable by this user alone: a value can be a secret.
    fn change(
        &mut self,
        provider: Provider,
        change: impl FnOnce(&mut Vec<Account>),
    ) -> Result<(), AccountError> {
        let directory = self.directory.as_ref().ok_or_else(no_profile)?;
        let mut next = self.all.clone();
        change(next.entry(provider).or_default());
        fs::create_dir_all(directory)?;
        // A named temporary file is private from the start.
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&serde_json::to_vec_pretty(&next)?)?;
        file.as_file().sync_all()?;
        file.persist(directory.join(FILE))
            .map_err(|error| error.error)?;
        self.all = next;
        Ok(())
    }

    /// What to type in a terminal to sign this account in.
    pub fn sign_in(&self, provider: Provider, id: &str, command: &str) -> String {
        let folder = self
            .find(provider, id)
            .ok()
            .and_then(|account| account.folder);
        match (folder, folder_variable(provider)) {
            (Some(folder), Some(variable)) => {
                let folder = folder.to_string_lossy();
                if cfg!(windows) {
                    // For PowerShell, which Butler's terminals start.
                    format!(
                        "$env:{variable} = '{}'; {command}",
                        folder.replace('\'', "''")
                    )
                } else {
                    format!("{variable}='{}' {command}", folder.replace('\'', r"'\''"))
                }
            }
            _ => command.into(),
        }
    }
}

fn no_profile() -> io::Error {
    io::Error::other("No local profile.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_have_their_own_folder_and_variables_and_are_private_on_disk() {
        let folder = tempfile::tempdir().unwrap();
        let mut accounts = Accounts::load(Some(folder.path())).unwrap();
        assert_eq!(accounts.of(Provider::Claude).len(), 1);
        let work = accounts.add(Provider::Claude, " Work ").unwrap();
        assert!(matches!(
            accounts.add(Provider::Claude, "Work"),
            Err(AccountError::Name)
        ));
        accounts
            .set_variable(Provider::Claude, &work.id, "TOKEN=a=b c")
            .unwrap();
        accounts
            .set_variable(Provider::Claude, USUAL, "HTTPS_PROXY=http://x")
            .unwrap();
        for wrong in ["TOKEN", "=x", "1A=x", "A B=x"] {
            assert!(
                accounts
                    .set_variable(Provider::Claude, USUAL, wrong)
                    .is_err()
            );
        }
        let read = Accounts::load(Some(folder.path())).unwrap();
        assert_eq!(read, accounts);
        let environment = read.environment(Provider::Claude, &work.id).unwrap();
        assert_eq!(environment["TOKEN"], "a=b c");
        assert!(
            Path::new(&environment["CLAUDE_CONFIG_DIR"])
                .parent()
                .is_some_and(|parent| parent.ends_with("accounts"))
        );
        let usual = read.environment(Provider::Claude, USUAL).unwrap();
        assert_eq!(usual.into_keys().collect::<Vec<_>>(), ["HTTPS_PROXY"]);
        assert!(read.environment(Provider::Codex, USUAL).unwrap().is_empty());
        let command = read.sign_in(Provider::Claude, &work.id, "claude auth login");
        assert!(command.contains("CLAUDE_CONFIG_DIR") && command.ends_with("claude auth login"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(folder.path().join(FILE))
                .unwrap()
                .permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        accounts
            .remove_variable(Provider::Claude, USUAL, "HTTPS_PROXY")
            .unwrap();
        accounts.remove(Provider::Claude, &work.id).unwrap();
        assert!(matches!(
            accounts.environment(Provider::Claude, &work.id),
            Err(AccountError::Removed)
        ));
    }
}
