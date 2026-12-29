//! Which agents are installed, for the Providers settings page and the
//! composer. Version checks run in the background and never sign in.

use crate::{
    account_settings::AccountSettings, preferences::Preferences, thread_details::ClipboardWriter,
};
use butler::{
    accounts::{AccountError, Accounts, USUAL},
    agent::{ModelChoice, program::Programs},
    profile::Provider,
};
use incular::{prelude::*, runtime::BuildContext};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
enum State {
    Checking,
    Missing,
    Installed { version: Option<String> },
}

struct Inner {
    programs: Programs,
    preferences: Preferences,
    known: RefCell<HashMap<(Provider, Option<PathBuf>), State>>,
    changed: Signal<u64>,
    inputs: [TextEditingController; Provider::COUNT],
    models: [TextEditingController; Provider::COUNT],
    accounts: Signal<Rc<Accounts>>,
    settings: AccountSettings,
    clipboard: ClipboardWriter,
}

#[derive(Clone)]
pub struct ProviderPrograms(Rc<Inner>);

#[cfg(test)]
thread_local! {
    /// Where a test keeps its own Git and GitHub CLI.
    pub static TEST_TOOLS: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

impl ProviderPrograms {
    pub fn new(programs: Programs, preferences: Preferences) -> Self {
        let inputs = Provider::ALL.map(|provider| {
            let input = TextEditingController::new();
            if let Some(path) = preferences.get().provider_binaries.get(&provider) {
                input.set_text(path.display().to_string());
            }
            input
        });
        let models = Provider::ALL.map(|provider| {
            let input = TextEditingController::new();
            if let Some(ids) = preferences.get().custom_models.get(&provider) {
                input.set_text(ids.join(", "));
            }
            input
        });
        let accounts = Accounts::load(preferences.directory().as_deref()).unwrap_or_else(|error| {
            eprintln!("Butler: {error}");
            Accounts::default()
        });
        Self(Rc::new(Inner {
            models,
            accounts: Signal::new(Rc::new(accounts)),
            settings: AccountSettings::new(),
            clipboard: ClipboardWriter::default(),
            programs,
            preferences,
            known: RefCell::default(),
            changed: Signal::new(0),
            inputs,
        }))
    }

    /// Each provider's program in its usual account.
    pub fn programs(&self) -> Programs {
        let accounts = self.0.accounts.get();
        Provider::ALL
            .into_iter()
            .fold(self.0.programs.clone(), |programs, provider| match accounts
                .environment(provider, USUAL)
            {
                Ok(environment) => programs.in_account(provider, environment),
                Err(_) => programs,
            })
    }

    /// The program in the account that a thread uses.
    pub fn programs_for(&self, choice: &ModelChoice) -> Result<Programs, AccountError> {
        let account = choice.account.as_deref().unwrap_or(USUAL);
        let environment = self
            .0
            .accounts
            .get()
            .environment(choice.provider, account)?;
        Ok(self
            .0
            .programs
            .clone()
            .in_account(choice.provider, environment))
    }

    pub fn account_settings(&self) -> &AccountSettings {
        &self.0.settings
    }

    pub fn clipboard(&self) -> &ClipboardWriter {
        &self.0.clipboard
    }

    pub fn accounts(&self) -> Rc<Accounts> {
        self.0.accounts.get()
    }

    pub fn change_accounts<T>(
        &self,
        change: impl FnOnce(&mut Accounts) -> Result<T, AccountError>,
    ) -> Result<T, AccountError> {
        let mut accounts = (*self.0.accounts.get()).clone();
        let done = change(&mut accounts)?;
        self.0.accounts.set(Rc::new(accounts));
        Ok(done)
    }

    /// Where to find Git and the GitHub CLI.
    #[cfg(not(test))]
    pub fn tools(&self) -> Programs {
        self.0.programs.clone()
    }

    #[cfg(test)]
    pub fn tools(&self) -> Programs {
        TEST_TOOLS.with_borrow(|folder| {
            Programs::only_in(
                folder
                    .as_deref()
                    .unwrap_or(std::path::Path::new("/usr/bin")),
            )
        })
    }

    /// The program chosen in settings, if the user chose one.
    pub fn chosen(&self, provider: Provider) -> Option<PathBuf> {
        self.0
            .preferences
            .get()
            .provider_binaries
            .get(&provider)
            .cloned()
    }

    pub fn installed(&self, provider: Provider) -> bool {
        self.0
            .programs
            .find(provider, self.chosen(provider).as_deref())
            .is_ok()
    }

    /// Look again the next time the page is open.
    pub fn forget(&self) {
        self.0
            .known
            .borrow_mut()
            .retain(|_, state| *state == State::Checking);
    }

    /// Runs while the settings page builds.
    pub fn check(&self, cx: &BuildContext) {
        self.0.changed.get();
        for provider in Provider::ALL {
            let key = (provider, self.chosen(provider));
            if self.0.known.borrow().contains_key(&key) {
                continue;
            }
            self.0
                .known
                .borrow_mut()
                .insert(key.clone(), State::Checking);
            let (programs, status) = (self.0.programs.clone(), self.clone());
            let _ = cx.spawn_blocking(
                {
                    let chosen = key.1.clone();
                    move || match programs.find(provider, chosen.as_deref()) {
                        Ok(path) => State::Installed {
                            version: programs.version(&path),
                        },
                        Err(_) => State::Missing,
                    }
                },
                move |found, _| {
                    let found = found.unwrap_or(State::Missing);
                    status.0.known.borrow_mut().insert(key, found);
                    status
                        .0
                        .changed
                        .update(|count| *count = count.wrapping_add(1));
                },
            );
        }
    }

    /// Whether the last look found it. None while it is still looking.
    pub fn found(&self, provider: Provider) -> Option<bool> {
        match self
            .0
            .known
            .borrow()
            .get(&(provider, self.chosen(provider)))
        {
            None | Some(State::Checking) => None,
            Some(State::Missing) => Some(false),
            Some(State::Installed { .. }) => Some(true),
        }
    }

    pub fn status(&self, provider: Provider) -> String {
        let known = self.0.known.borrow();
        match known.get(&(provider, self.chosen(provider))) {
            None | Some(State::Checking) => "Checking...".into(),
            Some(State::Missing) => "Not installed".into(),
            Some(State::Installed { version: None }) => "Installed".into(),
            Some(State::Installed {
                version: Some(version),
            }) => format!("Installed · v{}", version.trim_start_matches('v')),
        }
    }

    pub fn input(&self, provider: Provider) -> TextEditingController {
        self.0.inputs[index(provider)].clone()
    }

    pub fn models_input(&self, provider: Provider) -> TextEditingController {
        self.0.models[index(provider)].clone()
    }

    pub fn save_models(&self, provider: Provider) {
        let typed = self.0.models[index(provider)].text();
        self.0.preferences.save_custom_models(provider, &typed);
    }

    /// An empty field goes back to finding the program on PATH.
    pub fn save(&self, provider: Provider) {
        let text = self.0.inputs[index(provider)].text();
        let path = Some(text.trim()).filter(|text| !text.is_empty());
        if path.map(PathBuf::from) == self.chosen(provider) {
            return;
        }
        self.0.preferences.update(|settings| {
            match path {
                Some(path) => settings.provider_binaries.insert(provider, path.into()),
                None => settings.provider_binaries.remove(&provider),
            };
        });
    }

    /// What to run in a terminal to sign in. Butler never handles passwords.
    pub fn sign_in(provider: Provider) -> &'static str {
        match provider {
            Provider::Codex => "codex login",
            Provider::Claude => "claude auth login",
            Provider::Cursor => "cursor-agent login",
            Provider::Grok => "grok login",
            Provider::OpenCode => "opencode auth login",
            Provider::Kiro => "kiro-cli login",
        }
    }
}

fn index(provider: Provider) -> usize {
    Provider::ALL
        .iter()
        .position(|other| *other == provider)
        .unwrap_or_default()
}
