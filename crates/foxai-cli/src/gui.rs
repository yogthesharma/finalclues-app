//! Launching, stopping and inspecting the FinalClues GUI process.
//!
//! The GUI is located in this order:
//!
//! 1. `$FOXAI_APP_BIN`, an explicit path for tests and development;
//! 2. the executable inside `~/Applications/FinalClues.app`, the bundle installed by
//!    the release tarball. The binary in `Contents/MacOS` is started directly
//!    (not through `open`) so the CLI keeps the child pid and `finalclues stop` and
//!    `finalclues status` keep working;
//! 3. `foxai-app` (`foxai-app.exe` on Windows) next to the `fclues` binary, used
//!    by development builds.
//!
//! When none exists the CLI prints a clear message instead of failing
//! obscurely.
//!
//! The app is started detached so it keeps running after the terminal that ran
//! `start` goes away, until the user runs `stop`, quits from the tray or uses
//! the quit shortcut. On Unix the child calls `setsid` between fork and exec, so
//! it leaves the terminal's session and process group and a closing terminal
//! (or an editor that kills its process tree) can neither `SIGHUP` nor kill it.
//! On Windows it is created with `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`.
//! The child is always `exec`'ed directly by the CLI (never `open` or
//! launchd), which on macOS keeps permission prompts attributed to the terminal
//! app the user started FinalClues from.
//!
//! The pidfile stores the pid and the executable path of the app. A pid that has
//! been reused by an unrelated process therefore neither counts as "running" nor
//! gets killed. Starting is serialised with a lock file so two concurrent
//! `fclues start` calls cannot spawn two instances.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use foxai_core::paths;

use crate::invoked_name;

/// How long a fresh app process must stay alive before it counts as started.
const STARTUP_GRACE: Duration = Duration::from_millis(900);
/// How long the second process may take to hand an action to the running app.
const ACTION_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `stop` waits after SIGTERM before escalating.
const STOP_GRACE: Duration = Duration::from_secs(5);
/// How long `stop` waits after SIGKILL before giving up.
const FORCE_STOP_GRACE: Duration = Duration::from_secs(2);
/// How long a concurrent `start` waits for the other launch to finish.
const LOCK_WAIT: Duration = Duration::from_secs(2);
/// A lock file older than this is stale even if its process cannot be checked.
const LOCK_STALE_AFTER: Duration = Duration::from_secs(30);

/// What the first instance should open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchRequest {
    /// The full app with the overlay.
    Start,
    /// The full app with the settings window on top.
    Settings,
}

impl LaunchRequest {
    /// Arguments for the app. Settings goes through `--action` so the first
    /// instance is a normal, fully working app with the settings window shown
    /// (a settings-only instance would not have the overlay `start` needs).
    fn app_args(self) -> &'static [&'static str] {
        match self {
            Self::Start => &[],
            Self::Settings => &["--action", "settings"],
        }
    }

    /// The action to ask an already running app for.
    fn action(self) -> &'static str {
        match self {
            Self::Start => "show",
            Self::Settings => "settings",
        }
    }
}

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

/// The pidfile contents: the process id plus the executable that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PidRecord {
    pid: u32,
    /// Executable path written by the launcher (a bare file name on Windows,
    /// where the process listing does not expose paths). `None` for a legacy
    /// pidfile that only contains a pid.
    marker: Option<String>,
}

fn parse_pid_record(text: &str) -> Option<PidRecord> {
    let mut lines = text.lines();
    let pid = lines
        .next()?
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|pid| *pid != 0)?;
    let marker = lines
        .next()
        .map(str::trim)
        .filter(|marker| !marker.is_empty())
        .map(str::to_owned);
    Some(PidRecord { pid, marker })
}

fn format_pid_record(pid: u32, marker: &str) -> String {
    format!("{pid}\n{marker}\n")
}

fn read_pid_record(path: &Path) -> Result<Option<PidRecord>> {
    match fs::read_to_string(path) {
        Ok(text) => match parse_pid_record(&text) {
            Some(record) => Ok(Some(record)),
            None => {
                // An unreadable pidfile is stale, never a reason to kill a pid.
                let _ = fs::remove_file(path);
                Ok(None)
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("could not read {}", path.display())),
    }
}

/// The executable name of a live process, if it exists.
fn process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }

    #[cfg(unix)]
    {
        let output = Command::new("ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (!name.is_empty()).then_some(name)
    }

    #[cfg(windows)]
    {
        let filter = format!("PID eq {pid}");
        let output = Command::new("tasklist")
            .args(["/FI", filter.as_str(), "/NH", "/FO", "CSV"])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut columns = line.split(',');
            let image = columns.next()?.trim().trim_matches('"');
            let found = columns.next()?.trim().trim_matches('"');
            if found == pid.to_string() && !image.is_empty() {
                return Some(image.to_owned());
            }
        }
        None
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        None
    }
}

