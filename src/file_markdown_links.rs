//! Workspace-relative Markdown file targets. The click handler still opens the
//! result with the workspace's descriptor-anchored file reader.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::OsString,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReference {
    pub authored_href: String,
    path: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub end_line: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTarget {
    pub path: PathBuf,
    pub line: Option<usize>,
}

fn positive(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<usize>().ok().filter(|&n| n > 0)
}

fn split_hash(hash: &str) -> Option<(usize, Option<usize>, Option<usize>)> {
    let hash = hash.strip_prefix(['L', 'l'])?;
    if let Some((line, column)) = hash.split_once(['C', 'c']) {
        return Some((positive(line)?, Some(positive(column)?), None));
    }
    if let Some((line, end)) = hash.split_once('-') {
        let line = positive(line)?;
        let end = positive(end.strip_prefix(['L', 'l']).unwrap_or(end))?;
        return Some((line, None, (end > line).then_some(end)));
    }
    Some((positive(hash)?, None, None))
}

fn split_colon(path: &str) -> Option<(&str, Option<usize>, Option<usize>, Option<usize>)> {
    let Some((name, position)) = path.split_once(':') else {
        return Some((path, None, None, None));
    };
    if let Some((line, column)) = position.split_once(':') {
        return Some((name, Some(positive(line)?), Some(positive(column)?), None));
    }
    if let Some((line, end)) = position.split_once('-') {
        let line = positive(line)?;
        let end = positive(end)?;
        return Some((name, Some(line), None, (end > line).then_some(end)));
    }
    Some((name, Some(positive(position)?), None, None))
}

fn unescape_path(raw: &str) -> Option<String> {
    let mut output = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    let hex = |b: u8| -> Option<u8> { (b as char).to_digit(16).map(|n| n as u8) };
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let value = (hex(bytes.next()?)? << 4) | hex(bytes.next()?)?;
            // Never reinterpret encoded path delimiters.
            if matches!(value, b'/' | b'\\') {
                return None;
            }
            output.push(value);
        } else {
            output.push(byte);
        }
    }
    let path = String::from_utf8(output).ok()?;
    (!path
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '\\' | '<' | '>' | '"' | '|' | '?' | '*')))
    .then_some(path)
}

fn is_generic_tld(value: &str) -> bool {
    matches!(
        value,
        "com"
            | "net"
            | "org"
            | "io"
            | "dev"
            | "app"
            | "ai"
            | "co"
            | "edu"
            | "gov"
            | "mil"
            | "info"
            | "biz"
            | "xyz"
            | "me"
            | "tv"
            | "gg"
            | "chat"
            | "cloud"
            | "site"
            | "online"
            | "tech"
            | "store"
            | "link"
    )
}

fn is_named_file(raw: &str) -> bool {
    matches!(
        raw,
        "Makefile"
            | "makefile"
            | "GNUmakefile"
            | "Dockerfile"
            | "Containerfile"
            | "Justfile"
            | "justfile"
            | "Rakefile"
            | "Gemfile"
            | "Procfile"
            | "Brewfile"
            | "Caddyfile"
            | "Vagrantfile"
            | "Jenkinsfile"
            | "Podfile"
            | "Fastfile"
            | "BUILD"
            | "WORKSPACE"
            | "LICENSE"
            | "LICENCE"
            | "COPYING"
            | "NOTICE"
            | "AUTHORS"
            | "CONTRIBUTORS"
            | "CHANGELOG"
            | "README"
            | "CODEOWNERS"
    )
}

fn looks_local(raw: &str) -> bool {
    if raw.starts_with("./") || raw.starts_with("../") || raw.contains('/') {
        return true;
    }
    // A bare domain is not an implicitly relative file. An explicit
    // `./` or parent directory still names a local file of that suffix.
    if !raw.contains(char::is_whitespace)
        && let Some((_, tld)) = raw.rsplit_once('.')
        && is_generic_tld(&tld.to_ascii_lowercase())
    {
        return false;
    }
    is_named_file(raw)
        || raw.rsplit_once('.').is_some_and(|(stem, suffix)| {
            !stem.is_empty()
                && !suffix.is_empty()
                && suffix
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_'))
        })
}

