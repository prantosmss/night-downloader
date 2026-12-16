//! The optional update check.
//!
//! The app reads a small release file: the copy published as a release asset
//! is tried first, then the copy the landing page uses. It accepts the file
//! only when it describes a genuinely newer version, and verifies the setup
//! program's size and SHA-256 before anything runs. All network and file work
//! happens on a worker thread, never on the UI thread. A failed check is
//! silent: a user who is offline should not be told that anything is wrong.

use std::cmp::Ordering;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::platform;

/// The release metadata, in the order it is tried: the copy uploaded with
/// the release first (it is written at release time and never lags), then
/// the copy published with the site.
pub const LATEST_URLS: [&str; 2] = [
    "https://github.com/prantosmss/night-downloader/releases/latest/download/latest.json",
    "https://prantosmss.github.io/night-downloader/latest.json",
];

/// The only host allowed to serve the setup program. The release file points
/// at GitHub's stable download URL, which redirects to its asset host.
const RELEASE_URL_PREFIX: &str = "https://github.com/prantosmss/night-downloader/releases/";

const INSTALLER_NAME: &str = "Night-Downloader-Setup.exe";
/// A sanity cap for the update description, not a user-facing limit.
const MAX_METADATA_BYTES: usize = 256 * 1024;
/// A sanity cap for the setup program. The real file is about 10 MB.
const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;
/// Keep the tooltip small and readable.
const MAX_NOTES: usize = 6;
const MAX_NOTE_CHARS: usize = 180;

/// Quiet setup flags used by the updater. `/AUTOUPDATE=1` is a custom flag the
/// setup script uses to reopen the app after a silent install.
pub const INSTALLER_ARGUMENTS: [&str; 4] = [
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/AUTOUPDATE=1",
];

/// A newer release, already validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub release_url: String,
    pub installer_url: String,
    pub installer_size: u64,
    pub installer_sha256: String,
    pub notes: Vec<String>,
}

/// What a download attempt finished with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadOutcome {
    Done,
    /// The user closed the update window while the file was arriving.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Numeric(u64),
    Text(String),
}

impl Version {
    /// Parse `0.9.0-alpha`, `1.2.3`, or `1.2.3-rc.1`. Build metadata after
    /// `+` is ignored, as semver requires for ordering.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().strip_prefix('v').unwrap_or(text.trim());
        let text = text.split_once('+').map_or(text, |(core, _)| core);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, Some(pre)),
            Some(_) => return None,
            None => (text, None),
        };

        let mut parts = core.split('.');
        let major = parse_number(parts.next()?)?;
        let minor = parse_number(parts.next()?)?;
        let patch = parse_number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }

        let pre = match pre {
            Some(pre) => {
                let mut identifiers = Vec::new();
                for part in pre.split('.') {
                    if part.is_empty() {
                        return None;
                    }
                    if part.chars().all(|ch| ch.is_ascii_digit()) {
                        identifiers.push(PreId::Numeric(parse_number(part)?));
                    } else if part
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                    {
                        identifiers.push(PreId::Text(part.to_owned()));
                    } else {
                        return None;
                    }
                }
                identifiers
            }
            None => Vec::new(),
        };

        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

