use std::{
    io,
    path::{Path, PathBuf},
};

/// The full path of something that exists, without links.
///
/// `Path::canonicalize` gives Windows paths a `\\\\?\\` in front, which Git
/// and most other programs cannot read.
pub trait RealPath {
    fn real_path(&self) -> io::Result<PathBuf>;
}

impl RealPath for Path {
    fn real_path(&self) -> io::Result<PathBuf> {
        dunce::canonicalize(self)
    }
}
