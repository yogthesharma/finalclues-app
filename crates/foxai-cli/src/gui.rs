//! Launching, stopping and inspecting the FinalClues GUI process.
//!
//! The GUI is located in this order:
//!
//! 1. `$FOXAI_APP_BIN`, an explicit path for tests and development;
//! 2. the executable inside `~/Applications/FinalClues.app`, the bundle installed by
//!    the release tarball. The binary in `Contents/MacOS` is started directly
//!    (not through `open`) so the CLI keeps the child pid and `finalclues stop` and
//!    `finalclues status` keep working;
//! 3. `foxai-app` (`foxai-app.exe` on Windows) next to the `finalclues` binary, used
//!    by development builds.
//!
//! When none exists the CLI prints a clear message instead of failing
//! obscurely.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use foxai_core::paths;

/// Candidate paths for the GUI executable, most specific first.
fn app_binary_candidates(
    env_override: Option<PathBuf>,
    home: Option<&Path>,
    current_exe: Option<&Path>,
) -> Vec<PathBuf> {
    if let Some(path) = env_override {
        return vec![path];
    }

    let mut candidates = Vec::new();
    if let Some(home) = home
        && let Some(executable) =
            bundle_executable(&home.join("Applications").join("FinalClues.app"))
    {
        candidates.push(executable);
    }
    if let Some(current_exe) = current_exe {
        let mut sibling = current_exe.to_path_buf();
        sibling.set_file_name(if cfg!(windows) {
            "foxai-app.exe"
        } else {
            "foxai-app"
        });
        candidates.push(sibling);
    }
    candidates
}

/// First existing candidate, falling back to the first candidate so `launch`
/// can report the path it looked for.
fn resolve_app_binary(
    env_override: Option<PathBuf>,
    home: Option<&Path>,
    current_exe: Option<&Path>,
) -> Option<PathBuf> {
    let candidates = app_binary_candidates(env_override, home, current_exe);
    if let Some(existing) = candidates.iter().find(|path| path.is_file()) {
        return Some(existing.clone());
    }
    candidates.into_iter().next()
}

/// The GUI executable, or the path `launch` should report when it is missing.
fn app_binary() -> PathBuf {
    let env_override = env::var_os("FOXAI_APP_BIN")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let home = dirs::home_dir();
    let current_exe = env::current_exe().ok();

    resolve_app_binary(env_override, home.as_deref(), current_exe.as_deref()).unwrap_or_else(|| {
        let mut path = env::current_exe().unwrap_or_else(|_| PathBuf::from("finalclues"));
        path.set_file_name(if cfg!(windows) {
            "foxai-app.exe"
        } else {
            "foxai-app"
        });
        path
    })
}

/// The main executable inside a `FinalClues.app` bundle.
fn bundle_executable(app: &Path) -> Option<PathBuf> {
    let macos = app.join("Contents").join("MacOS");
    if let Some(name) = plist_bundle_executable(&app.join("Contents").join("Info.plist")) {
        let candidate = macos.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    // `FinalClues` is the bundle's product name; `foxai-app` is the crate
    // binary name used by development builds.
    for name in ["foxai-app", "FinalClues"] {
        let candidate = macos.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Read `CFBundleExecutable` from an XML `Info.plist` without a plist crate.
/// Returns `None` for a missing or binary plist.
fn plist_bundle_executable(plist: &Path) -> Option<String> {
    let text = fs::read_to_string(plist).ok()?;
    let after_key = text.split("<key>CFBundleExecutable</key>").nth(1)?;
    let after_open = after_key.split("<string>").nth(1)?;
    let value = after_open.split("</string>").next()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn read_pid_file() -> Result<Option<u32>> {
    let path = paths::pid_file()?;
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text.trim().parse::<u32>().ok().filter(|pid| *pid != 0)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("could not read {}", path.display())),
    }
}

/// True when a process with `pid` exists. Uses `kill -0` on Unix and
/// `tasklist` on Windows so the CLI needs no platform-specific crate.
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    #[cfg(unix)]
    {
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[cfg(windows)]
    {
        let filter = format!("PID eq {pid}");
        Command::new("tasklist")
            .args(["/FI", filter.as_str(), "/NH", "/FO", "CSV"])
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\"")))
            .unwrap_or(false)
    }

    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// The pid of the running app, removing a stale pidfile on the way.
pub fn running_pid() -> Result<Option<u32>> {
    let Some(pid) = read_pid_file()? else {
        return Ok(None);
    };
    if process_alive(pid) {
        Ok(Some(pid))
    } else {
        let pid_path = paths::pid_file()?;
        let _ = fs::remove_file(pid_path);
        Ok(None)
    }
}

fn write_pid(pid: u32) -> Result<()> {
    let path = paths::pid_file()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    fs::write(&path, format!("{pid}\n"))
        .with_context(|| format!("could not write {}", path.display()))
}

/// Launch the GUI detached from the terminal, with its output in `app.log`.
pub fn launch(settings: bool) -> Result<()> {
    if let Some(pid) = running_pid()? {
        bail!("FinalClues is already running (pid {pid}). Run `finalclues stop` first.");
    }

    let binary = app_binary();
    if !binary.is_file() {
        bail!(
            "GUI not installed yet: expected the app binary at `{}`. This build ships the CLI only; a later FinalClues release adds the app window.",
            binary.display()
        );
    }

    let log_path = paths::app_log_file()?;
    if let Some(parent) = log_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("could not open {}", log_path.display()))?;

    let mut command = Command::new(&binary);
    if settings {
        command.arg("--settings");
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log));

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        command.creation_flags(0x0000_0008 | 0x0000_0200);
    }

    let child = command
        .spawn()
        .with_context(|| format!("could not launch {}", binary.display()))?;
    write_pid(child.id())?;

    println!("Started FinalClues (pid {}).", child.id());
    println!("Logs: {}", log_path.display());
    Ok(())
}