fn parse_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A finished release is newer than any preview of it.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_pre(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre(left: &[PreId], right: &[PreId]) -> Ordering {
    for (a, b) in left.iter().zip(right.iter()) {
        let order = match (a, b) {
            (PreId::Numeric(a), PreId::Numeric(b)) => a.cmp(b),
            (PreId::Numeric(_), PreId::Text(_)) => Ordering::Less,
            (PreId::Text(_), PreId::Numeric(_)) => Ordering::Greater,
            (PreId::Text(a), PreId::Text(b)) => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatestFile {
    version: String,
    tag: String,
    release_url: String,
    #[serde(default)]
    notes: Vec<String>,
    installer: AssetInfo,
}

#[derive(Debug, Deserialize)]
struct AssetInfo {
    name: String,
    url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: String,
}

/// The system's own HTTPS support. `ureq` ships no default backend when its
/// own TLS feature is off, so the connector is installed explicitly. This
/// trusts the same certificate store as the browser.
fn tls_connector() -> Result<Arc<ureq::native_tls::TlsConnector>> {
    let tls = ureq::native_tls::TlsConnector::new()
        .context("the system's secure connection could not be started")?;
    Ok(Arc::new(tls))
}

/// Read the release metadata and return a release only when it is newer
/// than the running version. Each feed is tried in turn. HTTPS-only plus a
/// redirect cap keeps a bad release file from moving the request somewhere
/// unsafe; the release asset redirects to GitHub's object host, so the cap
/// has room for it.
pub fn check(current: &str) -> Result<Option<Release>> {
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .tls_connector(tls_connector()?)
        .redirects(5)
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(12))
        .timeout(Duration::from_secs(20))
        .build();
    first_available(&LATEST_URLS, |url| read_latest(&agent, url, current))
}

/// Fetch one feed URL and interpret it. Only a transport or parse failure
/// reaches the caller as an error; the caller decides whether to try the
/// next feed.
fn read_latest(agent: &ureq::Agent, url: &str, current: &str) -> Result<Option<Release>> {
    let response = agent
        .get(url)
        .call()
        .context("the update check could not reach the release page")?;
    if response.status() != 200 {
        bail!("the update check returned {}", response.status());
    }
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_METADATA_BYTES as u64 + 1)
        .read_to_string(&mut body)
        .context("the update information could not be read")?;
    if body.len() > MAX_METADATA_BYTES {
        bail!("the update information is larger than expected");
    }
    interpret_latest(&body, current)
}

/// Try each feed in order until one answers. `Ok(None)` means the feed says
/// the running version is already current, so the search stops there; only
/// an error moves on to the next feed. If every feed fails, the last error
/// is returned.
fn first_available<F>(urls: &[&str], mut fetch: F) -> Result<Option<Release>>
where
    F: FnMut(&str) -> Result<Option<Release>>,
{
    let mut last_error = None;
    for url in urls {
        match fetch(url) {
            Ok(found) => return Ok(found),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no update feed is configured")))
}

/// Pure part of the check, so the ordering and validation rules can be tested
/// without a network.
pub fn interpret_latest(text: &str, current: &str) -> Result<Option<Release>> {
    let data: LatestFile =
        serde_json::from_str(text).context("the update information could not be read")?;
    let latest = Version::parse(&data.version)
        .with_context(|| format!("the update version {:?} is not valid", data.version))?;
    let running = Version::parse(current)
        .with_context(|| format!("the running version {current:?} is not valid"))?;
    if latest <= running {
        return Ok(None);
    }

    if data.tag != format!("v{}", data.version) {
        bail!("the update tag does not match its version");
    }
    if !data.release_url.starts_with(RELEASE_URL_PREFIX) {
        bail!("the update page is not on the release site");
    }
    if data.installer.name != INSTALLER_NAME {
        bail!("the update does not point at the expected setup program");
    }
    if !data.installer.url.starts_with(RELEASE_URL_PREFIX) {
        bail!("the update download is not on the release site");
    }
    if data.installer.size == 0 || data.installer.size > MAX_INSTALLER_BYTES {
        bail!("the update size is not reasonable");
    }
    let sha256 = data.installer.sha256.to_ascii_lowercase();
    if !is_sha256(&sha256) {
        bail!("the update checksum is not valid");
    }

    Ok(Some(Release {
        version: data.version,
        release_url: data.release_url,
        installer_url: data.installer.url,
        installer_size: data.installer.size,
        installer_sha256: sha256,
        notes: clean_notes(data.notes),
    }))
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn clean_notes(notes: Vec<String>) -> Vec<String> {
    notes
        .into_iter()
        .map(|note| {
            note.lines()
                .next()
                .unwrap_or_default()
                .trim()
                .trim_start_matches(['-', '*', '•'])
                .trim()
                .to_owned()
        })
        .filter(|note| !note.is_empty())
        .map(|note| truncate_chars(&note, MAX_NOTE_CHARS))
        .take(MAX_NOTES)
        .collect()
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut shortened: String = text.chars().take(max.saturating_sub(1)).collect();
    shortened.push('…');
    shortened
}

/// Where a verified setup program waits for the app to close.
pub fn installer_path() -> PathBuf {
    platform::data_dir().join("updates").join(INSTALLER_NAME)
}

/// A verified setup program waiting for the UI to close. The size and
/// checksum are kept so the file can be checked once more right before it
/// runs, after the engine has stopped.
#[derive(Debug, Clone)]
pub struct PendingInstall {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

/// Download and verify the setup program. The caller passes a cancellation
/// check so closing the update window stops an in-flight download.
pub fn download_installer(
    release: &Release,
    destination: &Path,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DownloadOutcome> {
    let parent = destination
        .parent()
        .context("the update download has no folder")?;
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;

    let part = destination.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let _ = std::fs::remove_file(destination);

    let result = write_installer(release, &part, cancelled, progress);
    match result {
        Ok(DownloadOutcome::Done) => {
            std::fs::rename(&part, destination)
                .with_context(|| format!("moving the update into {}", destination.display()))?;
            Ok(DownloadOutcome::Done)
        }
        Ok(DownloadOutcome::Cancelled) => {
            let _ = std::fs::remove_file(&part);
            Ok(DownloadOutcome::Cancelled)
        }
        Err(error) => {
            let _ = std::fs::remove_file(&part);
            Err(error)
        }
    }
}

fn write_installer(
    release: &Release,
    part: &Path,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<DownloadOutcome> {
    // The setup program is larger, so there is no overall deadline; the
    // connect and per-read timeouts still stop a stalled server.
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .tls_connector(tls_connector()?)
        .redirects(5)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build();
    let response = agent
        .get(&release.installer_url)
        .call()
        .context("the update could not be downloaded")?;
    if response.status() != 200 {
        bail!("the update download returned {}", response.status());
    }

    let file =
        std::fs::File::create(part).with_context(|| format!("creating {}", part.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    let mut reader = response.into_reader();
    let mut downloaded: u64 = 0;
    let mut reported: u64 = 0;
    let mut buffer = vec![0_u8; 64 * 1024];

    loop {
        if cancelled() {
            return Ok(DownloadOutcome::Cancelled);
        }
        let read = reader.read(&mut buffer).context("reading the update")?;
        if read == 0 {
            break;
        }
        downloaded = downloaded.saturating_add(read as u64);
        if downloaded > release.installer_size {
            bail!("the update is larger than the release file says");
        }
        writer.write_all(&buffer[..read])?;
        // The window only needs a few updates per second.
        if downloaded.saturating_sub(reported) >= 256 * 1024 {
            reported = downloaded;
            progress(downloaded, release.installer_size);
        }
    }
    writer.flush()?;
    drop(writer);

    if downloaded != release.installer_size {
        bail!(
            "the update is {downloaded} bytes, expected {}",
            release.installer_size
        );
    }
    verify_file(part, release.installer_size, &release.installer_sha256)?;
    progress(downloaded, release.installer_size);
    Ok(DownloadOutcome::Done)
}

/// Check the size and SHA-256 of a file on disk. Used by tests and by the
/// download path before a setup program is allowed to run.
pub fn verify_file(path: &Path, size: u64, sha256: &str) -> Result<()> {
    let metadata =
        std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if metadata.len() != size {
        bail!("the update is {} bytes, expected {size}", metadata.len());
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let actual = hex_digest(Sha256::digest(&bytes).as_slice());
    if actual != sha256.to_ascii_lowercase() {
        bail!("the update checksum does not match");
    }
    Ok(())
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// True when the running copy belongs to the installed app. The portable ZIP
/// has no uninstaller, so it never turns itself into an installed copy.
pub fn is_installed_copy() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(installed_copy_in))
        .unwrap_or(false)
}

fn installed_copy_in(folder: &Path) -> bool {
    folder.join("unins000.exe").is_file()
}

/// Start the downloaded setup program. The app has already stopped its engine
/// and released the single-instance lock when this runs.
pub fn launch_installer(path: &Path) -> Result<()> {
    std::process::Command::new(path)
        .args(INSTALLER_ARGUMENTS)
        .spawn()
        .with_context(|| format!("starting {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(version: &str, installer_url: &str, sha256: &str) -> String {
        format!(
            r#"{{
                "schemaVersion": 1,
                "version": "{version}",
                "tag": "v{version}",
                "publishedAt": "2026-12-05T12:00:00.000Z",
                "releaseUrl": "https://github.com/prantosmss/night-downloader/releases/tag/v{version}",
                "notesUrl": "https://github.com/prantosmss/night-downloader/releases/tag/v{version}",
                "notes": ["Pause Chrome before trying a download", "Keep the settings list moving"],
                "installer": {{
                    "name": "Night-Downloader-Setup.exe",
                    "url": "{installer_url}",
                    "size": 9911494,
                    "sha256": "{sha256}"
                }}
            }}"#
        )
    }

    const HASH: &str = "5390d345331c98a530c3c7d5cdb5f760cffbee55eb6590d27b0fb92db875bd04";

    #[test]
    fn versions_order_newer_previews_correctly() {
        assert!(Version::parse("0.9.0-alpha").unwrap() > Version::parse("0.8.0-alpha").unwrap());
        assert!(Version::parse("0.8.1-alpha").unwrap() > Version::parse("0.8.0-alpha").unwrap());
        assert!(Version::parse("0.9.0-alpha.1").unwrap() > Version::parse("0.9.0-alpha").unwrap());
        assert!(Version::parse("0.9.0").unwrap() > Version::parse("0.9.0-alpha").unwrap());
        assert_eq!(
            Version::parse("0.9.0-alpha").unwrap(),
            Version::parse("v0.9.0-alpha+build.4").unwrap()
        );
        assert!(Version::parse("0.9.0-alpha").is_some());
        assert!(Version::parse("0.9.0-").is_none());
        assert!(Version::parse("0.9").is_none());
        assert!(Version::parse("0.9.0 alpha").is_none());
    }

    #[test]
    fn only_a_newer_release_is_offered() {
        let newer = sample(
            "0.9.0-alpha",
            "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe",
            HASH,
        );
        let release = interpret_latest(&newer, "0.8.0-alpha")
            .expect("the release should parse")
            .expect("the release is newer");
        assert_eq!(release.version, "0.9.0-alpha");
        assert_eq!(release.notes.len(), 2);

        assert!(interpret_latest(&newer, "0.9.0-alpha")
            .expect("the release should parse")
            .is_none());
        assert!(interpret_latest(&newer, "1.0.0-alpha")
            .expect("the release should parse")
            .is_none());

        let older = sample(
            "0.7.0-alpha",
            "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe",
            HASH,
        );
        assert!(interpret_latest(&older, "0.8.0-alpha")
            .expect("the release should parse")
            .is_none());
    }

    #[test]
    fn unsafe_or_mismatched_metadata_is_refused() {
        let http = sample(
            "0.9.0-alpha",
            "http://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe",
            HASH,
        );
        assert!(interpret_latest(&http, "0.8.0-alpha").is_err());

        let wrong_host = sample(
            "0.9.0-alpha",
            "https://example.com/Night-Downloader-Setup.exe",
            HASH,
        );
        assert!(interpret_latest(&wrong_host, "0.8.0-alpha").is_err());

        let bad_hash = sample(
            "0.9.0-alpha",
            "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe",
            "not-a-hash",
        );
        assert!(interpret_latest(&bad_hash, "0.8.0-alpha").is_err());

        let wrong_tag = sample(
            "0.9.0-alpha",
            "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe",
            HASH,
        )
        .replace("\"tag\": \"v0.9.0-alpha\"", "\"tag\": \"v0.8.0-alpha\"");
        assert!(interpret_latest(&wrong_tag, "0.8.0-alpha").is_err());
    }

    #[test]
    fn a_changed_file_fails_verification() {
        let path = temp_path("verify");
        std::fs::write(&path, b"hello").expect("the test file should be written");
        let hash = hex_digest(Sha256::digest(b"hello").as_slice());
        assert!(verify_file(&path, 5, &hash).is_ok());
        assert!(verify_file(&path, 5, HASH).is_err());
        assert!(verify_file(&path, 4, &hash).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn installed_copies_are_recognised() {
        let path = temp_path("installed");
        std::fs::create_dir_all(&path).expect("the test folder should be created");
        assert!(!is_installed_copy_for(&path));
        std::fs::write(path.join("unins000.exe"), b"stub")
            .expect("the marker file should be written");
        assert!(is_installed_copy_for(&path));
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn installer_arguments_are_silent_and_relaunch() {
        assert!(INSTALLER_ARGUMENTS.contains(&"/VERYSILENT"));
        assert!(INSTALLER_ARGUMENTS.contains(&"/AUTOUPDATE=1"));
    }

    #[test]
    fn notes_stay_short_and_plain() {
        let notes = clean_notes(vec![
            " First change \nthis line is dropped".into(),
            "- Bulleted change".into(),
            "   ".into(),
            "x".repeat(300),
            "1".into(),
            "2".into(),
            "3".into(),
            "4".into(),
        ]);
        assert_eq!(notes[0], "First change");
        assert_eq!(notes[1], "Bulleted change");
        assert_eq!(notes.len(), MAX_NOTES);
        assert!(notes[2].chars().count() <= MAX_NOTE_CHARS);
        assert!(notes[2].ends_with('…'));
        assert!(notes
            .iter()
            .all(|note| note.chars().count() <= MAX_NOTE_CHARS));
    }

    fn release(version: &str) -> Release {
        Release {
            version: version.to_owned(),
            release_url: format!(
                "https://github.com/prantosmss/night-downloader/releases/tag/v{version}"
            ),
            installer_url: "https://github.com/prantosmss/night-downloader/releases/latest/download/Night-Downloader-Setup.exe"
                .to_owned(),
            installer_size: 9911494,
            installer_sha256: HASH.to_owned(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn the_release_asset_feed_is_tried_before_the_site_copy() {
        assert_eq!(
            LATEST_URLS[0],
            "https://github.com/prantosmss/night-downloader/releases/latest/download/latest.json"
        );
        assert_eq!(
            LATEST_URLS[1],
            "https://prantosmss.github.io/night-downloader/latest.json"
        );
        assert!(LATEST_URLS[0].starts_with("https://"));
        assert!(LATEST_URLS[1].starts_with("https://"));
    }

    #[test]
    fn the_first_feed_that_answers_ends_the_search() {
        let urls = ["https://example.com/feed-a", "https://example.com/feed-b"];
        let mut asked: Vec<String> = Vec::new();
        let found = first_available(&urls, |url| {
            asked.push(url.to_owned());
            Ok(Some(release("0.9.0-alpha")))
        })
        .expect("the first feed should answer");
        assert_eq!(found.expect("a release").version, "0.9.0-alpha");
        assert_eq!(asked, [urls[0].to_owned()]);
    }

    #[test]
    fn a_failing_feed_falls_through_to_the_next_one() {
        let urls = ["https://example.com/feed-a", "https://example.com/feed-b"];
        let mut asked: Vec<String> = Vec::new();
        let found = first_available(&urls, |url| {
            asked.push(url.to_owned());
            if url == urls[0] {
                anyhow::bail!("the first feed is unreachable");
            }
            Ok(Some(release("0.9.0-alpha")))
        })
        .expect("the second feed should answer");
        assert_eq!(found.expect("a release").version, "0.9.0-alpha");
        assert_eq!(asked, [urls[0].to_owned(), urls[1].to_owned()]);
    }

    #[test]
    fn an_up_to_date_feed_stops_the_search() {
        let urls = ["https://example.com/feed-a", "https://example.com/feed-b"];
        let mut asked: Vec<String> = Vec::new();
        let found = first_available(&urls, |url| {
            asked.push(url.to_owned());
            Ok(None)
        })
        .expect("the first feed should answer");
        assert!(found.is_none());
        assert_eq!(asked, [urls[0].to_owned()]);
    }

    #[test]
    fn every_feed_failing_is_an_error() {
        let urls = ["https://example.com/feed-a", "https://example.com/feed-b"];
        let mut asked: Vec<String> = Vec::new();
        let result = first_available(&urls, |url| {
            asked.push(url.to_owned());
            anyhow::bail!("{url} is unreachable")
        });
        assert!(result.is_err());
        assert_eq!(asked, [urls[0].to_owned(), urls[1].to_owned()]);
    }

    fn is_installed_copy_for(folder: &Path) -> bool {
        installed_copy_in(folder)
    }

    fn temp_path(name: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let key = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("night-update-{name}-{}-{key}", std::process::id()))
    }
}