/// True when the recorded pid still belongs to the expected executable.
fn process_matches(record: &PidRecord, actual: Option<&str>) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    match &record.marker {
        Some(marker) if marker.contains('/') || marker.contains('\\') => {
            paths_match(actual, marker)
        }
        Some(marker) => names_match(actual, marker),
        // Legacy pidfile: only accept an app process, never the CLI that may
        // now have inherited the same pid.
        None => is_app_process_name(actual),
    }
}

fn paths_match(actual: &str, expected: &str) -> bool {
    if actual == expected {
        return true;
    }
    match (fs::canonicalize(actual), fs::canonicalize(expected)) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => false,
    }
}

fn names_match(actual: &str, expected: &str) -> bool {
    let actual = file_name_lower(actual);
    let expected = file_name_lower(expected);
    actual == expected || strip_exe(&actual) == strip_exe(&expected)
}

fn file_name_lower(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
        .to_ascii_lowercase()
}

fn strip_exe(name: &str) -> &str {
    name.strip_suffix(".exe").unwrap_or(name)
}

fn is_app_process_name(name: &str) -> bool {
    // On macOS `ps -o comm=` gives the executable path, so a real bundle can be
    // told apart from the same-named `finalclues` CLI. Elsewhere only the
    // development binary is unambiguous.
    let lower = name.replace('\\', "/").to_ascii_lowercase();
    if lower.contains(".app/contents/macos/") {
        return true;
    }
    strip_exe(&file_name_lower(name)) == "foxai-app"
}

fn record_alive(record: &PidRecord) -> bool {
    process_matches(record, process_name(record.pid).as_deref())
}

/// True when a process with `pid` exists. Kept for simple liveness checks; the
/// identity check above is what `status`/`stop` use.
pub fn process_alive(pid: u32) -> bool {
    process_name(pid).is_some()
}

/// The running app record, removing a stale pidfile on the way.
fn running_record() -> Result<Option<PidRecord>> {
    let path = paths::pid_file()?;
    match read_pid_record(&path)? {
        Some(record) if record_alive(&record) => Ok(Some(record)),
        Some(_) => {
            let _ = fs::remove_file(path);
            Ok(None)
        }
        None => Ok(None),
    }
}

/// The pid of the running app, removing a stale or reused pidfile on the way.
pub fn running_pid() -> Result<Option<u32>> {
    Ok(running_record()?.map(|record| record.pid))
}

fn write_pid(pid: u32, marker: &str) -> Result<()> {
    let path = paths::pid_file()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }
    fs::write(&path, format_pid_record(pid, marker))
        .with_context(|| format!("could not write {}", path.display()))
}

/// Serialises concurrent launches without an extra crate.
struct LaunchLock {
    path: PathBuf,
}

impl LaunchLock {
    fn acquire(path: PathBuf) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    if lock_is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        bail!(
                            "another `{} start` is already in progress; wait a moment and try again.",
                            invoked_name()
                        );
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("could not create {}", path.display()));
                }
            }
        }
    }
}

impl Drop for LaunchLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_is_stale(path: &Path) -> bool {
    match fs::read_to_string(path) {
        Ok(text) => match parse_pid_record(&text) {
            // The lock belongs to a CLI process, not to the app, so only the
            // pid is meaningful here.
            Some(record) => !process_alive(record.pid),
            None => fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .map(|age| age > LOCK_STALE_AFTER)
                .unwrap_or(true),
        },
        // The file vanished between create_new and read; retry.
        Err(_) => true,
    }
}

