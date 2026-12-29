//! rust-template-spawn-server - entry point.
//!
//! The `#[foundation_main]` macro handles CLI parsing, config
//! resolution, logging init, OIDC discovery, listener binding,
//! systemd integration, and graceful shutdown.  This file only
//! contains the application-specific setup.

use rust_template_foundation::main as foundation_main;
use rust_template_foundation::Server;
use rust_template_spawn_server::config::Config;
use rust_template_spawn_server::frontend::Frontend;
use rust_template_spawn_server::web_base::AppState;
use std::process::ExitCode;

#[foundation_main]
pub async fn main(
  _config: Config,
  server: Server,
) -> Result<ExitCode, rust_template_foundation::ServerError> {
  let server = server
    .with_state(|base| AppState { base })
    // Serve the embedded Elm frontend as an SPA, falling back to
    // `index.html` for client-side routes.
    .spa::<Frontend>();
  server.listen().await?;
  Ok(ExitCode::SUCCESS)
}
