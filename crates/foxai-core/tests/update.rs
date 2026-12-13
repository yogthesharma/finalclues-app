//! Update tests. The HTTP server is a local `wiremock` instance and the
//! tarball is built in-process, so nothing touches the network.

// The install/checksum tests and their helpers are unix-only.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::Path;

use foxai_core::update::{
    self, InstallPaths, LatestManifest, PlatformArtifact, ReqwestHttp, UpdateError,
};
use semver::Version;
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Build a `.tar.gz` with `finalclues` and `FinalClues.app` at the archive root.
fn build_tarball(binary: &[u8], plist: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());

    let mut binary_header = tar::Header::new_gnu();
    binary_header.set_size(binary.len() as u64);
    binary_header.set_mode(0o755);
    binary_header.set_cksum();
    builder
        .append_data(&mut binary_header, "finalclues", binary)
        .expect("append finalclues");

    let mut plist_header = tar::Header::new_gnu();
    plist_header.set_size(plist.len() as u64);
    plist_header.set_mode(0o644);
    plist_header.set_cksum();
    builder
        .append_data(
            &mut plist_header,
            "FinalClues.app/Contents/Info.plist",
            plist.as_bytes(),
        )
        .expect("append app");

    let tar_bytes = builder.into_inner().expect("tar bytes");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar_bytes).expect("gzip");
    encoder.finish().expect("gzip finish")
}

/// Build a `.zip` with the given entries at the archive root, like the Windows
/// release artifact (`finalclues.exe`, `fclues.exe`, `foxai-app.exe`).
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

fn manifest_json(version: &str, platform: &str, url: &str, sha256: &str) -> String {
    format!(
        r#"{{"version":"{version}","released_at":"2026-01-01T00:00:00Z","platforms":{{"{platform}":{{"url":"{url}","sha256":"{sha256}"}}}}}}"#
    )
}

/// Mount `latest.json` and the archive on `server` and fetch the manifest.
async fn serve_release(
    server: &MockServer,
    version: &str,
    platform: &str,
    extension: &str,
    archive: &[u8],
    sha256: &str,
) -> LatestManifest {
    let artifact_path = format!("/releases/{version}/finalclues-{version}-{platform}.{extension}");
    let artifact_url = format!("{}{artifact_path}", server.uri());

    Mock::given(method("GET"))
        .and(path("/releases/latest.json"))
        .respond_with(ResponseTemplate::new(200).set_body_string(manifest_json(
            version,
            platform,
            &artifact_url,
            sha256,
        )))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(artifact_path))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(archive.to_vec()))
        .mount(server)
        .await;

    let http = ReqwestHttp::new();
    update::fetch_manifest(&http, &server.uri())
        .await
        .expect("manifest")
}

fn sample_paths(root: &Path) -> (InstallPaths, std::path::PathBuf) {
    let binary = root.join("bin").join("finalclues");
    fs::create_dir_all(binary.parent().expect("bin dir")).expect("create bin");
    fs::write(&binary, b"old-binary").expect("old binary");

    let app = root.join("Applications").join("FinalClues.app");
    fs::create_dir_all(app.join("Contents")).expect("create app");
    fs::write(app.join("Contents/Info.plist"), "old-plist").expect("old plist");

    (
        InstallPaths {
            binary: binary.clone(),
            app: app.clone(),
        },
        app,
    )
}

fn assert_unchanged(paths: &InstallPaths, app: &Path) {
    assert_eq!(fs::read(&paths.binary).expect("read binary"), b"old-binary");
    assert_eq!(
        fs::read_to_string(app.join("Contents/Info.plist")).expect("read plist"),
        "old-plist"
    );
    #[cfg(unix)]
    assert!(
        !paths.binary.with_file_name("fclues").exists(),
        "no short command before the update is applied"
    );
}

