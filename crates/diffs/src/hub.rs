//! What DiffsHub does before anything is drawn: finding the diff that a link
//! means, cutting a patch into files while it still arrives, and keeping one
//! list of them for the page and its tree.
use crate::{FileChange, FileDiff, Problem, parse_file};
use memchr::memmem;
use std::{borrow::Cow, collections::HashMap, fmt, sync::Arc};

/// Changes on GitHub that have an address of their own.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Target {
    pub owner: String,
    pub repo: String,
    pub what: What,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum What {
    Pull(u64),
    Commit(String),
    /// Two ends with dots between them, as GitHub writes a comparison.
    Compare(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BadLink {
    Empty,
    /// Only GitHub is read.
    OtherSite,
    /// A page of GitHub that is not a pull request, commit or comparison.
    NoDiff,
}

impl fmt::Display for BadLink {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Empty => "Paste a link to a pull request, commit or comparison.",
            Self::OtherSite => "Only links to GitHub can be opened.",
            Self::NoDiff => "This link isn't a pull request, commit or comparison.",
        })
    }
}

impl std::error::Error for BadLink {}

/// Names that GitHub allows. Nothing else gets into an address.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn is_sha(text: &str) -> bool {
    (4..=40).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `%2F` and the like, as a browser's address bar has them.
fn decoded(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return text.into();
    }
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let escaped = (*first == b'%')
            .then(|| std::str::from_utf8(tail.get(..2)?).ok())
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        bytes.push(escaped.unwrap_or(*first));
        rest = &tail[if escaped.is_some() { 2 } else { 0 }..];
    }
    String::from_utf8(bytes).map_or_else(|_| text.into(), Cow::from)
}

fn encoded(text: &str, keep: &[u8]) -> String {
    use fmt::Write;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) || keep.contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

impl Target {
    /// Read a link, a path like `owner/repo/pull/12` or `owner/repo#12`.
    pub fn parse(input: &str) -> Result<Self, BadLink> {
        let input = input.trim();
        if input.is_empty() {
            return Err(BadLink::Empty);
        }
        if let Some((repo, number)) = input.split_once('#')
            && let Some((owner, repo)) = repo.split_once('/')
            && let Ok(number) = number.parse()
            && is_name(owner)
            && is_name(repo)
        {
            return Ok(Self::new(owner, repo, What::Pull(number)));
        }
        let schemeless = input
            .strip_prefix("https://")
            .or_else(|| input.strip_prefix("http://"));
        let path = match schemeless {
            None if input.contains("://") => return Err(BadLink::OtherSite),
            None if input.starts_with('/') => &input[1..],
            _ => {
                let rest = schemeless.unwrap_or(input);
                let (first, path) = rest.split_once('/').unwrap_or((rest, ""));
                match first.to_ascii_lowercase().as_str() {
                    "github.com" | "www.github.com" => path,
                    "patch-diff.githubusercontent.com" => {
                        path.strip_prefix("raw/").ok_or(BadLink::NoDiff)?
                    }
                    // An account's name has no dot, and a site's has one.
                    other if schemeless.is_some() || other.contains('.') => {
                        return Err(BadLink::OtherSite);
                    }
                    _ => rest,
                }
            }
        };
        Self::of_path(path).ok_or(BadLink::NoDiff)
    }

    fn new(owner: &str, repo: &str, what: What) -> Self {
        Self {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            what,
        }
    }

