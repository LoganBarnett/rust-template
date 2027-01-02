//! The flake half of the bump.
//!
//! `nix flake update` moves only the inputs it is given, so a hold is
//! applied before the update: a held input is left out of the command.

use crate::compose::{self, AppliedBump};
use crate::error::DependencyBumpError;
use crate::flake_lock::{self, FlakeLock};
use crate::holds::{self, Hold, HoldKind};
use crate::lockfile::{Bump, Snapshot};
use crate::process;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What the flake half works from: the workspace, what flake.lock held
/// before the update, and the direct inputs no hold keeps back.
pub struct Plan {
  workspace_dir: PathBuf,
  before: Snapshot,
  inputs: Vec<String>,
}

/// Reads flake.lock and checks the flake input holds against it.  Nothing
/// is changed.
pub fn plan(
  workspace_dir: &Path,
  held: &[Hold],
) -> Result<Plan, DependencyBumpError> {
  let lock_path = lock_path(workspace_dir);
  let lock = lock_at(&lock_path)?;
  let roots = lock.root_inputs();
  holds::unmatched(
    HoldKind::FlakeInput,
    |name| roots.iter().any(|root| root == name),
    held,
  )
  .map_or(Ok(()), |hold| {
    Err(DependencyBumpError::FlakeHoldUnknownInputError {
      input: hold.name.clone(),
      path: lock_path.clone(),
    })
  })?;
  Ok(Plan {
    workspace_dir: workspace_dir.to_path_buf(),
    before: lock.snapshot(),
    inputs: roots
      .into_iter()
      .filter(|root| {
        holds::of_kind(HoldKind::FlakeInput, held)
          .all(|hold| hold.name != *root)
      })
      .collect(),
  })
}

impl Plan {
  /// Runs `nix flake update` over the unheld inputs and returns what moved.
  pub fn applied(&self) -> Result<Vec<AppliedBump>, DependencyBumpError> {
    self.moved_by_update(None).map(|moved| {
      moved
        .iter()
        .map(|bump| AppliedBump::new(bump, compose::maintenance_entry(bump)))
        .collect()
    })
  }

  /// The moves an update would make.  Nix has no dry run, so it writes the
  /// lock it would have written to a scratch file.  The flake's own lock is
  /// left alone.
  pub fn previewed(&self) -> Result<Vec<Bump>, DependencyBumpError> {
    let lock_path = lock_path(&self.workspace_dir);
    let scratch = tempfile::tempdir()
      .map_err(|source| DependencyBumpError::FlakePreviewDirError { source })?;
    let preview = scratch.path().join("flake.lock");
    // Nix writes the output lock only when an input moved.  Starting from a
    // copy makes an unmoved lock read back as no bumps.
    std::fs::copy(&lock_path, &preview).map_err(|source| {
      DependencyBumpError::FlakePreviewCopyError {
        from: lock_path.clone(),
        to: preview.clone(),
        source,
      }
    })?;
    self.moved_by_update(Some(&preview))
  }

  /// Updates the plan's inputs and returns what moved.  With `output`, nix
  /// writes the new lock there in place of the flake's own.  A plan with no
  /// inputs left runs nothing, since a bare `nix flake update` moves them
  /// all.
  fn moved_by_update(
    &self,
    output: Option<&Path>,
  ) -> Result<Vec<Bump>, DependencyBumpError> {
    if self.inputs.is_empty() {
      Ok(Vec::new())
    } else {
      update(&self.workspace_dir, output, &self.inputs)?;
      lock_at(
        &output
          .map_or_else(|| lock_path(&self.workspace_dir), Path::to_path_buf),
      )
      .map(|after| flake_lock::bumps_between(&self.before, &after.snapshot()))
    }
  }
}

fn lock_path(workspace_dir: &Path) -> PathBuf {
  workspace_dir.join("flake.lock")
}

fn lock_at(path: &Path) -> Result<FlakeLock, DependencyBumpError> {
  std::fs::read_to_string(path)
    .map_err(|source| DependencyBumpError::LockfileReadError {
      path: path.to_path_buf(),
      source,
    })
    .and_then(|text| {
      flake_lock::parsed(&text).map_err(|source| {
        DependencyBumpError::FlakeLockParseError {
          path: path.to_path_buf(),
          source,
        }
      })
    })
}

/// Runs `nix flake update` for the named inputs, streaming nix's own
/// narration through to the user.
fn update(
  workspace_dir: &Path,
  output: Option<&Path>,
  inputs: &[String],
) -> Result<(), DependencyBumpError> {
  process::success(
    |source| DependencyBumpError::FlakeUpdateSpawnError { source },
    |status| DependencyBumpError::FlakeUpdateFailedError { status },
    Command::new("nix")
      .args(["flake", "update"])
      .args(inputs)
      .args(
        output.into_iter().flat_map(|path| {
          [OsStr::new("--output-lock-file"), path.as_os_str()]
        }),
      )
      .current_dir(workspace_dir),
  )
}
