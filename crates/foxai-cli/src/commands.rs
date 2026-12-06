//! Implementations of the CLI commands.

use std::env;
use std::fs;
use std::path::Path;
use std::process::Command as ProcessCommand;

use anyhow::{Context, Result, bail};
use foxai_core::api::{DeviceCodeRequest, MeResponse, NoticeResponse};
use foxai_core::auth::{AuthError, PollTiming};
use foxai_core::config::{ConfigFile, account_url};
use foxai_core::paths;
use foxai_core::platform;
use foxai_core::update::{self, InstallPaths, ReqwestHttp};
use inquire::{Confirm, Text};

use crate::app::App;
use crate::cli::{Command, ConfigCommand};
use crate::gui;

/// Dispatch a parsed command.
pub async fn run(command: Command) -> Result<()> {
    match command {
        Command::Setup => setup().await,
        Command::Login { no_browser } => login(no_browser).await,
        Command::Logout => logout().await,
        Command::Whoami => whoami().await,
        Command::Buy => buy(),
        Command::Config { command } => config_command(command),
        Command::Start => gui::launch(false),
        Command::Stop => gui::stop(),
        Command::Status => status().await,
        Command::Logs { follow, lines } => gui::show_logs(follow, lines).await,
        Command::Settings => gui::launch(true),
        Command::Update { check } => update_command(check).await,
        Command::Version => {
            print_version();
            Ok(())
        }
    }
}

async fn update_command(check_only: bool) -> Result<()> {
    #[cfg(windows)]
    {
        let _ = check_only;
        bail!(
            "`foxai update` is not available on Windows yet. \
             Download the latest Fox AI installer from the website instead."
        );
    }

    #[cfg(not(windows))]
    {
        let app = App::load()?;
        let config = app.config()?;
        let current = platform::version();
        let http = ReqwestHttp::new();

        let manifest = update::fetch_manifest(&http, &config.account.download_url)
            .await
            .context("could not fetch the release manifest")?;
        let Some(latest) = update::available_update(&current, &manifest)
            .context("could not read the release version")?
        else {
            println!("Fox AI is up to date ({current}).");
            return Ok(());
        };

        if check_only {
            println!("Fox AI {latest} is available (you have {current}).");
            println!("Run `foxai update` to install it.");
            return Ok(());
        }

        // Download and verify before touching anything, so a failed download or
        // checksum leaves the installed files untouched.
        println!("Downloading Fox AI {latest}...");
        let work_dir = env::temp_dir().join(format!("foxai-update-{}", std::process::id()));
        let prepared = update::prepare(&http, &manifest, platform::platform(), &work_dir)
            .await
            .context("could not download the update")?;

        let paths = InstallPaths::discover().context("could not locate the installed files")?;

        // Stop the app only right before replacing files, and restart it after.
        let was_running = gui::running_pid()?.is_some();
        if was_running {
            println!("Stopping the running app...");
            gui::stop()?;
        }

        let applied = prepared.apply(&paths);
        if was_running {
            match gui::launch(false) {
                Ok(()) => {}
                Err(err) => eprintln!("warning: could not restart Fox AI: {err:#}"),
            }
        }
        prepared.cleanup();
        applied.context("could not install the update")?;

        println!("Updated Fox AI from {current} to {}.", prepared.version());
        Ok(())
    }
}

fn print_version() {
    println!("foxai {} ({})", platform::version(), platform::platform());
    println!("client: {}", platform::client_string());
}