fn assert_installed(paths: &InstallPaths, app: &Path) {
    assert_eq!(fs::read(&paths.binary).expect("read binary"), b"new-binary");
    assert_eq!(
        fs::read_to_string(app.join("Contents/Info.plist")).expect("read plist"),
        "new-plist"
    );
    #[cfg(unix)]
    {
        let short = paths.binary.with_file_name("fclues");
        assert!(
            fs::symlink_metadata(&short)
                .expect("short command")
                .file_type()
                .is_symlink(),
            "fclues is installed as a symlink"
        );
        assert_eq!(
            fs::read(&short).expect("read through the symlink"),
            b"new-binary"
        );
    }
}

#[test]
fn up_to_date_when_manifest_is_not_newer() {
    let manifest = LatestManifest {
        version: "0.1.0".to_owned(),
        released_at: "2026-01-01T00:00:00Z".to_owned(),
        platforms: BTreeMap::new(),
    };
    let current = Version::parse("0.1.0").expect("version");
    assert!(
        update::available_update(&current, &manifest)
            .expect("check")
            .is_none()
    );
}

#[test]
fn newer_manifest_reports_the_new_version() {
    let manifest = LatestManifest {
        version: "1.2.3".to_owned(),
        released_at: "2026-01-01T00:00:00Z".to_owned(),
        platforms: BTreeMap::new(),
    };
    let current = Version::parse("0.1.0").expect("version");
    assert_eq!(
        update::available_update(&current, &manifest).expect("check"),
        Some(Version::parse("1.2.3").expect("version"))
    );
}

#[tokio::test]
async fn missing_platform_entry_is_reported() {
    let manifest = LatestManifest {
        version: "9.9.9".to_owned(),
        released_at: "2026-01-01T00:00:00Z".to_owned(),
        platforms: BTreeMap::from([(
            "some-other-platform".to_owned(),
            PlatformArtifact {
                url: "http://127.0.0.1/never".to_owned(),
                sha256: String::new(),
            },
        )]),
    };
    let work = tempdir().expect("workdir");
    let install_dir = tempdir().expect("install");
    let (paths, _) = sample_paths(install_dir.path());

    let error = update::install(
        &ReqwestHttp::new(),
        &manifest,
        "macos-arm64",
        work.path(),
        &paths,
    )
    .await
    .expect_err("must fail");
    assert!(matches!(error, UpdateError::PlatformNotFound { .. }));
}

#[cfg(unix)]
#[tokio::test]
async fn prepare_verifies_before_apply_touches_the_install() {
    let server = MockServer::start().await;
    let platform = foxai_core::platform::platform();
    let tarball = build_tarball(b"new-binary", "new-plist");
    let manifest = serve_release(
        &server,
        "9.9.9",
        platform,
        "tar.gz",
        &tarball,
        &sha256_hex(&tarball),
    )
    .await;

    let work = tempdir().expect("workdir");
    let install_dir = tempdir().expect("install");
    let (paths, app) = sample_paths(install_dir.path());

    let http = ReqwestHttp::new();
    let prepared = update::prepare(&http, &manifest, platform, work.path())
        .await
        .expect("prepare");

    assert_eq!(
        *prepared.version(),
        Version::parse("9.9.9").expect("version")
    );
    assert_unchanged(&paths, &app);

    prepared.apply(&paths).expect("apply");
    assert_installed(&paths, &app);
    prepared.cleanup();
    assert!(!work.path().exists(), "cleanup removes the work directory");
}

