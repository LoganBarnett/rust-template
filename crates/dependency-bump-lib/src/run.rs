//! The run itself: which lockfiles are bumped, in what order, and what is
//! written once they have moved.
//!
//! [`crate::cargo`] and [`crate::flake`] hold the two halves.  Every half
//! plans before any half updates.

use crate::cargo;
use crate::compose::AppliedBump;
use crate::error::DependencyBumpError;
use crate::flake;
use crate::holds::{self, Hold};
use crate::lockfile::Bump;
use crate::process;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A lockfile the engine can bump.  A run takes them in the order they are
/// declared here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ecosystem {
  /// `Cargo.lock`, through `cargo update`.
  Cargo,
  /// `flake.lock`, through `nix flake update`.
  Flake,
}

impl Ecosystem {
  fn tracked_lock(self) -> &'static TrackedLock {
    match self {
      Self::Cargo => &CARGO_LOCK,
      Self::Flake => &FLAKE_LOCK,
    }
  }

  /// Reads this ecosystem's lockfile and checks its holds.  Nothing is
  /// changed.
  fn plan(
    self,
    workspace_dir: &Path,
    held: &[Hold],
  ) -> Result<Plan, DependencyBumpError> {
    match self {
      Self::Cargo => cargo::plan(workspace_dir, held).map(Plan::Cargo),
      Self::Flake => flake::plan(workspace_dir, held).map(Plan::Flake),
    }
  }
}

/// What one ecosystem's half of a run works from.
enum Plan {
  Cargo(cargo::Plan),
  Flake(flake::Plan),
}

impl Plan {
  /// Runs the update and returns what moved.
  fn applied(&self) -> Result<Vec<AppliedBump>, DependencyBumpError> {
    match self {
      Self::Cargo(plan) => plan.applied(),
      Self::Flake(plan) => plan.applied(),
    }
  }

  /// Learns what an update would move.  Nothing is touched.
  fn previewed(&self) -> Result<Preview, DependencyBumpError> {
    match self {
      Self::Cargo(plan) => plan.previewed().map(|()| Preview::Narrated),
      Self::Flake(plan) => plan.previewed().map(Preview::Moves),
    }
  }
}

/// What a dry run learned about one ecosystem.
#[derive(Debug, Clone)]
pub enum Preview {
  /// The tool narrated its own preview to the terminal.
  Narrated,
  /// The moves an update would make.  The tool has no preview of its own,
  /// so these are left for the caller to narrate.
  Moves(Vec<Bump>),
}

impl Preview {
  /// The moves left for the caller to narrate.
  pub fn moves(&self) -> &[Bump] {
    match self {
      Self::Narrated => &[],
      Self::Moves(bumps) => bumps,
    }
  }
}

/// A lockfile as git tracks it: the name the errors give it, and the
/// pathspecs that must start clean.
struct TrackedLock {
  name: &'static str,
  pathspecs: &'static [&'static str],
}

const CARGO_LOCK: TrackedLock = TrackedLock {
  name: "Cargo.lock",
  pathspecs: &["Cargo.lock", ":(glob)**/Cargo.lock"],
};

const FLAKE_LOCK: TrackedLock = TrackedLock {
  name: "flake.lock",
  pathspecs: &["flake.lock"],
};

/// What a run was asked to do.
#[derive(Debug, Clone)]
pub struct RunOptions {
  /// Workspace to bump.  Its root holds Cargo.toml and both lockfiles.
  pub workspace_dir: PathBuf,
  /// Changelog file, relative to the workspace; skipped when absent.
  pub changelog_file: String,
  /// TSV report destination; `None` writes no report.
  pub report_file: Option<PathBuf>,
  /// The lockfiles to bump.
  pub ecosystems: BTreeSet<Ecosystem>,
  /// Preview what would move without touching anything.
  pub dry_run: bool,
}

/// What a run did.
#[derive(Debug, Clone)]
pub struct BumpOutcome {
  pub bumps: Vec<AppliedBump>,
  pub held: Vec<Hold>,
  pub changelog_updated: bool,
  /// What a dry run learned, one preview per ecosystem.  It is empty
  /// otherwise.
  pub previews: Vec<Preview>,
}

/// Runs the bump and reports what moved.  The report file is the only
/// machine contract — it is written empty when nothing moved, and not at
/// all on `dry_run`.
pub fn run(options: &RunOptions) -> Result<BumpOutcome, DependencyBumpError> {
  let held = holds::holds(&options.workspace_dir.join("Cargo.toml"))?;
  held.iter().for_each(|hold| {
    tracing::info!(
      kind = %hold.kind,
      name = %hold.name,
      reason = %hold.reason,
      "hold declared; this dependency will not advance"
    );
  });
  // Every plan is made before any update.  A bad hold in one ecosystem,
  // found after another's update, would leave half a bump in the working
  // tree.
  options
    .ecosystems
    .iter()
    .map(|ecosystem| ecosystem.plan(&options.workspace_dir, &held))
    .collect::<Result<Vec<_>, _>>()
    .and_then(|plans| {
      if options.dry_run {
        previewed_outcome(held, &plans)
      } else {
        applied_outcome(options, held, &plans)
      }
    })
}

