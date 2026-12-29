//! Messages set aside for later. Reference: T3 Code v0.1.11
//! promptStashStore.ts, which also keeps 20.

use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const MOST: usize = 20;
const FILE: &str = "prompt-stash.json";
/// The snippet in the list.
const SNIPPET: usize = 90;

#[derive(Debug, thiserror::Error)]
pub enum StashError {
    #[error("could not write the stash: {0}")]
    Io(#[from] io::Error),
    #[error("the stash file is damaged: {0}")]
    Damaged(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub id: Uuid,
    pub created_at_millis: u64,
    pub text: String,
    #[serde(default)]
    pub images: Vec<PathBuf>,
}

impl Prompt {
    /// One short line that stands for the message.
    pub fn snippet(&self) -> String {
        let line = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        match (line.chars().count(), self.images.len()) {
            (0, 1) => "(1 image)".into(),
            (0, count) => format!("({count} images)"),
            (length, _) if length <= SNIPPET => line,
            _ => line.chars().take(SNIPPET).chain(['…']).collect(),
        }
    }
}

/// Newest first. Every change is on disk before it counts.
#[derive(Debug, Default)]
pub struct Stash {
    folder: Option<PathBuf>,
    prompts: Vec<Prompt>,
}

impl Stash {
    pub fn load(folder: Option<&Path>) -> Result<Self, StashError> {
        let prompts = match folder.map(|folder| fs::read(folder.join(FILE))) {
            Some(Ok(data)) => serde_json::from_slice(&data)?,
            Some(Err(error)) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error.into());
            }
            _ => Vec::new(),
        };
        Ok(Self {
            folder: folder.map(Path::to_owned),
            prompts,
        })
    }

    pub fn prompts(&self) -> &[Prompt] {
        &self.prompts
    }

    /// Sets a message aside, and gives back the oldest one if it had to go.
    pub fn add(&mut self, prompt: Prompt) -> Result<Option<Prompt>, StashError> {
        let mut next = self.prompts.clone();
        next.insert(0, prompt);
        let dropped = (next.len() > MOST).then(|| next.pop()).flatten();
        self.replace(next)?;
        Ok(dropped)
    }

    pub fn take(&mut self, id: Uuid) -> Result<Option<Prompt>, StashError> {
        let Some(at) = self.prompts.iter().position(|prompt| prompt.id == id) else {
            return Ok(None);
        };
        let mut next = self.prompts.clone();
        let taken = next.remove(at);
        self.replace(next)?;
        Ok(Some(taken))
    }

    fn replace(&mut self, prompts: Vec<Prompt>) -> Result<(), StashError> {
        if let Some(folder) = &self.folder {
            fs::create_dir_all(folder)?;
            let mut file = tempfile::NamedTempFile::new_in(folder)?;
            serde_json::to_writer(&mut file, &prompts)?;
            file.flush()?;
            file.as_file().sync_all()?;
            file.persist(folder.join(FILE))
                .map_err(|error| error.error)?;
        }
        self.prompts = prompts;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(text: &str, images: usize) -> Prompt {
        Prompt {
            id: Uuid::new_v4(),
            created_at_millis: 1,
            text: text.into(),
            images: vec!["a.png".into(); images],
        }
    }

    #[test]
    fn the_newest_twenty_are_kept_and_survive_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let mut stash = Stash::load(Some(folder.path())).unwrap();
        let first = prompt("first", 0);
        assert_eq!(stash.add(first.clone()).unwrap(), None);
        for number in 1..MOST {
            stash.add(prompt(&number.to_string(), 0)).unwrap();
        }
        assert_eq!(stash.add(prompt("last", 1)).unwrap(), Some(first));
        let mut stash = Stash::load(Some(folder.path())).unwrap();
        assert_eq!(stash.prompts().len(), MOST);
        let newest = stash.prompts()[0].clone();
        assert_eq!((newest.text.as_str(), newest.images.len()), ("last", 1));
        assert_eq!(stash.take(newest.id).unwrap(), Some(newest.clone()));
        assert_eq!(stash.take(newest.id).unwrap(), None);
        assert_eq!(
            Stash::load(Some(folder.path())).unwrap().prompts().len(),
            MOST - 1
        );
    }

    #[test]
    fn a_damaged_file_is_reported_and_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(FILE), "{").unwrap();
        assert!(matches!(
            Stash::load(Some(folder.path())),
            Err(StashError::Damaged(_))
        ));
        assert_eq!(fs::read(folder.path().join(FILE)).unwrap(), b"{");
    }

    #[test]
    fn a_snippet_is_one_short_line() {
        assert_eq!(prompt(" a\n\n b ", 0).snippet(), "a b");
        assert_eq!(prompt("", 1).snippet(), "(1 image)");
        assert_eq!(prompt(" ", 3).snippet(), "(3 images)");
        assert_eq!(prompt(&"é".repeat(91), 0).snippet().chars().count(), 91);
    }
}
