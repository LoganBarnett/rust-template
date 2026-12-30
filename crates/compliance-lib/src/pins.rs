//! Resolving the three foundation pins a spawn carries.
//!
//! A spawn consumes rust-template through two independently-pinned edges:
//! - the `rust-template-foundation` git dependency, whose resolved revision is
//!   recorded in the spawn's `Cargo.lock`, and
//! - the `foundation` flake input, whose revision is recorded in `flake.lock`.
//!
//! The template's own current `HEAD` is the third reference.  `pins-agree`
//! checks the two spawn edges against each other; `pins-current` checks them
//! against the template `HEAD`.  All three are read locally — no network.
//!
//! A spawn's workflow callers pin a release tag and not a revision.
//! `workflow-pins-agree` compares that tag with the release the two edges
//! belong to.  [`release_tag`] reads it from the template checkout's tags.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// The git glob for the tags the publish workflow cuts.
/// `scripts/test-template-lock.sh` matches releases the same way.
const RELEASE_TAGS: &str = "v[0-9]*";

/// The template's current `HEAD` commit, via `git rev-parse` run in
/// `template_dir`.  Returns `Err` with a human reason on any git failure.
pub fn template_head(template_dir: &Path) -> Result<String, String> {
  git_stdout(template_dir, &["rev-parse", "HEAD"])
}

/// The release tag the foundation revision `rev` belongs to.  It is read from
/// the tags of the checkout at `template_dir`.
///
/// A revision belongs to the first release that contains it.  The pin a spawn
/// copies is the parent of a release commit, so it carries no tag of its own.
/// A revision past every release takes the newest release it descends from.
/// A spawn emitted from an unreleased checkout sits there.
pub fn release_tag(template_dir: &Path, rev: &str) -> Result<String, String> {
  // The revision comes from a spawn's lock files and is handed to git as an
  // argument.  A commit id cannot be mistaken for an option.
  if rev.is_empty() || !rev.chars().all(|c| c.is_ascii_hexdigit()) {
    Err(format!("\"{rev}\" is not a commit id"))
  } else {
    git_stdout(
      template_dir,
      &[
        "tag",
        "--list",
        RELEASE_TAGS,
        "--contains",
        rev,
        "--sort=version:refname",
      ],
    )
    .and_then(|containing| {
      containing.lines().next().map_or_else(
        || {
          git_stdout(
            template_dir,
            &[
              "describe",
              "--tags",
              "--abbrev=0",
              "--match",
              RELEASE_TAGS,
              rev,
            ],
          )
        },
        |first| Ok(first.to_string()),
      )
    })
  }
}

/// The trimmed standard output of `git <args>` run in `dir`, or a human reason
/// it failed.
fn git_stdout(dir: &Path, args: &[&str]) -> Result<String, String> {
  // `current_dir` is used instead of git's `-C` so no short-only flag is
  // needed at all.
  Command::new("git")
    .current_dir(dir)
    .args(args)
    .output()
    .map_err(|error| format!("could not run git in {}: {error}", dir.display()))
    .and_then(|output| {
      if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
      } else {
        Err(format!(
          "git {} failed in {}: {}",
          args.join(" "),
          dir.display(),
          String::from_utf8_lossy(&output.stderr).trim()
        ))
      }
    })
}

#[derive(Debug, Deserialize)]
struct CargoLock {
  #[serde(default)]
  package: Vec<LockPackage>,
}

#[derive(Debug, Deserialize)]
struct LockPackage {
  name: String,
  #[serde(default)]
  source: Option<String>,
}

/// The foundation revision pinned in a spawn's `Cargo.lock` text, or `None`
/// when foundation is absent or not consumed as a git dependency (e.g. a path
/// override during local development).
pub fn cargo_foundation_rev(lock_text: &str) -> Result<Option<String>, String> {
  let lock: CargoLock = toml::from_str(lock_text)
    .map_err(|error| format!("could not parse Cargo.lock: {error}"))?;
  Ok(
    lock
      .package
      .into_iter()
      .find(|package| package.name == "rust-template-foundation")
      .and_then(|package| package.source)
      .and_then(|source| rev_from_git_source(&source)),
  )
}

/// A cargo git source looks like
/// `git+https://github.com/.../rust-template.git?...#<rev>`; the revision is
/// the fragment after `#`.
fn rev_from_git_source(source: &str) -> Option<String> {
  source.rsplit_once('#').map(|(_, rev)| rev.to_string())
}

#[derive(Debug, Deserialize)]
struct FlakeLock {
  #[serde(default)]
  nodes: BTreeMap<String, FlakeNode>,
}

#[derive(Debug, Deserialize)]
struct FlakeNode {
  #[serde(default)]
  locked: Option<FlakeLocked>,
}

#[derive(Debug, Deserialize)]
struct FlakeLocked {
  #[serde(default)]
  rev: Option<String>,
}

/// The foundation revision pinned by the `foundation` input in a spawn's
/// `flake.lock` text, or `None` when the input is absent.
pub fn flake_foundation_rev(lock_text: &str) -> Result<Option<String>, String> {
  let lock: FlakeLock = serde_json::from_str(lock_text)
    .map_err(|error| format!("could not parse flake.lock: {error}"))?;
  Ok(
    lock
      .nodes
      .get("foundation")
      .and_then(|node| node.locked.as_ref())
      .and_then(|locked| locked.rev.clone()),
  )
}

