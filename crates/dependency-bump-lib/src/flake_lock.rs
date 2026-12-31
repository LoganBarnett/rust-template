//! Flake lock snapshots and the input diff.
//!
//! The engine reads flake.lock before and after `nix flake update` and
//! derives what moved from the two snapshots.  An input is known by its path
//! from the root, such as `foundation/nixpkgs`.  The node keys in the lock
//! are not stable names: nix renumbers `nixpkgs_2` freely between writes.

use crate::lockfile::{self, Bump, Snapshot};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Git's default abbreviation of a revision.
const REVISION_ABBREVIATION: usize = 7;

/// The parts of a flake.lock the bump reads.
#[derive(Debug, Deserialize)]
pub struct FlakeLock {
  root: String,
  nodes: BTreeMap<String, Node>,
}

#[derive(Debug, Deserialize)]
struct Node {
  #[serde(default)]
  inputs: BTreeMap<String, InputRef>,
  locked: Option<Locked>,
}

/// What an input of a node points at.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum InputRef {
  /// The key of the node this input locks.
  Node(String),
  /// A `follows` path to an input locked elsewhere.  That input is reported
  /// under its own path, so a follower is never walked.
  #[expect(
    dead_code,
    reason = "The path is parsed so that an array matches this variant.  \
              Nothing reads it."
  )]
  Follows(Vec<String>),
}

#[derive(Debug, Deserialize)]
struct Locked {
  rev: Option<String>,
  #[serde(rename = "narHash")]
  nar_hash: Option<String>,
}

impl Locked {
  /// What tells one locked state from the next: the revision, or the content
  /// hash for an input that has none, such as a tarball.
  fn identity(&self) -> Option<&String> {
    self.rev.as_ref().or(self.nar_hash.as_ref())
  }
}

impl FlakeLock {
  /// The inputs `nix flake update` can move by name: the direct inputs that
  /// lock a node of their own.
  pub fn root_inputs(&self) -> Vec<String> {
    self
      .locking_inputs(&self.root)
      .map(|(name, _)| name.clone())
      .collect()
  }

  /// The locked identity of every input, keyed by its path from the root.
  pub fn snapshot(&self) -> Snapshot {
    self.locked_under("", &self.root).into_iter().collect()
  }

  /// The inputs of a node that lock a node of their own, with that node's
  /// key.
  fn locking_inputs<'a>(
    &'a self,
    node_key: &str,
  ) -> impl Iterator<Item = (&'a String, &'a String)> {
    self
      .nodes
      .get(node_key)
      .into_iter()
      .flat_map(|node| &node.inputs)
      .filter_map(|(name, input)| match input {
        InputRef::Node(key) => Some((name, key)),
        InputRef::Follows(_) => None,
      })
  }

  fn locked_under(
    &self,
    prefix: &str,
    node_key: &str,
  ) -> Vec<(String, Vec<String>)> {
    self
      .locking_inputs(node_key)
      .flat_map(|(name, key)| {
        let path = format!("{prefix}{name}");
        self
          .nodes
          .get(key)
          .and_then(|node| node.locked.as_ref())
          .and_then(Locked::identity)
          .map(|identity| (path.clone(), vec![identity.clone()]))
          .into_iter()
          .chain(self.locked_under(&format!("{path}/"), key))
          .collect::<Vec<_>>()
      })
      .collect()
  }
}

/// Parses the text of a flake.lock.
pub fn parsed(text: &str) -> Result<FlakeLock, serde_json::Error> {
  serde_json::from_str(text)
}

/// The inputs that moved between two snapshots, as the report names them.
///
/// An input that moved carries its whole subtree with it, so the inputs
/// beneath it get no row of their own.  A nested input that moved under an
/// unmoved parent does get one.  Otherwise a lock change could land with no
/// row to account for it.
pub fn bumps_between(before: &Snapshot, after: &Snapshot) -> Vec<Bump> {
  let moved = lockfile::bumps_between(before, after);
  moved
    .iter()
    .filter(|bump| {
      !moved
        .iter()
        .any(|other| is_beneath(&bump.name, &other.name))
    })
    .map(|bump| Bump {
      name: format!("flake input {}", bump.name),
      from: abbreviated(&bump.from).to_string(),
      to: abbreviated(&bump.to).to_string(),
    })
    .collect()
}

/// Whether the input at `path` sits anywhere beneath the one at `ancestor`.
fn is_beneath(path: &str, ancestor: &str) -> bool {
  path
    .strip_prefix(ancestor)
    .is_some_and(|rest| rest.starts_with('/'))
}

