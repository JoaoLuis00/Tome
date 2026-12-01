//! Sextant binary entrypoint (CLI lands in Phase 3; `serve` in Phase 4).

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    println!("Sextant v{}", env!("CARGO_PKG_VERSION"));
    println!("CLI commands are coming in Phase 3. Run `cargo test` to exercise the core engine.");
    ExitCode::SUCCESS
}
