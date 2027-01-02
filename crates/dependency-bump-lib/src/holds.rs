//! The hold table: crates and flake inputs the bump must not advance,
//! declared under `[workspace.metadata.dependency-bump]` in the workspace
//! manifest.
//!
//! A hold carries a mandatory reason so the "why" travels with the "what":
//! every run reports the held set, and a hold with no justification cannot
//! exist.  Richer rules (bump A only alongside B; hold until an issue's
//! fix ships in a release tag) are planned on this same table — see
//! tasks.org.

use crate::error::DependencyBumpError;
use serde::Deserialize;
use std::fmt;
use std::path::Path;

/// Which lockfile a hold speaks of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HoldKind {
  /// A package in `Cargo.lock`.
  Crate,
  /// A direct input of the flake in `flake.lock`.  A nested input follows
  /// its parent's lock, so it cannot be held alone.
  FlakeInput,
}

impl fmt::Display for HoldKind {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(match self {
      HoldKind::Crate => "crate",
      HoldKind::FlakeInput => "flake input",
    })
  }
}

/// One held dependency: excluded from the bump until a human lifts the hold.
#[derive(Debug, Clone, Deserialize)]
pub struct Hold {
  /// Spelled `type` in the manifest.
  #[serde(rename = "type")]
  pub kind: HoldKind,
  /// The lockfile package or the flake input held where it is.
  pub name: String,
  /// Why the hold exists; surfaced in every run's output.
  pub reason: String,
}

/// The `[workspace.metadata.dependency-bump]` table shape.
#[derive(Debug, Default, Deserialize)]
struct Policy {
  #[serde(default)]
  hold: Vec<Hold>,
}

/// Reads the hold set from the workspace manifest.  A manifest without the
/// metadata table holds nothing — that is the common case, not an error.
pub fn holds(manifest_path: &Path) -> Result<Vec<Hold>, DependencyBumpError> {
  std::fs::read_to_string(manifest_path)
    .map_err(|source| DependencyBumpError::WorkspaceManifestReadError {
      path: manifest_path.to_path_buf(),
      source,
    })
    .and_then(|manifest| {
      parse_holds(&manifest).map_err(|source| {
        DependencyBumpError::HoldTableParseError {
          path: manifest_path.to_path_buf(),
          source,
        }
      })
    })
}

fn parse_holds(manifest: &str) -> Result<Vec<Hold>, toml::de::Error> {
  toml::from_str::<toml::Value>(manifest).and_then(|value| {
    value
      .get("workspace")
      .and_then(|workspace| workspace.get("metadata"))
      .and_then(|metadata| metadata.get("dependency-bump"))
      .cloned()
      .map_or(Ok(Vec::new()), |policy| {
        policy.try_into::<Policy>().map(|parsed| parsed.hold)
      })
  })
}

/// The holds that speak of one lockfile.
pub fn of_kind(kind: HoldKind, held: &[Hold]) -> impl Iterator<Item = &Hold> {
  held.iter().filter(move |hold| hold.kind == kind)
}

/// The first hold of `kind` that names nothing locked.  Such a hold is a
/// misspelling, and the dependency it meant to keep back would move.
pub fn unmatched(
  kind: HoldKind,
  is_locked: impl Fn(&str) -> bool,
  held: &[Hold],
) -> Option<&Hold> {
  of_kind(kind, held).find(|hold| !is_locked(&hold.name))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hold(kind: HoldKind, name: &str) -> Hold {
    Hold {
      kind,
      name: name.to_string(),
      reason: "for the test".to_string(),
    }
  }

  #[test]
  fn a_hold_that_names_nothing_locked_is_unmatched() {
    let held = [hold(HoldKind::Crate, "libc"), hold(HoldKind::Crate, "lbic")];
    let found = unmatched(HoldKind::Crate, |name| name == "libc", &held);
    assert_eq!(found.map(|hold| hold.name.as_str()), Some("lbic"));
  }

  #[test]
  fn a_hold_of_another_kind_is_not_judged() {
    let held = [hold(HoldKind::FlakeInput, "nixpkgs")];
    assert!(unmatched(HoldKind::Crate, |_| false, &held).is_none());
  }

  #[test]
  fn parses_holds_of_each_type_with_reasons() {
    let manifest = r#"
      [workspace.metadata.dependency-bump]
      hold = [
        { type = "crate", name = "libc", reason = "waiting on a fix" },
        { type = "flake-input", name = "nixpkgs", reason = "breaks Elm" },
      ]
    "#;
    let holds = parse_holds(manifest).unwrap();
    assert_eq!(holds.len(), 2);
    assert_eq!(holds[0].kind, HoldKind::Crate);
    assert_eq!(holds[0].name, "libc");
    assert_eq!(holds[0].reason, "waiting on a fix");
    assert_eq!(holds[1].kind, HoldKind::FlakeInput);
    assert_eq!(holds[1].name, "nixpkgs");
  }

  #[test]
  fn missing_table_means_no_holds() {
    let manifest = r#"
      [workspace]
      members = []
    "#;
    assert!(parse_holds(manifest).unwrap().is_empty());
  }

  #[test]
  fn empty_hold_list_means_no_holds() {
    let manifest = r#"
      [workspace.metadata.dependency-bump]
      hold = []
    "#;
    assert!(parse_holds(manifest).unwrap().is_empty());
  }

  #[test]
  fn a_hold_without_a_reason_is_an_error() {
    let manifest = r#"
      [workspace.metadata.dependency-bump]
      hold = [{ type = "crate", name = "libc" }]
    "#;
    assert!(parse_holds(manifest).is_err());
  }

  #[test]
  fn a_hold_without_a_type_is_an_error() {
    let manifest = r#"
      [workspace.metadata.dependency-bump]
      hold = [{ package = "libc", reason = "waiting on a fix" }]
    "#;
    assert!(parse_holds(manifest).is_err());
  }

  #[test]
  fn a_hold_of_an_unknown_type_is_an_error() {
    let manifest = r#"
      [workspace.metadata.dependency-bump]
      hold = [{ type = "gem", name = "rake", reason = "wrong tool" }]
    "#;
    assert!(parse_holds(manifest).is_err());
  }

  #[test]
  fn malformed_manifest_is_an_error() {
    assert!(parse_holds("not toml [").is_err());
  }
}
