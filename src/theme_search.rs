//! Themes from Open VSX, the public store of VS Code extensions. Pinned T3
//! openVsxThemes.ts: only free licences, a checksum, and limits on what a
//! package may hold.

use crate::theme_maker;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use std::{
    io::{Cursor, Read as _},
    time::Duration,
};
use thiserror::Error;
use ureq::{
    http::Uri,
    tls::{RootCerts, TlsConfig},
};
use zip::ZipArchive;

pub const STORE: &str = "https://open-vsx.org";
const LICENSES: [&str; 9] = [
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC0-1.0",
    "ISC",
    "MIT",
    "MPL-2.0",
    "Unlicense",
];
const LARGEST_ANSWER: u64 = 512 * 1024;
const LARGEST_PACKAGE: u64 = 20 * 1024 * 1024;
const LARGEST_FILE: u64 = 256 * 1024;
const MOST_THEMES: usize = 40;
const DEEPEST: usize = 8;
const FOUND: usize = 8;

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("Open VSX could not be reached: {0}")]
    Network(#[from] ureq::Error),
    #[error("Open VSX gave an answer that could not be read.")]
    Answer,
    #[error("The theme's download was changed on the way. Nothing was added.")]
    Checksum,
    #[error("The theme's package could not be read: {0}")]
    Package(String),
    #[error("That extension has no color themes Butler can use.")]
    NoThemes,
}

impl From<zip::result::ZipError> for SearchError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Package(error.to_string())
    }
}

/// An extension with themes that may be used freely.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Extension {
    pub namespace: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub license: String,
    pub downloads: u64,
    version: String,
    package: String,
    checksum: String,
}

#[derive(Deserialize)]
struct Page {
    extensions: Vec<Named>,
}

#[derive(Deserialize)]
struct Named {
    namespace: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Facts {
    namespace: String,
    name: String,
    version: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    download_count: u64,
    files: Files,
}

#[derive(Deserialize)]
struct Files {
    download: String,
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    publisher: String,
    version: String,
    #[serde(default)]
    contributes: Contributes,
}

#[derive(Default, Deserialize)]
struct Contributes {
    #[serde(default)]
    themes: Vec<Contribution>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Contribution {
    path: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    ui_theme: Option<String>,
}

#[derive(Clone)]
pub struct Store {
    address: String,
    agent: ureq::Agent,
}

impl Default for Store {
    fn default() -> Self {
        Self::at(STORE)
    }
}

impl Store {
    pub fn at(address: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .https_only(address.starts_with("https:"))
            .build()
            .new_agent();
        Self {
            address: address.into(),
            agent,
        }
    }

    fn bytes(&self, address: &str, limit: u64) -> Result<Vec<u8>, SearchError> {
        let mut answer = self.agent.get(address).call()?;
        let body = answer.body_mut().with_config().limit(limit);
        Ok(body.read_to_vec()?)
    }

    fn read<T: DeserializeOwned>(&self, address: &str) -> Result<T, SearchError> {
        let bytes = self.bytes(address, LARGEST_ANSWER)?;
        serde_json::from_slice(&bytes).map_err(|_| SearchError::Answer)
    }

    /// Slow. The most used ones first.
    pub fn search(&self, words: &str) -> Result<Vec<Extension>, SearchError> {
        let query = encoded(words.trim());
        let page: Page = self.read(&format!(
            "{}/api/-/search?query={query}&category=Themes&sortBy=downloadCount&sortOrder=desc&size=16",
            self.address
        ))?;
        let named = page.extensions.len();
        let mut found = Vec::new();
        let mut failed = None;
        // One after the other would be slow, and each is small.
        std::thread::scope(|scope| {
            let facts = page.extensions.iter().take(16).map(|extension| {
                let (space, name) = (encoded(&extension.namespace), encoded(&extension.name));
                let address = format!("{}/api/{space}/{name}", self.address);
                scope.spawn(move || self.read::<Facts>(&address))
            });
            for facts in facts.collect::<Vec<_>>() {
                match facts.join().unwrap_or(Err(SearchError::Answer)) {
                    Ok(facts) => found.extend(self.usable(facts)),
                    Err(error) => failed = Some(error),
                }
            }
        });
        found.truncate(FOUND);
        match failed {
            Some(error) if found.is_empty() && named > 0 => Err(error),
            _ => Ok(found),
        }
    }