    fn of_path(path: &str) -> Option<Self> {
        let path = path.split(['?', '#']).next()?.trim_end_matches('/');
        let mut parts = path.splitn(4, '/');
        let (owner, repo) = (parts.next()?, parts.next()?);
        let (kind, rest) = (parts.next()?, parts.next()?);
        let plain = |text: &str| {
            let text = text.strip_suffix(".diff").unwrap_or(text);
            text.strip_suffix(".patch").unwrap_or(text).to_owned()
        };
        let what = match kind {
            "pull" => {
                let mut parts = rest.split('/');
                let number = plain(parts.next()?).parse().ok()?;
                match (parts.next(), parts.next()) {
                    (Some("files" | "changes" | "commits"), Some(sha)) if is_sha(sha) => {
                        What::Commit(sha.to_owned())
                    }
                    _ => What::Pull(number),
                }
            }
            "commit" => What::Commit(Some(plain(rest)).filter(|sha| is_sha(sha))?),
            "compare" => {
                let range = decoded(rest).into_owned();
                let range = plain(&range);
                let odd = |sign: char| sign.is_control() || sign.is_whitespace();
                (range.contains("..")
                    && !range.contains(odd)
                    && range.split('/').all(|part| part != ".."))
                .then_some(What::Compare(range))?
            }
            _ => return None,
        };
        (is_name(owner) && is_name(repo)).then(|| Self::new(owner, repo, what))
    }

    /// The page a person would open.
    pub fn page(&self) -> String {
        let (owner, repo) = (&self.owner, &self.repo);
        let what = match &self.what {
            What::Pull(number) => format!("pull/{number}"),
            What::Commit(sha) => format!("commit/{sha}"),
            What::Compare(range) => format!("compare/{}", encoded(range, b"/:@")),
        };
        format!("https://github.com/{owner}/{repo}/{what}")
    }

    /// Where the whole patch is, for anyone.
    pub fn diff(&self) -> String {
        format!("{}.diff", self.page())
    }

    /// The same in GitHub's API, for someone signed in.
    pub fn api_path(&self) -> String {
        let (owner, repo) = (&self.owner, &self.repo);
        let what = match &self.what {
            What::Pull(number) => format!("pulls/{number}"),
            What::Commit(sha) => format!("commits/{sha}"),
            What::Compare(range) => format!("compare/{}", encoded(range, b"")),
        };
        format!("repos/{owner}/{repo}/{what}")
    }
}

/// A short name, like `owner/repo #12`.
impl fmt::Display for Target {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}/{}", self.owner, self.repo)?;
        match &self.what {
            What::Pull(number) => write!(out, " #{number}"),
            What::Commit(sha) => write!(out, "@{}", &sha[..sha.len().min(7)]),
            What::Compare(range) => write!(out, " {range}"),
        }
    }
}

const BOUNDARY: &[u8] = b"\ndiff --git ";

/// Cuts a patch into files as it comes in. A file is handed on once the next
/// one starts, so each is whole.
#[derive(Default)]
pub struct Splitter {
    buffer: Vec<u8>,
    /// How much of the buffer was searched already.
    searched: usize,
    started: bool,
}

/// What is left when a patch ends.
#[derive(Debug, Eq, PartialEq)]
pub enum Rest {
    Nothing,
    /// The last file.
    File(Vec<u8>),
    /// No file was seen at all, so this may be a patch without Git's headers.
    Whole(Vec<u8>),
}

impl Splitter {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(bytes);
        let mut files = Vec::new();
        let finder = memmem::Finder::new(BOUNDARY);
        let mut from = 0;
        if !self.started && self.buffer.starts_with(&BOUNDARY[1..]) {
            (self.started, self.searched) = (true, 1);
        }
        while let Some(found) = finder.find(&self.buffer[self.searched..]) {
            let next = self.searched + found + 1;
            if self.started {
                // The head of a mailed patch goes with the file after it.
                let split = mail_head(&self.buffer[from..next]).map_or(next, |at| from + at);
                files.push(self.buffer[from..split].to_vec());
                from = split;
            }
            self.started = true;
            self.searched = next;
        }
        self.buffer.drain(..from);
        // The start of a boundary may be all that came of it.
        let end = self.buffer.len().saturating_sub(BOUNDARY.len() - 1);
        self.searched = end.max(self.searched - from);
        files
    }

    pub fn finish(self) -> Rest {
        if self.buffer.trim_ascii().is_empty() {
            Rest::Nothing
        } else if self.started {
            Rest::File(self.buffer)
        } else {
            Rest::Whole(self.buffer)
        }
    }
}