fn inline_hostname(segment: &str, has_position: bool) -> bool {
    if segment.starts_with('.') {
        return false;
    }
    let lower = segment.to_ascii_lowercase();
    if lower == "localhost" {
        return true;
    }
    let Some((_, tld)) = lower.rsplit_once('.') else {
        return false;
    };
    if lower
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return true;
    }
    is_generic_tld(tld)
        || (!has_position
            && matches!(
                tld,
                "uk" | "de"
                    | "fr"
                    | "nl"
                    | "se"
                    | "no"
                    | "fi"
                    | "dk"
                    | "pl"
                    | "ch"
                    | "at"
                    | "be"
                    | "es"
                    | "it"
                    | "pt"
                    | "eu"
                    | "us"
                    | "ca"
                    | "au"
                    | "nz"
                    | "jp"
                    | "kr"
                    | "cn"
                    | "br"
                    | "ru"
                    | "mx"
                    | "ie"
                    | "cz"
                    | "tr"
                    | "sg"
                    | "hk"
                    | "cc"
            ))
}

fn ascii_file_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, suffix)| {
        !suffix.is_empty()
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

fn spaced_absolute_file_path(path: &str, root: &str) -> bool {
    use std::sync::LazyLock;
    static WORD: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[\p{L}\p{M}\p{N}._$+@()\[\]-]+$").unwrap());
    let body = &path[root.len()..];
    let Some(first_space) = body.find(' ') else {
        return false;
    };
    if body.ends_with("//") {
        return false;
    }
    let body_without_trailing_slash = body.strip_suffix('/').unwrap_or(body);
    if !body_without_trailing_slash.split('/').all(|segment| {
        segment.split(' ').enumerate().all(|(index, word)| {
            WORD.is_match(word)
                && !(index > 0
                    && word.starts_with('-')
                    && word
                        .trim_start_matches('-')
                        .chars()
                        .next()
                        .is_some_and(char::is_alphabetic))
        })
    }) {
        return false;
    }
    if body[..first_space]
        .rsplit_once('/')
        .is_some_and(|(dirs, _)| dirs.split('/').any(|part| matches!(part, "bin" | "sbin")))
    {
        return false;
    }
    if root == "/"
        && !body[first_space..].contains('/')
        && !body.starts_with("Users/")
        && !body.starts_with("home/")
    {
        return false;
    }
    let name = body.rsplit('/').next().unwrap_or("");
    body.ends_with('/') || ascii_file_extension(name) || is_named_file(name)
}

/// Advisory classification from the pinned T3 inline-code path heuristic.
/// This does not authorize a path or change explicit Markdown destinations.
/// The eventual open still runs the independent workspace-only path parser.
pub fn inline_code_candidate(raw: &str) -> Option<String> {
    use regex::Regex;
    use std::sync::LazyLock;
    static POSITION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r":[0-9]+(?::[0-9]+|-[0-9]+)?$").unwrap());
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]\.[0-9][^.]*$").unwrap());
    let token = raw.trim();
    if token.is_empty() || token.contains('`') {
        return None;
    }
    let normalized = token.replace('\\', "/");
    let pos = POSITION.find(&normalized);
    let path = pos.map_or(normalized.as_str(), |m| &normalized[..m.start()]);
    let separator = path.contains('/');
    if !separator && pos.is_none() {
        return None;
    }
    if path
        .split('/')
        .any(|part| part == "…" || (part.len() >= 3 && part.bytes().all(|b| b == b'.')))
    {
        return None;
    }
    let windows_drive = path.as_bytes().get(0..3).is_some_and(|bytes| {
        bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
    });
    let root = if windows_drive {
        Some(&path[..3])
    } else if path.starts_with("~/") {
        Some("~/")
    } else if path.starts_with('/') {
        Some("/")
    } else {
        None
    };
    if token.chars().any(char::is_whitespace)
        && !root.is_some_and(|prefix| spaced_absolute_file_path(path, prefix))
    {
        return None;
    }
    if root.is_some() || path.starts_with("./") || path.starts_with("../") {
        return Some(normalized);
    }
    if path.ends_with('/') || inline_hostname(path.split('/').next()?, pos.is_some()) {
        return None;
    }
    let name = path.rsplit('/').next()?;
    if VERSION.is_match(name) {
        return None;
    }
    let extension = name
        .rsplit_once('.')
        .map(|(_, suffix)| suffix)
        .filter(|suffix| !suffix.is_empty());
    let ascii_extension = ascii_file_extension(name);
    if !ascii_extension
        && !is_named_file(name)
        && (pos.is_none() || (separator && extension.is_none()))
    {
        return None;
    }
    Some(normalized)
}

