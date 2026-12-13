//! Self-update support for the `finalclues` CLI.
//!
//! The release pipeline publishes a `latest.json` manifest and one archive per
//! platform under `<download_url>/releases/` (a `.tar.gz` on macOS, a `.zip` on
//! Windows). This module fetches the manifest, compares versions, verifies the
//! downloaded archive and replaces the installed files: the `finalclues` binary
//! and the `FinalClues.app` bundle on macOS, the `finalclues.exe`, `fclues.exe`
//! and `foxai-app.exe` executables on Windows.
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
    /// The downloaded archive is not a valid archive of its type.
    #[error("the update archive could not be read: {0}")]
    Archive(String),
    /// The archive contains an entry whose path would escape the extraction
    /// directory.
    #[error("the update archive contains an unsafe path `{0}`")]
    UnsafePath(String),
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

/// Where the updater writes the new installed files.
#[derive(Debug, Clone)]
pub struct InstallPaths {
    /// Path of the running CLI executable (`finalclues`, or `finalclues.exe` /
    /// `fclues.exe` on Windows).
    pub binary: PathBuf,
    /// macOS: the `FinalClues.app` bundle, normally `~/Applications/FinalClues.app`.
    /// Windows: the sibling `foxai-app.exe`.
    pub app: PathBuf,
}

