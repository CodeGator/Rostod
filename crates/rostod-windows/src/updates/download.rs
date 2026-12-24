//! Downloading a release's installer and checking it against the release's checksum file. Both come over HTTPS from
//! this repository's releases, and GitHub's redirects are followed only to where it keeps release files.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};

use super::{http, Problem};

/// Where this repository's release files are, less the tag and the name.
pub const RELEASES: &str = "https://github.com/CodeGator/Rostod/releases/download/";
/// The servers GitHub redirects a release file's request to.
const FILE_SERVERS: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
/// The release file that lists the others' SHA-256.
const CHECKSUMS: &str = "SHA256SUMS.txt";
/// The release file with the maintainer's signature of [`CHECKSUMS`], made by `tools/sign-release.ps1`.
const SIGNATURE: &str = "SHA256SUMS.txt.minisig";
/// The key that signs releases (minisign's `.pub` file). Rostod trusts a checksum file only if this key signed it.
const UPDATE_KEY: &str = include_str!("update-key.pub");
/// The longest signature file that is read (bytes). An SLH-DSA signature, which `minisign` 2 makes, is about 10 000
/// bytes once written out as text.
const MOST_SIGNATURE: u64 = 32 << 10;
/// The longest checksum file that is read (bytes).
const MOST_CHECKSUMS: u64 = 64 << 10;
/// The largest installer that is taken (bytes).
const MOST_INSTALLER: u64 = 200 << 20;
/// The longest one file may take to arrive.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// What the folders made for updates are called, in the temporary files.
pub(super) const FOLDER: &str = "rostod-update-";

/// A SHA-256, which is written as 64 hexadecimal digits (in lower case when Rostod writes one).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sha256Sum([u8; 32]);

impl Sha256Sum {
    /// The sum written in `digits`, in either case. `None` unless it is exactly 64 hexadecimal digits.
    fn parse(digits: &str) -> Option<Sha256Sum> {
        let digits = digits.as_bytes();
        if digits.len() != 64 {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (byte, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
            let pair = std::str::from_utf8(pair).ok()?;
            // `from_str_radix` also takes a sign, which is not a digit.
            if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Sha256Sum(bytes))
    }
}

impl std::fmt::Display for Sha256Sum {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// Written as its digits, which is how a job file keeps it.
impl serde::Serialize for Sha256Sum {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Sha256Sum {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let digits = String::deserialize(deserializer)?;
        Sha256Sum::parse(&digits).ok_or_else(|| serde::de::Error::custom("not a SHA-256"))
    }
}

/// An installer that has arrived and matches its checksum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub version: String,
    /// A folder made for this update, which holds the installer.
    pub folder: PathBuf,
    pub installer: PathBuf,
    pub sha256: Sha256Sum,
}

/// A download under way, away from the screen.
pub struct Download {
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    pub(super) result: Receiver<Result<Ready, Problem>>,
}

impl Download {
    /// Fetch the installer of `version` from under `releases`.
    pub(super) fn start(releases: &str, strict: bool, version: &str) -> Download {
        let done = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, result) = channel();
        let from = From {
            releases: releases.to_string(),
            strict,
            key: strict.then_some(UPDATE_KEY),
        };
        let version = version.to_string();
        let progress = Progress {
            done: done.clone(),
            total: total.clone(),
            cancel: cancel.clone(),
        };
        std::thread::spawn(move || {
            let got = fetch(&from, &version, &progress);
            // No one is waiting for one that was cancelled.
            if let Err(unwanted) = sender.send(got) {
                if let Ok(ready) = unwanted.0 {
                    discard(&ready.folder);
                }
            }
        });
        Download {
            done,
            total,
            cancel,
            result,
        }
    }