/// The folders to show with each file whose name another file shares. Pinned
/// T3 fileLinks.ts, `buildFileLinkParentSuffixByPath`.
pub fn parent_suffixes(paths: &BTreeSet<String>) -> HashMap<String, String> {
    let parents = |path: &str| -> Vec<String> {
        let mut parts: Vec<_> = path
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        parts.pop();
        parts
    };
    let last = |parts: &[String], depth: usize| parts[parts.len() - depth..].join("/");
    let mut named: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
    for path in paths {
        let name = path.rsplit('/').next().unwrap_or(path);
        named.entry(name).or_default().push(path);
    }
    let mut found = HashMap::new();
    for group in named.into_values().filter(|group| group.len() > 1) {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for path in &group {
            let parts = parents(path);
            for depth in 1..=parts.len() {
                *counts.entry(last(&parts, depth)).or_default() += 1;
            }
        }
        for path in group {
            let parts = parents(path);
            if parts.is_empty() {
                continue;
            }
            let own = (1..=parts.len())
                .find(|depth| counts[&last(&parts, *depth)] == 1)
                .unwrap_or(parts.len());
            found.insert(path.clone(), last(&parts, own.max(2).min(parts.len())));
        }
    }
    found
}

impl FileReference {
    pub fn parse(href: &str) -> Option<Self> {
        if href.is_empty() || href.len() > 4096 || href.trim() != href || href.contains('?') {
            return None;
        }
        let (raw, hash) = href
            .split_once('#')
            .map_or((href, None), |(path, hash)| (path, Some(hash)));
        let decoded = unescape_path(raw)?;
        let (path, mut line, mut column, mut end_line) = split_colon(&decoded)?;
        if let Some(hash) = hash {
            let (at, col, end) = split_hash(hash)?;
            if line.is_none() {
                line = Some(at);
                column = col;
                end_line = end;
            }
        }
        if path.starts_with(['/', '~']) || path.ends_with('/') || !looks_local(path) {
            return None;
        }
        if path.split('/').any(|segment| {
            segment.is_empty()
                || segment == "…"
                || (segment.len() >= 3 && segment.bytes().all(|b| b == b'.'))
        }) {
            return None;
        }
        let name = Path::new(path).file_name()?.to_str()?;
        if matches!(name, "." | "..") {
            return None;
        }
        Some(Self {
            authored_href: href.into(),
            path: path.into(),
            line,
            column,
            end_line,
        })
    }

    pub fn basename(&self) -> &str {
        self.path.rsplit('/').next().expect("validated file path")
    }

    pub fn chip_label(&self) -> String {
        self.label_beside(None)
    }

    /// With the folders that tell it from another file of the same name.
    pub fn label_beside(&self, folders: Option<&str>) -> String {
        let name = match folders {
            Some(folders) => format!("{} · {folders}", self.basename()),
            None => self.basename().to_owned(),
        };
        match (self.line, self.end_line, self.column) {
            (Some(line), Some(end), _) => format!("{name} · L{line}–{end}"),
            (Some(line), _, Some(column)) => format!("{name} · L{line}:C{column}"),
            (Some(line), _, _) => format!("{name} · L{line}"),
            _ => name,
        }
    }

