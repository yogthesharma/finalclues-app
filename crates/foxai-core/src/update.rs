//! Self-update support for the `finalclues` CLI.
//!
//! The release pipeline publishes a `latest.json` manifest and one tarball per
//! platform under `<download_url>/releases/`. This module fetches the manifest,
//! compares versions, verifies the downloaded tarball and replaces the `finalclues`
//! binary and the `FinalClues.app` bundle.
//!
//! HTTP and the install locations are abstracted ([`HttpClient`] and
//! [`InstallPaths`]) so the tests can run against a local `wiremock` server and
//! a temporary install directory.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

/// One platform's release artifact in `latest.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct PlatformArtifact {
    /// Absolute download URL of the tarball.
    pub url: String,
    /// Lower-case hex SHA-256 of the tarball.
    pub sha256: String,
}

/// The `latest.json` manifest written by `scripts/make-latest-json.sh`.
#[derive(Debug, Clone, Deserialize)]
pub struct LatestManifest {
    /// Newest published version.
    pub version: String,
    /// RFC 3339 UTC publication time.
    pub released_at: String,
    /// Platform string (`macos-arm64`, `macos-x64`) to artifact.
    pub platforms: BTreeMap<String, PlatformArtifact>,
}

/// Errors from checking for or installing an update.
#[derive(Debug, Error)]
pub enum UpdateError {
    /// The HTTP request could not be sent or the body could not be read.
    #[error("network error: {0}")]
    Http(#[from] reqwest::Error),
    /// The server returned a non-success status.
    #[error("request to {url} returned HTTP {status}")]
    Status {
        /// HTTP status code.
        status: u16,
        /// Requested URL.
        url: String,
    },
    /// The manifest is not valid JSON or does not match the schema.
    #[error("could not parse the release manifest: {0}")]
    Manifest(String),
    /// A version string is not valid semver.
    #[error("invalid version `{0}`: {1}")]
    Version(String, String),
    /// The manifest has no artifact for the current platform.
    #[error("no release artifact for platform `{platform}` (available: {available:?})")]
    PlatformNotFound {
        /// Platform string that was requested.
        platform: String,
        /// Platforms present in the manifest.
        available: Vec<String>,
    },
    /// The downloaded tarball does not match the expected checksum.
    #[error("checksum mismatch for the downloaded update: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// SHA-256 from the manifest.
        expected: String,
        /// SHA-256 of the downloaded bytes.
        actual: String,
    },
    /// The tarball is missing an expected entry.
    #[error("the update archive does not contain `{0}`")]
    MissingEntry(String),
    /// An install target has no parent directory to stage the replacement in.
    #[error("cannot update {0}: it has no parent directory")]
    MissingParent(PathBuf),
    /// The home directory could not be determined.
    #[error("could not determine the home directory")]
    NoHome,
    /// A filesystem operation failed.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// A boxed, sendable future returned by [`HttpClient::get`].
pub type HttpFuture<'a> = Pin<Box<dyn Future<Output = Result<Vec<u8>, UpdateError>> + Send + 'a>>;

/// Minimal HTTP client used by the updater.
///
/// The updater only needs to `GET` bytes, so a tiny trait keeps it testable
/// without touching the network. The release tests point it at a local
/// `wiremock` server.
pub trait HttpClient {
    /// `GET` `url` and return the response body.
    fn get<'a>(&'a self, url: &'a str) -> HttpFuture<'a>;
}

/// [`HttpClient`] backed by [`reqwest`].
#[derive(Debug, Clone)]
pub struct ReqwestHttp {
    client: reqwest::Client,
}

impl ReqwestHttp {
    /// Build a client with the FinalClues user agent.
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(crate::platform::user_agent())
            .build()
            .unwrap_or_default();
        Self { client }
    }
}

impl Default for ReqwestHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient for ReqwestHttp {
    fn get<'a>(&'a self, url: &'a str) -> HttpFuture<'a> {
        Box::pin(async move {
            let response = self.client.get(url).send().await?;
            let status = response.status();
            let body = response.bytes().await?;
            if status.is_success() {
                Ok(body.to_vec())
            } else {
                Err(UpdateError::Status {
                    status: status.as_u16(),
                    url: url.to_owned(),
                })
            }
        })
    }
}