impl InstallPaths {
    /// Discover the default locations for the running binary.
    ///
    /// On macOS the executable path is canonicalised so running `fclues update`
    /// through the short-name symlink still replaces the real `finalclues`
    /// binary, and the app bundle is `~/Applications/FinalClues.app`.
    ///
    /// On Windows the CLI, the short command and the app all live in one folder
    /// (the installer puts them in `%LOCALAPPDATA%\finalclues\bin`), so the app
    /// is the `foxai-app.exe` next to the running executable. The path is not
    /// canonicalised there: `fs::canonicalize` can add a `\\?\` verbatim prefix
    /// that some Windows APIs reject, and `current_exe` is already absolute.
    pub fn discover() -> Result<Self, UpdateError> {
        let binary = std::env::current_exe()?;

        #[cfg(windows)]
        {
            let app = binary
                .parent()
                .map(|dir| dir.join("foxai-app.exe"))
                .ok_or_else(|| UpdateError::MissingParent(binary.clone()))?;
            Ok(Self { binary, app })
        }

        #[cfg(not(windows))]
        {
            let binary = fs::canonicalize(&binary).unwrap_or(binary);
            let home = dirs::home_dir().ok_or(UpdateError::NoHome)?;
            Ok(Self {
                binary,
                app: home.join("Applications").join("FinalClues.app"),
            })
        }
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

/// The files an extracted update provides, resolved to their paths in the
/// extraction directory.
#[derive(Debug)]
enum Payload {
    /// macOS: the `finalclues` binary and the `FinalClues.app` bundle.
    Macos {
        /// Extracted `finalclues` binary.
        binary: PathBuf,
        /// Extracted `FinalClues.app` bundle.
        app: PathBuf,
    },
    /// Windows: `finalclues.exe` and `foxai-app.exe`, plus an optional
    /// `fclues.exe` (copied from `finalclues.exe` when the archive omits it).
    Windows {
        /// Extracted `finalclues.exe`.
        cli: PathBuf,
        /// Extracted `foxai-app.exe`.
        app: PathBuf,
        /// Extracted `fclues.exe`, when the archive ships one.
        short: Option<PathBuf>,
    },
}

/// A downloaded, checksum-verified update that is ready to be applied.
#[derive(Debug)]
pub struct PreparedUpdate {
    version: Version,
    payload: Payload,
    work_dir: PathBuf,
}

impl PreparedUpdate {
    /// The version that will be installed.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// Replace the installed files with the prepared payload.
    ///
    /// Nothing under [`InstallPaths`] is touched before this call, so the
    /// caller can download and verify the update first and only then stop the
    /// running app. On macOS the `finalclues` binary is replaced atomically
    /// (staged next to the target, then renamed), the `fclues` symlink is
    /// refreshed, and the app bundle is moved aside to a backup and restored if
    /// the swap fails. On Windows each executable is staged, the existing one is
    /// renamed aside and the staged file is renamed into place.
    pub fn apply(&self, paths: &InstallPaths) -> Result<(), UpdateError> {
        match &self.payload {
            Payload::Macos { binary, app } => {
                replace_binary(binary, &paths.binary)?;
                install_short_command(&paths.binary)?;
                replace_app(app, &paths.app)?;
            }
            Payload::Windows { cli, app, short } => {
                // The running CLI may be `finalclues.exe` or `fclues.exe`; both
                // live in the same folder as `foxai-app.exe`, and both must be
                // replaced, so resolve the folder and use the fixed file names.
                let dir = paths
                    .binary
                    .parent()
                    .ok_or_else(|| UpdateError::MissingParent(paths.binary.clone()))?;
                replace_windows_payload(dir, cli, app, short.as_deref())?;
            }
        }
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
    let extract_dir = work_dir.join("extracted");

    // The archive type follows the artifact URL: Windows releases are `.zip`,
    // macOS releases are `.tar.gz`.
    if artifact.url.to_ascii_lowercase().ends_with(".zip") {
        let archive = work_dir.join("artifact.zip");
        fs::write(&archive, &bytes)?;
        extract_zip(&archive, &extract_dir)?;
    } else {
        let archive = work_dir.join("artifact.tar.gz");
        fs::write(&archive, &bytes)?;
        extract_tar_gz(&archive, &extract_dir)?;
    }

    // The expected payload follows the target platform.
    let payload = if platform.starts_with("windows") {
        prepare_windows_payload(&extract_dir)?
    } else {
        prepare_macos_payload(&extract_dir)?
    };

    Ok(PreparedUpdate {
        version,
        payload,
        work_dir: work_dir.to_path_buf(),
    })
}

/// The macOS payload: `finalclues` (required) and `FinalClues.app` (required).
fn prepare_macos_payload(extract_dir: &Path) -> Result<Payload, UpdateError> {
    let binary = extract_dir.join("finalclues");
    if !binary.is_file() {
        return Err(UpdateError::MissingEntry("finalclues".to_owned()));
    }
    let app = extract_dir.join("FinalClues.app");
    if !app.is_dir() {
        return Err(UpdateError::MissingEntry("FinalClues.app".to_owned()));
    }
    Ok(Payload::Macos { binary, app })
}

/// The Windows payload: `finalclues.exe` and `foxai-app.exe` are required;
/// `fclues.exe` is optional and is copied from `finalclues.exe` when absent.
fn prepare_windows_payload(extract_dir: &Path) -> Result<Payload, UpdateError> {
    let cli = extract_dir.join("finalclues.exe");
    if !cli.is_file() {
        return Err(UpdateError::MissingEntry("finalclues.exe".to_owned()));
    }
    let app = extract_dir.join("foxai-app.exe");
    if !app.is_file() {
        return Err(UpdateError::MissingEntry("foxai-app.exe".to_owned()));
    }
    let short = extract_dir.join("fclues.exe");
    let short = short.is_file().then_some(short);
    Ok(Payload::Windows { cli, app, short })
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

/// Extract a `.zip` (the Windows release format) into `dest`.
///
/// Every entry is resolved with [`zip::read::ZipFile::enclosed_name`], which
/// rejects absolute paths, `..` escapes and NUL bytes, so a malicious archive
/// cannot write outside `dest`. Unix permissions from the archive are applied
/// when present.
fn extract_zip(zipfile: &Path, dest: &Path) -> Result<(), UpdateError> {
    fs::create_dir_all(dest)?;
    let file = fs::File::open(zipfile)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|err| UpdateError::Archive(err.to_string()))?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| UpdateError::Archive(err.to_string()))?;

        let Some(relative) = entry.enclosed_name() else {
            let name = entry
                .name()
                .map(|name| name.into_owned())
                .unwrap_or_else(|_| format!("entry #{index}"));
            return Err(UpdateError::UnsafePath(name));
        };
        let out = dest.join(relative);

        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut outfile = fs::File::create(&out)?;
        io::copy(&mut entry, &mut outfile)?;

        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&out, fs::Permissions::from_mode(mode));
        }
    }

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
/// both commands available. Windows ships `fclues.exe` inside the zip and
/// replaces it through [`replace_windows_payload`], so this is a no-op there.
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

    #[cfg(not(unix))]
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

