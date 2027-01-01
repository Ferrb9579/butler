//! Metadata from Git's NUL-delimited raw/numstat review output. Path bytes
//! stay separate from presentation so tabs, newlines and non-UTF-8 paths
//! never turn into a different filename when a row is opened.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeType {
    Change,
    New,
    Deleted,
    RenamePure,
    RenameChanged,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiffFileStat<'a> {
    pub path: &'a [u8],
    pub previous_path: Option<&'a [u8]>,
    pub change: Option<ChangeType>,
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidDiffMetadata;

pub fn parse_review_numstat(raw: &[u8]) -> Result<Vec<DiffFileStat<'_>>, InvalidDiffMetadata> {
    parse_review_numstat_with_whitespace(raw, false)
}

pub fn parse_review_numstat_with_whitespace(
    raw: &[u8],
    ignore_whitespace: bool,
) -> Result<Vec<DiffFileStat<'_>>, InvalidDiffMetadata> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let records = raw.strip_suffix(b"\0").ok_or(InvalidDiffMetadata)?;
    let mut fields = records.split(|b| *b == 0);
    let mut files = Vec::new();
    let mut change_types = BTreeMap::new();
    while let Some(field) = fields.next() {
        if field.starts_with(b":") {
            let status = field
                .rsplit(|b| *b == b' ')
                .next()
                .ok_or(InvalidDiffMetadata)?;
            let (change, two_paths) = match status {
                b"A" => (ChangeType::New, false),
                b"D" => (ChangeType::Deleted, false),
                b"R100" => (ChangeType::RenamePure, true),
                [b'R', ..] => (ChangeType::RenameChanged, true),
                [b'C', ..] => (ChangeType::Change, true),
                [b'M' | b'T' | b'U' | b'X' | b'B', ..] => (ChangeType::Change, false),
                _ => return Err(InvalidDiffMetadata),
            };
            if two_paths {
                take_path(&mut fields)?;
            }
            let mut raw_modes = field[1..].split(|byte| *byte == b' ');
            let before = raw_modes.next().ok_or(InvalidDiffMetadata)?;
            let after = raw_modes.next().ok_or(InvalidDiffMetadata)?;
            // Git can emit a raw same-mode M while -w suppresses the
            // corresponding numstat row. No other incomplete pairing is
            // accepted (in particular, preserve mode-only and rename rows).
            let raw_only = ignore_whitespace
                && status == b"M"
                && before == after
                && matches!(before, b"100644" | b"100755");
            if change_types
                .insert(take_path(&mut fields)?, (change, raw_only))
                .is_some()
            {
                return Err(InvalidDiffMetadata);
            }
            continue;
        }
        let mut cols = field.splitn(3, |b| *b == b'\t');
        let additions = count(cols.next().ok_or(InvalidDiffMetadata)?)?;
        let deletions = count(cols.next().ok_or(InvalidDiffMetadata)?)?;
        let path = cols.next().ok_or(InvalidDiffMetadata)?;
        if additions.is_none() != deletions.is_none() {
            return Err(InvalidDiffMetadata);
        }
        let (path, previous_path) = if path.is_empty() {
            let previous_path = take_path(&mut fields)?;
            (take_path(&mut fields)?, Some(previous_path))
        } else {
            (path, None)
        };
        files.push(DiffFileStat {
            path,
            previous_path,
            change: change_types.remove(path).map(|(change, _)| change),
            additions: additions.unwrap_or(0),
            deletions: deletions.unwrap_or(0),
            binary: additions.is_none(),
        });
    }
    if change_types.values().all(|(_, raw_only)| *raw_only) {
        Ok(files)
    } else {
        Err(InvalidDiffMetadata)
    }
}

fn take_path<'a>(
    fields: &mut impl Iterator<Item = &'a [u8]>,
) -> Result<&'a [u8], InvalidDiffMetadata> {
    fields
        .next()
        .filter(|p| !p.is_empty())
        .ok_or(InvalidDiffMetadata)
}

