//! Semantic, per-operation errors for the dependency-bump engine.

use std::path::PathBuf;
use std::process::ExitStatus;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DependencyBumpError {
  #[error("could not read the workspace manifest {path}: {source}")]
  WorkspaceManifestReadError {
    path: PathBuf,
    source: std::io::Error,
  },
  #[error("could not parse the hold table in {path}: {source}")]
  HoldTableParseError {
    path: PathBuf,
    source: toml::de::Error,
  },
  #[error("could not read the lockfile {path}: {source}")]
  LockfileReadError {
    path: PathBuf,
    source: std::io::Error,
  },
  #[error("could not parse the lockfile {path}: {source}")]
  LockfileParseError {
    path: PathBuf,
    source: toml::de::Error,
  },
  #[error("could not parse the flake lock {path}: {source}")]
  FlakeLockParseError {
    path: PathBuf,
    source: serde_json::Error,
  },
  #[error("could not run git to verify {lockfile} is clean: {source}")]
  LockfileCleanCheckError {
    lockfile: &'static str,
    source: std::io::Error,
  },
  #[error(
    "git could not report the state of {lockfile} (exited with {status})"
  )]
  LockfileCleanCheckFailedError {
    lockfile: &'static str,
    status: ExitStatus,
  },
  #[error(
    "{lockfile} already has uncommitted changes; commit or restore them \
     first so the bump report reflects only this run"
  )]
  LockfileDirtyError { lockfile: &'static str },
  #[error(
    "the hold on crate {package} names no package locked in {path}; \
     correct the name or drop the hold"
  )]
  CrateHoldUnknownPackageError { package: String, path: PathBuf },
  #[error("could not run cargo update: {source}")]
  CargoUpdateSpawnError { source: std::io::Error },
  #[error("cargo update exited with {status}")]
  CargoUpdateFailedError { status: ExitStatus },
  #[error(
    "could not run cargo update to re-pin held package {package}: {source}"
  )]
  HoldRepinSpawnError {
    package: String,
    source: std::io::Error,
  },
  #[error("re-pinning held package {package} exited with {status}")]
  HoldRepinFailedError { package: String, status: ExitStatus },
  #[error(
    "held package {package} moved from {from} to {to} and the re-pin did \
     not put it back; cargo reported success and changed nothing"
  )]
  HoldRepinIneffectiveError {
    package: String,
    from: String,
    to: String,
  },
  #[error(
    "the hold on flake input {input} names no direct input locked in \
     {path}; correct the name or drop the hold"
  )]
  FlakeHoldUnknownInputError { input: String, path: PathBuf },
  #[error("could not run nix flake update: {source}")]
  FlakeUpdateSpawnError { source: std::io::Error },
  #[error("nix flake update exited with {status}")]
  FlakeUpdateFailedError { status: ExitStatus },
  #[error(
    "could not create a scratch directory for the flake lock preview: \
     {source}"
  )]
  FlakePreviewDirError { source: std::io::Error },
  #[error(
    "could not copy the flake lock {from} to {to} for the preview: {source}"
  )]
  FlakePreviewCopyError {
    from: PathBuf,
    to: PathBuf,
    source: std::io::Error,
  },
  #[error("could not run changelog-roller for the {package} bump: {source}")]
  ChangelogInsertSpawnError {
    package: String,
    source: std::io::Error,
  },
  #[error("changelog-roller for the {package} bump exited with {status}")]
  ChangelogInsertFailedError { package: String, status: ExitStatus },
  #[error("could not run org-fmt on {path}: {source}")]
  OrgFmtSpawnError {
    path: PathBuf,
    source: std::io::Error,
  },
  #[error("org-fmt on {path} exited with {status}")]
  OrgFmtFailedError { path: PathBuf, status: ExitStatus },
  #[error("could not write the bump report to {path}: {source}")]
  ReportWriteError {
    path: PathBuf,
    source: std::io::Error,
  },
}
