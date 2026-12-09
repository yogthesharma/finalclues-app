//! The short `fclues` command line client (same code as `finalclues`).

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    foxai_cli::run().await
}
