//! Bounded verifier for local desktop editor binaries. Merely probing a
//! workspace never runs its commands or invokes an editor.

use crate::RealPath;
use std::{
    fs::{self, Metadata},
    io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Identity {
    pub path: PathBuf,
    file: crate::folder::Identity,
    bytes: u64,
    modified: Option<std::time::SystemTime>,
}

impl Identity {
    fn new(path: PathBuf, meta: &Metadata) -> io::Result<Self> {
        Ok(Self {
            file: crate::folder::identity(&fs::File::open(&path)?)?,
            path,
            bytes: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

fn bound(path: &Path, allowed: &[PathBuf]) -> Option<PathBuf> {
    allowed
        .iter()
        .filter(|root| path.starts_with(root))
        .max_by_key(|root| root.components().count())
        .cloned()
}

/// The folders are the same as below. Windows keeps who may change a program
/// out of reach of ordinary code, so here its place has to do.
#[cfg(windows)]
pub fn verify(
    candidate: &Path,
    installation_bases: &[PathBuf],
    workspace: &Path,
    _: u32,
) -> io::Result<Option<Identity>> {
    let inside_scope = |path: &Path| {
        path.is_absolute()
            && !path.starts_with(workspace)
            && !path.components().any(|part| part == Component::ParentDir)
            && bound(path, installation_bases).is_some()
    };
    let named = ["exe", "cmd", "bat"];
    let program = if candidate.extension().is_some() && candidate.is_file() {
        Some(candidate.to_owned())
    } else {
        named
            .iter()
            .map(|kind| candidate.with_extension(kind))
            .find(|path| path.is_file())
    };
    let Some(program) = program.filter(|path| inside_scope(path)) else {
        return Ok(None);
    };
    let program = program.real_path()?;
    if !inside_scope(&program) {
        return Ok(None);
    }
    let metadata = fs::symlink_metadata(&program)?;
    Identity::new(program, &metadata).map(Some)
}

/// The caller supplies existing approved installation bases, not search
/// directories derived from a project or an ambient shell. An approved
/// user's own installation may be writable to that user, but no group or
/// other account can alter the selected executable or its containing path.
#[cfg(unix)]
pub fn verify(
    candidate: &Path,
    installation_bases: &[PathBuf],
    workspace: &Path,
    desktop_uid: u32,
) -> io::Result<Option<Identity>> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let inside_scope = |path: &Path| {
        path.is_absolute()
            && !path.starts_with(workspace)
            && !path.components().any(|part| part == Component::ParentDir)
    };
    let Some(search_base) =
        bound(candidate, installation_bases).filter(|_| inside_scope(candidate))
    else {
        return Ok(None);
    };
    let owned = |meta: &Metadata| {
        (meta.uid() == 0 || meta.uid() == desktop_uid) && meta.permissions().mode() & 0o022 == 0
    };
    let trusted_parents = |path: &Path, base: &Path| -> io::Result<bool> {
        for ancestor in path.ancestors().skip(1) {
            let meta = match fs::symlink_metadata(ancestor) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(error) => return Err(error),
            };
            if !meta.is_dir() || !owned(&meta) {
                return Ok(false);
            }
            if ancestor == base {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if !trusted_parents(candidate, &search_base)? {
        return Ok(None);
    }
    let canonical = match candidate.real_path() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some(base) = bound(&canonical, installation_bases).filter(|_| inside_scope(&canonical))
    else {
        return Ok(None);
    };
    if base.real_path()? != base {
        return Ok(None);
    }
    let metadata = fs::symlink_metadata(&canonical)?;
    if !metadata.is_file()
        || !owned(&metadata)
        || metadata.permissions().mode() & 0o111 == 0
        || metadata.permissions().mode() & 0o6000 != 0
    {
        return Ok(None);
    }
    if !trusted_parents(&canonical, &base)? {
        return Ok(None);
    }
    Identity::new(canonical, &metadata).map(Some)
}

/// Repeat the verifier after an explicit click before handing off the
/// executable. An application replacement invalidates the shown option.
pub fn still_matches(
    previous: &Identity,
    installation_bases: &[PathBuf],
    workspace: &Path,
    desktop_uid: u32,
) -> bool {
    verify(&previous.path, installation_bases, workspace, desktop_uid)
        .ok()
        .flatten()
        .as_ref()
        == Some(previous)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    #[test]
    fn root_bounded_probe_rejects_untrusted_paths_and_a_replacement() {
        let dir = std::env::temp_dir()
            .real_path()
            .unwrap()
            .join(format!("butler-editor-bin-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temporary = Temp(dir);
        let local = temporary.0.real_path().unwrap();
        let installed = local.join("installed");
        let workspace = local.join("project");
        fs::create_dir(&installed).unwrap();
        fs::create_dir(&workspace).unwrap();
        let bin = installed.join("fixture-editor");
        let override_path = workspace.join("fixture-editor");
        fs::write(&bin, "not an executable fixture payload").unwrap();
        fs::write(&override_path, "not a launcher").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&override_path, fs::Permissions::from_mode(0o755)).unwrap();
        let uid = fs::metadata(&installed).unwrap().uid();
        let bases = [installed.clone()];
        let shown = verify(&bin, &bases, &workspace, uid).unwrap().unwrap();
        assert!(still_matches(&shown, &bases, &workspace, uid));
        assert!(
            verify(&override_path, &bases, &workspace, uid)
                .unwrap()
                .is_none()
        );
        let escape = installed.join("looks-installed");
        symlink(&override_path, &escape).unwrap();
        assert!(verify(&escape, &bases, &workspace, uid).unwrap().is_none());
        let writable = installed.join("writable-dir");
        fs::create_dir(&writable).unwrap();
        fs::set_permissions(&writable, fs::Permissions::from_mode(0o777)).unwrap();
        let unsafe_leaf = writable.join("looks-safe");
        fs::copy(&bin, &unsafe_leaf).unwrap();
        fs::set_permissions(&unsafe_leaf, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            verify(&unsafe_leaf, &bases, &workspace, uid)
                .unwrap()
                .is_none()
        );
        let writable_alias = writable.join("links-to-good-install");
        symlink(&bin, &writable_alias).unwrap();
        assert!(
            verify(&writable_alias, &bases, &workspace, uid)
                .unwrap()
                .is_none()
        );
        let replaced = installed.join("replacement");
        fs::write(&replaced, "a different installed file").unwrap();
        fs::set_permissions(&replaced, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&replaced, &bin).unwrap();
        assert!(!still_matches(&shown, &bases, &workspace, uid));
        assert!(verify(&bin, &bases, &workspace, uid).unwrap().is_some());
    }
}
