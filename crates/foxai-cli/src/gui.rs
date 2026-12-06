//! Launching, stopping and inspecting the Fox AI GUI process.
//!
//! The GUI binary is `foxai-app`, shipped next to the `foxai` binary. Until
//! that binary exists (a later job), the CLI prints a clear message instead of
//! failing obscurely.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use foxai_core::paths;

/// Name of the GUI binary next to the CLI.
fn app_binary() -> PathBuf {
    if let Some(path) = env::var_os("FOXAI_APP_BIN").filter(|path| !path.is_empty()) {
        return PathBuf::from(path);
    }

    let mut path = env::current_exe().unwrap_or_else(|_| PathBuf::from("foxai"));
    path.set_file_name(if cfg!(windows) {
        "foxai-app.exe"
    } else {
        "foxai-app"
    });
    path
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
        bail!("Fox AI is already running (pid {pid}). Run `foxai stop` first.");
    }

    let binary = app_binary();
    if !binary.is_file() {
        bail!(
            "GUI not installed yet: expected the app binary at `{}`. This build ships the CLI only; a later Fox AI release adds the app window.",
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

    println!("Started Fox AI (pid {}).", child.id());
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
        println!("Fox AI is not running.");
        return Ok(());
    };

    let pid_path = paths::pid_file()?;
    if !process_alive(pid) {
        let _ = fs::remove_file(&pid_path);
        println!("Fox AI is not running (removed a stale pidfile).");
        return Ok(());
    }

    terminate(pid)?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && process_alive(pid) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let _ = fs::remove_file(&pid_path);
    if process_alive(pid) {
        println!("Asked Fox AI (pid {pid}) to stop, but it is still running.");
    } else {
        println!("Stopped Fox AI (pid {pid}).");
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
            "No app log yet at {}. Start Fox AI with `foxai start`.",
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
