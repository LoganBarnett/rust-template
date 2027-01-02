//! The one way the engine runs a tool it requires to succeed.

use crate::error::DependencyBumpError;
use std::process::{Command, ExitStatus};

/// Runs the command and requires a zero exit.  The command's own output
/// streams through to the user.  `spawn_error` names a command that could
/// not start, and `exit_error` names one that exited non-zero.
pub fn success(
  spawn_error: impl FnOnce(std::io::Error) -> DependencyBumpError,
  exit_error: impl FnOnce(ExitStatus) -> DependencyBumpError,
  command: &mut Command,
) -> Result<(), DependencyBumpError> {
  command.status().map_err(spawn_error).and_then(|status| {
    if status.success() {
      Ok(())
    } else {
      Err(exit_error(status))
    }
  })
}