fn terminate(pid: u32) -> Result<()> {
    #[cfg(unix)]
    {
        // SIGTERM asks the app to shut down cleanly so it can flush its log.
        Command::new("kill")
            .arg("-TERM")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("could not run kill")?;
    }

    #[cfg(windows)]
    {
        let pid_arg = pid.to_string();
        Command::new("taskkill")
            .args(["/PID", pid_arg.as_str(), "/T"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("could not run taskkill")?;
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        bail!("stopping the app is not supported on this platform");
    }

    Ok(())
}

/// Stop the running app, waiting briefly for a graceful exit.
pub fn stop() -> Result<()> {
    let Some(pid) = read_pid_file()? else {
        println!("FinalClues is not running.");
        return Ok(());
    };

    let pid_path = paths::pid_file()?;
    if !process_alive(pid) {
        let _ = fs::remove_file(&pid_path);
        println!("FinalClues is not running (removed a stale pidfile).");
        return Ok(());
    }

    terminate(pid)?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && process_alive(pid) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let _ = fs::remove_file(&pid_path);
    if process_alive(pid) {
        println!("Asked FinalClues (pid {pid}) to stop, but it is still running.");
    } else {
        println!("Stopped FinalClues (pid {pid}).");
    }
    Ok(())
}

fn print_tail(path: &Path, lines: usize) -> Result<u64> {
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    for line in &all[start..] {
        println!("{line}");
    }
    Ok(text.len() as u64)
}

/// Print the last `lines` lines of the app log, optionally following it.
pub async fn show_logs(follow: bool, lines: usize) -> Result<()> {
    let path = paths::app_log_file()?;
    let mut offset = if path.exists() {
        print_tail(&path, lines)?
    } else {
        println!(
            "No app log yet at {}. Start FinalClues with `finalclues start`.",
            path.display()
        );
        if !follow {
            return Ok(());
        }
        0
    };

    if !follow {
        return Ok(());
    }

    println!("Following {}. Press Ctrl-C to stop.", path.display());
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                let Ok(metadata) = fs::metadata(&path) else {
                    continue;
                };
                if metadata.len() < offset {
                    offset = 0;
                }
                if metadata.len() > offset {
                    let mut file = match File::open(&path) {
                        Ok(file) => file,
                        Err(_) => continue,
                    };
                    file.seek(SeekFrom::Start(offset))?;
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes)?;
                    print!("{}", String::from_utf8_lossy(&bytes));
                    std::io::stdout().flush().ok();
                    offset = metadata.len();
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key>
	<string>com.finalclues.app</string>
	<key>CFBundleExecutable</key>
	<string>FinalClues</string>
</dict>
</plist>
"#;

    fn write(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().expect("parent directory")).expect("create parent");
        fs::write(path, contents).expect("write file");
    }

    #[test]
    fn lookup_prefers_env_then_bundle_then_sibling() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        let bundle = home.join("Applications").join("FinalClues.app");
        write(&bundle.join("Contents").join("Info.plist"), PLIST);
        let bundle_executable = bundle.join("Contents").join("MacOS").join("FinalClues");
        write(&bundle_executable, "app");

        let cli = dir.path().join("bin").join("finalclues");
        write(&cli, "cli");
        let sibling = dir.path().join("bin").join("foxai-app");
        write(&sibling, "dev");

        let env_binary = dir.path().join("custom");
        write(&env_binary, "env");
        assert_eq!(
            resolve_app_binary(
                Some(env_binary.clone()),
                Some(home.as_path()),
                Some(cli.as_path())
            ),
            Some(env_binary),
            "FOXAI_APP_BIN wins"
        );

        assert_eq!(
            resolve_app_binary(None, Some(home.as_path()), Some(cli.as_path())),
            Some(bundle_executable),
            "the installed bundle wins over a sibling foxai-app"
        );

        let other_home = dir.path().join("other-home");
        fs::create_dir_all(&other_home).expect("create other home");
        assert_eq!(
            resolve_app_binary(None, Some(other_home.as_path()), Some(cli.as_path())),
            Some(sibling),
            "without a bundle the sibling foxai-app is used"
        );
    }

    #[test]
    fn env_override_is_returned_even_when_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("does-not-exist");
        assert_eq!(
            resolve_app_binary(Some(missing.clone()), None, None),
            Some(missing)
        );
    }

    #[test]
    fn bundle_without_plist_falls_back_to_known_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bundle = dir.path().join("FinalClues.app");
        let executable = bundle.join("Contents").join("MacOS").join("foxai-app");
        write(&executable, "app");
        assert_eq!(bundle_executable(&bundle), Some(executable));
    }

    #[test]
    fn bundle_without_executable_is_skipped_for_the_sibling() {
        let dir = tempfile::tempdir().expect("tempdir");
        let home = dir.path().join("home");
        fs::create_dir_all(
            home.join("Applications")
                .join("FinalClues.app")
                .join("Contents"),
        )
        .expect("empty bundle");

        let cli = dir.path().join("bin").join("finalclues");
        write(&cli, "cli");
        let sibling = dir.path().join("bin").join("foxai-app");
        write(&sibling, "dev");

        assert_eq!(
            resolve_app_binary(None, Some(home.as_path()), Some(cli.as_path())),
            Some(sibling)
        );
    }
}