/// Launch the GUI detached from the terminal, with its output in `app.log`.
///
/// On Unix the child starts a new session (`setsid`) so closing the terminal
/// that ran `start` cannot `SIGHUP` or kill it; on Windows it gets
/// `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`. The child is still spawned
/// directly, never through `open` or launchd.
///
/// Waits briefly after spawning and reports the last log lines when the app
/// exits immediately (a missing display, a crash, or an already running
/// instance that the pidfile did not know about).
pub fn launch(request: LaunchRequest) -> Result<()> {
    let lock_path = paths::data_dir()?.join("finalclues.launch.lock");
    let _lock = LaunchLock::acquire(lock_path)?;

    if let Some(pid) = running_pid()? {
        // A concurrent `start` lost the race with another launch. Treat that
        // as success and forward the request to the instance that won.
        match send_action(request.action()) {
            Ok(()) => println!(
                "FinalClues is already running (pid {pid}); sent `{}`.",
                request.action()
            ),
            Err(err) => println!(
                "FinalClues is already running (pid {pid}), but the `{}` request failed: {err:#}",
                request.action()
            ),
        }
        return Ok(());
    }

    let binary = app_binary();
    if !binary.is_file() {
        bail!(
            "FinalClues app is not installed yet: expected the app binary at `{}`. This build ships the CLI only; a later FinalClues release adds the app window.",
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
    command.args(request.app_args());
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

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Run `setsid` in the child between fork and exec so the app leads its
        // own session and process group. The child stays `exec`'ed directly by
        // this process (no `open`/launchd), which on macOS keeps permission
        // prompts attributed to the terminal app the user ran `start` from.
        // SAFETY: `setsid` is async-signal-safe and only affects the calling
        // child; the closure runs after fork and before exec.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    let mut child = command
        .spawn()
        .with_context(|| format!("could not launch {}", binary.display()))?;

    if let Some(status) = wait_for_startup(&mut child)? {
        // The single-instance plugin exits 0 after forwarding its arguments to
        // an app that the pidfile did not know about.
        if status.success() {
            println!(
                "FinalClues was already running; passed the `{}` request to it.",
                request.action()
            );
            return Ok(());
        }
        let tail = last_log_lines(&log_path, 12);
        if tail.is_empty() {
            bail!(
                "FinalClues exited immediately ({status}) and wrote nothing to {}. Run `{} logs` after trying again.",
                log_path.display(),
                invoked_name()
            );
        }
        bail!("FinalClues exited immediately ({status}). Last log lines:\n{tail}");
    }

    // Unix process listings show the executed path, so storing it tells a real
    // app process apart from a CLI process that later reuses the pid.
    let marker = if cfg!(windows) {
        binary
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("foxai-app")
            .to_owned()
    } else {
        binary.to_string_lossy().into_owned()
    };
    write_pid(child.id(), &marker)?;
    wait_for_control_channel(&binary);

    println!("Started FinalClues (pid {}).", child.id());
    println!("Logs: {}", log_path.display());
    Ok(())
}

/// Wait until the app accepts commands, so `start` followed at once by another
/// command cannot race it (the second launch would become a second app).
fn wait_for_control_channel(binary: &Path) {
    #[cfg(unix)]
    if binary.file_name().is_some_and(|name| name != "sleep") {
        let socket = Path::new("/tmp/com_finalclues_app_si.sock");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && std::os::unix::net::UnixStream::connect(socket).is_err()
        {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(not(unix))]
    let _ = binary;
}

fn wait_for_startup(child: &mut Child) -> Result<Option<std::process::ExitStatus>> {
    let deadline = Instant::now() + STARTUP_GRACE;
    loop {
        if let Some(status) = child.try_wait().context("could not check the new app")? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn last_log_lines(path: &Path, lines: usize) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..]
        .iter()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Ask the running app to perform `action` through its single-instance handler.
///
/// The app accepts `--action <show|hide|listen|pause|clear|screenshot|settings>`;
/// the second process exits as soon as the running instance has handled it.
pub fn send_action(action: &str) -> Result<()> {
    let binary = app_binary();
    if !binary.is_file() {
        bail!(
            "FinalClues app is not installed yet: expected the app binary at `{}`.",
            binary.display()
        );
    }

    let mut child = Command::new(&binary)
        .arg("--action")
        .arg(action)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("could not launch {}", binary.display()))?;

    let deadline = Instant::now() + ACTION_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().context("could not check the app")? {
            if status.success() {
                return Ok(());
            }
            bail!(
                "the running FinalClues rejected `{action}` ({status}); update the app and try again"
            );
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("FinalClues did not answer the `{action}` request in time");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn terminate(pid: u32, force: bool) -> Result<()> {
    #[cfg(unix)]
    {
        // SIGTERM asks the app to shut down cleanly so it can flush its log;
        // SIGKILL is the escalation when it ignores the request.
        Command::new("kill")
            .arg(if force { "-KILL" } else { "-TERM" })
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("could not run kill")?;
    }

    #[cfg(windows)]
    {
        let pid_arg = pid.to_string();
        let mut command = Command::new("taskkill");
        command.args(["/PID", pid_arg.as_str(), "/T"]);
        if force {
            command.arg("/F");
        }
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("could not run taskkill")?;
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (pid, force);
        bail!("stopping the app is not supported on this platform");
    }

    Ok(())
}

/// Stop the running app, escalating from SIGTERM to SIGKILL when it does not
/// quit within [`STOP_GRACE`].
pub fn stop() -> Result<()> {
    let Some(record) = running_record()? else {
        println!("FinalClues is not running.");
        return Ok(());
    };

    terminate(record.pid, false)?;
    wait_until_gone(&record, STOP_GRACE);

    if record_alive(&record) {
        println!(
            "FinalClues (pid {}) ignored the stop request; forcing it to quit.",
            record.pid
        );
        terminate(record.pid, true)?;
        wait_until_gone(&record, FORCE_STOP_GRACE);
    }

    if record_alive(&record) {
        bail!(
            "FinalClues (pid {}) could not be stopped; quit it from the tray menu or Activity Monitor.",
            record.pid
        );
    }

    let pid_path = paths::pid_file()?;
    let _ = fs::remove_file(pid_path);
    println!("Stopped FinalClues (pid {}).", record.pid);
    Ok(())
}

fn wait_until_gone(record: &PidRecord, grace: Duration) {
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline && record_alive(record) {
        std::thread::sleep(Duration::from_millis(100));
    }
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
            "No app log yet at {}. Start FinalClues with `{} start`.",
            path.display(),
            invoked_name()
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
        let sibling = dir.path().join("bin").join(SIBLING_NAME);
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

    /// The sibling GUI executable name `app_binary_candidates` looks for.
    const SIBLING_NAME: &str = if cfg!(windows) {
        "foxai-app.exe"
    } else {
        "foxai-app"
    };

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
        let sibling = dir.path().join("bin").join(SIBLING_NAME);
        write(&sibling, "dev");

        assert_eq!(
            resolve_app_binary(None, Some(home.as_path()), Some(cli.as_path())),
            Some(sibling)
        );
    }

    #[test]
    fn pid_record_round_trips_and_rejects_junk() {
        let record = parse_pid_record("1234\nfoxai-app\n").expect("record");
        assert_eq!(
            record,
            PidRecord {
                pid: 1234,
                marker: Some("foxai-app".to_owned())
            }
        );
        assert_eq!(format_pid_record(1234, "foxai-app"), "1234\nfoxai-app\n");

        let legacy = parse_pid_record("99\n").expect("legacy record");
        assert_eq!(legacy.marker, None);
        assert!(parse_pid_record("not a pid\n").is_none());
        assert!(parse_pid_record("0\n").is_none());
        assert!(parse_pid_record("").is_none());
    }

    #[test]
    fn a_reused_pid_does_not_match_an_unrelated_process() {
        let record = PidRecord {
            pid: 42,
            marker: Some("foxai-app".to_owned()),
        };
        assert!(process_matches(
            &record,
            Some("/Applications/FinalClues.app/Contents/MacOS/foxai-app")
        ));
        assert!(process_matches(&record, Some("foxai-app.exe")));
        assert!(!process_matches(&record, Some("/usr/bin/python3")));
        assert!(!process_matches(&record, Some("/usr/bin/finalclues")));
        assert!(!process_matches(&record, None));
    }

    #[test]
    fn the_bundle_executable_name_is_accepted() {
        let record = PidRecord {
            pid: 7,
            marker: Some("FinalClues".to_owned()),
        };
        assert!(process_matches(
            &record,
            Some("/Users/me/Applications/FinalClues.app/Contents/MacOS/FinalClues")
        ));
    }

    #[test]
    fn a_stored_path_does_not_match_the_cli_that_reused_the_pid() {
        let bundle = "/Applications/FinalClues.app/Contents/MacOS/FinalClues";
        let record = PidRecord {
            pid: 42,
            marker: Some(bundle.to_owned()),
        };
        assert!(process_matches(&record, Some(bundle)));
        assert!(!process_matches(&record, Some("/usr/local/bin/finalclues")));
        assert!(!process_matches(&record, Some("/usr/local/bin/fclues")));
        assert!(!process_matches(&record, Some("FinalClues")));
    }

    #[test]
    fn legacy_pidfiles_only_accept_app_processes() {
        let record = PidRecord {
            pid: 7,
            marker: None,
        };
        assert!(process_matches(&record, Some("foxai-app")));
        assert!(process_matches(
            &record,
            Some("/Applications/FinalClues.app/Contents/MacOS/FinalClues")
        ));
        assert!(!process_matches(&record, Some("finalclues")));
        assert!(!process_matches(&record, Some("fclues")));
        assert!(!process_matches(&record, Some("shortcutd")));
        assert!(!process_matches(&record, None));
    }

    #[test]
    fn a_missing_lock_file_is_stale() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(lock_is_stale(&dir.path().join("missing.lock")));
    }

    #[test]
    fn a_lock_held_by_a_live_cli_is_not_stale() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lock = dir.path().join("finalclues.launch.lock");
        fs::write(&lock, format!("{}\n", std::process::id())).expect("lock file");
        assert!(!lock_is_stale(&lock));
    }

    #[test]
    fn settings_launches_a_full_app_through_an_action() {
        assert!(LaunchRequest::Start.app_args().is_empty());
        assert_eq!(LaunchRequest::Start.action(), "show");
        assert_eq!(
            LaunchRequest::Settings.app_args(),
            &["--action", "settings"]
        );
        assert_eq!(LaunchRequest::Settings.action(), "settings");
    }
}