/// A template checkout for tests.  Its history is shaped like the real one.
#[cfg(test)]
pub(crate) mod fixture {
  use std::path::Path;
  use std::process::Command;

  /// A repository whose every merge commit is followed by the release commit
  /// that carries the tag.  One merge at the end has no release yet.
  pub(crate) struct TemplateRepo {
    pub(crate) dir: tempfile::TempDir,
    /// The parent of the `v0.9.0` release commit.
    pub(crate) first_merge: String,
    /// The commit `v0.9.0` tags.
    pub(crate) first_release: String,
    /// The parent of the `v0.10.0` release commit.
    pub(crate) second_merge: String,
    /// A commit no release contains.
    pub(crate) unreleased: String,
  }

  /// The flake checks run the tests in a sandbox that has no git.
  pub(crate) fn git_missing() -> bool {
    Command::new("git").arg("--version").output().is_err()
  }

  /// `v0.9.0` sorts after `v0.10.0` as text and before it as a version.
  pub(crate) fn template_repo() -> TemplateRepo {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    git(path, &["init", "--quiet"]);
    let first_merge = commit(path, "first change");
    let first_release = release(path, "v0.9.0");
    let second_merge = commit(path, "second change");
    release(path, "v0.10.0");
    let unreleased = commit(path, "third change");
    TemplateRepo {
      dir,
      first_merge,
      first_release,
      second_merge,
      unreleased,
    }
  }

  fn commit(dir: &Path, message: &str) -> String {
    git(dir, &["commit", "--allow-empty", "--message", message]);
    git(dir, &["rev-parse", "HEAD"])
  }

  fn release(dir: &Path, tag: &str) -> String {
    let rev = commit(dir, &format!("chore: release {tag}"));
    git(dir, &["tag", "--annotate", tag, "--message", tag]);
    rev
  }

  /// Runs git with the host's configuration left out.  A signing key or a
  /// hooks path there would reach these commits.
  fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
      .current_dir(dir)
      .args(args)
      .env("GIT_CONFIG_GLOBAL", "/dev/null")
      .env("GIT_CONFIG_NOSYSTEM", "1")
      .env("GIT_AUTHOR_NAME", "Test")
      .env("GIT_AUTHOR_EMAIL", "test@example.com")
      .env("GIT_COMMITTER_NAME", "Test")
      .env("GIT_COMMITTER_EMAIL", "test@example.com")
      .output()
      .unwrap();
    assert!(
      output.status.success(),
      "git {args:?} failed: {}",
      String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
  }
}

#[cfg(test)]
mod tests {
  use super::fixture::{git_missing, template_repo};
  use super::*;

  #[test]
  fn a_release_commit_belongs_to_its_own_release() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    assert_eq!(
      release_tag(repo.dir.path(), &repo.first_release),
      Ok("v0.9.0".to_string())
    );
  }

  #[test]
  fn the_parent_of_a_release_commit_belongs_to_that_release() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    // Both releases contain the first merge.  The earlier one wins.
    assert_eq!(
      release_tag(repo.dir.path(), &repo.first_merge),
      Ok("v0.9.0".to_string())
    );
    assert_eq!(
      release_tag(repo.dir.path(), &repo.second_merge),
      Ok("v0.10.0".to_string())
    );
  }

  #[test]
  fn a_revision_past_every_release_takes_the_newest_one_behind_it() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    assert_eq!(
      release_tag(repo.dir.path(), &repo.unreleased),
      Ok("v0.10.0".to_string())
    );
  }

  #[test]
  fn a_revision_the_checkout_lacks_is_an_error() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    let absent = "0123456789abcdef0123456789abcdef01234567";
    assert!(release_tag(repo.dir.path(), absent).is_err());
  }

  #[test]
  fn text_that_is_no_commit_id_never_reaches_git() {
    let nowhere = Path::new("/nonexistent");
    assert_eq!(
      release_tag(nowhere, "--output=x"),
      Err("\"--output=x\" is not a commit id".to_string())
    );
  }

  #[test]
  fn extracts_cargo_git_rev() {
    let lock = r#"
[[package]]
name = "rust-template-foundation"
version = "0.10.0"
source = "git+https://github.com/LoganBarnett/rust-template.git#abc123def"
"#;
    assert_eq!(
      cargo_foundation_rev(lock).unwrap(),
      Some("abc123def".to_string())
    );
  }

  #[test]
  fn cargo_path_dependency_has_no_rev() {
    let lock = r#"
[[package]]
name = "rust-template-foundation"
version = "0.10.0"
"#;
    assert_eq!(cargo_foundation_rev(lock).unwrap(), None);
  }

  #[test]
  fn extracts_flake_rev() {
    let lock = r#"
{
  "nodes": {
    "foundation": { "locked": { "rev": "abc123def", "type": "github" } },
    "nixpkgs": { "locked": { "rev": "999" } }
  },
  "root": "root",
  "version": 7
}
"#;
    assert_eq!(
      flake_foundation_rev(lock).unwrap(),
      Some("abc123def".to_string())
    );
  }

  #[test]
  fn missing_flake_foundation_input_is_none() {
    let lock = r#"{ "nodes": { "nixpkgs": {} }, "version": 7 }"#;
    assert_eq!(flake_foundation_rev(lock).unwrap(), None);
  }
}