#[cfg(unix)]
#[tokio::test]
async fn newer_version_installs_binary_and_app() {
    let server = MockServer::start().await;
    let platform = foxai_core::platform::platform();
    let tarball = build_tarball(b"new-binary", "new-plist");
    let manifest = serve_release(
        &server,
        "9.9.9",
        platform,
        "tar.gz",
        &tarball,
        &sha256_hex(&tarball),
    )
    .await;

    let work = tempdir().expect("workdir");
    let install_dir = tempdir().expect("install");
    let (paths, app) = sample_paths(install_dir.path());

    let installed = update::install(
        &ReqwestHttp::new(),
        &manifest,
        platform,
        work.path(),
        &paths,
    )
    .await
    .expect("install");

    assert_eq!(installed, Version::parse("9.9.9").expect("version"));
    assert_installed(&paths, &app);

    // No staging or backup directories are left behind.
    let parent = paths.app.parent().expect("Applications dir");
    let leftovers: Vec<_> = fs::read_dir(parent)
        .expect("read Applications")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".FinalClues.app")
        })
        .collect();
    assert!(leftovers.is_empty(), "leftover backups: {leftovers:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn bad_checksum_aborts_without_changing_files() {
    let server = MockServer::start().await;
    let platform = foxai_core::platform::platform();
    let tarball = build_tarball(b"new-binary", "new-plist");
    let manifest = serve_release(
        &server,
        "9.9.9",
        platform,
        "tar.gz",
        &tarball,
        &"0".repeat(64),
    )
    .await;

    let work = tempdir().expect("workdir");
    let install_dir = tempdir().expect("install");
    let (paths, app) = sample_paths(install_dir.path());

    let error = update::install(
        &ReqwestHttp::new(),
        &manifest,
        platform,
        work.path(),
        &paths,
    )
    .await
    .expect_err("must fail");

    assert!(matches!(error, UpdateError::ChecksumMismatch { .. }));
    assert_unchanged(&paths, &app);
}

/// The Windows zip payload extracts on any platform (the archive type follows
/// the artifact URL, not the host).
#[tokio::test]
async fn prepare_extracts_the_windows_zip_on_any_platform() {
    let server = MockServer::start().await;
    let zip = build_zip(&[
        ("finalclues.exe", b"new-cli"),
        ("fclues.exe", b"new-short"),
        ("foxai-app.exe", b"new-app"),
    ]);
    let manifest = serve_release(
        &server,
        "9.9.9",
        "windows-x64",
        "zip",
        &zip,
        &sha256_hex(&zip),
    )
    .await;

    let work = tempdir().expect("workdir");
    let prepared = update::prepare(&ReqwestHttp::new(), &manifest, "windows-x64", work.path())
        .await
        .expect("prepare");
    assert_eq!(
        *prepared.version(),
        Version::parse("9.9.9").expect("version")
    );
    prepared.cleanup();
}

/// The Windows replacement flow runs on any OS: all three executables are
/// replaced even when the CLI was invoked as `fclues.exe`.
#[tokio::test]
async fn windows_update_installs_every_executable_from_the_zip() {
    let server = MockServer::start().await;
    let zip = build_zip(&[
        ("finalclues.exe", b"new-cli"),
        ("fclues.exe", b"new-short"),
        ("foxai-app.exe", b"new-app"),
    ]);
    let manifest = serve_release(
        &server,
        "9.9.9",
        "windows-x64",
        "zip",
        &zip,
        &sha256_hex(&zip),
    )
    .await;

    let work = tempdir().expect("workdir");
    let install = tempdir().expect("install");
    let bin = install.path().join("bin");
    fs::create_dir_all(&bin).expect("bin dir");
    fs::write(bin.join("finalclues.exe"), b"old-cli").expect("old cli");
    fs::write(bin.join("fclues.exe"), b"old-short").expect("old short");
    fs::write(bin.join("foxai-app.exe"), b"old-app").expect("old app");

    // Invoked through `fclues.exe`, so `binary` is the short command.
    let paths = InstallPaths {
        binary: bin.join("fclues.exe"),
        app: bin.join("foxai-app.exe"),
    };
    update::install(
        &ReqwestHttp::new(),
        &manifest,
        "windows-x64",
        work.path(),
        &paths,
    )
    .await
    .expect("install");

    assert_eq!(
        fs::read(bin.join("finalclues.exe")).expect("read cli"),
        b"new-cli"
    );
    assert_eq!(
        fs::read(bin.join("fclues.exe")).expect("read short"),
        b"new-short"
    );
    assert_eq!(
        fs::read(bin.join("foxai-app.exe")).expect("read app"),
        b"new-app"
    );

    let leftovers: Vec<_> = fs::read_dir(&bin)
        .expect("read bin")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".old-") || name.contains(".new-"))
        .collect();
    assert!(leftovers.is_empty(), "leftover backups: {leftovers:?}");
}
