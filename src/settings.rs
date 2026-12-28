//! Preferences kept in one readable file. Older settings keep their own
//! files. Unknown fields are preserved, so an older Butler does not erase
//! what a newer one has saved.

use crate::{agent::TurnOptions, profile::Provider};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(crate) const FILE: &str = "settings.json";
const LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// The model and access controls last used, for new threads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<TurnOptions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_binaries: BTreeMap<Provider, PathBuf>,
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

pub(crate) fn load(profile: &Path) -> io::Result<Settings> {
    let file = match File::open(profile.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(error) => return Err(error),
    };
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The settings file is too large.",
        ));
    }
    serde_json::from_slice(&data).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;
    use std::fs;

    #[test]
    fn edits_keep_other_fields_and_a_damaged_file_is_not_replaced() {
        let folder = std::env::temp_dir().join(format!("butler-settings-{}", uuid::Uuid::new_v4()));
        let profile = Profile::new(&folder);
        assert_eq!(profile.settings().unwrap(), Settings::default());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(FILE), r#"{"fromTheFuture":{"a":1}}"#).unwrap();
        profile
            .update_settings(|settings| {
                settings
                    .provider_binaries
                    .insert(Provider::Codex, "/opt/codex".into());
            })
            .unwrap();
        let text = fs::read_to_string(folder.join(FILE)).unwrap();
        assert!(text.contains("fromTheFuture") && text.contains("/opt/codex"));
        fs::write(folder.join(FILE), "{").unwrap();
        assert!(
            profile
                .update_settings(|settings| settings.composer = None)
                .is_err()
        );
        assert_eq!(fs::read_to_string(folder.join(FILE)).unwrap(), "{");
        fs::remove_dir_all(folder).unwrap();
    }
}