    fn usable(&self, facts: Facts) -> Option<Extension> {
        let license = facts.license?;
        LICENSES.contains(&license.as_str()).then_some(())?;
        let own = |address: &String| {
            let (own, given) = (self.address.parse::<Uri>(), address.parse::<Uri>());
            matches!((own, given), (Ok(own), Ok(given))
                if own.scheme() == given.scheme() && own.authority() == given.authority())
        };
        Some(Extension {
            title: facts
                .display_name
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| facts.name.clone()),
            namespace: facts.namespace,
            name: facts.name,
            description: facts.description.unwrap_or_default(),
            license,
            downloads: facts.download_count,
            version: facts.version,
            package: Some(facts.files.download).filter(own)?,
            checksum: facts.files.sha256.filter(own)?,
        })
    }

    /// Slow. T3 theme files made of the extension's themes.
    pub fn fetch(&self, extension: &Extension) -> Result<Vec<Value>, SearchError> {
        let package = self.bytes(&extension.package, LARGEST_PACKAGE)?;
        let sum = self.bytes(&extension.checksum, LARGEST_FILE)?;
        let told = String::from_utf8_lossy(&sum).to_lowercase();
        let real = Sha256::digest(&package);
        let real = real.iter().map(|byte| format!("{byte:02x}"));
        if told.split_whitespace().next() != Some(real.collect::<String>().as_str()) {
            return Err(SearchError::Checksum);
        }
        themes(package, extension)
    }
}

/// For a part of an address. Everything but plain letters and digits is
/// spelled out.
fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

type Package = ZipArchive<Cursor<Vec<u8>>>;

fn object(package: &mut Package, path: &str) -> Result<Map<String, Value>, SearchError> {
    let bad = || SearchError::Package(format!("{path} is not a theme file of a usual size"));
    let file = package.by_name(path)?;
    let mut text = String::new();
    file.take(LARGEST_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|_| bad())?;
    if text.len() as u64 > LARGEST_FILE {
        return Err(bad());
    }
    match json5::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(bad()),
    }
}