fn count(bytes: &[u8]) -> Result<Option<u64>, InvalidDiffMetadata> {
    if bytes == b"-" {
        return Ok(None);
    }
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(InvalidDiffMetadata);
    }
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|value| value.parse().ok())
        .map(Some)
        .ok_or(InvalidDiffMetadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::RealPath;

    #[test]
    fn distinguishes_new_deleted_changed_and_both_rename_states() {
        let raw = b":100644 100644 a1 b2 R100\0before name\0after\tname\0:100644 100644 a1 b2 R075\0old\0new\0:000000 100644 00 b2 A\0picture\xff.png\0:100644 000000 a1 00 D\0removed\0:100644 100644 a1 b2 M\0type\nnotes\00\t0\t\0before name\0after\tname\03\t2\t\0old\0new\0-\t-\tpicture\xff.png\00\t7\tremoved\01\t1\ttype\nnotes\0";
        let files = parse_review_numstat(raw).unwrap();
        assert_eq!(
            files.iter().map(|f| f.change).collect::<Vec<_>>(),
            [
                ChangeType::RenamePure,
                ChangeType::RenameChanged,
                ChangeType::New,
                ChangeType::Deleted,
                ChangeType::Change
            ]
            .map(Some)
        );
        assert_eq!(files[0].path, b"after\tname");
        assert_eq!(files[0].previous_path, Some(b"before name".as_slice()));
        assert_eq!((files[1].additions, files[1].deletions), (3, 2));
        assert_eq!(files[2].path, b"picture\xff.png");
        assert!(files[2].binary);
        assert_eq!(files[3].deletions, 7);
        assert_eq!(files[4].path, b"type\nnotes");
        assert!(!files[4].binary);
    }

    #[test]
    fn incomplete_output_never_looks_like_an_empty_diff() {
        assert_eq!(parse_review_numstat(b"").unwrap(), vec![]);
        assert_eq!(parse_review_numstat(b"1\t0\tfoo"), Err(InvalidDiffMetadata));
        assert_eq!(
            parse_review_numstat(b":100644 100644 aa bb M\0file\0"),
            Err(InvalidDiffMetadata)
        );
        assert_eq!(
            parse_review_numstat(b"1\t0\t\0old\0"),
            Err(InvalidDiffMetadata)
        );
        assert_eq!(
            parse_review_numstat(b"-\t7\tfile\0"),
            Err(InvalidDiffMetadata)
        );
        assert_eq!(
            parse_review_numstat(b"18446744073709551616\t0\tfile\0"),
            Err(InvalidDiffMetadata)
        );
        assert_eq!(
            parse_review_numstat(b"1\t0\t:literal\0").unwrap()[0].change,
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_git_output_for_real_rename_binary_and_unusual_local_paths() {
        use std::{ffi::OsString, fs, os::unix::ffi::OsStringExt, path::PathBuf, process::Command};
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        // Test-only Git in a newly seeded disposable repository. The app
        // never resolves project Git executables through developer PATH.
        let fixture = Fixture(
            std::env::temp_dir()
                .real_path()
                .unwrap()
                .join(format!("butler-diff-stat-{}", uuid::Uuid::new_v4())),
        );
        fs::create_dir(&fixture.0).unwrap();
        let run = |args: &[&str]| {
            let output = Command::new("git")
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .envs([
                    ("HOME", "/dev/null"),
                    ("GIT_CONFIG_NOSYSTEM", "1"),
                    ("GIT_CONFIG_GLOBAL", "/dev/null"),
                    ("GIT_ALLOW_PROTOCOL", ""),
                    ("GIT_AUTHOR_NAME", "Fixture"),
                    ("GIT_AUTHOR_EMAIL", "fixture@example.invalid"),
                    ("GIT_COMMITTER_NAME", "Fixture"),
                    ("GIT_COMMITTER_EMAIL", "fixture@example.invalid"),
                ])
                .args(["-c", "core.hooksPath=/dev/null"])
                .args(args)
                .current_dir(&fixture.0)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "fixture git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            output.stdout
        };
        run(&["init", "--quiet", "--template="]);
        fs::write(fixture.0.join("before"), b"line one\nline two\n").unwrap();
        fs::write(fixture.0.join("deleted"), b"gone\n").unwrap();
        run(&["add", "--all"]);
        run(&["commit", "--quiet", "-m", "before"]);
        fs::rename(fixture.0.join("before"), fixture.0.join("after\tname")).unwrap();
        fs::remove_file(fixture.0.join("deleted")).unwrap();
        fs::write(
            fixture.0.join(OsString::from_vec(b"binary\xff".to_vec())),
            b"data\0binary",
        )
        .unwrap();
        run(&["add", "--all"]);
        let stdout = run(&[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--raw",
            "--numstat",
            "-z",
            "HEAD",
            "--",
        ]);
        let files = parse_review_numstat(&stdout).unwrap();
        assert_eq!(files.len(), 3);
        let rename = files.iter().find(|f| f.path == b"after\tname").unwrap();
        assert_eq!(rename.change, Some(ChangeType::RenamePure));
        assert_eq!(rename.previous_path, Some(b"before".as_slice()));
        assert!(
            files
                .iter()
                .any(|f| f.path == b"binary\xff" && f.binary && f.change == Some(ChangeType::New))
        );
        assert!(files.iter().any(|f| f.path == b"deleted"
            && f.deletions == 1
            && f.change == Some(ChangeType::Deleted)));
    }
}
