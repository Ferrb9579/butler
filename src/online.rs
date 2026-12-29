//! Two public lists that change more often than Butler is released: what
//! models cost, and which models there are. Both are only downloaded, and
//! the last copy is kept for when there is no network.
//! Pinned T3 UsageService.ts and ModelManifest.ts.

use crate::agent::{catalog, manifest};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, SystemTime},
};
use ureq::tls::{RootCerts, TlsConfig};

const LIMIT: u64 = 32 * 1024 * 1024;

pub struct Published {
    address: &'static str,
    file: &'static str,
    /// How long a copy is good for.
    keep: Duration,
}

/// LiteLLM's price for each model.
pub const PRICES: Published = Published {
    address: "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json",
    file: "model-prices.json",
    keep: Duration::from_secs(24 * 60 * 60),
};

/// T3 Code's list of models.
pub const MODELS: Published = Published {
    address: "https://raw.githubusercontent.com/pingdotgg/t3code/main/apps/server/src/provider/model-manifest.json",
    file: "model-manifest.json",
    keep: Duration::from_secs(60 * 60),
};

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("could not download it: {0}")]
    Network(#[from] ureq::Error),
    #[error("could not keep it: {0}")]
    Disk(#[from] std::io::Error),
}

/// The folder with the last copies. Without one, nothing is downloaded.
#[derive(Clone, Debug, Default)]
pub struct Shelf(Option<PathBuf>);

impl Shelf {
    pub fn new(folder: PathBuf) -> Self {
        Self(Some(folder))
    }

    /// The last list of models, if it is newer than the built-in one.
    pub fn use_saved_models(&self) {
        if let Some(models) = self
            .saved(&MODELS)
            .and_then(|text| manifest::read(&text).ok())
        {
            catalog::renew(models);
        }
    }

    /// Looks for a newer list of models now and every hour from here on.
    pub fn keep_models_new(&self) {
        let shelf = self.clone();
        std::thread::spawn(move || {
            loop {
                if let Some(Ok(text)) = shelf.renewed(&MODELS, None)
                    && let Ok(models) = manifest::read(&text)
                {
                    catalog::renew(models);
                }
                std::thread::sleep(MODELS.keep);
            }
        });
    }

    pub fn saved(&self, list: &Published) -> Option<String> {
        fs::read_to_string(self.0.as_ref()?.join(list.file)).ok()
    }

    fn age(&self, list: &Published) -> Option<Duration> {
        let changed = fs::metadata(self.0.as_ref()?.join(list.file))
            .and_then(|metadata| metadata.modified())
            .ok()?;
        // A time ahead of the clock tells nothing.
        SystemTime::now().duration_since(changed).ok()
    }

    /// Slow. A newer copy, if the kept one is older than `at_most`, or older
    /// than such a list is good for.
    pub fn renewed(
        &self,
        list: &Published,
        at_most: Option<Duration>,
    ) -> Option<Result<String, DownloadError>> {
        let folder = self.0.as_ref()?;
        let keep = at_most.unwrap_or(list.keep);
        if self.age(list).is_some_and(|age| age < keep) {
            return None;
        }
        Some(download(list.address).and_then(|text| {
            fs::create_dir_all(folder)?;
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            file.write_all(text.as_bytes())?;
            file.persist(folder.join(list.file))
                .map_err(|error| error.error)?;
            Ok(text)
        }))
    }
}

fn download(address: &str) -> Result<String, DownloadError> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        // The computer's own certificates, so a company's proxy works.
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(true)
        .build()
        .new_agent();
    let mut answer = agent.get(address).call()?;
    Ok(answer
        .body_mut()
        .with_config()
        .limit(LIMIT)
        .read_to_string()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_copy_is_kept_and_no_folder_means_no_network() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(PRICES.file), "{}").unwrap();
        let shelf = Shelf::new(folder.path().into());
        assert_eq!(shelf.saved(&PRICES).as_deref(), Some("{}"));
        assert!(shelf.renewed(&PRICES, None).is_none());
        assert!(shelf.saved(&MODELS).is_none());
        assert!(Shelf::default().renewed(&MODELS, None).is_none());
    }

    /// Needs the network: `cargo test --lib published -- --ignored`.
    #[test]
    #[ignore = "downloads both lists"]
    fn the_published_lists_still_read() {
        let folder = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(folder.path().join("new"));
        let prices = shelf.renewed(&PRICES, None).unwrap().unwrap();
        let prices = crate::usage_prices::Prices::read(&prices).unwrap();
        assert!(prices.knows("claude-opus-4-5") && prices.knows("gpt-5"));
        let models = shelf.renewed(&MODELS, None).unwrap().unwrap();
        assert!(crate::agent::manifest::read(&models).is_ok());
        assert_eq!(shelf.saved(&MODELS), Some(models));
    }
}