/// Where the updater writes the new `finalclues` binary and `FinalClues.app` bundle.
#[derive(Debug, Clone)]
pub struct InstallPaths {
    /// Path of the running `finalclues` binary.
    pub binary: PathBuf,
    /// Path of the `FinalClues.app` bundle, normally `~/Applications/FinalClues.app`.
    pub app: PathBuf,
}

impl InstallPaths {
    /// Discover the default locations for the running binary.
    ///
    /// The executable path is canonicalised so running `fclues update` through
    /// the short-name symlink still replaces the real `finalclues` binary.
    pub fn discover() -> Result<Self, UpdateError> {
        let binary = std::env::current_exe()?;
        let binary = fs::canonicalize(&binary).unwrap_or(binary);
        let home = dirs::home_dir().ok_or(UpdateError::NoHome)?;
        Ok(Self {
            binary,
            app: home.join("Applications").join("FinalClues.app"),
        })
    }
}

/// URL of the manifest below `download_url`.
pub fn manifest_url(download_url: &str) -> String {
    format!(
        "{}/releases/latest.json",
        download_url.trim_end_matches('/')
    )
}

fn parse_version(raw: &str) -> Result<Version, UpdateError> {
    Version::parse(raw.trim()).map_err(|err| UpdateError::Version(raw.to_owned(), err.to_string()))
}

/// Fetch and parse `<download_url>/releases/latest.json`.
pub async fn fetch_manifest<H: HttpClient>(
    http: &H,
    download_url: &str,
) -> Result<LatestManifest, UpdateError> {
    let url = manifest_url(download_url);
    let body = http.get(&url).await?;
    serde_json::from_slice(&body).map_err(|err| UpdateError::Manifest(err.to_string()))
}

/// Return the manifest version when it is newer than `current`.
pub fn available_update(
    current: &Version,
    manifest: &LatestManifest,
) -> Result<Option<Version>, UpdateError> {
    let latest = parse_version(&manifest.version)?;
    Ok((latest > *current).then_some(latest))
}

/// A downloaded, checksum-verified update that is ready to be applied.
#[derive(Debug)]
pub struct PreparedUpdate {
    version: Version,
    new_binary: PathBuf,
    new_app: PathBuf,
    work_dir: PathBuf,
}

impl PreparedUpdate {
    /// The version that will be installed.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// Replace the installed `finalclues` binary and `FinalClues.app` bundle.
    ///
    /// Nothing under [`InstallPaths`] is touched before this call, so the
    /// caller can download and verify the update first and only then stop the
    /// running app. The `finalclues` binary is replaced atomically (staged next to
    /// the target, then renamed); the app bundle is moved aside to a backup and
    /// restored if the replacement fails.
    pub fn apply(&self, paths: &InstallPaths) -> Result<(), UpdateError> {
        replace_binary(&self.new_binary, &paths.binary)?;
        install_short_command(&paths.binary)?;
        replace_app(&self.new_app, &paths.app)?;
        Ok(())
    }

    /// Remove the temporary download and extraction directory.
    pub fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.work_dir);
    }
}

/// Download and verify the artifact for `platform` without touching the
/// installed files.
pub async fn prepare<H: HttpClient>(
    http: &H,
    manifest: &LatestManifest,
    platform: &str,
    work_dir: &Path,
) -> Result<PreparedUpdate, UpdateError> {
    let version = parse_version(&manifest.version)?;
    let artifact =
        manifest
            .platforms
            .get(platform)
            .ok_or_else(|| UpdateError::PlatformNotFound {
                platform: platform.to_owned(),
                available: manifest.platforms.keys().cloned().collect(),
            })?;

    let bytes = http.get(&artifact.url).await?;
    verify_sha256(&bytes, &artifact.sha256)?;

    if work_dir.exists() {
        fs::remove_dir_all(work_dir)?;
    }
    fs::create_dir_all(work_dir)?;
    let tarball = work_dir.join("artifact.tar.gz");
    fs::write(&tarball, &bytes)?;

    let extract_dir = work_dir.join("extracted");
    extract_tar_gz(&tarball, &extract_dir)?;

    let new_binary = extract_dir.join("finalclues");
    if !new_binary.is_file() {
        return Err(UpdateError::MissingEntry("finalclues".to_owned()));
    }
    let new_app = extract_dir.join("FinalClues.app");
    if !new_app.is_dir() {
        return Err(UpdateError::MissingEntry("FinalClues.app".to_owned()));
    }

    Ok(PreparedUpdate {
        version,
        new_binary,
        new_app,
        work_dir: work_dir.to_path_buf(),
    })
}

