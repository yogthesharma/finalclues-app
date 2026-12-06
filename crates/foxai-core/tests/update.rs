//! Update tests. The HTTP server is a local `wiremock` instance and the
//! tarball is built in-process, so nothing touches the network.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write;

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

/// Build a `.tar.gz` with `foxai` and `FoxAI.app` at the archive root.
fn build_tarball(binary: &[u8], plist: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());

    let mut binary_header = tar::Header::new_gnu();
    binary_header.set_size(binary.len() as u64);
    binary_header.set_mode(0o755);
    binary_header.set_cksum();
    builder
        .append_data(&mut binary_header, "foxai", binary)
        .expect("append foxai");

    let mut plist_header = tar::Header::new_gnu();
    plist_header.set_size(plist.len() as u64);
    plist_header.set_mode(0o644);
    plist_header.set_cksum();
    builder
        .append_data(
            &mut plist_header,
            "FoxAI.app/Contents/Info.plist",
            plist.as_bytes(),
        )
        .expect("append app");

    let tar_bytes = builder.into_inner().expect("tar bytes");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&tar_bytes).expect("gzip");
    encoder.finish().expect("gzip finish")
}

fn manifest_json(version: &str, platform: &str, url: &str, sha256: &str) -> String {
    format!(
        r#"{{"version":"{version}","released_at":"2026-01-01T00:00:00Z","platforms":{{"{platform}":{{"url":"{url}","sha256":"{sha256}"}}}}}}"#
    )
}

fn sample_paths(root: &std::path::Path) -> (InstallPaths, std::path::PathBuf) {
    let binary = root.join("bin").join("foxai");
    fs::create_dir_all(binary.parent().expect("bin dir")).expect("create bin");
    fs::write(&binary, b"old-binary").expect("old binary");

    let app = root.join("Applications").join("FoxAI.app");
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
async fn newer_version_installs_binary_and_app() {
    let server = MockServer::start().await;
    let platform = foxai_core::platform::platform();
    let tarball = build_tarball(b"new-binary", "new-plist");
    let sha = sha256_hex(&tarball);
    let artifact_path = format!("/releases/9.9.9/foxai-9.9.9-{platform}.tar.gz");
    let artifact_url = format!("{}{artifact_path}", server.uri());

    Mock::given(method("GET"))
        .and(path("/releases/latest.json"))
        .respond_with(ResponseTemplate::new(200).set_body_string(manifest_json(
            "9.9.9",
            platform,
            &artifact_url,
            &sha,
        )))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(artifact_path))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(tarball.clone()))
        .mount(&server)
        .await;

    let work = tempdir().expect("workdir");
    let install_dir = tempdir().expect("install");
    let (paths, app) = sample_paths(install_dir.path());

    let http = ReqwestHttp::new();
    let manifest = update::fetch_manifest(&http, &server.uri())
        .await
        .expect("manifest");
    let installed = update::install(&http, &manifest, platform, work.path(), &paths)
        .await
        .expect("install");

    assert_eq!(installed, Version::parse("9.9.9").expect("version"));
    assert_eq!(fs::read(&paths.binary).expect("read binary"), b"new-binary");
    assert_eq!(
        fs::read_to_string(app.join("Contents/Info.plist")).expect("read plist"),
        "new-plist"
    );

    // No staging or backup directories are left behind.
    let parent = paths.app.parent().expect("Applications dir");
    let leftovers: Vec<_> = fs::read_dir(parent)
        .expect("read Applications")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".FoxAI.app")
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
    let artifact_path = format!("/releases/9.9.9/foxai-9.9.9-{platform}.tar.gz");
    let artifact_url = format!("{}{artifact_path}", server.uri());

    Mock::given(method("GET"))
        .and(path("/releases/latest.json"))
        .respond_with(ResponseTemplate::new(200).set_body_string(manifest_json(
            "9.9.9",
            platform,
            &artifact_url,
            &"0".repeat(64),
        )))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(artifact_path))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(tarball.clone()))
        .mount(&server)
        .await;

    let work = tempdir().expect("workdir");
    let install_dir = tempdir().expect("install");
    let (paths, app) = sample_paths(install_dir.path());

    let http = ReqwestHttp::new();
    let manifest = update::fetch_manifest(&http, &server.uri())
        .await
        .expect("manifest");
    let error = update::install(&http, &manifest, platform, work.path(), &paths)
        .await
        .expect_err("must fail");

    assert!(matches!(error, UpdateError::ChecksumMismatch { .. }));
    assert_eq!(fs::read(&paths.binary).expect("read binary"), b"old-binary");
    assert_eq!(
        fs::read_to_string(app.join("Contents/Info.plist")).expect("read plist"),
        "old-plist"
    );
}
