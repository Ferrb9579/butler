//! Safe bounded writes for an existing local workspace file.
//! Revisions and saves for the local file editor.
use crate::{
    calls,
    folder::{self, Identity},
    project_file_views::{TEXT_PREVIEW_BYTES, anchored_target, invalid_path},
    remote::{self, Fault, wire},
};
use serde::{Deserialize, Serialize};
use serde_with::{base64::Base64, serde_as};
use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
};

/// A local, non-truncated file captured for an explicit edit. The revision
/// is bound to both the registered root and the exact original file.
#[derive(Clone, Debug)]
pub struct EditSnapshot {
    pub text: String,
    root: PathBuf,
    relative: PathBuf,
    original: Vec<u8>,
    identity: Identity,
}

/// What tells a server which file an app has open.
#[serde_as]
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Saved {
    #[serde_as(as = "Base64")]
    original: Vec<u8>,
    identity: Identity,
}

impl Saved {
    pub fn snapshot(self, root: &Path, relative: &Path) -> io::Result<EditSnapshot> {
        let Self { original, identity } = self;
        let text = original
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(&original);
        let text = std::str::from_utf8(text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
            .to_owned();
        Ok(EditSnapshot {
            text,
            root: root.to_owned(),
            relative: relative.to_owned(),
            original,
            identity,
        })
    }
}

impl EditSnapshot {
    pub fn saved(self) -> Saved {
        Saved {
            original: self.original,
            identity: self.identity,
        }
    }
}

fn stale_file() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "The file changed on disk. Reopen it before saving.",
    )
}

fn editable_bytes(file: &mut std::fs::File) -> io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    if !file.metadata()?.is_file() {
        return Err(invalid_path());
    }
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take((TEXT_PREVIEW_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > TEXT_PREVIEW_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Files larger than 1 MiB are read-only.",
        ));
    }
    let utf8 = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    if utf8.contains(&0) || std::str::from_utf8(utf8).is_err() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Binary files are read-only.",
        ));
    }
    Ok(bytes)
}

pub fn open_edit(root: &Path, relative: &Path) -> io::Result<EditSnapshot> {
    let call = || {
        Ok(calls::OpenFile {
            path: wire(relative)?,
        })
    };
    if let Some(answer) = remote::ask(root, call) {
        return answer?.snapshot(root, relative);
    }
    let (directory, leaf) = anchored_target(root, relative)?;
    let mut file = directory.edit(leaf)?;
    let before = file.metadata()?;
    rights::eligible(&file)?;
    let original = editable_bytes(&mut file)?;
    let after = file.metadata()?;
    if before.len() != after.len() || before.modified()? != after.modified()? {
        return Err(stale_file());
    }
    let utf8 = original
        .strip_prefix(&[0xef, 0xbb, 0xbf])
        .unwrap_or(&original);
    let text = std::str::from_utf8(utf8).expect("UTF-8 checked").to_owned();
    let has_crlf = text.contains("\r\n");
    let has_lf = text
        .as_bytes()
        .iter()
        .enumerate()
        .any(|(i, &byte)| byte == b'\n' && (i == 0 || text.as_bytes()[i - 1] != b'\r'));
    let has_lone_cr = text
        .as_bytes()
        .iter()
        .enumerate()
        .any(|(i, &byte)| byte == b'\r' && text.as_bytes().get(i + 1) != Some(&b'\n'));
    if (has_crlf && has_lf) || has_lone_cr {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Mixed or unsupported line endings are read-only.",
        ));
    }
    Ok(EditSnapshot {
        text,
        original,
        root: root.to_owned(),
        relative: relative.to_owned(),
        identity: folder::identity(&file)?,
    })
}

fn not_eligible() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "This file is not eligible for safe editing.",
    )
}

/// What replacing a file has to keep, and which files it would change into
/// something else.
#[cfg(unix)]
mod rights {
    use super::*;
    use rustix::{
        fs::{self, Mode},
        io::Errno,
        process::{Gid, geteuid},
    };
    use std::{fs::File, os::unix::fs::MetadataExt};

    #[derive(Debug, Eq, PartialEq)]
    pub struct Rights {
        owner: u32,
        group: u32,
        mode: u32,
    }

