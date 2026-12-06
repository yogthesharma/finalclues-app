//! Command line definitions.

use clap::{Parser, Subcommand};

/// Fox AI desktop client.
#[derive(Debug, Parser)]
#[command(name = "foxai", version, about = "Fox AI desktop client")]
pub struct Cli {
    /// Subcommand to run.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Accept the privacy notice, sign in and choose basic settings.
    Setup,
    /// Sign in with a device code.
    Login {
        /// Do not open the verification URL in the browser.
        #[arg(long)]
        no_browser: bool,
    },
    /// Revoke this device and delete the stored token.
    Logout,
    /// Show the signed-in account, credits left and devices.
    Whoami,
    /// Open the account page in the browser to buy more minutes.
    Buy,
    /// Read or change the configuration file.
    Config {
        /// Configuration operation.
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Launch the Fox AI app in the background.
    Start,
    /// Stop the running Fox AI app.
    Stop,
    /// Show whether the app is running, who is signed in and the credits left.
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
    /// Open the Fox AI settings window.
    Settings,
    /// Check for and install a newer Fox AI release.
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
