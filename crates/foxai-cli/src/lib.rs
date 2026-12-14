//! The `finalclues` / `fclues` command line client.
//!
//! The crate is a library so both binary targets (`finalclues` and the short
//! `fclues`) share the same code without duplicating a build target. Commands
//! are terminal-first: the app overlay only handles sign-in when the CLI cannot
//! (no TTY).

pub mod app;
pub mod cli;
pub mod commands;
pub mod gui;
pub mod logging;
pub mod telemetry;

use std::process::ExitCode;

use clap::{CommandFactory as _, FromArgMatches as _};
use foxai_core::api::ApiError;
use foxai_core::auth::AuthError;
use foxai_core::config::ConfigError;
use foxai_core::token_store::TokenStoreError;

use crate::cli::Cli;

/// The short name of the binary this process was invoked as.
///
/// `fclues` and `finalclues` are the same build; hints and help use whichever
/// name the user typed. Anything else (a renamed copy, tests) behaves like
/// `finalclues`.
pub fn invoked_name() -> &'static str {
    let argv0 = std::env::args_os()
        .next()
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_else(|| "finalclues".to_owned());
    name_from_argv0(&argv0)
}

/// Pick the user-facing command name from an `argv[0]` string.
pub fn name_from_argv0(argv0: &str) -> &'static str {
    let stem = std::path::Path::new(argv0)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    if stem.eq_ignore_ascii_case("fclues") {
        "fclues"
    } else {
        "finalclues"
    }
}

/// Load the configuration, falling back to defaults when it cannot be read.
fn load_config() -> foxai_core::config::Config {
    foxai_core::paths::config_file()
        .ok()
        .and_then(|path| foxai_core::config::ConfigFile::load(&path).ok())
        .and_then(|file| file.config().ok())
        .unwrap_or_default()
}

/// Parse the arguments and run the requested command.
pub async fn run() -> ExitCode {
    let cli = parse();
    // Crash reports first (so they own the tracing layer), then logging.
    let _sentry_guard = telemetry::init_sentry(&load_config());
    let _log_guard = logging::init();

    // No subcommand is the common case: start the app.
    let command = cli.command.unwrap_or(cli::Command::Start);
    match commands::run(command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {}", report_error(&err));
            ExitCode::FAILURE
        }
    }
}

/// Parse with the invoked name so `--help` and usage lines show `fclues` when
/// that is what the user typed.
fn parse() -> Cli {
    let command = Cli::command().name(invoked_name());
    let matches = command.get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|err| err.exit())
}

/// Turn an error into the one-line message the CLI prints.
///
/// Known failure modes (unreachable API, expired session, token storage access,
/// corrupt `config.toml`) get an actionable sentence; everything else keeps its
/// original context. Hints use the name the user invoked.
pub fn report_error(err: &anyhow::Error) -> String {
    let invoked = invoked_name();

    if let Some(config) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<ConfigError>())
    {
        if let ConfigError::Parse { path, message } = config {
            return format!(
                "could not read {}: {}; run `{invoked} config edit` to fix it",
                path.display(),
                one_line(message)
            );
        }
        return one_line(&substitute_name(&config.to_string(), invoked));
    }

    if let Some(api) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<ApiError>())
    {
        match api {
            ApiError::Http(_) => {
                return format!(
                    "could not reach FinalClues ({}); check your connection and try again",
                    one_line(&api.to_string())
                );
            }
            ApiError::Status { status: 401, .. } => {
                return format!("your session has expired; run `{invoked} login` to sign in again");
            }
            _ => {}
        }
    }

    if let Some(auth) = err
        .chain()
        .find_map(|cause| cause.downcast_ref::<AuthError>())
    {
        match auth {
            AuthError::SessionExpired => {
                return format!("your session has expired; run `{invoked} login` to sign in again");
            }
            AuthError::NotLoggedIn => {
                return format!("you are not signed in; run `{invoked} login`");
            }
            AuthError::CodeExpired => {
                return format!("the login code expired; run `{invoked} login` again");
            }
            AuthError::TokenStore(TokenStoreError::Keyring(cause)) => {
                return format!(
                    "could not access the login keychain ({}); unlock the keychain and try again",
                    one_line(&cause.to_string())
                );
            }
            AuthError::TokenStore(TokenStoreError::Io(cause)) => {
                return format!(
                    "could not read the stored login credentials ({}); check the data directory permissions",
                    one_line(&cause.to_string())
                );
            }
            _ => {}
        }
    }

    one_line(&substitute_name(&format!("{err:#}"), invoked))
}

/// Rewrite the core crate's `finalclues` command hints to the invoked name.
///
/// Only backticked command hints are touched so URLs such as
/// `https://dl.finalclues.com` stay intact.
fn substitute_name(message: &str, invoked: &str) -> String {
    let message = message.replace("`finalclues`", &format!("`{invoked}`"));
    message.replace("`finalclues ", &format!("`{invoked} "))
}

fn one_line(message: &str) -> String {
    message.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_invoked_binary_name_is_used() {
        assert_eq!(name_from_argv0("/usr/local/bin/fclues"), "fclues");
        assert_eq!(name_from_argv0("fclues.exe"), "fclues");
        assert_eq!(name_from_argv0("/usr/local/bin/finalclues"), "finalclues");
        assert_eq!(name_from_argv0("/tmp/renamed"), "finalclues");
    }

    #[test]
    fn hints_are_one_line() {
        assert_eq!(one_line("a\nb   c"), "a b c");
    }

    #[test]
    fn corrupt_config_errors_name_the_file_and_suggest_config_edit() {
        let path = std::path::PathBuf::from("/tmp/finalclues/config.toml");
        let err = anyhow::Error::new(ConfigError::Parse {
            path: path.clone(),
            message: "TOML parse error at line 3, column 1\n  |\n3 | nope\n".to_owned(),
        });
        let message = report_error(&err);
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(message.contains("line 3"), "{message}");
        assert!(message.contains("config edit"), "{message}");
        assert_eq!(message.lines().count(), 1, "{message}");
    }

    #[test]
    fn command_hints_keep_urls_intact() {
        let message = substitute_name(
            "could not read https://dl.finalclues.com: run `finalclues login`",
            "fclues",
        );
        assert_eq!(
            message,
            "could not read https://dl.finalclues.com: run `fclues login`"
        );
    }
}
