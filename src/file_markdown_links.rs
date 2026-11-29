//! Workspace-relative Markdown file targets. The click handler still opens the
//! result with the workspace's descriptor-anchored file reader.
use std::{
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

fn looks_local(raw: &str) -> bool {
    if raw.starts_with("./") || raw.starts_with("../") || raw.contains('/') {
        return true;
    }
    // A bare domain is not an implicitly relative file. An explicit
    // `./` or parent directory still names a local file of that suffix.
    if !raw.contains(char::is_whitespace)
        && let Some((_, tld)) = raw.rsplit_once('.')
        && matches!(
            tld.to_ascii_lowercase().as_str(),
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
    {
        return false;
    }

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
    ) || raw.rsplit_once('.').is_some_and(|(stem, suffix)| {
        !stem.is_empty()
            && !suffix.is_empty()
            && suffix
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_'))
    })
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
        let name = self.basename();
        match (self.line, self.end_line, self.column) {
            (Some(line), Some(end), _) => format!("{name} · L{line}–{end}"),
            (Some(line), _, Some(column)) => format!("{name} · L{line}:C{column}"),
            (Some(line), _, _) => format!("{name} · L{line}"),
            _ => name.to_owned(),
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
            path: result.iter().collect(),
            line: self.line,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
