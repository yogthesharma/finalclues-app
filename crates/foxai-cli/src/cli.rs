//! Command line definitions.

use clap::{Parser, Subcommand};

/// FinalClues desktop client.
///
/// Running without a command starts FinalClues (`start`). Hints and help use
/// `fclues` or `finalclues`, whichever name you invoked.
#[derive(Debug, Parser)]
#[command(name = "finalclues", version, about = "FinalClues desktop client")]
pub struct Cli {
    /// Subcommand to run. Defaults to `start`.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Top-level commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Accept the privacy notice, sign in and choose basic settings.
    Setup,
    /// Sign in with a device code. Says so when you are already signed in.
    Login {
        /// Do not open the verification URL in the browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Revoke this device and delete the stored token.
    Logout,
    /// Show the signed-in account, balance and devices.
    Whoami,
    /// Add credits (top up from $5).
    Buy,
    /// Read or change the configuration file.
    Config {
        /// Configuration operation.
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Start FinalClues (the default when no command is given).
    Start,
    /// Restart FinalClues (stop it first if it is running).
    Restart,
    /// Stop the running FinalClues app.
    Stop,
    /// Show whether the app is running, who is signed in, the balance and the
    /// next step to take.
    Status,
    /// Show the app log.
    Logs {
        /// Keep printing new log lines until interrupted.
        #[arg(short, long)]
        follow: bool,
        /// Number of lines to print.
        #[arg(short = 'n', long = "lines", default_value_t = 50)]
        lines: usize,
    },
    /// Open the settings window, whether or not the app is already running.
    Settings,
    /// Show the answer overlay and diagram in the running app.
    Show,
    /// Hide the answer overlay and diagram in the running app.
    Hide,
    /// Start listening to the other side of the call.
    Listen,
    /// Stop listening to the other side of the call.
    Pause,
    /// Clear the current session memory in the running app.
    Clear,
    /// Take a screenshot and ask about it (requires the running app).
    Screenshot,
    /// Check and allow microphone, system audio and screen access.
    Permissions,
    /// Check for and install a newer FinalClues release.
    Update {
        /// Only report whether a newer version exists; do not install it.
        #[arg(long)]
        check: bool,
    },
    /// Print the client version and platform.
    Version,
}

/// Operations on `config.toml`.
#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print one value.
    Get {
        /// Dotted key, for example `voice.capture_mic`.
        key: String,
    },
    /// Validate and set one value.
    Set {
        /// Dotted key, for example `voice.capture_mic`.
        key: String,
        /// New value. Lists accept `a,b` or `["a","b"]`.
        value: String,
    },
    /// Print every known and preserved key.
    List,
    /// Open the file in $VISUAL, $EDITOR or the platform editor.
    Edit,
    /// Print the path of the configuration file.
    Path,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_subcommand_means_start() {
        let cli = Cli::try_parse_from(["fclues"]).expect("parse");
        assert!(cli.command.is_none());
    }

    #[test]
    fn control_commands_parse() {
        for (arg, expected) in [
            ("restart", "restart"),
            ("show", "show"),
            ("hide", "hide"),
            ("listen", "listen"),
            ("pause", "pause"),
            ("clear", "clear"),
            ("screenshot", "screenshot"),
            ("permissions", "permissions"),
            ("settings", "settings"),
        ] {
            let cli = Cli::try_parse_from(["fclues", arg]).expect("parse");
            let actual = match cli.command.expect("command") {
                Command::Restart => "restart",
                Command::Show => "show",
                Command::Hide => "hide",
                Command::Listen => "listen",
                Command::Pause => "pause",
                Command::Clear => "clear",
                Command::Screenshot => "screenshot",
                Command::Permissions => "permissions",
                Command::Settings => "settings",
                other => panic!("unexpected command: {other:?}"),
            };
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn login_accepts_no_browser() {
        let cli = Cli::try_parse_from(["fclues", "login", "--no-browser"]).expect("parse");
        assert!(matches!(
            cli.command,
            Some(Command::Login { no_browser: true })
        ));
    }
}