/// A path in the package, as written in the file `from`.
fn beside(from: &str, path: &str) -> Option<String> {
    if path.starts_with('/') || path.contains([':', '\0']) {
        return None;
    }
    let path = path.replace('\\', "/");
    let mut parts = from.split('/').collect::<Vec<_>>();
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            // It stays inside the extension's own folder.
            ".." if parts.len() > 1 => drop(parts.pop()),
            ".." => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// A theme with the colors of those that it includes.
fn whole(
    package: &mut Package,
    path: &str,
    depth: usize,
) -> Result<Map<String, Value>, SearchError> {
    let mut theme = object(package, path)?;
    let Some(base) = theme.get("include").and_then(Value::as_str) else {
        return Ok(theme);
    };
    if depth == DEEPEST {
        return Err(SearchError::Package(
            "its themes include too many others".into(),
        ));
    }
    let base = beside(path, base)
        .ok_or_else(|| SearchError::Package("a theme leads out of the package".into()))?;
    let base = whole(package, &base, depth + 1)?;
    let mut colors = base.get("colors").cloned().unwrap_or(Value::Null);
    match (&mut colors, theme.remove("colors")) {
        (Value::Object(all), Some(Value::Object(own))) => all.extend(own),
        (_, Some(own)) => colors = own,
        _ => {}
    }
    theme.insert("colors".into(), colors);
    Ok(theme)
}

fn themes(package: Vec<u8>, extension: &Extension) -> Result<Vec<Value>, SearchError> {
    const MANIFEST: &str = "extension/package.json";
    let mut package = ZipArchive::new(Cursor::new(package))?;
    let manifest: Manifest = serde_json::from_value(object(&mut package, MANIFEST)?.into())
        .map_err(|_| SearchError::Package("it does not say what it holds".into()))?;
    let same = |left: &str, right: &str| left.eq_ignore_ascii_case(right);
    if !same(&manifest.publisher, &extension.namespace)
        || !same(&manifest.name, &extension.name)
        || manifest.version != extension.version
    {
        return Err(SearchError::Package("it holds another extension".into()));
    }
    let mut made = Vec::new();
    for theme in manifest.contributes.themes.into_iter().take(MOST_THEMES) {
        let Some(path) = beside(MANIFEST, &theme.path) else {
            continue;
        };
        // Some hold older kinds of themes besides.
        let Ok(mut file) = whole(&mut package, &path, 0) else {
            continue;
        };
        let kind = match theme.ui_theme.as_deref() {
            Some("vs") => Some("light"),
            Some("vs-dark") => Some("dark"),
            Some(high @ ("hc-black" | "hc-light")) => Some(high),
            _ => None,
        };
        if let Some(kind) = kind {
            file.insert("type".into(), kind.into());
        }
        let label = theme.label.unwrap_or_else(|| extension.title.clone());
        file.insert("displayName".into(), label.clone().into());
        file.insert("name".into(), label.into());
        made.extend(theme_maker::from_vscode(&file.into()));
    }
    if made.is_empty() {
        return Err(SearchError::NoThemes);
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::HashMap,
        io::{BufRead as _, BufReader, Write as _},
        net::TcpListener,
    };

    fn packed(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// A store on this computer with these pages, by path without the query.
    fn store(pages: impl FnOnce(&str) -> HashMap<String, Vec<u8>>) -> Store {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let pages = pages(&address);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let path = first.split([' ', '?']).nth(1).unwrap();
                let (state, body) = match pages.get(path) {
                    Some(body) => ("200 OK", body.as_slice()),
                    None => ("404 Not Found", &b""[..]),
                };
                let head = format!(
                    "HTTP/1.1 {state}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        Store::at(&address)
    }

    #[test]
    fn a_theme_is_found_checked_and_unpacked() {
        let package = packed(&[
            (
                "extension/package.json",
                r#"{"name":"night","publisher":"Ann","version":"1.0.0","contributes":{"themes":[
                    {"label":"Night","uiTheme":"vs-dark","path":"./themes/night.json"},
                    {"label":"Away","path":"../../secret.json"},
                    {"label":"Old","path":"./themes/old.tmTheme"}]}}"#,
            ),
            (
                "extension/themes/night.json",
                "{ // with a comment\n\"include\": \"../base.json\", \"colors\": {\"focusBorder\": \"#ff8800\"},}",
            ),
            (
                "extension/base.json",
                r##"{"colors":{"editor.background":"#101418","focusBorder":"#000000"}}"##,
            ),
            ("extension/themes/old.tmTheme", "<plist/>"),
        ]);
        let sum = Sha256::digest(&package);
        let sum = sum
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let store = store(|address| {
            let facts = |name: &str, license: &str, sum: &str| {
                serde_json::json!({
                    "namespace": "ann", "name": name, "version": "1.0.0", "displayName": "Night Themes",
                    "license": license, "downloadCount": 12,
                    "files": { "download": format!("{address}/night.vsix"), "sha256": format!("{address}/{sum}") },
                })
                .to_string()
                .into_bytes()
            };
            let names = ["night", "closed", "changed"]
                .map(|name| serde_json::json!({ "namespace": "ann", "name": name }));
            HashMap::from([
                (
                    "/api/-/search".into(),
                    serde_json::json!({ "extensions": names })
                        .to_string()
                        .into(),
                ),
                ("/api/ann/night".into(), facts("night", "MIT", "sum")),
                (
                    "/api/ann/closed".into(),
                    facts("closed", "Proprietary", "sum"),
                ),
                ("/api/ann/changed".into(), facts("changed", "MIT", "other")),
                ("/night.vsix".into(), package),
                ("/sum".into(), format!("{sum}  night.vsix\n").into()),
                ("/other".into(), "0".repeat(64).into()),
            ])
        });
        let found = store.search("night & day").unwrap();
        let names = found
            .iter()
            .map(|found| found.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["night", "changed"], "a closed licence is left out");
        assert_eq!(
            (found[0].title.as_str(), found[0].downloads),
            ("Night Themes", 12)
        );

        let themes = store.fetch(&found[0]).unwrap();
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0]["name"], "Night");
        assert_eq!(themes[0]["appearance"], "dark");
        assert_eq!(themes[0]["colors"]["canvas"], "#101418");
        assert!(matches!(store.fetch(&found[1]), Err(SearchError::Checksum)));
    }

    #[test]
    fn addresses_and_paths_stay_where_they_belong() {
        assert_eq!(encoded("a b&c/é"), "a%20b%26c%2F%C3%A9");
        let from = "extension/themes/a.json";
        assert_eq!(
            beside(from, "./b.json").as_deref(),
            Some("extension/themes/b.json")
        );
        assert_eq!(
            beside(from, "..\\b.json").as_deref(),
            Some("extension/b.json")
        );
        assert_eq!(beside(from, "../../b.json"), None);
        assert_eq!(beside(from, "/etc/x"), None);
        assert_eq!(beside(from, "C:/x"), None);
        let elsewhere = Facts {
            namespace: "a".into(),
            name: "b".into(),
            version: "1".into(),
            display_name: None,
            description: None,
            license: Some("MIT".into()),
            download_count: 0,
            files: Files {
                download: "https://open-vsx.org.example.com/x".into(),
                sha256: Some("https://open-vsx.org/x".into()),
            },
        };
        assert_eq!(Store::default().usable(elsewhere), None);
    }
}
