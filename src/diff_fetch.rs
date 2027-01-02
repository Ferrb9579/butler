//! Gets the diff behind a link from GitHub, a piece at a time.
//!
//! The address that anyone can open is asked first. Where that does not give
//! the diff, as for a private repository, the user's own `gh` is asked.
use crate::agent::program::Programs;
use butler_diffs::hub::{Arrived, Rest, Splitter, Target};
use std::{
    io::{self, Read},
    process::{Command, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread,
    time::Duration,
};
use ureq::tls::{RootCerts, TlsConfig};

const SITE: &str = "https://github.com/";
/// Files that may wait to be taken before reading pauses.
const WAITING: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("GitHub did not answer: {0}")]
    Network(#[from] ureq::Error),
    #[error("The diff broke off: {0}")]
    Broken(#[from] io::Error),
    #[error(
        "GitHub has no public diff at this link. For a private repository, \
         install GitHub CLI and run gh auth login."
    )]
    NotFound,
    #[error("GitHub is asked too often right now. Try again in a few minutes.")]
    TooOften,
    #[error("GitHub answered with a page instead of a diff.")]
    NoDiff,
    #[error("GitHub answered with status {0}.")]
    Status(u16),
    #[error("GitHub CLI has no access to this diff.")]
    Cli,
}

/// What comes of a fetch. Nothing more follows `Done`.
pub enum News {
    Files(Arrived),
    Done(Result<(), FetchError>),
}

/// Opens the text of a diff. Another one stands in for GitHub in tests.
pub trait Source: Send + Sync {
    fn open(&self, target: &Target) -> Result<Box<dyn Read + Send>, FetchError>;
}

/// Read a diff on a thread of its own. The thread ends when the receiver is
/// dropped.
pub fn fetch(source: Arc<dyn Source>, target: Target) -> Receiver<News> {
    let (out, news) = sync_channel(WAITING);
    thread::spawn(move || {
        let done = read(&*source, &target, &out);
        let _ = out.send(News::Done(done));
    });
    news
}

fn read(source: &dyn Source, target: &Target, out: &SyncSender<News>) -> Result<(), FetchError> {
    let mut text = source.open(target)?;
    let (mut splitter, mut piece) = (Splitter::default(), vec![0; 64 * 1024]);
    loop {
        let length = match text.read(&mut piece) {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        for file in splitter.push(&piece[..length]) {
            if out.send(News::Files(Arrived::file(file))).is_err() {
                // Nobody waits for the rest.
                return Ok(());
            }
        }
    }
    let rest = match splitter.finish() {
        Rest::Nothing => return Ok(()),
        Rest::File(text) => Arrived::file(text),
        Rest::Whole(text) => Arrived::whole(text),
    };
    if rest.is_empty() {
        return Err(FetchError::NoDiff);
    }
    let _ = out.send(News::Files(rest));
    Ok(())
}

pub struct GitHub {
    site: String,
    agent: ureq::Agent,
    programs: Programs,
}

impl GitHub {
    pub fn new(programs: Programs) -> Self {
        Self::at(SITE, programs)
    }

    /// `site` ends with a slash.
    pub fn at(site: &str, programs: Programs) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            // GitHub takes its time over a large comparison.
            .timeout_recv_response(Some(Duration::from_secs(90)))
            .timeout_recv_body(Some(Duration::from_secs(15 * 60)))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .https_only(site.starts_with("https:"))
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self {
            site: site.into(),
            agent,
            programs,
        }
    }

    fn public(&self, target: &Target) -> Result<Box<dyn Read + Send>, FetchError> {
        let address = target.diff().replacen(SITE, &self.site, 1);
        let answer = self.agent.get(&address).call()?;
        match answer.status().as_u16() {
            200..=299 => {}
            // A private repository looks like none.
            404 => return Err(FetchError::NotFound),
            403 | 429 => return Err(FetchError::TooOften),
            other => return Err(FetchError::Status(other)),
        }
        let plain = answer.body().mime_type().is_some_and(|kind| {
            kind == "text/plain"
                || kind.starts_with("application/vnd.github")
                || kind.contains("diff")
        });
        if !plain {
            return Err(FetchError::NoDiff);
        }
        Ok(Box::new(answer.into_body().into_reader()))
    }

    /// `None` without GitHub CLI.
    fn signed_in(&self, target: &Target) -> Option<Result<Box<dyn Read + Send>, FetchError>> {
        let program = self.programs.locate("gh")?;
        let mut command = Command::new(program);
        command
            .args(["api", &target.api_path(), "-H"])
            .arg("Accept: application/vnd.github.diff")
            .env("PATH", self.programs.search_path())
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Some(Cli::start(command).map(|cli| Box::new(cli) as _))
    }
}