/// Download, verify and install the artifact for `platform`.
///
/// Convenience wrapper around [`prepare`] and [`PreparedUpdate::apply`]. The
/// CLI uses the two steps separately so it can stop and restart the running app
/// around the file replacement.
pub async fn install<H: HttpClient>(
    http: &H,
    manifest: &LatestManifest,
    platform: &str,
    work_dir: &Path,
    paths: &InstallPaths,
) -> Result<Version, UpdateError> {
    let prepared = prepare(http, manifest, platform, work_dir).await?;
    let version = prepared.version.clone();
    let result = prepared.apply(paths);
    prepared.cleanup();
    result?;
    Ok(version)
}

fn verify_sha256(bytes: &[u8], expected: &str) -> Result<(), UpdateError> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut actual = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(actual, "{byte:02x}");
    }
    if actual.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err(UpdateError::ChecksumMismatch {
            expected: expected.trim().to_owned(),
            actual,
        })
    }
}

fn extract_tar_gz(tarball: &Path, dest: &Path) -> Result<(), UpdateError> {
    fs::create_dir_all(dest)?;
    let file = fs::File::open(tarball)?;
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    archive.unpack(dest)?;
    Ok(())
}

fn replace_binary(new_binary: &Path, target: &Path) -> Result<(), UpdateError> {
    let parent = target
        .parent()
        .ok_or_else(|| UpdateError::MissingParent(target.to_path_buf()))?;
    fs::create_dir_all(parent)?;

    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("finalclues");
    let staged = parent.join(format!(".{name}.new-{}", std::process::id()));
    if staged.exists() {
        fs::remove_file(&staged)?;
    }
    fs::copy(new_binary, &staged)?;
    if let Err(err) = fs::rename(&staged, target) {
        let _ = fs::remove_file(&staged);
        return Err(UpdateError::Io(err));
    }
    Ok(())
}

/// Install the short `fclues` command next to `finalclues`.
///
/// The release tarball contains a `fclues` symlink; doing it here as well means
/// an update through the `fclues` name or from an older tarball still leaves
/// both commands available.
fn install_short_command(target: &Path) -> Result<(), UpdateError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let name = target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("finalclues");
        if name.eq_ignore_ascii_case("fclues") {
            return Ok(());
        }
        let parent = target
            .parent()
            .ok_or_else(|| UpdateError::MissingParent(target.to_path_buf()))?;
        let short = parent.join("fclues");
        match fs::symlink_metadata(&short) {
            Ok(_) => fs::remove_file(&short)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        symlink(name, short)?;
    }

    #[cfg(windows)]
    {
        let mut short = target.to_path_buf();
        short.set_file_name("fclues.exe");
        fs::copy(target, short)?;
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = target;
    }

    Ok(())
}

fn replace_app(new_app: &Path, target: &Path) -> Result<(), UpdateError> {
    let parent = target
        .parent()
        .ok_or_else(|| UpdateError::MissingParent(target.to_path_buf()))?;
    fs::create_dir_all(parent)?;

    let pid = std::process::id();
    let staged = parent.join(format!(".FinalClues.app.new-{pid}"));
    let backup = parent.join(format!(".FinalClues.app.old-{pid}"));
    if staged.exists() {
        fs::remove_dir_all(&staged)?;
    }
    copy_dir_all(new_app, &staged)?;

    let had_old = target.exists();
    if had_old {
        if backup.exists() {
            fs::remove_dir_all(&backup)?;
        }
        fs::rename(target, &backup)?;
    }

    match fs::rename(&staged, target) {
        Ok(()) => {
            if had_old {
                let _ = fs::remove_dir_all(&backup);
            }
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_dir_all(&staged);
            if had_old {
                let _ = fs::rename(&backup, target);
            }
            Err(UpdateError::Io(err))
        }
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_all(&from, &to)?;
        } else if file_type.is_symlink() {
            copy_symlink(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    let target = fs::read_link(src)?;
    std::os::unix::fs::symlink(target, dst)
}

#[cfg(windows)]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    let target = fs::read_link(src)?;
    if src.is_dir() {
        std::os::windows::fs::symlink_dir(target, dst)
    } else {
        std::os::windows::fs::symlink_file(target, dst)
    }
}