    /// Bytes of the installer that have arrived, and how many there are (0 until known).
    pub(super) fn progress(&self) -> (u64, u64) {
        (
            self.done.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }
}

impl Drop for Download {
    /// A download no one is looking at is stopped.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct From {
    releases: String,
    /// HTTPS and the allowed servers only. Tests ask a stand-in on this computer without it.
    strict: bool,
    /// The key the checksum file must be signed with. `None` only for the tests' stand-in server, which has no key.
    key: Option<&'static str>,
}

#[derive(Default)]
struct Progress {
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

/// The name of a release's installer.
fn installer_name(version: &str) -> String {
    format!("Rostod-{version}-x64.msi")
}

/// Whether `url` is one of this repository's release files, or a place GitHub sends a request for one.
fn allowed(url: &str) -> bool {
    if url.starts_with(RELEASES) {
        // Nothing that climbs out of the releases.
        let path = url.split(['?', '#']).next().unwrap_or_default();
        return !path.contains("..") && !path.contains('%') && !path.contains('\\');
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let server = rest.split(['/', '?', '#']).next().unwrap_or_default();
    FILE_SERVERS.contains(&server)
}

/// Ask for `url`, following redirects one at a time so each can be checked.
fn open(from: &From, url: String) -> Result<http::Reply, Problem> {
    let mut url = url;
    for _ in 0..5 {
        if from.strict && !allowed(&url) {
            return Err(Problem::with(
                "The download led away from Rostod's releases, so it was stopped.",
                url,
            ));
        }
        let reply = http::get(&url, None, from.strict, PATIENCE)
            .map_err(|e| Problem::with("The download could not be started.", e))?;
        match reply.status {
            200 => return Ok(reply),
            301 | 302 | 303 | 307 | 308 => {
                url = reply
                    .location
                    .clone()
                    .ok_or_else(|| Problem::new("GitHub redirected the download nowhere."))?;
            }
            404 => return Err(Problem::with("The release is missing a file.", url)),
            code => return Err(Problem::new(format!("GitHub answered with error {code}."))),
        }
    }
    Err(Problem::new("GitHub redirected the download too often."))
}

/// The checksum `sums` gives for the file called `name`, in the format of `sha256sum`.
fn checksum_for(sums: &str, name: &str) -> Option<Sha256Sum> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.trim_end().split_once(' ')?;
        let file = file.strip_prefix([' ', '*']).unwrap_or(file);
        (file == name).then(|| Sha256Sum::parse(sum))?
    })
}

/// Check that `signature` is `key`'s signature of exactly `sums`. Only a checksum file that passes is believed.
fn verify_sums(sums: &str, signature: &str, key: &str) -> Result<(), Problem> {
    let key = PublicKey::decode(key).map_err(|e| {
        Problem::with(
            "This copy of Rostod has no valid key to check updates with, so none was installed.",
            e,
        )
    })?;
    let signature = Signature::decode(signature)
        .map_err(|e| Problem::with("The release's signature could not be read.", e))?;
    // Not `allow_legacy`: only the signatures `minisign` makes today.
    key.verify(sums.as_bytes(), &signature, false).map_err(|e| {
        Problem::with(
            "The release's checksum file is not signed by Rostod's key, so the update was refused.",
            e,
        )
    })
}

/// The SHA-256 of what `from` reads.
pub(super) fn sha256_of(mut from: impl Read) -> std::io::Result<Sha256Sum> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 << 10];
    loop {
        match from.read(&mut buffer)? {
            0 => break,
            n => hash.update(&buffer[..n]),
        }
    }
    Ok(Sha256Sum(hash.finalize().into()))
}

/// A new, empty folder in the temporary files.
fn new_folder() -> std::io::Result<PathBuf> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // The clock ticks coarsely, so two folders made at once need more than the time to tell them apart.
    static MADE: AtomicU64 = AtomicU64::new(0);
    let made = MADE.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("{FOLDER}{}-{now}-{made}", std::process::id()));
    // Not `create_dir_all`: one that is there already is not ours.
    std::fs::create_dir(&folder)?;
    Ok(folder)
}

