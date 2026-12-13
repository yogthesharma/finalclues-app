//! Implementations of the CLI commands.

use std::env;
use std::fs;
use std::io::IsTerminal;
use std::path::Path;
use std::process::Command as ProcessCommand;

use anyhow::{Context, Result, bail};
use foxai_core::api::{BillingRates, DeviceCodeRequest, MeResponse, NoticeResponse};
use foxai_core::auth::{AuthError, PollTiming};
use foxai_core::balance::{
    credits_line as core_credits_line, credits_unavailable_line as core_credits_unavailable_line,
};
use foxai_core::config::{ConfigFile, account_url};
use foxai_core::paths;
use foxai_core::platform;
use foxai_core::update::{self, InstallPaths, ReqwestHttp};
use inquire::{Confirm, Text};

use crate::app::App;
use crate::cli::{Command, ConfigCommand};
use crate::gui;
use crate::invoked_name;

/// Dispatch a parsed command.
pub async fn run(command: Command) -> Result<()> {
    match command {
        Command::Setup => setup().await,
        Command::Login { no_browser } => login(no_browser).await,
        Command::Logout => logout().await,
        Command::Whoami => whoami().await,
        Command::Buy => buy(),
        Command::Config { command } => config_command(command),
        Command::Start => start().await,
        Command::Restart => restart().await,
        Command::Stop => gui::stop(),
        Command::Status => status().await,
        Command::Logs { follow, lines } => gui::show_logs(follow, lines).await,
        Command::Settings => settings(),
        Command::Show => control("show"),
        Command::Hide => control("hide"),
        Command::Listen => control("listen"),
        Command::Pause => control("pause"),
        Command::Clear => control("clear"),
        Command::Screenshot => control("screenshot"),
        Command::Permissions => permissions(),
        Command::Update { check } => update_command(check).await,
        Command::Version => {
            print_version();
            Ok(())
        }
    }
}

/// The credits line (C7 v4), with its `finalclues buy` hint renamed.
fn credits_line(rates: &BillingRates, account_url: Option<&str>) -> String {
    let total = rates
        .credits
        .as_ref()
        .map(|credits| credits.total)
        .unwrap_or(0);
    core_credits_line(
        total,
        rates.mins_left_assist,
        rates.mins_left_notes,
        account_url,
    )
    .replace("`finalclues ", &format!("`{} ", invoked_name()))
}

/// The credits-unavailable fallback (C7 v4), with its `finalclues buy` hint
/// renamed. Used when the server did not publish credits; it never prints a
/// dollar balance.
fn credits_unavailable_line(account_url: Option<&str>) -> String {
    core_credits_unavailable_line(account_url)
        .replace("`finalclues ", &format!("`{} ", invoked_name()))
}

/// The account line: credits when the server published them (C7 v4), the
/// credits-unavailable fallback otherwise (an older server, or a failed rates
/// read). The product is credits-only, so this never prints a dollar balance.
fn account_line(rates: Option<&BillingRates>, account_url: Option<&str>) -> String {
    match rates.filter(|rates| rates.credits.is_some()) {
        Some(rates) => credits_line(rates, account_url),
        None => credits_unavailable_line(account_url),
    }
}

/// Start the app. When the app is already running this is a successful no-op
/// that brings the overlay to the front.
async fn start() -> Result<()> {
    if let Some(pid) = gui::running_pid()? {
        match gui::send_action("show") {
            Ok(()) => println!("FinalClues is already running (pid {pid}); showing the overlay."),
            Err(err) => println!(
                "FinalClues is already running (pid {pid}), but the overlay could not be brought to the front: {err:#}"
            ),
        }
        return Ok(());
    }

    let mut app = App::load()?;
    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if let Err(err) = prepare_start(&mut app, interactive).await {
        println!("warning: {}", crate::report_error(&err));
        println!("Starting FinalClues anyway.");
    }
    gui::launch(gui::LaunchRequest::Start)
}

/// Stop the app (if needed) and start it again.
async fn restart() -> Result<()> {
    gui::stop()?;
    start().await
}

/// Open the settings window, whether or not the app is running.
fn settings() -> Result<()> {
    if let Some(pid) = gui::running_pid()? {
        gui::send_action("settings")?;
        println!("Opened FinalClues settings (pid {pid}).");
        return Ok(());
    }
    gui::launch(gui::LaunchRequest::Settings)
}

fn control(action: &str) -> Result<()> {
    let Some(pid) = gui::running_pid()? else {
        bail!(
            "FinalClues is not running. Start it with `{} start`.",
            invoked_name()
        );
    };
    gui::send_action(action)
        .with_context(|| format!("could not send `{action}` to FinalClues (pid {pid})"))?;
    println!("{}", action_confirmation(action));
    Ok(())
}

/// Open the permission checklist, first explaining which app macOS asks about.
fn permissions() -> Result<()> {
    print_permission_owner_hint();
    control("permissions")
}

