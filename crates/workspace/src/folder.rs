//! A folder that stays the one that was opened.
//!
//! Everything below it is reached from the open folder, one name at a time
//! and never through a link, so that a folder that is swapped for a link
//! while Butler works cannot lead it out of a project.

use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Folder,
    File,
    /// A link, a pipe, a device.
    Other,
}

/// Which file on the computer this is, whatever it is called now.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Identity {
    volume: u64,
    file: u64,
}

pub use native::{Folder, identity};

/// A name below a path in a project, which is shown with `/` everywhere.
pub fn below(path: &Path, name: &OsStr) -> PathBuf {
    let mut whole = path.as_os_str().to_owned();
    if !whole.is_empty() {
        whole.push("/");
    }
    whole.push(name);
    whole.into()
}

/// A path as Git writes it, with slashes between its parts. `None` where the
/// computer cannot have such a name.
pub fn git_path(bytes: &[u8]) -> Option<&Path> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(Path::new(OsStr::from_bytes(bytes)))
    }
    #[cfg(windows)]
    {
        std::str::from_utf8(bytes).ok().map(Path::new)
    }
}

impl Folder {
    /// Opens an absolute path, whose every part has to be a real folder.
    pub fn open(path: &Path) -> io::Result<Self> {
        let (top, rest) = native::top(path)?;
        rest.components().try_fold(top, |folder, part| match part {
            Component::Normal(name) => folder.child(name),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The folder's path is not a plain one.",
            )),
        })
    }

    pub fn descend<'a>(&self, names: impl IntoIterator<Item = &'a OsStr>) -> io::Result<Self> {
        names
            .into_iter()
            .try_fold(self.try_clone()?, |folder, name| folder.child(name))
    }

    /// Its direct contents, without the folder itself and its parent.
    pub fn entries(&self) -> io::Result<impl Iterator<Item = io::Result<(OsString, Kind)>>> {
        native::entries(self)
    }
}

#[cfg(unix)]
mod native {
    use super::*;
    use rustix::{
        fd::OwnedFd,
        fs::{self, AtFlags, Dir, FileType, Mode, OFlags, Stat},
    };
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    #[derive(Debug)]
    pub struct Folder(OwnedFd);

    const FOLDER: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);
    /// Does not hang if the name is a pipe by now.
    const PLAIN: OFlags = OFlags::NOFOLLOW
        .union(OFlags::CLOEXEC)
        .union(OFlags::NONBLOCK);

    impl From<File> for Folder {
        fn from(folder: File) -> Self {
            Self(folder.into())
        }
    }

    pub(super) fn top(path: &Path) -> io::Result<(Folder, &Path)> {
        let rest = path.strip_prefix("/").map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "The path is not absolute.")
        })?;
        Ok((Folder(fs::open("/", FOLDER, Mode::empty())?), rest))
    }

    fn kind(mode: FileType) -> Kind {
        match mode {
            FileType::Directory => Kind::Folder,
            FileType::RegularFile => Kind::File,
            _ => Kind::Other,
        }
    }

    impl Folder {
        pub fn child(&self, name: &OsStr) -> io::Result<Self> {
            Ok(Self(fs::openat(&self.0, name, FOLDER, Mode::empty())?))
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Self(self.0.try_clone()?))
        }

        /// The open folder itself, for a program that is to run in it.
        pub fn handle(&self) -> io::Result<File> {
            Ok(File::from(self.0.try_clone()?))
        }

        fn stat(&self, name: &OsStr) -> io::Result<Stat> {
            Ok(fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?)
        }

        pub fn kind(&self, name: &OsStr) -> io::Result<Kind> {
            Ok(kind(FileType::from_raw_mode(self.stat(name)?.st_mode)))
        }

        pub fn identity(&self, name: &OsStr) -> io::Result<Identity> {
            let stat = self.stat(name)?;
            #[allow(clippy::unnecessary_cast, reason = "narrower on some systems")]
            Ok(Identity {
                volume: stat.st_dev as u64,
                file: stat.st_ino as u64,
            })
        }

        pub fn read(&self, name: &OsStr) -> io::Result<File> {
            Ok(fs::openat(&self.0, name, PLAIN | OFlags::RDONLY, Mode::empty())?.into())
        }

        pub fn edit(&self, name: &OsStr) -> io::Result<File> {
            Ok(fs::openat(&self.0, name, PLAIN | OFlags::RDWR, Mode::empty())?.into())
        }

        /// A new file that only this user can read.
        pub fn create(&self, name: &OsStr) -> io::Result<File> {
            Ok(fs::openat(
                &self.0,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::RUSR | Mode::WUSR,
            )?
            .into())
        }

        pub fn replace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            fs::renameat(&self.0, from, &self.0, to)?;
            // Some file systems cannot do this for a folder. The file's own
            // contents are on disk already.
            let _ = fs::fsync(&self.0);
            Ok(())
        }

        pub fn remove(&self, name: &OsStr) -> io::Result<()> {
            Ok(fs::unlinkat(&self.0, name, AtFlags::empty())?)
        }
    }

    pub(super) fn entries(
        folder: &Folder,
    ) -> io::Result<impl Iterator<Item = io::Result<(OsString, Kind)>>> {
        let again = folder.try_clone()?;
        Ok(Dir::read_from(&folder.0)?.filter_map(move |entry| {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => return Some(Err(error.into())),
            };
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                return None;
            }
            let kind = match entry.file_type() {
                FileType::Unknown => again.kind(name).unwrap_or(Kind::Other),
                known => kind(known),
            };
            Some(Ok((name.to_owned(), kind)))
        }))
    }

    pub fn identity(file: &File) -> io::Result<Identity> {
        let metadata = file.metadata()?;
        Ok(Identity {
            volume: metadata.dev(),
            file: metadata.ino(),
        })
    }
}