    pub fn label_names_file(&self, label: &str) -> bool {
        let label = label.trim().replace('\\', "/");
        let Some((path, line, column, end)) = split_colon(&label) else {
            return false;
        };
        if line.is_some_and(|line| Some(line) != self.line)
            || column.is_some_and(|column| Some(column) != self.column)
            || end.is_some_and(|end| Some(end) != self.end_line)
        {
            return false;
        }
        let label = path
            .strip_prefix("./")
            .unwrap_or(path)
            .trim_end_matches('/');
        let destination = self.path.strip_prefix("./").unwrap_or(&self.path);
        label.is_empty()
            || label == destination
            || destination
                .strip_suffix(label)
                .is_some_and(|prefix| prefix.ends_with('/'))
    }

    pub fn resolve(&self, markdown_file: &Path) -> Option<LocalTarget> {
        self.resolve_in(markdown_file.parent()?)
    }

    pub fn resolve_in(&self, base: &Path) -> Option<LocalTarget> {
        let mut result = Vec::<OsString>::new();
        for component in base.components() {
            match component {
                Component::Normal(name) => result.push(name.to_owned()),
                Component::CurDir => (),
                _ => return None,
            }
        }
        for part in self.path.split('/') {
            match part {
                "." => (),
                ".." => {
                    result.pop()?;
                }
                name => result.push(name.into()),
            }
        }
        (!result.is_empty()).then(|| LocalTarget {
            path: result.iter().fold(PathBuf::new(), |path, name| {
                crate::folder::below(&path, name)
            }),
            line: self.line,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaced_absolute_code_patterns_exclude_commands_and_preserve_path_classification() {
        assert!(inline_code_candidate("/usr/bin/python3 -m venv .venv").is_none());
        assert!(inline_code_candidate("/usr/local/bin/node server.js").is_none());
        assert!(inline_code_candidate("/Users/me/Mobile Documents/a - b.md").is_some());
        assert!(inline_code_candidate("C:\\Users\\Me\\My Documents\\file.txt:14").is_some());
    }

    #[test]
    fn accepts_markdown_relative_links_with_percent_encoded_utf8_and_exact_line_metadata() {
        let file = FileReference::parse("../spec/My%20r%C3%A9sum%C3%A9.md#L12-L17").unwrap();
        assert_eq!(file.basename(), "My résumé.md");
        assert_eq!(file.chip_label(), "My résumé.md · L12–17");
        assert_eq!(
            file.resolve(Path::new("docs/readme.md")).unwrap(),
            LocalTarget {
                path: "spec/My résumé.md".into(),
                line: Some(12)
            }
        );
        assert!(file.label_names_file("My résumé.md"));
        assert!(!file.label_names_file("My résumé.md:22"));
        assert!(!file.label_names_file("Read the guide"));
        assert_eq!(
            FileReference::parse("src/main.rs:12:7")
                .unwrap()
                .chip_label(),
            "main.rs · L12:C7"
        );
        assert_eq!(
            FileReference::parse("README").unwrap().chip_label(),
            "README"
        );
    }

    #[test]
    fn rejects_host_paths_malformed_urls_and_workspace_escape_without_double_decoding() {
        for invalid in [
            "https://secure.example/path",
            "example.com",
            "file:///tmp/local.md",
            "//remote/a.md",
            "C:/Users/n/notes.md",
            "~/private.md",
            "guide.md#heading",
            "a%2fb.md",
            "a%00b.md",
            "a%5cb.md",
            "a%F.md",
            "/usr/local/read.md",
            "folder/…/a.md",
        ] {
            assert!(FileReference::parse(invalid).is_none(), "{invalid}");
        }
        let escape = FileReference::parse("../../secret.md").unwrap();
        assert!(escape.resolve(Path::new("docs/index.md")).is_none());
        let literal = FileReference::parse("%252e%252e/file.md").unwrap();
        assert_eq!(
            literal.resolve(Path::new("docs/index.md")).unwrap().path,
            Path::new("docs/%2e%2e/file.md")
        );
    }
}