/// Where the last `From <commit> ` line of a file's text starts.
fn mail_head(text: &[u8]) -> Option<usize> {
    memmem::rfind_iter(text, b"\nFrom ")
        .map(|at| at + 1)
        .find(|at| {
            let rest = &text[at + 5..];
            let sha = rest.iter().take_while(|b| b.is_ascii_hexdigit()).count();
            sha > 0 && rest.get(sha) == Some(&b' ')
        })
}

/// The first digits of the commit that a file's text is headed by.
fn commit_of(head: &[u8]) -> Option<String> {
    let at = if head.starts_with(b"From ") {
        0
    } else {
        memmem::find(head, b"\nFrom ")? + 1
    };
    let rest = &head[at + 5..];
    let sha: Vec<u8> = rest
        .iter()
        .copied()
        .take_while(u8::is_ascii_hexdigit)
        .collect();
    (!sha.is_empty() && rest.get(sha.len()) == Some(&b' '))
        .then(|| String::from_utf8_lossy(&sha[..sha.len().min(5)]).into_owned())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub files: usize,
    pub added: u64,
    pub removed: u64,
}

/// One file of the page.
pub struct Entry {
    /// Its place in the tree, with the commit first if there are several.
    pub path: Vec<u8>,
    pub diff: Arc<FileDiff>,
    /// Its longest line, in character cells.
    pub widest: usize,
    /// A later entry is about the same file.
    pub replaced: bool,
    /// What to show in the tree, where a change looks like any other file.
    pub change: FileChange,
}

/// Every file that came so far, in the order of the patch.
#[derive(Default)]
pub struct Collection {
    entries: Vec<Entry>,
    stats: Stats,
    latest: HashMap<Vec<u8>, usize>,
    prefix: Option<String>,
    pub problems: Vec<Problem>,
}

/// A part of a patch, read away from the window's thread.
#[derive(Debug, Default)]
pub struct Arrived {
    commit: Option<String>,
    files: Vec<(FileDiff, usize)>,
    problems: Vec<Problem>,
}

impl Arrived {
    /// One file's text, with what stands above it.
    pub fn file(text: Vec<u8>) -> Self {
        let start = if text.starts_with(&BOUNDARY[1..]) {
            0
        } else {
            memmem::find(&text, BOUNDARY).map_or(0, |at| at + 1)
        };
        let commit = commit_of(&text[..start]);
        let text: Arc<[u8]> = text.into();
        let (end, mut problems) = (text.len(), Vec::new());
        let file = parse_file(&text, start..end, &mut problems);
        Self {
            commit,
            files: vec![measured(file)],
            problems,
        }
    }

    /// A patch that came without Git's headers.
    pub fn whole(text: Vec<u8>) -> Self {
        let parsed = crate::parse_patches(&text.into());
        let files = parsed.commits.into_iter().flat_map(|commit| commit.files);
        Self {
            commit: None,
            files: files.map(measured).collect(),
            problems: parsed.problems,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

fn measured(file: FileDiff) -> (FileDiff, usize) {
    let widest = file.widest();
    (file, widest)
}

impl Collection {
    pub fn take(&mut self, arrived: Arrived) {
        if arrived.commit.is_some() {
            self.prefix = arrived.commit;
        }
        self.problems.extend(arrived.problems);
        for (file, widest) in arrived.files {
            self.push(file, widest);
        }
    }

    fn push(&mut self, diff: FileDiff, widest: usize) {
        self.stats.files += 1;
        self.stats.added += u64::from(diff.added);
        self.stats.removed += u64::from(diff.removed);
        let path = match &self.prefix {
            Some(prefix) => [prefix.as_bytes(), b"/", &diff.path].concat(),
            None => diff.path.clone(),
        };
        let mut change = diff.change;
        if let Some(before) = self.latest.insert(path.clone(), self.entries.len()) {
            let before = &mut self.entries[before];
            before.replaced = true;
            // Taken out and put back is a change to the same file.
            if before.change == FileChange::Deleted && change != FileChange::Deleted {
                change = FileChange::Change;
            }
        }
        self.entries.push(Entry {
            path,
            diff: Arc::new(diff),
            widest,
            replaced: false,
            change,
        });
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
