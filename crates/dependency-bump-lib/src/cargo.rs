//! The cargo half of the bump.
//!
//! `cargo update` moves every crate at once, so a hold is applied after the
//! update: each held crate that moved is re-pinned to where it was.

use crate::audit::{self, Advisories, AuditProbeError};
use crate::cargo_lock;
use crate::compose::{self, AppliedBump};
use crate::error::DependencyBumpError;
use crate::holds::{self, Hold, HoldKind};
use crate::lockfile::{self, Bump, Snapshot};
use crate::process;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What the cargo half works from: the workspace, what Cargo.lock held
/// before the update, and the crate holds.
pub struct Plan {
  workspace_dir: PathBuf,
  before: Snapshot,
  held: Vec<Hold>,
}

/// Reads Cargo.lock and checks the crate holds against it.  Nothing is
/// changed.
pub fn plan(
  workspace_dir: &Path,
  held: &[Hold],
) -> Result<Plan, DependencyBumpError> {
  let lock_path = lock_path(workspace_dir);
  let before = cargo_lock::snapshot(&lock_path)?;
  holds::unmatched(HoldKind::Crate, |name| before.contains_key(name), held)
    .map_or(Ok(()), |hold| {
      Err(DependencyBumpError::CrateHoldUnknownPackageError {
        package: hold.name.clone(),
        path: lock_path.clone(),
      })
    })?;
  Ok(Plan {
    workspace_dir: workspace_dir.to_path_buf(),
    before,
    held: holds::of_kind(HoldKind::Crate, held).cloned().collect(),
  })
}

impl Plan {
  /// Runs `cargo update`, puts the held crates back, and returns what
  /// moved.
  pub fn applied(&self) -> Result<Vec<AppliedBump>, DependencyBumpError> {
    // The advisory set is read first, because it judges the lockfile as it
    // stood before the update.
    let advisories = advisories_or_empty(&self.workspace_dir);
    update(false, &self.workspace_dir)?;
    self.repin_held()?;
    self.moved().and_then(|moved| {
      // Cargo can exit zero from a re-pin that changed nothing.  It ignores
      // `--precise` against a vendored directory source.
      moved.iter().find(|bump| self.holds(bump)).map_or_else(
        || {
          Ok(
            moved
              .iter()
              .map(|bump| {
                AppliedBump::new(bump, compose::entry(&advisories, bump))
              })
              .collect(),
          )
        },
        |bump| {
          Err(DependencyBumpError::HoldRepinIneffectiveError {
            package: bump.name.clone(),
            from: bump.from.clone(),
            to: bump.to.clone(),
          })
        },
      )
    })
  }

  /// Has cargo narrate what an update would move.  Cargo writes nothing.
  pub fn previewed(&self) -> Result<(), DependencyBumpError> {
    update(true, &self.workspace_dir)
  }

  /// What has moved in Cargo.lock since the plan was made.
  fn moved(&self) -> Result<Vec<Bump>, DependencyBumpError> {
    cargo_lock::snapshot(&lock_path(&self.workspace_dir))
      .map(|current| lockfile::bumps_between(&self.before, &current))
  }

  fn holds(&self, bump: &Bump) -> bool {
    self.held.iter().any(|hold| hold.name == bump.name)
  }

  /// Re-pins every held package that `cargo update` advanced back to its
  /// pre-update version.  A hold that cargo cannot re-pin fails the run
  /// loudly.  Silently shipping a held bump is the one outcome the hold
  /// table exists to prevent.
  fn repin_held(&self) -> Result<(), DependencyBumpError> {
    self.held.iter().try_for_each(|hold| {
      self.moved().and_then(|moved| {
        moved
          .into_iter()
          .filter(|bump| bump.name == hold.name)
          .try_for_each(|bump| repin(&self.workspace_dir, &hold.reason, &bump))
      })
    })
  }
}

fn lock_path(workspace_dir: &Path) -> PathBuf {
  workspace_dir.join("Cargo.lock")
}

/// Runs `cargo update` across the whole workspace, streaming cargo's own
/// narration through to the user.  With `dry_run`, cargo previews and
/// touches nothing.
fn update(
  dry_run: bool,
  workspace_dir: &Path,
) -> Result<(), DependencyBumpError> {
  process::success(
    |source| DependencyBumpError::CargoUpdateSpawnError { source },
    |status| DependencyBumpError::CargoUpdateFailedError { status },
    Command::new("cargo")
      .arg("update")
      .args(dry_run.then_some("--dry-run"))
      .current_dir(workspace_dir),
  )
}

/// Puts one held package back: `name@new` names the moved instance
/// unambiguously even when several versions coexist in the graph, and
/// `--precise old` restores exactly the pre-update version.
fn repin(
  workspace_dir: &Path,
  reason: &str,
  bump: &Bump,
) -> Result<(), DependencyBumpError> {
  tracing::info!(
    package = %bump.name,
    from = %bump.from,
    to = %bump.to,
    reason,
    "holding package: re-pinning to its pre-update version"
  );
  process::success(
    |source| DependencyBumpError::HoldRepinSpawnError {
      package: bump.name.clone(),
      source,
    },
    |status| DependencyBumpError::HoldRepinFailedError {
      package: bump.name.clone(),
      status,
    },
    Command::new("cargo")
      .arg("update")
      .arg("--package")
      .arg(format!("{}@{}", bump.name, bump.to))
      .arg("--precise")
      .arg(&bump.from)
      .current_dir(workspace_dir),
  )
}

/// The advisory set, or empty when `cargo audit` cannot produce one.  An
/// advisory-database outage downgrades classification to Maintenance.  It
/// must never block the bump itself.
fn advisories_or_empty(workspace_dir: &Path) -> Advisories {
  audit_probe(workspace_dir).unwrap_or_else(|error| {
    tracing::warn!(
      %error,
      "cargo audit produced no readable report; every bump will be filed \
       under Maintenance"
    );
    Advisories::new()
  })
}

/// Runs `cargo audit --json` and parses its report.  `cargo audit` exits
/// non-zero when it FINDS advisories, so the exit status cannot separate
/// "found some" from "audit broke".  Parseable JSON on stdout is the
/// success signal instead, so the status goes unexamined here.
fn audit_probe(workspace_dir: &Path) -> Result<Advisories, AuditProbeError> {
  Command::new("cargo")
    .args(["audit", "--json"])
    .current_dir(workspace_dir)
    .stderr(Stdio::null())
    .output()
    .map_err(AuditProbeError::from)
    .and_then(|output| String::from_utf8(output.stdout).map_err(Into::into))
    .and_then(|json| audit::parse_advisories(&json).map_err(Into::into))
}