/// The outcome of a dry run.
fn previewed_outcome(
  held: Vec<Hold>,
  plans: &[Plan],
) -> Result<BumpOutcome, DependencyBumpError> {
  plans
    .iter()
    .map(Plan::previewed)
    .collect::<Result<Vec<_>, _>>()
    .map(|previews| BumpOutcome {
      bumps: Vec::new(),
      held,
      changelog_updated: false,
      previews,
    })
}

/// The outcome of a run that lands its bumps in the working tree.
fn applied_outcome(
  options: &RunOptions,
  held: Vec<Hold>,
  plans: &[Plan],
) -> Result<BumpOutcome, DependencyBumpError> {
  // Every lockfile is checked before any update, for the same reason every
  // plan is made first.
  options.ecosystems.iter().try_for_each(|ecosystem| {
    require_clean_lockfile(&options.workspace_dir, ecosystem.tracked_lock())
  })?;
  let applied = plans
    .iter()
    .map(Plan::applied)
    .collect::<Result<Vec<_>, _>>()?
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();

  let changelog_updated = (!applied.is_empty())
    .then(|| {
      update_changelog(
        &options.workspace_dir,
        &options.changelog_file,
        &applied,
      )
    })
    .transpose()?
    .unwrap_or(false);

  options
    .report_file
    .as_deref()
    .map(|path| write_report(path, &applied))
    .transpose()?;

  Ok(BumpOutcome {
    bumps: applied,
    held,
    changelog_updated,
    previews: Vec::new(),
  })
}

/// The post-update lockfile diff is the report, so the lockfiles must
/// start clean or the report would claim someone else's changes.
fn require_clean_lockfile(
  workspace_dir: &Path,
  lock: &TrackedLock,
) -> Result<(), DependencyBumpError> {
  Command::new("git")
    .args(["diff", "--quiet", "--"])
    .args(lock.pathspecs)
    .current_dir(workspace_dir)
    .status()
    .map_err(|source| DependencyBumpError::LockfileCleanCheckError {
      lockfile: lock.name,
      source,
    })
    .and_then(|status| match status.code() {
      Some(0) => Ok(()),
      Some(1) => Err(DependencyBumpError::LockfileDirtyError {
        lockfile: lock.name,
      }),
      _ => Err(DependencyBumpError::LockfileCleanCheckFailedError {
        lockfile: lock.name,
        status,
      }),
    })
}

/// Inserts one entry per bump and then normalises the file the way a local
/// pre-commit treefmt would (org-fmt wraps long lines), so the composed
/// changelog does not churn a later commit's diff.  A workspace without
/// the changelog file skips composition — the bump commit stands without
/// it.
fn update_changelog(
  workspace_dir: &Path,
  changelog_file: &str,
  bumps: &[AppliedBump],
) -> Result<bool, DependencyBumpError> {
  if !workspace_dir.join(changelog_file).is_file() {
    tracing::warn!(
      changelog = changelog_file,
      "no changelog file here; skipping the changelog entries"
    );
    return Ok(false);
  }
  bumps
    .iter()
    .try_for_each(|bump| insert_entry(workspace_dir, changelog_file, bump))
    .and_then(|()| org_fmt(workspace_dir, changelog_file))
    .map(|()| true)
}

fn insert_entry(
  workspace_dir: &Path,
  changelog_file: &str,
  bump: &AppliedBump,
) -> Result<(), DependencyBumpError> {
  process::success(
    |source| DependencyBumpError::ChangelogInsertSpawnError {
      package: bump.name.clone(),
      source,
    },
    |status| DependencyBumpError::ChangelogInsertFailedError {
      package: bump.name.clone(),
      status,
    },
    Command::new("changelog-roller")
      .arg("insert-item")
      .arg("--input-file")
      .arg(changelog_file)
      .arg("--heading")
      .arg(bump.entry.heading.to_string())
      .arg("--body")
      .arg(&bump.entry.body)
      .arg("--in-place")
      .current_dir(workspace_dir),
  )
}

fn org_fmt(
  workspace_dir: &Path,
  changelog_file: &str,
) -> Result<(), DependencyBumpError> {
  let path = workspace_dir.join(changelog_file);
  process::success(
    |source| DependencyBumpError::OrgFmtSpawnError {
      path: path.clone(),
      source,
    },
    |status| DependencyBumpError::OrgFmtFailedError {
      path: path.clone(),
      status,
    },
    Command::new("org-fmt")
      .arg("--in-place")
      .arg(changelog_file)
      .current_dir(workspace_dir),
  )
}

/// Writes the TSV report: `name<TAB>from<TAB>to<TAB>heading` per bump, an
/// empty file when nothing moved.  The report is the scheduled workflow's
/// only contract with this tool; stdout narrates for humans and is never
/// parsed.
fn write_report(
  path: &Path,
  bumps: &[AppliedBump],
) -> Result<(), DependencyBumpError> {
  std::fs::write(
    path,
    bumps
      .iter()
      .map(|bump| {
        format!(
          "{}\t{}\t{}\t{}\n",
          bump.name, bump.from, bump.to, bump.entry.heading
        )
      })
      .collect::<String>(),
  )
  .map_err(|source| DependencyBumpError::ReportWriteError {
    path: path.to_path_buf(),
    source,
  })
}
