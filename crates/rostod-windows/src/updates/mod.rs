//! Check for updates: asks GitHub for the latest published release. An installed Rostod offers to update itself; any
//! other copy offers the release's download page. GitHub is asked only when the user chooses the menu item, nothing
//! about the user is sent, and nothing is downloaded or installed until the user says so.
//!
//! This is Dunbrec's updating, taken over: the same checks on what is downloaded (its address, its SHA-256 from the
//! release's `SHA256SUMS.txt`) and the same helper that installs it once Rostod has closed. The window is
//! `dockupdate`; this is what it shows and does.

use std::path::Path;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::Duration;

mod download;
mod http;
pub mod install;

pub use download::Ready;
use download::{Download, RELEASES};

/// Where GitHub tells of the latest release, which is never a draft or a pre-release.
pub const LATEST: &str = "https://api.github.com/repos/CodeGator/Rostod/releases/latest";
/// The page of a release, less its tag.
const PAGES: &str = "https://github.com/CodeGator/Rostod/releases/tag/";
/// The version running.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The longest reply that is read (bytes).
const LIMIT: u64 = 1 << 20;
/// The most shown of a release's notes (characters).
const MOST_NOTES: usize = 600;
/// The longest the whole question may take.
const PATIENCE: Duration = Duration::from_secs(20);

/// Where updates come from and how they are installed. Tests put stand-ins here.
pub struct Setup {
    /// Where the latest release is asked about.
    pub latest: String,
    /// Where releases' files are, less the tag and the name.
    pub releases: String,
    /// Download only over HTTPS from this repository's releases.
    pub strict: bool,
    /// This copy was installed, so an installer can replace it.
    pub installed: bool,
    /// Whether another copy of Rostod is running.
    pub others: fn() -> Result<bool, install::ListError>,
    /// Start the helper with its job file.
    pub launch: fn(&Path, &Path) -> std::io::Result<()>,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            latest: LATEST.to_string(),
            releases: RELEASES.to_string(),
            strict: true,
            installed: install::installed_here(),
            others: install::others_running,
            launch: install::launch,
        }
    }
}

/// Delete a downloaded update that will not be installed.
pub fn discard(ready: &Ready) {
    download::discard(&ready.folder);
}

/// A version number, ordered as versions are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    numbers: [u64; 3],
    /// False for a pre-release, which comes before the release of the same numbers.
    released: bool,
}

impl Version {
    /// Read `1.2.3`, with or without a leading `v`, `-rc.1` or `+build`.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split_once('+').map_or(text, |(v, _)| v);
        let (numbers, released) = match text.split_once('-') {
            Some((numbers, label)) if !label.is_empty() => (numbers, false),
            Some(_) => return None,
            None => (text, true),
        };
        let mut parts = numbers.split('.').map(|part| {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse::<u64>().ok()).flatten()
        });
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        parts
            .next()
            .is_none()
            .then_some(Version { numbers, released })
    }

    pub fn text(self) -> String {
        let [major, minor, patch] = self.numbers;
        format!("{major}.{minor}.{patch}")
    }
}

/// Why the question went unanswered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    pub detail: Option<String>,
}

impl Problem {
    pub fn new(text: impl Into<String>) -> Self {
        Problem {
            text: text.into(),
            detail: None,
        }
    }

    pub fn with(text: &str, detail: impl std::fmt::Display) -> Self {
        Problem {
            text: text.into(),
            detail: Some(detail.to_string()),
        }
    }
}

/// What GitHub says of the latest release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// What is new in it, shown as plain text; may be empty.
    pub notes: String,
}

impl Release {
    /// Whether this is newer than the version running.
    pub fn is_newer(&self) -> bool {
        Version::parse(CURRENT).is_some_and(|current| self.version > current)
    }
}

/// The notes of a release's description. The line GitHub adds with a link to the list of changes says nothing here.
fn notes_of(body: &str) -> String {
    let kept: Vec<&str> = body
        .lines()
        .filter(|line| !line.starts_with("**Full Changelog**"))
        .collect();
    kept.join("\n").trim().chars().take(MOST_NOTES).collect()
}

/// The latest release, from GitHub's reply.
fn read_reply(body: &str) -> Result<Release, Problem> {
    let reply: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| Problem::with("GitHub's reply could not be read.", e))?;
    let tag = reply["tag_name"].as_str().unwrap_or_default();
    let version = Version::parse(tag)
        .filter(|v| v.released)
        .ok_or_else(|| Problem::with("GitHub's reply named no version.", tag))?;
    let notes = notes_of(reply["body"].as_str().unwrap_or_default());
    Ok(Release { version, notes })
}