/// Replace the three Windows executables in `dir` with the prepared payload.
///
/// The running CLI may have been invoked as `finalclues.exe` or `fclues.exe`;
/// both are replaced from the fixed file names, so the update works either way.
/// `fclues.exe` falls back to a copy of the new `finalclues.exe` when the
/// archive did not ship one.
fn replace_windows_payload(
    dir: &Path,
    new_cli: &Path,
    new_app: &Path,
    new_short: Option<&Path>,
) -> Result<(), UpdateError> {
    replace_windows_file(new_cli, &dir.join("finalclues.exe"))?;
    match new_short {
        Some(short) => replace_windows_file(short, &dir.join("fclues.exe"))?,
        None => replace_windows_file(new_cli, &dir.join("fclues.exe"))?,
    }
    replace_windows_file(new_app, &dir.join("foxai-app.exe"))?;

    // The running executable's own old file cannot be deleted while it runs;
    // try anyway, and leave anything still in use for the next update.
    cleanup_stale_backups(dir);
    Ok(())
}

/// Replace one Windows target file.
///
/// A running `.exe` cannot be overwritten or deleted, but it can be renamed, so
/// the new file is copied to a staged name in the same folder, the existing
/// target is renamed aside to a `<name>.old-<pid>` backup (a missing target is
/// fine), and the staged file is renamed into place. If the final rename fails
/// the backup is renamed back. Plain `std::fs`, so it is unit tested on any OS.
fn replace_windows_file(new_file: &Path, target: &Path) -> Result<(), UpdateError> {
    let parent = target
        .parent()
        .ok_or_else(|| UpdateError::MissingParent(target.to_path_buf()))?;
    fs::create_dir_all(parent)?;

    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| UpdateError::MissingParent(target.to_path_buf()))?;
    let pid = std::process::id();
    let staged = parent.join(format!(".{name}.new-{pid}"));
    let backup = parent.join(format!("{name}.old-{pid}"));

    if staged.exists() {
        fs::remove_file(&staged)?;
    }
    fs::copy(new_file, &staged)?;

    let had_old = match fs::rename(target, &backup) {
        Ok(()) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => {
            let _ = fs::remove_file(&staged);
            return Err(err.into());
        }
    };

    match fs::rename(&staged, target) {
        Ok(()) => {
            if had_old {
                let _ = fs::remove_file(&backup);
            }
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_file(&staged);
            if had_old {
                let _ = fs::rename(&backup, target);
            }
            Err(err.into())
        }
    }
}