/// A revision cut to git's abbreviation.  A content hash is not a revision
/// and passes through whole.
fn abbreviated(identity: &str) -> &str {
  identity
    .get(..REVISION_ABBREVIATION)
    .filter(|_| identity.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .unwrap_or(identity)
}

#[cfg(test)]
mod tests {
  use super::*;

  const ALPHA_ONE: &str = "1111111111111111111111111111111111111111";
  const ALPHA_TWO: &str = "2222222222222222222222222222222222222222";
  const NESTED_ONE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
  const NESTED_TWO: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

  /// A lock whose root has `alpha`, which itself has `nested`, and a
  /// `follower` that follows `alpha/nested`.
  fn lock(alpha: &str, nested: &str) -> FlakeLock {
    parsed(&format!(
      r#"{{
        "version": 7,
        "root": "root",
        "nodes": {{
          "root": {{
            "inputs": {{
              "alpha": "alpha_2",
              "follower": ["alpha", "nested"]
            }}
          }},
          "alpha_2": {{
            "inputs": {{ "nested": "nested" }},
            "locked": {{ "rev": "{alpha}", "narHash": "sha256-alpha" }}
          }},
          "nested": {{
            "locked": {{ "rev": "{nested}", "narHash": "sha256-nested" }}
          }}
        }}
      }}"#
    ))
    .unwrap()
  }

  fn bump(name: &str, from: &str, to: &str) -> Bump {
    Bump {
      name: name.to_string(),
      from: from.to_string(),
      to: to.to_string(),
    }
  }

  #[test]
  fn the_root_inputs_leave_out_a_follower() {
    assert_eq!(lock(ALPHA_ONE, NESTED_ONE).root_inputs(), vec!["alpha"]);
  }

  #[test]
  fn the_snapshot_keys_each_input_by_its_path() {
    let snapshot = lock(ALPHA_ONE, NESTED_ONE).snapshot();
    assert_eq!(
      snapshot.keys().collect::<Vec<_>>(),
      vec!["alpha", "alpha/nested"]
    );
    assert_eq!(snapshot["alpha"], vec![ALPHA_ONE]);
    assert_eq!(snapshot["alpha/nested"], vec![NESTED_ONE]);
  }

  #[test]
  fn a_moved_input_is_a_bump_at_the_short_revision() {
    assert_eq!(
      bumps_between(
        &lock(ALPHA_ONE, NESTED_ONE).snapshot(),
        &lock(ALPHA_TWO, NESTED_ONE).snapshot(),
      ),
      vec![bump("flake input alpha", "1111111", "2222222")]
    );
  }

  #[test]
  fn an_input_beneath_a_moved_input_gets_no_row() {
    assert_eq!(
      bumps_between(
        &lock(ALPHA_ONE, NESTED_ONE).snapshot(),
        &lock(ALPHA_TWO, NESTED_TWO).snapshot(),
      ),
      vec![bump("flake input alpha", "1111111", "2222222")]
    );
  }

  #[test]
  fn an_input_that_moved_beneath_an_unmoved_input_gets_a_row() {
    assert_eq!(
      bumps_between(
        &lock(ALPHA_ONE, NESTED_ONE).snapshot(),
        &lock(ALPHA_ONE, NESTED_TWO).snapshot(),
      ),
      vec![bump("flake input alpha/nested", "aaaaaaa", "bbbbbbb")]
    );
  }

  #[test]
  fn an_unmoved_lock_has_no_bumps() {
    let snapshot = lock(ALPHA_ONE, NESTED_ONE).snapshot();
    assert!(bumps_between(&snapshot, &snapshot).is_empty());
  }

  #[test]
  fn an_input_with_no_revision_is_known_by_its_content_hash() {
    let lock = |hash: &str| {
      parsed(&format!(
        r#"{{
          "root": "root",
          "nodes": {{
            "root": {{ "inputs": {{ "tarball": "tarball" }} }},
            "tarball": {{ "locked": {{ "narHash": "{hash}" }} }}
          }}
        }}"#
      ))
      .unwrap()
      .snapshot()
    };
    assert_eq!(
      bumps_between(&lock("sha256-one"), &lock("sha256-two")),
      vec![bump("flake input tarball", "sha256-one", "sha256-two")]
    );
  }

  #[test]
  fn a_malformed_lock_is_an_error() {
    assert!(parsed("not json {").is_err());
  }
}