/// Ask `url` for the latest release. `strict` (what [`Setup::strict`] says) asks only over HTTPS.
fn ask(url: &str, strict: bool) -> Result<Release, Problem> {
    let unreachable = "Rostod could not reach GitHub. Check your internet connection.";
    let reply = http::get(url, Some("application/vnd.github+json"), strict, PATIENCE)
        .map_err(|e| Problem::with(unreachable, e))?;
    match reply.status {
        200 => {}
        404 => return Err(Problem::new("No published release was found.")),
        403 | 429 => {
            return Err(Problem::new(
                "GitHub is limiting how often it can be asked. Try again later.",
            ));
        }
        code => return Err(Problem::new(format!("GitHub answered with error {code}."))),
    }
    let body = http::read_text(reply, LIMIT)
        .map_err(|e| Problem::with("GitHub's reply could not be read.", e))?;
    read_reply(&body)
}

pub enum State {
    Asking(Receiver<Result<Release, Problem>>),
    Answered(Result<Release, Problem>),
    Downloading(Release, Download),
}

/// The question about updates and, if the user goes on, the download: what the window shows and acts on.
pub struct Check {
    pub state: State,
    /// Why the last try to update did not go ahead.
    pub problem: Option<Problem>,
}

/// The page of the release `latest`, made from its numbers: nothing GitHub sent is opened as it stands.
pub fn page_of(latest: Version) -> String {
    format!("{PAGES}v{}", latest.text())
}

impl Check {
    /// Start asking `url`, away from the screen. `strict` asks only over HTTPS.
    pub fn start(url: &str, strict: bool) -> Self {
        let (sender, answer) = channel();
        let url = url.to_string();
        // Left to finish by itself if the window is closed first.
        std::thread::spawn(move || {
            let _ = sender.send(ask(&url, strict));
        });
        Self {
            state: State::Asking(answer),
            problem: None,
        }
    }

    /// Whether an answer or a download is still awaited.
    pub fn busy(&self) -> bool {
        matches!(self.state, State::Asking(_) | State::Downloading(..))
    }

    /// Take in what has arrived since the last look. Gives an installer that has been downloaded and checked.
    pub fn receive(&mut self) -> Option<Ready> {
        match &self.state {
            State::Asking(answer) => match answer.try_recv() {
                Ok(answer) => self.state = State::Answered(answer),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.state = State::Answered(Err(Problem::new("The check ended early.")));
                }
            },
            State::Downloading(release, download) => match download.result.try_recv() {
                Ok(Ok(ready)) => return Some(ready),
                Ok(Err(problem)) => {
                    self.problem = Some(problem);
                    self.state = State::Answered(Ok(release.clone()));
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.problem = Some(Problem::new("The download ended early."));
                    self.state = State::Answered(Ok(release.clone()));
                }
            },
            State::Answered(_) => {}
        }
        None
    }

    /// Start downloading, unless another copy of Rostod is running.
    pub fn update_now(&mut self, setup: &Setup) {
        let State::Answered(Ok(release)) = &self.state else {
            return;
        };
        let release = release.clone();
        self.problem = match (setup.others)() {
            Ok(false) => {
                let version = release.version.text();
                let download = Download::start(&setup.releases, setup.strict, &version);
                self.state = State::Downloading(release, download);
                None
            }
            Ok(true) => Some(Problem::new(
                "Another copy of Rostod is running, perhaps for another user of this computer. \
                 Close it, then click Update now again.",
            )),
            Err(e) => Some(Problem::with("Windows could not list what is running.", e)),
        };
    }

    /// A download that arrived could not be put to use: go back to the answer, saying why.
    pub fn back_with(&mut self, problem: Problem) {
        if let State::Downloading(release, _) = &self.state {
            self.problem = Some(problem);
            self.state = State::Answered(Ok(release.clone()));
        }
    }

    /// Stop a download, and go back to the answer.
    pub fn cancel_download(&mut self) {
        if let State::Downloading(release, _) = &self.state {
            // Dropping the download stops it.
            self.state = State::Answered(Ok(release.clone()));
        }
    }

    /// The download's progress: bytes that have arrived and how many there are (0 until known).
    pub fn progress(&self) -> Option<(u64, u64)> {
        match &self.state {
            State::Downloading(_, download) => Some(download.progress()),
            _ => None,
        }
    }
}

/// A stand-in for GitHub on this computer, which answers one request.
#[cfg(test)]
pub(crate) fn stand_in(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/latest", listener.local_addr().unwrap());
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let server = std::thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        let mut asked = Vec::new();
        let mut buffer = [0; 1024];
        while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
            match connection.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => asked.extend_from_slice(&buffer[..n]),
            }
        }
        // The asker may stop reading a reply that is too long.
        let _ = connection.write_all(reply.as_bytes());
        String::from_utf8_lossy(&asked).into_owned()
    });
    (url, server)
}

