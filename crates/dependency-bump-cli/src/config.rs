//! Staged configuration for the dependency bumper.
//!
//! Built on the foundation `MergeConfig` convention: each field becomes a
//! `--kebab-case` CLI flag (with a config-file and env-var
//! source), and `#[foundation_main]` resolves the layered `Config` before
//! `main` runs.
//!
//! `--report-file` is a `String` (empty means "no report") rather than an
//! `Option<String>` because `MergeConfig` already wraps every field in
//! `Option` for the CLI layer, and a double `Option` parses awkwardly.

use rust_template_dependency_bump_lib::{
  Ecosystem as Lockfile, LogFormat, LogLevel,
};
use rust_template_foundation::MergeConfig;
use std::collections::BTreeSet;

/// Which lockfiles a run bumps.
#[derive(
  Debug,
  Clone,
  Copy,
  Default,
  PartialEq,
  Eq,
  clap::ValueEnum,
  serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Ecosystem {
  /// Both lockfiles.
  #[default]
  All,
  /// `Cargo.lock` alone, through `cargo update`.
  Cargo,
  /// `flake.lock` alone, through `nix flake update`.
  Flake,
}

/// The lockfiles the flag selects.  `all` is a convenience of the command
/// line.  The engine knows only the lockfiles themselves.
impl From<Ecosystem> for BTreeSet<Lockfile> {
  fn from(ecosystem: Ecosystem) -> Self {
    match ecosystem {
      Ecosystem::All => Self::from([Lockfile::Cargo, Lockfile::Flake]),
      Ecosystem::Cargo => Self::from([Lockfile::Cargo]),
      Ecosystem::Flake => Self::from([Lockfile::Flake]),
    }
  }
}

#[derive(Debug, Clone, MergeConfig)]
pub struct Config {
  #[merge_config(common)]
  pub log_level: LogLevel,
  #[merge_config(common)]
  pub log_format: LogFormat,
  /// Which lockfiles to bump: `all`, `cargo`, or `flake`.
  #[merge_config(default = "Ecosystem::All")]
  pub ecosystem: Ecosystem,
  /// Changelog file to update; skipped with a notice when absent.
  #[merge_config(default = "\"CHANGELOG.org\".to_string()")]
  pub changelog: String,
  /// TSV report destination (empty = no report file).
  #[merge_config(default = "String::new()")]
  pub report_file: String,
  /// Workspace to bump (default: the current directory).
  #[merge_config(default = "\".\".to_string()")]
  pub workspace_dir: String,
  /// Preview what would move without touching anything.
  #[merge_config(default = "false")]
  pub dry_run: bool,
}
