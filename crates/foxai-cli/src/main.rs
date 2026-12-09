//! The `finalclues` command line client (also installed as `fclues`).

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    foxai_cli::run().await
}
