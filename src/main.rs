//! Tome binary entrypoint.

use std::process::ExitCode;

use clap::Parser;
use tome::app::cli::{self, Cli};

#[tokio::main]
async fn main() -> ExitCode {
    let args = Cli::parse();
    if let Err(err) = cli::run(args).await {
        eprintln!("error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
