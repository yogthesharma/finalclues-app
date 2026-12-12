use std::fs;

use foxai_core::config::{Config, ConfigFile};
use tempfile::tempdir;

#[test]
fn missing_file_loads_documented_defaults() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");

    let file = ConfigFile::load(&path).expect("load defaults");
    let config = file.config().expect("config");

    assert_eq!(config, Config::default());
    assert_eq!(config.account.api_base_url, "https://api.finalclues.com");
    assert_eq!(config.account.realtime_url, "wss://rt.finalclues.com/ws");
    assert_eq!(config.account.download_url, "https://dl.finalclues.com");
    assert_eq!(config.account.site_url, "https://finalclues.com");
    assert_eq!(config.voice.programming_language, "python");
    assert!(config.voice.capture_mic);
    assert_eq!(config.meeting.folder_mode, "assist");
    assert_eq!(config.meeting.quick_mode, "assist");
    assert_eq!(config.voice.spoken_language, "en");
    assert_eq!(config.ui.opacity, 0.95);
    assert_eq!(
        config.shortcuts.get("toggle_overlay").map(String::as_str),
        Some("CmdOrCtrl+Shift+Space")
    );
    assert!(!path.exists(), "loading alone must not create the file");
}

#[test]
fn save_preserves_comments_unknown_keys_and_unrelated_values() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(
        &path,
        r#"# my important comment
[voice]
capture_mic = false # inline comment
programming_language = "python"

[future]
enabled = true
name = "newer version"
"#,
    )
    .expect("write fixture");

    let mut file = ConfigFile::load(&path).expect("load");
    file.set("voice.programming_language", "rust")
        .expect("set known key");
    file.save().expect("save");

    let text = fs::read_to_string(&path).expect("read back");
    assert!(text.contains("# my important comment"));
    assert!(text.contains("# inline comment"));
    assert!(text.contains("[future]"));
    assert!(text.contains("enabled = true"));
    assert!(text.contains("name = \"newer version\""));
    assert!(text.contains("programming_language = \"rust\""));

    let file = ConfigFile::load(&path).expect("reload");
    let config = file.config().expect("config");
    assert_eq!(config.voice.programming_language, "rust");
    assert!(!config.voice.capture_mic);
    assert_eq!(
        config.shortcuts.get("screenshot").map(String::as_str),
        Some("Ctrl+Alt+S"),
        "shortcut defaults survive a partial table"
    );
}

#[test]
fn entries_include_defaults_and_preserved_unknown_keys() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(&path, "[future]\nenabled = true\n").expect("write");

    let file = ConfigFile::load(&path).expect("load");
    let entries = file.entries().expect("entries");

    assert!(entries.contains(&("future.enabled".to_owned(), "true".to_owned())));
    assert!(entries.contains(&("voice.capture_mic".to_owned(), "true".to_owned())));
    assert!(entries.contains(&("shortcuts.dictation".to_owned(), "Ctrl+Alt+M".to_owned())));
}

#[test]
fn set_rejects_unknown_keys_and_bad_types() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let mut file = ConfigFile::load(&path).expect("load");

    let error = file
        .set("voice.not_a_real_key", "true")
        .expect_err("unknown key");
    let message = error.to_string();
    assert!(message.contains("unknown config key `voice.not_a_real_key`"));
    assert!(message.contains("voice.capture_mic"));
    assert!(message.contains("notice.accepted_version"));

    let error = file
        .set("voice.capture_mic", "sometimes")
        .expect_err("bad bool");
    assert!(error.to_string().contains("expected a boolean"));

    let error = file
        .set("notice.accepted_version", "latest")
        .expect_err("bad int");
    assert!(error.to_string().contains("expected an integer"));

    let error = file.set("ui.opacity", "2.0").expect_err("bad range");
    assert!(error.to_string().contains("between 0.0 and 1.0"));
}

#[test]
fn set_then_get_supports_lists_and_shortcuts() {
    let dir = tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    let mut file = ConfigFile::load(&path).expect("load");

    file.set("voice.stt_keyterms", "Kubernetes, Tauri")
        .expect("set list");
    assert_eq!(
        file.get("voice.stt_keyterms").expect("get list"),
        "Kubernetes, Tauri"
    );

    file.set("shortcuts.dictation", "Alt+D")
        .expect("set shortcut");
    assert_eq!(file.get("shortcuts.dictation").expect("get"), "Alt+D");

    file.set_bool("voice.capture_mic", false).expect("set bool");
    file.set_int("notice.accepted_version", 3).expect("set int");
    file.save().expect("save");

    let reloaded = ConfigFile::load(&path).expect("reload");
    let config = reloaded.config().expect("config");
    assert!(!config.voice.capture_mic);
    assert_eq!(config.notice.accepted_version, 3);
    assert_eq!(config.voice.stt_keyterms, ["Kubernetes", "Tauri"]);
}