/// Windows has no way to open a name below an open folder. While Butler has
/// a folder open here, though, nobody can rename or delete it, so its path
/// keeps leading to it.
#[cfg(windows)]
mod native {
    use super::*;
    use std::{
        fs::{self, Metadata, OpenOptions},
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::PathBuf,
        sync::Arc,
    };

    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const REPARSE_POINT: u32 = 0x0400;
    const SHARE_READ: u32 = 1;
    const SHARE_WRITE: u32 = 2;

    #[derive(Clone, Debug)]
    pub struct Folder {
        path: PathBuf,
        /// Every folder down to this one, each held open.
        _held: Vec<Arc<File>>,
    }

    fn hold(path: &Path) -> io::Result<Arc<File>> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ | SHARE_WRITE)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(path)?;
        match kind(&file.metadata()?) {
            Kind::Folder => Ok(Arc::new(file)),
            _ => Err(io::ErrorKind::NotADirectory.into()),
        }
    }

    pub(super) fn top(path: &Path) -> io::Result<(Folder, &Path)> {
        let mut parts = path.components();
        let (Some(prefix @ Component::Prefix(_)), Some(Component::RootDir)) =
            (parts.next(), parts.next())
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The path is not absolute.",
            ));
        };
        let mut root = PathBuf::from(prefix.as_os_str());
        root.push(std::path::MAIN_SEPARATOR_STR);
        let held = vec![hold(&root)?];
        Ok((
            Folder {
                path: root,
                _held: held,
            },
            parts.as_path(),
        ))
    }

    fn kind(metadata: &Metadata) -> Kind {
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            Kind::Other
        } else if metadata.is_dir() {
            Kind::Folder
        } else if metadata.is_file() {
            Kind::File
        } else {
            Kind::Other
        }
    }

    impl Folder {
        fn at(&self, name: &OsStr) -> io::Result<PathBuf> {
            let mut parts = Path::new(name).components();
            match (parts.next(), parts.next()) {
                (Some(Component::Normal(only)), None) if only == name => Ok(self.path.join(name)),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Not a plain name.",
                )),
            }
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub fn child(&self, name: &OsStr) -> io::Result<Self> {
            let path = self.at(name)?;
            let mut held = self._held.clone();
            held.push(hold(&path)?);
            Ok(Self { path, _held: held })
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(self.clone())
        }

        pub fn kind(&self, name: &OsStr) -> io::Result<Kind> {
            Ok(kind(&fs::symlink_metadata(self.at(name)?)?))
        }

        pub fn identity(&self, name: &OsStr) -> io::Result<Identity> {
            identity(&self.plain(name, OpenOptions::new().read(true))?)
        }

        fn plain(&self, name: &OsStr, how: &mut OpenOptions) -> io::Result<File> {
            let file = how.custom_flags(OPEN_REPARSE_POINT).open(self.at(name)?)?;
            match kind(&file.metadata()?) {
                Kind::File => Ok(file),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Not a plain file.",
                )),
            }
        }

        pub fn read(&self, name: &OsStr) -> io::Result<File> {
            self.plain(name, OpenOptions::new().read(true))
        }

        pub fn edit(&self, name: &OsStr) -> io::Result<File> {
            self.plain(name, OpenOptions::new().read(true).write(true))
        }

        /// A new file, with the rights of the folder it is in.
        pub fn create(&self, name: &OsStr) -> io::Result<File> {
            self.plain(name, OpenOptions::new().write(true).create_new(true))
        }

        pub fn replace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            fs::rename(self.at(from)?, self.at(to)?)
        }

        pub fn remove(&self, name: &OsStr) -> io::Result<()> {
            fs::remove_file(self.at(name)?)
        }
    }

    pub(super) fn entries(
        folder: &Folder,
    ) -> io::Result<impl Iterator<Item = io::Result<(OsString, Kind)>>> {
        Ok(fs::read_dir(&folder.path)?.map(|entry| {
            let entry = entry?;
            // Read from the folder's own list, which does not follow links.
            let kind = entry.metadata().map_or(Kind::Other, |found| kind(&found));
            Ok((entry.file_name(), kind))
        }))
    }

    pub fn identity(file: &File) -> io::Result<Identity> {
        let found = winapi_util::file::information(file)?;
        Ok(Identity {
            volume: found.volume_serial_number(),
            file: found.file_index(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::RealPath;
    use std::{collections::BTreeMap, fs, io::Write};

    #[test]
    fn a_folder_lists_reads_and_replaces_only_its_own_plain_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = crate::RealPath::real_path(temp.path()).unwrap();
        fs::create_dir_all(root.join("one/two")).unwrap();
        fs::write(root.join("one/a.txt"), "old").unwrap();
        let folder = Folder::open(&root.join("one")).unwrap();
        let found: BTreeMap<_, _> = folder.entries().unwrap().map(Result::unwrap).collect();
        assert_eq!(
            found,
            BTreeMap::from([("a.txt".into(), Kind::File), ("two".into(), Kind::Folder)])
        );
        let mut file = folder.create("b.txt".as_ref()).unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        assert_eq!(
            folder.create("b.txt".as_ref()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let before = folder.identity("b.txt".as_ref()).unwrap();
        folder.replace("b.txt".as_ref(), "a.txt".as_ref()).unwrap();
        assert_eq!(folder.identity("a.txt".as_ref()).unwrap(), before);
        assert_eq!(fs::read(root.join("one/a.txt")).unwrap(), b"new");
        assert!(folder.child("a.txt".as_ref()).is_err());
        assert!(
            folder
                .read("two".as_ref())
                .and_then(|file| {
                    // Unix opens a folder for reading and then cannot read it.
                    io::read_to_string(file)
                })
                .is_err()
        );
        assert!(Folder::open(Path::new("relative")).is_err());
        assert!(Folder::open(&root.join("missing")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_named_but_never_followed() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().real_path().unwrap();
        fs::create_dir(root.join("real")).unwrap();
        fs::write(root.join("real/secret"), "x").unwrap();
        std::os::unix::fs::symlink("real", root.join("link")).unwrap();
        std::os::unix::fs::symlink("real/secret", root.join("file")).unwrap();
        let folder = Folder::open(&root).unwrap();
        assert_eq!(folder.kind("link".as_ref()).unwrap(), Kind::Other);
        assert!(folder.child("link".as_ref()).is_err());
        assert!(folder.read("file".as_ref()).is_err());
        assert!(Folder::open(&root.join("link")).is_err());
    }
}