/// Remove `*.old-*` files left behind by an earlier update.
///
/// On Windows the running executable cannot delete its own previous file while
/// it runs, so that file survives an update and is removed by a later run.
/// Errors are ignored: the file may still be in use, and the directory may not
/// exist.
pub fn cleanup_stale_backups(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ours = [
            "finalclues.exe.old-",
            "fclues.exe.old-",
            "foxai-app.exe.old-",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix));
        if ours {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// Build a `.zip` in memory, like the Windows release artifact.
    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, contents) in entries {
            writer.start_file(*name, options).expect("start file");
            writer.write_all(contents).expect("write entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }

    fn write(path: &Path, contents: &[u8]) {
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(path, contents).expect("write file");
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".old-") || name.contains(".new-"))
            .collect()
    }

    #[test]
    fn extract_zip_writes_every_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let zip_path = dir.path().join("artifact.zip");
        let bytes = build_zip(&[
            ("finalclues.exe", b"cli"),
            ("fclues.exe", b"short"),
            ("foxai-app.exe", b"app"),
        ]);
        fs::write(&zip_path, &bytes).expect("write zip");

        let dest = dir.path().join("extracted");
        extract_zip(&zip_path, &dest).expect("extract");
        assert_eq!(fs::read(dest.join("finalclues.exe")).expect("read"), b"cli");
        assert_eq!(fs::read(dest.join("fclues.exe")).expect("read"), b"short");
        assert_eq!(fs::read(dest.join("foxai-app.exe")).expect("read"), b"app");
    }

    #[test]
    fn extract_zip_rejects_path_traversal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let zip_path = dir.path().join("evil.zip");
        let bytes = build_zip(&[("../escape.txt", b"nope")]);
        fs::write(&zip_path, &bytes).expect("write zip");

        let dest = dir.path().join("extracted");
        let error = extract_zip(&zip_path, &dest).expect_err("must reject");
        assert!(matches!(error, UpdateError::UnsafePath(_)), "{error:?}");
        assert!(
            !dir.path().join("escape.txt").exists(),
            "the entry must not be written outside the destination"
        );
    }

    #[test]
    fn replace_windows_file_swaps_the_target_and_cleans_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("finalclues.exe");
        write(&target, b"old");
        let new_file = dir.path().join("staging").join("finalclues.exe");
        write(&new_file, b"new");

        replace_windows_file(&new_file, &target).expect("replace");
        assert_eq!(fs::read(&target).expect("read"), b"new");
        assert!(
            leftovers(dir.path()).is_empty(),
            "{:?}",
            leftovers(dir.path())
        );
    }

    #[test]
    fn replace_windows_file_creates_a_missing_target() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("fclues.exe");
        let new_file = dir.path().join("staging").join("fclues.exe");
        write(&new_file, b"new");

        replace_windows_file(&new_file, &target).expect("replace");
        assert_eq!(fs::read(&target).expect("read"), b"new");
    }

    fn windows_prepared(dir: &Path, short: Option<&str>) -> PreparedUpdate {
        let extract = dir.join("extracted");
        write(&extract.join("finalclues.exe"), b"new-cli");
        write(&extract.join("foxai-app.exe"), b"new-app");
        if let Some(short) = short {
            write(&extract.join(short), b"new-short");
        }
        PreparedUpdate {
            version: Version::parse("9.9.9").expect("version"),
            payload: Payload::Windows {
                cli: extract.join("finalclues.exe"),
                app: extract.join("foxai-app.exe"),
                short: short.map(|_| extract.join("fclues.exe")),
            },
            work_dir: dir.join("work"),
        }
    }

    #[test]
    fn windows_apply_replaces_both_cli_names_when_invoked_as_fclues() {
        let dir = tempfile::tempdir().expect("tempdir");
        let install = dir.path().join("bin");
        write(&install.join("finalclues.exe"), b"old-cli");
        write(&install.join("fclues.exe"), b"old-short");
        write(&install.join("foxai-app.exe"), b"old-app");

        let prepared = windows_prepared(dir.path(), Some("fclues.exe"));
        // Invoked through `fclues.exe`, but both names must be replaced.
        let paths = InstallPaths {
            binary: install.join("fclues.exe"),
            app: install.join("foxai-app.exe"),
        };
        prepared.apply(&paths).expect("apply");

        assert_eq!(
            fs::read(install.join("finalclues.exe")).expect("read"),
            b"new-cli"
        );
        assert_eq!(
            fs::read(install.join("fclues.exe")).expect("read"),
            b"new-short"
        );
        assert_eq!(
            fs::read(install.join("foxai-app.exe")).expect("read"),
            b"new-app"
        );
        assert!(leftovers(&install).is_empty(), "{:?}", leftovers(&install));
    }

    #[test]
    fn windows_apply_copies_finalclues_when_the_archive_has_no_fclues() {
        let dir = tempfile::tempdir().expect("tempdir");
        let install = dir.path().join("bin");
        write(&install.join("finalclues.exe"), b"old-cli");
        write(&install.join("fclues.exe"), b"old-short");
        write(&install.join("foxai-app.exe"), b"old-app");

        let prepared = windows_prepared(dir.path(), None);
        let paths = InstallPaths {
            binary: install.join("finalclues.exe"),
            app: install.join("foxai-app.exe"),
        };
        prepared.apply(&paths).expect("apply");

        assert_eq!(
            fs::read(install.join("fclues.exe")).expect("read"),
            b"new-cli",
            "fclues.exe falls back to a copy of the new finalclues.exe"
        );
    }

    #[test]
    fn cleanup_stale_backups_removes_old_files_and_ignores_missing_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(&dir.path().join("finalclues.exe.old-123"), b"old");
        write(&dir.path().join("keep.exe"), b"keep");

        cleanup_stale_backups(dir.path());

        assert!(!dir.path().join("finalclues.exe.old-123").exists());
        assert!(dir.path().join("keep.exe").exists());
        // A missing directory is a no-op, not a panic.
        cleanup_stale_backups(&dir.path().join("missing"));
    }
}
