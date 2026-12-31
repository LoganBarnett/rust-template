//! rust-template-dependency-bump-lib — the engine behind the scheduled
//! dependency-bump flow.
//!
//! `cargo update` and `nix flake update` are the update signals.  They read the
//! crates index and the flake inputs directly, so no bot PR, comment command,
//! or GitHub product surface is involved.  The engine owns the working-tree
//! transformation: audit-informed classification, both updates, the holds,
//! changelog composition, and the TSV report.  The scheduled workflow,
//! reusable-dependency-bump.yml, owns every remote side effect: branch, commit,
//! PR, CI dispatch, merge.
//!
//! Policy lives in the workspace manifest under
//! `[workspace.metadata.dependency-bump]`; see [`holds`] for the v1 hold
//! table and tasks.org for the planned coupled/conditional rules.

mod audit;
mod cargo;
mod cargo_lock;
mod compose;
mod error;
mod flake;
mod flake_lock;
mod holds;
mod lockfile;
mod process;
mod run;

pub use audit::Advisories;
pub use compose::{AppliedBump, Entry, Heading};
pub use error::DependencyBumpError;
pub use holds::{Hold, HoldKind};
pub use lockfile::Bump;
pub use run::{run, BumpOutcome, Ecosystem, Preview, RunOptions};
pub use rust_template_foundation::logging::{LogFormat, LogLevel};
