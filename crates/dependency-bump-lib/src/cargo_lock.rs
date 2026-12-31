//! Cargo.lock snapshots.
//!
//! Parsing the TOML rather than scraping a diff keeps multi-version packages
//! and formatting noise out of the signal.

use crate::error::DependencyBumpError;
use crate::lockfile::Snapshot;
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Deserialize)]
struct Lockfile {
  #[serde(default)]
  package: Vec<LockedPackage>,
}

#[derive(Debug, Deserialize)]
struct LockedPackage {
  name: String,
  version: String,
}

/// Parses the lockfile into a snapshot of resolved versions.
pub fn snapshot(lockfile_path: &Path) -> Result<Snapshot, DependencyBumpError> {
  std::fs::read_to_string(lockfile_path)
    .map_err(|source| DependencyBumpError::LockfileReadError {
      path: lockfile_path.to_path_buf(),
      source,
    })
    .and_then(|text| {
      toml::from_str::<Lockfile>(&text).map_err(|source| {
        DependencyBumpError::LockfileParseError {
          path: lockfile_path.to_path_buf(),
          source,
        }
      })
    })
    .map(|lockfile| {
      lockfile.package.into_iter().fold(
        Snapshot::new(),
        |mut snapshot, package| {
          snapshot
            .entry(package.name)
            .or_default()
            .push(package.version);
          snapshot
        },
      )
    })
    .map(|mut snapshot| {
      snapshot.values_mut().for_each(|versions| versions.sort());
      snapshot
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_a_lockfile_into_a_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Cargo.lock");
    std::fs::write(
      &path,
      r#"
        version = 4

        [[package]]
        name = "serde"
        version = "1.0.200"

        [[package]]
        name = "syn"
        version = "2.0.60"

        [[package]]
        name = "syn"
        version = "1.0.109"
      "#,
    )
    .unwrap();
    let snapshot = snapshot(&path).unwrap();
    assert_eq!(snapshot["serde"], vec!["1.0.200"]);
    assert_eq!(snapshot["syn"], vec!["1.0.109", "2.0.60"]);
  }
}