    /// Refuses files of others, set-ID bits, hard links and extended
    /// attributes, which a new file would not have.
    pub fn eligible(file: &File) -> io::Result<Rights> {
        let meta = file.metadata()?;
        let extended = match fs::flistxattr_query(file) {
            Ok(count) => count != 0,
            Err(Errno::NOTSUP) => false,
            Err(error) => return Err(error.into()),
        };
        if !meta.is_file()
            || meta.uid() != geteuid().as_raw()
            || meta.mode() & 0o7000 != 0
            || meta.nlink() != 1
            || extended
        {
            return Err(not_eligible());
        }
        Ok(Rights {
            owner: meta.uid(),
            group: meta.gid(),
            mode: meta.mode(),
        })
    }

    pub fn copy(from: &Rights, to: &File) -> io::Result<()> {
        if to.metadata()?.gid() != from.group {
            fs::fchown(to, None, Some(Gid::from_raw(from.group)))?;
        }
        Ok(fs::fchmod(
            to,
            Mode::from_raw_mode((from.mode & 0o777) as _),
        )?)
    }
}

/// A new file takes the rights of its folder here, so only what makes a file
/// more than its contents is refused.
#[cfg(windows)]
mod rights {
    use super::*;
    use std::fs::File;

    #[derive(Debug, Eq, PartialEq)]
    pub struct Rights;

    pub fn eligible(file: &File) -> io::Result<Rights> {
        let meta = file.metadata()?;
        let links = winapi_util::file::information(file)?.number_of_links();
        if !meta.is_file() || meta.permissions().readonly() || links != 1 {
            return Err(not_eligible());
        }
        Ok(Rights)
    }

    pub fn copy(_: &Rights, _: &File) -> io::Result<()> {
        Ok(())
    }
}

/// Replace a known local file through its containing descriptor after checking
/// the exact revision. The old file remains intact if preparation fails.
pub fn save_edit(expected: &EditSnapshot, text: &str) -> io::Result<EditSnapshot> {
    use std::{ffi::OsString, io::Write};
    if text.len() > TEXT_PREVIEW_BYTES || text.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Only UTF-8 text up to 1 MiB can be saved.",
        ));
    }
    let call = || {
        Ok::<_, Fault>(calls::SaveFile {
            path: wire(&expected.relative)?,
            opened: expected.clone().saved(),
            text: text.to_owned(),
        })
    };
    if let Some(answer) = remote::ask(&expected.root, call) {
        return answer?.snapshot(&expected.root, &expected.relative);
    }
    let (directory, leaf) = anchored_target(&expected.root, &expected.relative)?;
    let mut old = directory.edit(leaf)?;
    let revision = old.metadata()?;
    if folder::identity(&old)? != expected.identity
        || editable_bytes(&mut old)? != expected.original
    {
        return Err(stale_file());
    }
    // Replacing a file with another owner, set-ID bits or hard links would
    // change semantics. Fail closed instead of implicitly changing them.
    let kept = rights::eligible(&old)?;
    let mut bytes = Vec::with_capacity(text.len() + 3);
    if expected.original.starts_with(&[0xef, 0xbb, 0xbf]) {
        bytes.extend_from_slice(&[0xef, 0xbb, 0xbf]);
    }
    let uses_crlf =
        expected.text.contains("\r\n") && !expected.text.replace("\r\n", "").contains('\n');
    if uses_crlf {
        bytes.extend_from_slice(text.replace("\r\n", "\n").replace('\n', "\r\n").as_bytes());
    } else {
        bytes.extend_from_slice(text.as_bytes());
    }
    if bytes.len() > TEXT_PREVIEW_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Only UTF-8 text up to 1 MiB can be saved.",
        ));
    }
    if bytes == expected.original {
        return Ok(expected.clone());
    }
    let temporary = OsString::from(format!(".butler-edit-{}", uuid::Uuid::new_v4()));
    let mut replacement = directory.create(&temporary)?;
    let written = (|| {
        replacement.write_all(&bytes)?;
        rights::copy(&kept, &replacement)?;
        replacement.sync_all()?;
        let saved = folder::identity(&replacement)?;
        if directory.identity(leaf)? != expected.identity
            || rights::eligible(&old).ok() != Some(kept)
            || editable_bytes(&mut old)? != expected.original
            || old.metadata()?.modified()? != revision.modified()?
        {
            return Err(stale_file());
        }
        directory.replace(&temporary, leaf)?;
        Ok::<_, io::Error>(saved)
    })();
    if written.is_err() {
        let _ = directory.remove(&temporary);
    }
    let identity = written?;
    // Adopt only the revision we wrote. Rereading the path after rename would
    // accidentally accept a concurrent file replacement as our next baseline.
    let text = std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .expect("UTF-8 from an editor buffer")
        .to_owned();
    Ok(EditSnapshot {
        text,
        root: expected.root.clone(),
        relative: expected.relative.clone(),
        original: bytes,
        identity,
    })
}