async fn setup() -> Result<()> {
    let mut app = App::load()?;

    let notice = app
        .auth
        .api()
        .notice()
        .await
        .context("could not fetch the privacy and usage notice")?;
    print_notice(&app, &notice).await;
    println!();

    let accepted = Confirm::new("Accept the privacy and usage notice?")
        .with_default(false)
        .prompt()
        .context("could not read the answer")?;
    if !accepted {
        tracing::info!(version = notice.version, "user declined the privacy notice");
        bail!("privacy notice declined; setup stopped");
    }

    if !app.auth.is_logged_in() {
        perform_login(&mut app, false, false).await?;
    }

    let accepted_version = accept_notice_or_login(&mut app, notice.version).await?;
    app.config_file
        .set_int("notice.accepted_version", accepted_version)?;
    app.config_file.save()?;

    let config = app.config()?;
    let capture_mic = Confirm::new("Capture your microphone as well as system audio?")
        .with_default(config.voice.capture_mic)
        .prompt()
        .context("could not read the answer")?;
    let language = Text::new("Preferred programming language:")
        .with_default(&config.voice.programming_language)
        .prompt()
        .context("could not read the answer")?;
    let workspace = Text::new("Project folder to share (leave empty to skip):")
        .with_default(&config.project.workspace_dir)
        .prompt()
        .context("could not read the answer")?;

    let language = if language.trim().is_empty() {
        config.voice.programming_language
    } else {
        language.trim().to_owned()
    };
    app.config_file.set_bool("voice.capture_mic", capture_mic)?;
    app.config_file
        .set_string("voice.programming_language", &language)?;
    app.config_file
        .set_string("project.workspace_dir", workspace.trim())?;
    app.config_file.save()?;

    println!();
    println!("Configuration saved to {}.", app.config_path().display());
    println!("Run `foxai start` to launch Fox AI.");
    Ok(())
}

async fn accept_notice_or_login(app: &mut App, version: i64) -> Result<i64> {
    match app.auth.accept_notice(version).await {
        Ok(response) => Ok(response.version),
        Err(AuthError::NotLoggedIn | AuthError::SessionExpired) => {
            println!("Your saved session is no longer valid; signing in again.");
            perform_login(app, false, false).await?;
            let response = app
                .auth
                .accept_notice(version)
                .await
                .with_context(|| format!("could not record acceptance of notice v{version}"))?;
            Ok(response.version)
        }
        Err(err) => {
            Err(err).with_context(|| format!("could not record acceptance of notice v{version}"))
        }
    }
}

fn device_name() -> String {
    for variable in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(value) = env::var(variable) {
            let value = value.trim();
            if !value.is_empty() {
                return value.to_owned();
            }
        }
    }

    if let Ok(output) = ProcessCommand::new("hostname").output() {
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !value.is_empty() {
            return value;
        }
    }

    format!("Fox AI on {}", platform::platform())
}

async fn login(no_browser: bool) -> Result<()> {
    let mut app = App::load()?;
    perform_login(&mut app, no_browser, true).await
}

async fn perform_login(app: &mut App, no_browser: bool, check_notice: bool) -> Result<()> {
    let request = DeviceCodeRequest {
        client: platform::client_string(),
        device_name: device_name(),
        platform: platform::platform().to_owned(),
    };

    let code = app
        .auth
        .start_device_login(&request)
        .await
        .context("could not start the device login")?;

    println!();
    println!("Sign in to Fox AI:");
    println!("  1. Open {}", code.verification_uri);
    println!("  2. Enter this code: {}", code.user_code);
    println!();
    println!("Or open this link directly:");
    println!("  {}", code.verification_uri_complete);

    if !no_browser {
        match open::that_detached(&code.verification_uri_complete) {
            Ok(()) => {}
            Err(err) => {
                eprintln!("Could not open the browser ({err}); open the link above manually.")
            }
        }
    }

    println!();
    println!("Waiting for approval...");
    let response = app
        .auth
        .wait_for_device_login(&code, PollTiming::default())
        .await
        .context("login failed")?;

    app.config_file
        .set_string("account.device_id", &response.device_id)?;
    app.config_file
        .set_string("account.email", &response.user.email)?;
    app.config_file.save()?;

    println!();
    println!("Signed in as {}.", response.user.email);
    let site_url = app
        .config()
        .ok()
        .and_then(|config| account_url(&config.account.site_url));
    match app.auth.me().await {
        Ok(me) => println!(
            "{}",
            credits_line(me.balance_cents, me.mins_left, site_url.as_deref())
        ),
        Err(err) => tracing::debug!(error = %err, "could not load the credit balance"),
    }

    if check_notice {
        offer_notice_if_needed(app).await?;
    }
    Ok(())
}