/// Delete what an update put in `folder`, and the folder if that leaves it empty.
pub(super) fn discard(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = name.ends_with(".msi")
            || [
                super::install::HELPER,
                super::install::JOB,
                super::install::REPORT,
                super::install::LOG,
            ]
            .contains(&name.as_str());
        if ours {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(folder);
}

/// Fetch the installer of `version` and check it.
fn fetch(from: &From, version: &str, progress: &Progress) -> Result<Ready, Problem> {
    let name = installer_name(version);
    let tag = format!("{}v{version}/", from.releases);
    let sums = http::read_text(open(from, format!("{tag}{CHECKSUMS}"))?, MOST_CHECKSUMS)
        .map_err(|e| Problem::with("The release's checksum file could not be read.", e))?;
    // Before anything in it is believed.
    if let Some(key) = from.key {
        let signature =
            http::read_text(open(from, format!("{tag}{SIGNATURE}"))?, MOST_SIGNATURE)
                .map_err(|e| Problem::with("The release's signature could not be read.", e))?;
        verify_sums(&sums, &signature, key)?;
    }
    let expected = checksum_for(&sums, &name).ok_or_else(|| {
        Problem::with(
            "The release's checksum file does not list the installer.",
            &name,
        )
    })?;
    let reply = open(from, format!("{tag}{name}"))?;
    progress
        .total
        .store(reply.length.unwrap_or(0), Ordering::Relaxed);
    let folder =
        new_folder().map_err(|e| Problem::with("No folder could be made for the download.", e))?;
    let installer = folder.join(&name);
    let saved = save(reply, &installer, progress).and_then(|sum| {
        if sum == expected {
            Ok(())
        } else {
            Err(Problem::with(
                "The downloaded installer does not match the release's checksum, so it was \
                 deleted. Nothing was installed.",
                format!("Expected {expected}\nReceived {sum}"),
            ))
        }
    });
    if let Err(problem) = saved {
        discard(&folder);
        return Err(problem);
    }
    Ok(Ready {
        version: version.to_string(),
        folder,
        installer,
        sha256: expected,
    })
}

/// Write what `from` reads to `path`, giving its SHA-256.
fn save(mut from: impl Read, path: &Path, progress: &Progress) -> Result<Sha256Sum, Problem> {
    let unwritten = |e| Problem::with("The download could not be saved.", e);
    let broken = |e| Problem::with("The download stopped before it was complete.", e);
    let mut file = std::fs::File::create_new(path).map_err(unwritten)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 << 10];
    let mut done = 0;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(Problem::new("Cancelled."));
        }
        let n = from.read(&mut buffer).map_err(broken)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > MOST_INSTALLER {
            return Err(Problem::new(
                "The download is far larger than an installer.",
            ));
        }
        hash.update(&buffer[..n]);
        file.write_all(&buffer[..n]).map_err(unwritten)?;
        progress.done.store(done, Ordering::Relaxed);
    }
    file.sync_all().map_err(unwritten)?;
    Ok(Sha256Sum(hash.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::stand_in_files;

    const INSTALLER: &[u8] = b"not really an installer";

    fn sum() -> Sha256Sum {
        sha256_of(INSTALLER).unwrap()
    }

    fn fetched(files: Vec<(&str, &str, Vec<u8>)>, progress: &Progress) -> Result<Ready, Problem> {
        let from = From {
            releases: format!("{}/", stand_in_files(files)),
            strict: false,
            key: None,
        };
        fetch(&from, "9.1.0", progress)
    }

    const SUMS_PATH: &str = "/v9.1.0/SHA256SUMS.txt";
    const SIG_PATH: &str = "/v9.1.0/SHA256SUMS.txt.minisig";
    const MSI_PATH: &str = "/v9.1.0/Rostod-9.1.0-x64.msi";

    #[test]
    fn the_installer_is_fetched_and_matched_with_its_checksum() {
        // The standard test vector.
        assert_eq!(
            sha256_of(&b"abc"[..]).unwrap().to_string(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let sums = format!(
            "{}  Rostod-9.1.0-x64-portable.zip\n{}  Rostod-9.1.0-x64.msi\n",
            "0".repeat(64),
            sum().to_string().to_ascii_uppercase()
        );
        let progress = Progress::default();
        let ready = fetched(
            vec![
                (SUMS_PATH, "200 OK", sums.into_bytes()),
                (MSI_PATH, "200 OK", INSTALLER.to_vec()),
            ],
            &progress,
        )
        .unwrap();
        assert_eq!(std::fs::read(&ready.installer).unwrap(), INSTALLER);
        assert_eq!((ready.version.as_str(), &ready.sha256), ("9.1.0", &sum()));
        assert_eq!(
            progress.done.load(Ordering::Relaxed),
            INSTALLER.len() as u64
        );
        assert_eq!(
            progress.total.load(Ordering::Relaxed),
            INSTALLER.len() as u64
        );
        discard(&ready.folder);
        assert!(!ready.folder.exists());
    }

    #[test]
    fn a_download_that_cannot_be_trusted_or_is_not_wanted_leaves_nothing() {
        let good = format!("{}  Rostod-9.1.0-x64.msi\n", sum()).into_bytes();
        let wrong = format!("{}  Rostod-9.1.0-x64.msi\n", "0".repeat(64)).into_bytes();
        let other = format!("{}  Rostod-9.0.0-x64.msi\n", sum()).into_bytes();
        for (sums, cancel, why) in [
            (wrong, false, "does not match"),
            (other, false, "does not list"),
            (good, true, "Cancelled"),
        ] {
            let progress = Progress::default();
            progress.cancel.store(cancel, Ordering::Relaxed);
            let problem = fetched(
                vec![
                    (SUMS_PATH, "200 OK", sums),
                    (MSI_PATH, "200 OK", INSTALLER.to_vec()),
                ],
                &progress,
            )
            .expect_err(why);
            assert!(problem.text.contains(why), "{why}: {problem:?}");
        }
        let missing = fetched(
            vec![(SUMS_PATH, "404 Not Found", Vec::new())],
            &Progress::default(),
        )
        .unwrap_err();
        assert!(missing.text.contains("missing"), "{missing:?}");
    }

    /// The test vector of the `minisign-verify` crate: a key, and its signature of the bytes `test`.
    const TEST_KEY: &str = "untrusted comment: minisign public key E7620F1842B4E81F\n\
RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    const TEST_SIGNATURE: &str = "untrusted comment: signature from minisign secret key\n\
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\n\
trusted comment: timestamp:1556193335\tfile:test\n\
y/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==";

    #[test]
    fn only_the_keys_own_signature_of_the_exact_checksums_is_believed() {
        assert!(verify_sums("test", TEST_SIGNATURE, TEST_KEY).is_ok());
        // Changed text, a changed signature, a signature that is not one, and a key that is not one.
        let flipped = TEST_SIGNATURE.replace("y/rUw2y8", "y/rUw2y9");
        for (sums, signature, key, why) in [
            (
                "Test",
                TEST_SIGNATURE,
                TEST_KEY,
                "not signed by Rostod's key",
            ),
            (
                "test",
                flipped.as_str(),
                TEST_KEY,
                "not signed by Rostod's key",
            ),
            ("test", "nonsense", TEST_KEY, "could not be read"),
            ("test", TEST_SIGNATURE, "REPLACE_ME", "no valid key"),
        ] {
            let problem = verify_sums(sums, signature, key).unwrap_err();
            assert!(problem.text.contains(why), "{why}: {problem:?}");
        }
        // The key that ships is a key (the signature is not its, so only the signature is refused).
        let shipped = verify_sums("test", TEST_SIGNATURE, UPDATE_KEY).unwrap_err();
        assert!(!shipped.text.contains("no valid key"), "{shipped:?}");
    }

    #[test]
    fn checksums_without_a_good_signature_stop_the_update_before_the_installer() {
        let sums = format!("{}  Rostod-9.1.0-x64.msi\n", sum()).into_bytes();
        for (status, signature, why) in [
            ("404 Not Found", Vec::new(), "missing"),
            ("200 OK", TEST_SIGNATURE.as_bytes().to_vec(), "not signed"),
        ] {
            let files = vec![
                (SUMS_PATH, "200 OK", sums.clone()),
                (SIG_PATH, status, signature),
            ];
            let from = From {
                releases: format!("{}/", stand_in_files(files)),
                strict: false,
                key: Some(TEST_KEY),
            };
            let problem = fetch(&from, "9.1.0", &Progress::default()).unwrap_err();
            assert!(problem.text.contains(why), "{why}: {problem:?}");
        }
    }

    #[test]
    fn a_checksum_is_exactly_sixty_four_hexadecimal_digits() {
        let digits = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sum = Sha256Sum::parse(digits).unwrap();
        assert_eq!(sum.to_string(), digits);
        // Either case is the same sum, and it is written in lower case.
        assert_eq!(Sha256Sum::parse(&digits.to_uppercase()), Some(sum));
        for bad in [
            "",
            &digits[1..],
            &format!("{digits}0"),
            &digits.replace('b', "g"),
            &format!("+{}", &digits[1..]),
        ] {
            assert_eq!(Sha256Sum::parse(bad), None, "{bad}");
        }
        // As a job file keeps it.
        let kept = serde_json::to_string(&sum).unwrap();
        assert_eq!(kept, format!("\"{digits}\""));
        assert_eq!(serde_json::from_str::<Sha256Sum>(&kept).unwrap(), sum);
        assert!(serde_json::from_str::<Sha256Sum>("\"abc\"").is_err());
        // The line of a checksum file for a name.
        let listed = format!("{digits} *Rostod-1.0.0-x64.msi\n");
        assert_eq!(checksum_for(&listed, "Rostod-1.0.0-x64.msi"), Some(sum));
        assert_eq!(checksum_for(&listed, "other.msi"), None);
    }

    #[test]
    fn a_redirect_is_followed() {
        let moved = stand_in_files(vec![("/real", "200 OK", INSTALLER.to_vec())]);
        let first = stand_in_files(vec![(
            "/asked",
            "302 Found",
            format!("{moved}/real").into(),
        )]);
        let from = From {
            releases: String::new(),
            strict: false,
            key: None,
        };
        let reply = open(&from, format!("{first}/asked")).unwrap();
        assert_eq!(http::read_text(reply, 1000).unwrap().as_bytes(), INSTALLER);
    }

    /// Run with `cargo test -p rostod-windows -- --ignored`: it downloads a real release (a few megabytes) over HTTPS,
    /// through GitHub's redirect, and checks it against the release's checksum.
    #[test]
    #[ignore = "downloads from GitHub"]
    fn the_real_release_downloads_and_matches_its_checksum() {
        let from = From {
            releases: RELEASES.to_string(),
            strict: true,
            // Releases from before updates were signed have no signature to check.
            key: None,
        };
        let ready = fetch(&from, "0.11.0", &Progress::default()).expect("the release downloads");
        assert!(std::fs::metadata(&ready.installer).unwrap().len() > 100_000);
        discard(&ready.folder);
    }

    #[test]
    fn only_https_and_this_repositorys_releases_are_allowed() {
        for url in [
            "https://github.com/CodeGator/Rostod/releases/download/v1.0.0/SHA256SUMS.txt",
            "https://release-assets.githubusercontent.com/a/b?sig=x%2F..",
            "https://objects.githubusercontent.com/a",
        ] {
            assert!(allowed(url), "{url}");
        }
        for url in [
            "http://github.com/CodeGator/Rostod/releases/download/v1.0.0/a.msi",
            "https://github.com/Someone/Rostod/releases/download/v1.0.0/a.msi",
            "https://github.com/CodeGator/Rostod/releases/download/../../x",
            "https://github.com/CodeGator/Rostod/releases/download/%2e%2e/x",
            "https://raw.githubusercontent.com/a",
            "https://release-assets.githubusercontent.com.example.com/a",
            "https://release-assets.githubusercontent.com@example.com/a",
            "https://example.com/release-assets.githubusercontent.com",
            "http://objects.githubusercontent.com/a",
            "/relative",
        ] {
            assert!(!allowed(url), "{url}");
        }
        // The check is made before anything is asked.
        let from = From {
            releases: String::new(),
            strict: true,
            key: None,
        };
        let problem = open(&from, "https://example.com/a".into()).err().unwrap();
        assert!(problem.text.contains("led away"), "{problem:?}");
    }
}