/// The source keeps each file's saves serialized while its visible draft
/// continues to change. An older completion never replaces that newer draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavePhase {
    Clean,
    Dirty,
    Saving,
    Failed { message: String, needs_reload: bool },
}

pub struct SaveSession {
    snapshot: EditSnapshot,
    draft: String,
    running: Option<u64>,
    sequence: u64,
    error: Option<(String, bool)>,
}

pub struct SaveRequest {
    id: u64,
    revision: EditSnapshot,
    content: String,
}

impl SaveRequest {
    pub fn run(self) -> (u64, io::Result<EditSnapshot>) {
        (self.id, save_edit(&self.revision, &self.content))
    }
}

fn display_text(text: &str) -> String {
    text.replace("\r\n", "\n")
}

impl SaveSession {
    pub fn new(snapshot: EditSnapshot) -> Self {
        let draft = display_text(&snapshot.text);
        Self {
            snapshot,
            draft,
            running: None,
            sequence: 0,
            error: None,
        }
    }

    pub fn target(&self) -> (PathBuf, PathBuf) {
        (self.snapshot.root.clone(), self.snapshot.relative.clone())
    }

    pub fn refresh_failed(&mut self, message: String) {
        self.error = Some((message, true));
    }

    pub fn draft(&self) -> &str {
        &self.draft
    }