impl Source for GitHub {
    fn open(&self, target: &Target) -> Result<Box<dyn Read + Send>, FetchError> {
        let public = self.public(target);
        match public {
            Ok(text) => Ok(text),
            // The first answer says more than that gh did not help.
            Err(error) => match self.signed_in(target) {
                Some(Ok(text)) => Ok(text),
                _ => Err(error),
            },
        }
    }
}

/// The output of a program that is stopped when nobody reads it any more.
struct Cli {
    child: std::process::Child,
    out: io::Chain<io::Cursor<Vec<u8>>, std::process::ChildStdout>,
}

impl Cli {
    /// Waits for the first bytes, because a failure gives none.
    fn start(mut command: Command) -> Result<Self, FetchError> {
        let mut child = command.spawn()?;
        let mut out = child.stdout.take().ok_or(FetchError::NoDiff)?;
        let mut first = vec![0; 4096];
        let length = out.read(&mut first)?;
        first.truncate(length);
        // gh prints GitHub's message, which is JSON, where a call failed.
        if length == 0 && !child.wait()?.success() || first.starts_with(b"{") {
            let _ = child.kill();
            let _ = child.wait();
            return Err(FetchError::Cli);
        }
        Ok(Self {
            child,
            out: io::Cursor::new(first).chain(out),
        })
    }
}

impl Read for Cli {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let length = self.out.read(into)?;
        if length == 0 && !into.is_empty() && !self.child.wait()?.success() {
            return Err(io::Error::other("GitHub CLI stopped early"));
        }
        Ok(length)
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        net::TcpListener,
        path::Path,
    };

    /// A site on this computer that gives everyone the same answer.
    fn site(head: &'static str, body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let head = format!(
                    "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        address
    }

    const DIFF: &[u8] = b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-1\n+2\n\
        diff --git a/b b/b\nnew file mode 100644\n--- /dev/null\n+++ b/b\n@@ -0,0 +1 @@\n+b\n";

    fn all(address: &str, programs: &Path) -> (usize, Result<(), FetchError>) {
        let source = GitHub::at(address, Programs::only_in(programs));
        let news = fetch(Arc::new(source), Target::parse("o/r#1").unwrap());
        let mut files = butler_diffs::hub::Collection::default();
        loop {
            match news.recv().unwrap() {
                News::Files(arrived) => files.take(arrived),
                News::Done(done) => return (files.entries().len(), done),
            }
        }
    }

    #[test]
    fn a_public_diff_is_read_into_files() {
        let empty = tempfile::tempdir().unwrap();
        let address = site("200 OK\r\nContent-Type: text/plain; charset=utf-8", DIFF);
        let (files, done) = all(&address, empty.path());
        done.unwrap();
        assert_eq!(files, 2);
    }

    #[test]
    fn a_page_or_a_refusal_is_not_taken_for_a_diff() {
        let empty = tempfile::tempdir().unwrap();
        let page = site("200 OK\r\nContent-Type: text/html", b"<html>Sign in</html>");
        assert!(matches!(
            all(&page, empty.path()),
            (0, Err(FetchError::NoDiff))
        ));
        let none = site("404 Not Found", b"");
        assert!(matches!(
            all(&none, empty.path()),
            (0, Err(FetchError::NotFound))
        ));
        let busy = site("429 Too Many Requests", b"");
        assert!(matches!(
            all(&busy, empty.path()),
            (0, Err(FetchError::TooOften))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_private_diff_comes_from_the_github_cli() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let tool = |script: &str| {
            let path = folder.path().join("gh");
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
        };
        let private = site("404 Not Found", b"");
        let text = String::from_utf8_lossy(DIFF);
        tool(&format!(
            "#!/bin/sh\n[ \"$2\" = repos/o/r/pulls/1 ] || exit 1\n/bin/cat <<'END'\n{text}END\n"
        ));
        let (files, done) = all(&private, folder.path());
        done.unwrap();
        assert_eq!(files, 2);
        // gh has no access either, so the first answer stands.
        tool("#!/bin/sh\necho '{\"message\":\"Not Found\"}'\nexit 1\n");
        assert!(matches!(
            all(&private, folder.path()),
            (0, Err(FetchError::NotFound))
        ));
    }
}