async fn offer_notice_if_needed(app: &mut App) -> Result<()> {
    let me = match app.auth.me().await {
        Ok(me) => me,
        Err(err) => {
            eprintln!("Could not check the privacy notice version: {err}");
            return Ok(());
        }
    };
    let notice = match app.auth.api().notice().await {
        Ok(notice) => notice,
        Err(err) => {
            eprintln!("Could not fetch the current privacy notice: {err}");
            return Ok(());
        }
    };
    if me.notice_version >= notice.version {
        return Ok(());
    }

    println!();
    println!(
        "Fox AI has an updated privacy and usage notice (you accepted v{}, current is v{}).",
        me.notice_version, notice.version
    );
    print_notice(app, &notice).await;
    println!();

    let accepted = Confirm::new("Accept the updated privacy and usage notice?")
        .with_default(false)
        .prompt()
        .context("could not read the answer")?;
    if !accepted {
        println!("The notice was not accepted. Run `foxai setup` to accept it later.");
        return Ok(());
    }

    let response = app
        .auth
        .accept_notice(notice.version)
        .await
        .with_context(|| format!("could not record acceptance of notice v{}", notice.version))?;
    app.config_file
        .set_int("notice.accepted_version", response.version)?;
    app.config_file.save()?;
    println!("Notice version {} accepted.", response.version);
    Ok(())
}

async fn print_notice(app: &App, notice: &NoticeResponse) {
    println!(
        "Fox AI privacy and usage notice, version {}",
        notice.version
    );
    match app.auth.api().download_markdown(&notice.markdown_url).await {
        Ok(markdown) => println!("\n{}\n", markdown.trim()),
        Err(err) => println!(
            "\nCould not download the notice text ({err}).\nRead it at: {}\n",
            notice.url
        ),
    }
}

async fn whoami() -> Result<()> {
    let app = App::load()?;
    let config = app.config()?;
    let me = app.auth.me().await.context("could not load the account")?;
    print_me(&me, &config.account.site_url);
    Ok(())
}

fn print_me(me: &MeResponse, site_url: &str) {
    println!("email:   {}", me.email);
    println!(
        "{}",
        credits_line(
            me.balance_cents,
            me.mins_left,
            account_url(site_url).as_deref()
        )
    );
    println!("notice:  v{}", me.notice_version);
    if me.devices.is_empty() {
        println!("devices: none");
    } else {
        println!("devices:");
        for device in &me.devices {
            let name = if device.name.is_empty() {
                device.id.as_str()
            } else {
                device.name.as_str()
            };
            let platform = if device.platform.is_empty() {
                "unknown platform"
            } else {
                device.platform.as_str()
            };
            match &device.last_seen_at {
                Some(last_seen) => println!("  - {name} ({platform}), last seen {last_seen}"),
                None => println!("  - {name} ({platform})"),
            }
        }
    }
}

/// The balance line shown by `foxai status`, `foxai whoami` and after login.
///
/// `mins_left` is `-1` for unlimited and `0` when the balance buys no minutes.
fn credits_line(balance_cents: i64, mins_left: i64, account_url: Option<&str>) -> String {
    if mins_left < 0 {
        "Balance: unlimited".to_owned()
    } else if mins_left == 0 {
        let balance = format_dollars(balance_cents);
        match account_url {
            Some(url) => format!("Balance: {balance} — top up from $5: {url}"),
            None => format!("Balance: {balance} — top up from $5 — run `foxai buy`."),
        }
    } else {
        format!(
            "Balance: {} (≈ {mins_left} min)",
            format_dollars(balance_cents)
        )
    }
}

/// Format integer US cents as dollars with two decimals. Zero and negative
/// balances print as `$0.00`.
fn format_dollars(cents: i64) -> String {
    if cents <= 0 {
        return "$0.00".to_owned();
    }
    format!("${}.{:02}", cents / 100, cents % 100)
}

async fn logout() -> Result<()> {
    let mut app = App::load()?;
    let config = app.config()?;
    app.auth
        .logout(Some(config.account.device_id.as_str()))
        .await
        .context("logout failed")?;
    app.config_file.set_string("account.device_id", "")?;
    app.config_file.set_string("account.email", "")?;
    app.config_file.save()?;
    println!("Logged out.");
    Ok(())
}

fn buy() -> Result<()> {
    let app = App::load()?;
    let config = app.config()?;
    match account_url(&config.account.site_url) {
        Some(url) => {
            open::that_detached(&url)
                .with_context(|| format!("could not open {url} in the browser"))?;
            println!("Opening {url} to add credits.");
        }
        None => {
            println!("No website URL is configured, so `foxai buy` has nowhere to go.");
            println!("Set it with:");
            println!("  foxai config set account.site_url https://<your-domain>");
        }
    }
    Ok(())
}