    /// The current text projected into the file's original line-ending style.
    /// This does not write or add the non-text BOM.
    pub fn restore_source_line_endings<'a>(&self, active_text: &'a str) -> Cow<'a, str> {
        if self.snapshot.text.contains("\r\n") {
            Cow::Owned(active_text.replace("\r\n", "\n").replace('\n', "\r\n"))
        } else {
            Cow::Borrowed(active_text)
        }
    }

    pub fn set_draft(&mut self, value: &str) {
        self.draft = display_text(value);
    }

    pub fn phase(&self) -> SavePhase {
        if let Some((message, reload)) = &self.error {
            return SavePhase::Failed {
                message: message.clone(),
                needs_reload: *reload,
            };
        }
        if self.running.is_some() {
            return SavePhase::Saving;
        }
        if self.draft == display_text(&self.snapshot.text) {
            SavePhase::Clean
        } else {
            SavePhase::Dirty
        }
    }

    pub fn prepare(&mut self) -> Option<SaveRequest> {
        if self.phase() != SavePhase::Dirty {
            return None;
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.running = Some(self.sequence);
        Some(SaveRequest {
            id: self.sequence,
            revision: self.snapshot.clone(),
            content: self.draft.clone(),
        })
    }

    pub fn complete(&mut self, id: u64, result: io::Result<EditSnapshot>) {
        if self.running != Some(id) {
            return;
        }
        self.running = None;
        match result {
            Ok(revision) => self.snapshot = revision,
            Err(error) => {
                let needs_reload = matches!(
                    error.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::NotFound
                );
                self.error = Some((error.to_string(), needs_reload));
            }
        }
    }

    pub fn fail_interrupted(&mut self) {
        if self.running.take().is_some() {
            // An operation interrupted after its write may already have
            // committed. Reopen instead of guessing what exists on disk.
            self.error = Some((
                "File save was interrupted. Reopen the file before saving.".into(),
                true,
            ));
        }
    }

    /// Only retries failures that could recover without accepting a new
    /// external revision, such as a temporarily full filesystem.
    pub fn retry(&mut self) -> bool {
        if self.error.as_ref().is_some_and(|(_, reload)| !reload) {
            self.error = None;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RealPath;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::{fs, path::PathBuf};
    #[test]
    fn a_mixed_newline_document_is_not_silently_reformatted() {
        let fixture = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-edit-mixed-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(&fixture.0).unwrap();
        let bytes = b"one\r\ntwo\nthree\r\n";
        let relative = Path::new("notes.txt");
        std::fs::write(fixture.0.join(relative), bytes).unwrap();
        assert_eq!(
            open_edit(&fixture.0, relative).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(std::fs::read(fixture.0.join(relative)).unwrap(), bytes);
    }

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn save_queue_serializes_revisions_and_preserves_newer_user_typing() {
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-edit-queue-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir_all(&f.0).unwrap();
        let root = f.0.real_path().unwrap();
        let relative = Path::new("queue.txt");
        let path = root.join(relative);
        fs::write(&path, "First line\r\n").unwrap();
        let mut editing = SaveSession::new(open_edit(&root, relative).unwrap());
        assert_eq!(editing.draft(), "First line\n");
        editing.set_draft("Second line\n");
        let first = editing.prepare().unwrap();
        editing.set_draft("Third line\n");
        assert!(editing.prepare().is_none());
        let (id, result) = first.run();
        editing.complete(id, result);
        assert_eq!(editing.draft(), "Third line\n");
        assert_eq!(editing.phase(), SavePhase::Dirty);
        let (id, result) = editing.prepare().unwrap().run();
        editing.complete(id, result);
        assert_eq!(fs::read_to_string(&path).unwrap(), "Third line\r\n");
        assert_eq!(editing.phase(), SavePhase::Clean);
        editing.set_draft("New draft after external edit");
        let next = editing.prepare().unwrap();
        fs::write(&path, "Outside editor change").unwrap();
        let (id, result) = next.run();
        editing.complete(id, result);
        assert!(matches!(
            editing.phase(),
            SavePhase::Failed {
                needs_reload: true,
                ..
            }
        ));
        assert!(!editing.retry());
        assert!(editing.prepare().is_none());
        assert_eq!(editing.draft(), "New draft after external edit");
        assert_eq!(fs::read_to_string(&path).unwrap(), "Outside editor change");
    }

    #[cfg(unix)]
    #[test]
    fn safe_edit_preserves_bom_line_endings_mode_and_rejects_external_change() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-edit-{}", uuid::Uuid::new_v4())),
        );
        let root = f.0.join("edit-root");
        fs::create_dir_all(&root).unwrap();
        let root = root.real_path().unwrap();
        let path = root.join("note.txt");
        let before = [vec![0xef, 0xbb, 0xbf], b"Before\r\nA note\r\n".to_vec()].concat();
        fs::write(&path, &before).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let before_edit = open_edit(&root, Path::new("note.txt")).unwrap();
        let saved = save_edit(&before_edit, "After\nA note\n").unwrap();
        let expected = [vec![0xef, 0xbb, 0xbf], b"After\r\nA note\r\n".to_vec()].concat();
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(saved.text, "After\r\nA note\r\n");
        assert_eq!(
            save_edit(&before_edit, "Stale").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        fs::write(&path, b"An edit from another app").unwrap();
        assert_eq!(
            save_edit(&saved, "Stale again").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), b"An edit from another app");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn safe_edit_never_replaces_a_symlink_or_a_hard_link() {
        let f = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-edit-links-{}", uuid::Uuid::new_v4())),
        );
        let root = f.0.join("edit-root");
        fs::create_dir_all(&root).unwrap();
        let root = root.real_path().unwrap();
        let path = root.join("note.txt");
        let outside = f.0.join("outside.txt");
        fs::write(&path, b"Original").unwrap();
        fs::write(&outside, b"Outside stays unchanged").unwrap();
        let snapshot = open_edit(&root, Path::new("note.txt")).unwrap();
        fs::hard_link(&path, root.join("also.txt")).unwrap();
        assert_eq!(
            save_edit(&snapshot, "Rejected").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
        assert!(save_edit(&snapshot, "Rejected again").is_err());
        assert!(open_edit(&root, Path::new("note.txt")).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"Outside stays unchanged");
        assert_eq!(fs::read(root.join("also.txt")).unwrap(), b"Original");
    }
}