/// One line explaining that macOS attributes capture permissions to the app
/// FinalClues was started from (the terminal), and that a different terminal
/// app needs them granted again.
fn print_permission_owner_hint() {
    let owner = platform::permission_owner_name().unwrap_or_else(|| "your terminal app".to_owned());
    println!(
        "macOS gives Microphone, Screen Recording and System Audio Recording to the app you started FinalClues from ({owner}); starting FinalClues from a different terminal app needs those permissions again there."
    );
}

fn action_confirmation(action: &str) -> &'static str {
    match action {
        "show" => "Overlay shown.",
        "hide" => "Overlay hidden.",
        "listen" => "Listening started.",
        "pause" => "Listening stopped.",
        "clear" => "Session cleared.",
        "screenshot" => "Screenshot taken.",
        "permissions" => "Permission checklist opened in the overlay.",
        "settings" => "Settings opened.",
        _ => "Done.",
    }
}

/// Make sure the terminal is ready to launch: sign in and accept the current
/// privacy notice when running interactively.
///
/// A missing TTY only prints what to do; the overlay handles sign-in. Network
/// failures are reported and do not block the launch.
async fn prepare_start(app: &mut App, interactive: bool) -> Result<()> {
    let invoked = invoked_name();

    if !app.auth.is_logged_in() {
        if interactive {
            println!("You are not signed in yet. Starting the sign-in flow...");
            perform_login(app, false, true).await?;
        } else {
            println!(
                "Sign-in is required. Run `{invoked} login` in a terminal, or sign in from the FinalClues window."
            );
        }
        return Ok(());
    }

    match app.auth.me().await {
        Ok(me) => match app.auth.api().notice().await {
            Ok(notice) if me.notice_version < notice.version => {
                if interactive {
                    println!(
                        "FinalClues has an updated privacy and usage notice (you accepted v{}, current is v{}).",
                        me.notice_version, notice.version
                    );
                    accept_notice(app, &notice).await?;
                } else {
                    println!(
                        "The privacy notice needs to be accepted. Run `{invoked} login` or `{invoked} start` in a terminal."
                    );
                }
            }
            Ok(_) => {}
            Err(err) => println!(
                "Could not check the privacy notice: {}",
                crate::report_error(&anyhow::Error::new(err))
            ),
        },
        Err(AuthError::SessionExpired | AuthError::NotLoggedIn) => {
            if interactive {
                println!("Your saved session is no longer valid; signing in again.");
                perform_login(app, false, true).await?;
            } else {
                println!("Your saved session has expired. Run `{invoked} login` in a terminal.");
            }
        }
        Err(err) => println!(
            "Could not check your account: {}",
            crate::report_error(&anyhow::Error::new(err))
        ),
    }
    Ok(())
}

async fn update_command(check_only: bool) -> Result<()> {
    let app = App::load()?;
    let config = app.config()?;
    let current = platform::version();
    let http = ReqwestHttp::new();

    // On Windows a running executable cannot delete its own previous file, so
    // remove `*.old-*` leftovers from an earlier update before doing anything
    // else. macOS replaces its files without leaving those behind.
    #[cfg(windows)]
    {
        if let Ok(paths) = InstallPaths::discover() {
            if let Some(dir) = paths.binary.parent() {
                update::cleanup_stale_backups(dir);
            }
            if let Some(dir) = paths.app.parent() {
                update::cleanup_stale_backups(dir);
            }
        }
    }

    let manifest = update::fetch_manifest(&http, &config.account.download_url)
        .await
        .context("could not fetch the release manifest")?;
    let Some(latest) = update::available_update(&current, &manifest)
        .context("could not read the release version")?
    else {
        println!("FinalClues is up to date ({current}).");
        return Ok(());
    };

    if check_only {
        println!("FinalClues {latest} is available (you have {current}).");
        println!("Run `{} update` to install it.", invoked_name());
        return Ok(());
    }

    // Download and verify before touching anything, so a failed download or
    // checksum leaves the installed files untouched.
    println!("Downloading FinalClues {latest}...");
    let work_dir = env::temp_dir().join(format!("finalclues-update-{}", std::process::id()));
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
        match gui::launch(gui::LaunchRequest::Start) {
            Ok(()) => {}
            Err(err) => eprintln!("warning: could not restart FinalClues: {err:#}"),
        }
    }
    prepared.cleanup();
    applied.context("could not install the update")?;

    println!(
        "Updated FinalClues from {current} to {}.",
        prepared.version()
    );
    Ok(())
}