async fn status() -> Result<()> {
    let app = App::load()?;

    match gui::running_pid()? {
        Some(pid) => println!("status: running (pid {pid})"),
        None => println!("status: not running"),
    }

    if app.auth.is_logged_in() {
        let config = app.config()?;
        if config.account.email.is_empty() {
            println!("account: logged in");
        } else {
            println!("account: {}", config.account.email);
        }
        match app.auth.me().await {
            Ok(me) => println!(
                "{}",
                credits_line(
                    me.balance_cents,
                    me.mins_left,
                    account_url(&config.account.site_url).as_deref()
                )
            ),
            Err(err) => eprintln!("Could not load the credit balance: {err}"),
        }
    } else {
        println!("account: not logged in");
    }

    println!("config: {}", app.config_path().display());
    Ok(())
}

fn config_command(command: ConfigCommand) -> Result<()> {
    let path = paths::config_file().context("could not resolve the config path")?;
    match command {
        ConfigCommand::Get { key } => {
            let file = ConfigFile::load(&path)?;
            println!("{}", file.get(&key)?);
        }
        ConfigCommand::Set { key, value } => {
            let mut file = ConfigFile::load(&path)?;
            file.set(&key, &value)?;
            file.save()?;
            println!("{key} = {}", file.get(&key)?);
        }
        ConfigCommand::List => {
            let file = ConfigFile::load(&path)?;
            for (key, value) in file.entries()? {
                println!("{key} = {value}");
            }
        }
        ConfigCommand::Edit => edit_config(&path)?,
        ConfigCommand::Path => println!("{}", path.display()),
    }
    Ok(())
}

fn edit_config(path: &Path) -> Result<()> {
    // Create the commented default file when it is missing. An existing but
    // invalid file is opened as-is so the user can fix it.
    if !path.exists() {
        let file = ConfigFile::load(path)?;
        file.save()?;
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create {}", parent.display()))?;
    }

    let editor = env::var_os("VISUAL")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("EDITOR").filter(|value| !value.is_empty()));
    let status = if let Some(editor) = editor {
        let editor = editor.to_string_lossy();
        let mut parts = editor.split_whitespace();
        let program = parts
            .next()
            .context("the editor command in $VISUAL or $EDITOR is empty")?;
        ProcessCommand::new(program)
            .args(parts)
            .arg(path)
            .status()
            .with_context(|| format!("could not run editor `{program}`"))?
    } else {
        default_editor(path)?
    };

    if !status.success() {
        bail!("the editor exited with status {status}");
    }
    Ok(())
}

fn default_editor(path: &Path) -> Result<std::process::ExitStatus> {
    #[cfg(target_os = "macos")]
    let status = ProcessCommand::new("open").arg("-t").arg(path).status();

    #[cfg(target_os = "windows")]
    let status = ProcessCommand::new("notepad").arg(path).status();

    #[cfg(all(unix, not(target_os = "macos")))]
    let status = ProcessCommand::new("xdg-open").arg(path).status();

    #[cfg(not(any(unix, windows)))]
    let status: std::io::Result<std::process::ExitStatus> = Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no editor is available on this platform",
    ));

    status.context("could not open the configuration file in an editor")
}

#[cfg(test)]
mod tests {
    use super::{credits_line, format_dollars};

    #[test]
    fn credits_line_covers_balance_unlimited_and_empty() {
        assert_eq!(
            credits_line(420, 52, Some("https://fox.example/account/")),
            "Balance: $4.20 (≈ 52 min)"
        );
        assert_eq!(credits_line(0, -1, None), "Balance: unlimited");
        assert_eq!(
            credits_line(0, 0, Some("https://fox.example/account/")),
            "Balance: $0.00 — top up from $5: https://fox.example/account/"
        );
        assert!(credits_line(0, 0, None).starts_with("Balance: $0.00 — top up from $5"));
        assert!(credits_line(0, 0, None).contains("`foxai buy`"));
        // A negative balance prints as $0.00, not "-$0.05".
        assert!(credits_line(-5, 0, None).contains("Balance: $0.00"));
    }

    #[test]
    fn format_dollars_rounds_down_to_cents() {
        assert_eq!(format_dollars(420), "$4.20");
        assert_eq!(format_dollars(500), "$5.00");
        assert_eq!(format_dollars(5), "$0.05");
        assert_eq!(format_dollars(0), "$0.00");
        assert_eq!(format_dollars(-37), "$0.00");
    }
}