/// A stand-in for GitHub's file servers: each of `files` (path, status, body, or for a redirect where it leads)
/// answers one request, in order. Gives the address the paths are under.
#[cfg(test)]
pub(crate) fn stand_in_files(files: Vec<(&str, &str, Vec<u8>)>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let files: Vec<(String, String, Vec<u8>)> = files
        .into_iter()
        .map(|(path, status, body)| (path.to_string(), status.to_string(), body))
        .collect();
    std::thread::spawn(move || {
        for (path, status, body) in files {
            let Ok((mut connection, _)) = listener.accept() else {
                return;
            };
            let mut asked = Vec::new();
            let mut buffer = [0; 1024];
            while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                match connection.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => asked.extend_from_slice(&buffer[..n]),
                }
            }
            let asked = String::from_utf8_lossy(&asked);
            assert!(asked.starts_with(&format!("GET {path} ")), "{asked}");
            let (head, body) = if status.starts_with("30") {
                let to = String::from_utf8_lossy(&body);
                (format!("location: {to}\r\n"), Vec::new())
            } else {
                (String::new(), body)
            };
            let head = format!(
                "HTTP/1.1 {status}\r\n{head}content-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            // The asker may have stopped listening.
            let _ = connection.write_all(head.as_bytes());
            let _ = connection.write_all(&body);
        }
    });
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        let ascending = ["0.7.0", "v0.8.0-rc.1", "0.8.0", "0.8.1", "0.10.0", "1.0.0"];
        for pair in ascending.windows(2) {
            assert!(version(pair[0]) < version(pair[1]), "{pair:?}");
        }
        assert_eq!(version("v1.2.3+build.5"), version("1.2.3"));
        for bad in [
            "", "v", "1.2", "1.2.3.4", "1.2.x", "1.2.-3", "1.2.3-", "+1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version::parse(CURRENT).is_some());
    }

    #[test]
    fn github_is_asked_for_the_latest_release_and_told_only_the_name() {
        let reply = r#"{"tag_name":"v9.1.0","html_url":"x",
            "body":"Better docks.\r\n\r\n**Full Changelog**: https://example.com"}"#;
        let (url, server) = stand_in("200 OK", reply);
        let release = Release {
            version: version("9.1.0"),
            notes: "Better docks.".into(),
        };
        assert_eq!(ask(&url, false), Ok(release));
        let asked = server.join().unwrap().to_ascii_lowercase();
        assert!(asked.starts_with("get /latest http/1.1"), "{asked}");
        assert!(asked.contains("user-agent: rostod\r\n"), "{asked}");
    }

    #[test]
    fn a_check_that_fails_says_why() {
        let long = format!(r#"{{"tag_name":"{}"}}"#, "1".repeat(LIMIT as usize));
        for (status, body, why) in [
            ("404 Not Found", "{}", "No published release"),
            ("403 Forbidden", "{}", "limiting"),
            ("500 Oops", "", "error 500"),
            ("200 OK", "<html>", "could not be read"),
            ("200 OK", "{}", "named no version"),
            ("200 OK", r#"{"tag_name":"nightly"}"#, "named no version"),
            (
                "200 OK",
                r#"{"tag_name":"v9.0.0-rc.1"}"#,
                "named no version",
            ),
            ("200 OK", long.as_str(), "could not be read"),
        ] {
            let (url, server) = stand_in(status, body);
            let problem = ask(&url, false).expect_err(why);
            assert!(problem.text.contains(why), "{why}: {problem:?}");
            server.join().unwrap();
        }
        // Nothing is listening.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let problem = ask(&format!("http://127.0.0.1:{port}/"), false).unwrap_err();
        assert!(problem.text.contains("could not reach"), "{problem:?}");
    }

    /// Run with `cargo test -p rostod-windows -- --ignored`: it asks the real GitHub, over the real network.
    #[test]
    #[ignore = "asks GitHub"]
    fn the_real_github_names_the_latest_release() {
        let release = ask(LATEST, true).expect("GitHub answers");
        assert!(release.version >= version("0.11.0"), "{release:?}");
    }

    #[test]
    fn only_a_newer_release_is_an_update() {
        let release = |v: &str| Release {
            version: version(v),
            notes: String::new(),
        };
        assert!(release("999.0.0").is_newer());
        assert!(!release(CURRENT).is_newer());
        assert!(!release("0.0.1").is_newer());
    }

    #[test]
    fn the_release_page_is_made_from_the_numbers() {
        assert_eq!(
            page_of(version("1.2.3")),
            "https://github.com/CodeGator/Rostod/releases/tag/v1.2.3"
        );
    }

    #[test]
    fn nothing_is_started_when_another_copy_is_running_or_cannot_be_looked_for() {
        let answered = || Check {
            state: State::Answered(Ok(Release {
                version: version("999.0.0"),
                notes: String::new(),
            })),
            problem: None,
        };
        let mut check = answered();
        let setup = Setup {
            installed: true,
            others: || Ok(true),
            ..Setup::default()
        };
        check.update_now(&setup);
        assert!(!check.busy());
        assert!(check
            .problem
            .as_ref()
            .unwrap()
            .text
            .contains("Another copy"));
        let mut check = answered();
        let setup = Setup {
            others: || Err(install::ListError::TooSlow),
            ..setup
        };
        check.update_now(&setup);
        assert!(!check.busy());
        assert!(check
            .problem
            .as_ref()
            .unwrap()
            .text
            .contains("could not list"));
    }
}