fn print_version() {
    println!(
        "{} {} ({})",
        invoked_name(),
        platform::version(),
        platform::platform()
    );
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
    println!();
    print_permission_owner_hint();
    println!("Run `{} start` to launch FinalClues.", invoked_name());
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

async fn login(no_browser: bool) -> Result<()> {
    let mut app = App::load()?;
    if app.auth.is_logged_in() {
        let email = app.config()?.account.email;
        if email.is_empty() {
            println!("You are already signed in.");
        } else {
            println!("You are already signed in as {email}.");
        }
        println!(
            "Run `{} logout` first to sign out and use a different account.",
            invoked_name()
        );
        return Ok(());
    }
    perform_login(&mut app, no_browser, true).await
}

async fn perform_login(app: &mut App, no_browser: bool, check_notice: bool) -> Result<()> {
    let request = DeviceCodeRequest {
        client: platform::client_string(),
        device_name: platform::device_name(),
        platform: platform::platform().to_owned(),
    };

    let code = app
        .auth
        .start_device_login(&request)
        .await
        .context("could not start the device login")?;

    println!();
    println!("Sign in to FinalClues:");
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
        Ok(_) => {
            let rates = app.auth.billing_rates().await.ok();
            println!("{}", account_line(rates.as_ref(), site_url.as_deref()));
        }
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
            eprintln!(
                "Could not check the privacy notice version: {}",
                crate::report_error(&anyhow::Error::new(err))
            );
            return Ok(());
        }
    };
    let notice = match app.auth.api().notice().await {
        Ok(notice) => notice,
        Err(err) => {
            eprintln!(
                "Could not fetch the current privacy notice: {}",
                crate::report_error(&anyhow::Error::new(err))
            );
            return Ok(());
        }
    };
    if me.notice_version >= notice.version {
        return Ok(());
    }

    println!();
    println!(
        "FinalClues has an updated privacy and usage notice (you accepted v{}, current is v{}).",
        me.notice_version, notice.version
    );
    accept_notice(app, &notice).await
}

async fn accept_notice(app: &mut App, notice: &NoticeResponse) -> Result<()> {
    print_notice(app, notice).await;
    println!();

    let accepted = Confirm::new("Accept the updated privacy and usage notice?")
        .with_default(false)
        .prompt()
        .context("could not read the answer")?;
    if !accepted {
        println!(
            "The notice was not accepted. Run `{} login` to accept it later.",
            invoked_name()
        );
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
        "FinalClues privacy and usage notice, version {}",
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
    let rates = app.auth.billing_rates().await.ok();
    print_me(&me, rates.as_ref(), &config.account.site_url);
    Ok(())
}

fn print_me(me: &MeResponse, rates: Option<&BillingRates>, site_url: &str) {
    println!("email:   {}", me.email);
    println!("{}", account_line(rates, account_url(site_url).as_deref()));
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

async fn logout() -> Result<()> {
    let mut app = App::load()?;
    if !app.auth.is_logged_in() {
        println!("You are not signed in; nothing to log out.");
        return Ok(());
    }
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
            println!(
                "No website URL is configured, so `{} buy` has nowhere to go.",
                invoked_name()
            );
            println!("Set it with:");
            println!(
                "  {} config set account.site_url https://<your-domain>",
                invoked_name()
            );
        }
    }
    Ok(())
}

async fn status() -> Result<()> {
    let app = App::load()?;
    let invoked = invoked_name();

    let running = gui::running_pid()?;
    match running {
        Some(pid) => println!("status: running (pid {pid})"),
        None => println!("status: not running"),
    }

    let mut signed_in = app.auth.is_logged_in();
    let mut notice_outdated = false;

    if signed_in {
        let config = app.config()?;
        if config.account.email.is_empty() {
            println!("account: logged in");
        } else {
            println!("account: {}", config.account.email);
        }
        match app.auth.me().await {
            Ok(me) => {
                let rates = app.auth.billing_rates().await.ok();
                println!(
                    "{}",
                    account_line(
                        rates.as_ref(),
                        account_url(&config.account.site_url).as_deref()
                    )
                );
                if let Ok(notice) = app.auth.api().notice().await {
                    notice_outdated = me.notice_version < notice.version;
                }
            }
            Err(AuthError::SessionExpired | AuthError::NotLoggedIn) => {
                signed_in = false;
                println!("account: your session has expired");
            }
            Err(err) => println!(
                "Could not load the balance: {}",
                crate::report_error(&anyhow::Error::new(err))
            ),
        }
    } else {
        println!("account: not logged in");
    }

    if let Ok(dir) = foxai_core::paths::data_dir()
        && let Ok(engine) = std::fs::read_to_string(dir.join("speech-engine"))
    {
        println!("speech: {engine}, last time you listened");
    }

    println!("config: {}", app.config_path().display());

    let next = if !signed_in {
        format!("run `{invoked} login` to sign in")
    } else if notice_outdated {
        format!("run `{invoked} start` to accept the updated privacy notice")
    } else if running.is_none() {
        format!("run `{invoked} start` to launch FinalClues")
    } else {
        format!("run `{invoked} show` to bring up the overlay")
    };
    println!("next: {next}.");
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
