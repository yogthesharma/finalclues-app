use std::path::PathBuf;

use assert_cmd::Command;
use foxai_core::platform;
use predicates::prelude::*;
use tempfile::TempDir;

struct TestEnv {
    _dir: TempDir,
    config_dir: PathBuf,
    data_dir: PathBuf,
}

impl TestEnv {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_dir = dir.path().join("config");
        let data_dir = dir.path().join("data");
        Self {
            _dir: dir,
            config_dir,
            data_dir,
        }
    }

    fn finalclues(&self) -> Command {
        self.binary("finalclues")
    }

    fn fclues(&self) -> Command {
        self.binary("fclues")
    }

    fn binary(&self, name: &str) -> Command {
        let mut command = Command::cargo_bin(name).expect("cli binary");
        command
            .env("FOXAI_CONFIG_DIR", &self.config_dir)
            .env("FOXAI_DATA_DIR", &self.data_dir)
            .env("FOXAI_DISABLE_KEYCHAIN", "1");
        command
    }

    fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }
}

#[test]
fn version_prints_client_version_and_platform() {
    let env = TestEnv::new();
    env.finalclues()
        .arg("version")
        .assert()
        .success()
        .stdout(predicate::str::contains(env!("CARGO_PKG_VERSION")))
        .stdout(predicate::str::contains(format!(
            "({})",
            platform::platform()
        )))
        .stdout(predicate::str::contains("fox-app/"));
}

#[test]
fn config_set_get_list_and_path_round_trip() {
    let env = TestEnv::new();

    env.finalclues()
        .args(["config", "set", "voice.capture_mic", "false"])
        .assert()
        .success()
        .stdout(predicate::str::contains("voice.capture_mic = false"));

    env.finalclues()
        .args(["config", "get", "voice.capture_mic"])
        .assert()
        .success()
        .stdout("false\n");

    env.finalclues()
        .args(["config", "get", "voice.programming_language"])
        .assert()
        .success()
        .stdout("python\n");

    env.finalclues()
        .args(["config", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "voice.programming_language = python",
        ))
        .stdout(predicate::str::contains(
            "shortcuts.toggle_overlay = CmdOrCtrl+Shift+Space",
        ));

    let path = env.config_file();
    env.finalclues()
        .args(["config", "path"])
        .assert()
        .success()
        .stdout(predicate::str::contains(path.to_string_lossy().to_string()));

    let text = std::fs::read_to_string(&path).expect("config written");
    assert!(text.contains("# FinalClues configuration."));
    assert!(text.contains("capture_mic = false"));
}

#[test]
fn config_set_rejects_unknown_keys_with_a_helpful_message() {
    let env = TestEnv::new();
    env.finalclues()
        .args(["config", "set", "voice.nope", "true"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown config key `voice.nope`"))
        .stderr(predicate::str::contains("voice.capture_mic"))
        .stderr(predicate::str::contains("shortcuts.dictation"));
}

#[test]
fn config_set_rejects_wrong_types() {
    let env = TestEnv::new();
    env.finalclues()
        .args(["config", "set", "voice.capture_mic", "sometimes"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("expected a boolean"));
}

#[test]
fn status_reports_not_running_and_not_logged_in() {
    let env = TestEnv::new();
    env.finalclues()
        .arg("status")
        .assert()
        .success()
        .stdout(predicate::str::contains("status: not running"))
        .stdout(predicate::str::contains("account: not logged in"))
        .stdout(predicate::str::contains("config: "))
        .stdout(predicate::str::contains(
            env.config_file().to_string_lossy().to_string(),
        ))
        .stdout(predicate::str::contains(
            "next: run `finalclues login` to sign in",
        ));

    assert!(!env.data_dir.join("finalclues.pid").exists());
}

#[test]
fn fclues_uses_its_short_name_in_help_and_version() {
    let env = TestEnv::new();
    env.fclues()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("fclues"))
        .stdout(predicate::str::contains("restart"))
        .stdout(predicate::str::contains("screenshot"));

    env.fclues()
        .arg("version")
        .assert()
        .success()
        .stdout(predicate::str::starts_with("fclues "));
}

#[test]
fn control_commands_explain_that_the_app_is_not_running() {
    let env = TestEnv::new();
    for action in ["show", "hide", "listen", "pause", "clear", "screenshot"] {
        env.fclues()
            .arg(action)
            .assert()
            .failure()
            .stderr(predicate::str::contains("FinalClues is not running"))
            .stderr(predicate::str::contains("`fclues start`"));
    }
}

#[test]
fn logout_when_signed_out_says_so() {
    let env = TestEnv::new();
    env.finalclues()
        .arg("logout")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "You are not signed in; nothing to log out.",
        ));
}

#[test]
fn buy_without_a_site_url_explains_how_to_set_it() {
    let env = TestEnv::new();
    // The default now points at the production site, so blank it out to reach
    // the "not configured" path.
    env.finalclues()
        .args(["config", "set", "account.site_url", ""])
        .assert()
        .success();
    env.finalclues()
        .arg("buy")
        .assert()
        .success()
        .stdout(predicate::str::contains("No website URL is configured"))
        .stdout(predicate::str::contains("account.site_url"));
}

#[test]
fn config_site_url_round_trips() {
    let env = TestEnv::new();
    env.finalclues()
        .args(["config", "set", "account.site_url", "https://fox.example"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "account.site_url = https://fox.example",
        ));
    env.finalclues()
        .args(["config", "get", "account.site_url"])
        .assert()
        .success()
        .stdout("https://fox.example\n");
}
