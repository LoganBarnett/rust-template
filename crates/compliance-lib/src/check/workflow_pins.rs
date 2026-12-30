//! The `workflow-pins-agree` kind.  A spawn's workflow callers are its third
//! foundation pin.  Each one names a release tag because `uses:` takes no
//! expression.  This kind compares that tag with the release the two lock file
//! pins belong to.

use super::{
  pins, read_file, relative_display, walk_files, FileRead, Pins, Verdict,
};
use crate::pins::release_tag;
use std::collections::BTreeSet;
use std::path::Path;

/// What marks a call into rust-template's reusable workflows.  It leaves the
/// owner out so a fork may call its own copy.  The `*-uses-reusable` checks do
/// the same.
const REUSABLE_WORKFLOWS: &str = "rust-template/.github/workflows/";

/// One job that calls a rust-template reusable workflow.
#[derive(Debug, PartialEq, Eq)]
struct WorkflowCall {
  /// The caller's path under the spawn root.
  file: String,
  job: String,
  /// The reusable workflow's file name.
  workflow: String,
  /// What follows the `@`.  It is empty when the call names no ref.
  git_ref: String,
}

/// Pass when every call into rust-template's reusable workflows names the
/// release both foundation pins belong to.
pub(super) fn workflow_pins_agree(dir: &Path, template_dir: &Path) -> Verdict {
  match pins(dir) {
    Pins::Skip(reason) => Verdict::Skip { reason },
    Pins::Error(detail) => Verdict::Error { detail },
    Pins::Both { cargo, flake } => workflow_calls(dir)
      .and_then(|calls| {
        pinned_release(template_dir, &cargo, &flake)
          .map(|release| agreement(&calls, &release))
      })
      .unwrap_or_else(|verdict| verdict),
  }
}

/// Every call the spawn's workflows make into rust-template's reusable
/// workflows.  They come in file order.  An error is the verdict that ends the
/// check early.
fn workflow_calls(dir: &Path) -> Result<Vec<WorkflowCall>, Verdict> {
  walk_files(&dir.join(".github/workflows"))
    .into_iter()
    .filter(|path| is_workflow(path))
    .collect::<BTreeSet<_>>()
    .into_iter()
    .map(|path| file_calls(dir, &path))
    .collect::<Result<Vec<_>, _>>()
    .map(|calls| calls.into_iter().flatten().collect::<Vec<_>>())
    .and_then(|calls| {
      if calls.is_empty() {
        Err(Verdict::Skip {
          reason: "no workflow calls a rust-template reusable workflow"
            .to_string(),
        })
      } else {
        Ok(calls)
      }
    })
}

fn is_workflow(path: &Path) -> bool {
  path
    .extension()
    .and_then(|extension| extension.to_str())
    .is_some_and(|extension| ["yml", "yaml"].contains(&extension))
}

fn file_calls(dir: &Path, path: &Path) -> Result<Vec<WorkflowCall>, Verdict> {
  match read_file(path) {
    FileRead::Found(text) => calls_in(&relative_display(dir, path), &text)
      .map_err(|detail| Verdict::Fail { detail }),
    // The walk listed the file, so it has been removed since.
    FileRead::Missing => Ok(Vec::new()),
    FileRead::Error(detail) => Err(Verdict::Error { detail }),
  }
}

/// The calls the workflow text of `file` makes.  Only a job can call a
/// reusable workflow, so no step is read.
fn calls_in(file: &str, text: &str) -> Result<Vec<WorkflowCall>, String> {
  yaml_rust2::YamlLoader::load_from_str(text)
    .map_err(|error| format!("{file}: invalid YAML: {error}"))
    .map(|docs| {
      docs
        .first()
        .and_then(|doc| doc["jobs"].as_hash())
        .into_iter()
        .flatten()
        .filter_map(|(job, body)| {
          let (workflow, git_ref) = reusable_call(body["uses"].as_str()?)?;
          Some(WorkflowCall {
            file: file.to_string(),
            job: job.as_str()?.to_string(),
            workflow: workflow.to_string(),
            git_ref: git_ref.to_string(),
          })
        })
        .collect()
    })
}

/// The reusable workflow and the ref a `uses:` value names.  It is `None`
/// unless the value calls into rust-template.  A call with no `@` names an
/// empty ref.
fn reusable_call(uses: &str) -> Option<(&str, &str)> {
  uses
    .split_once(REUSABLE_WORKFLOWS)
    .map(|(_, call)| call.split_once('@').unwrap_or((call, "")))
}

/// The one release both pins belong to.  An error is the verdict that ends
/// the check early.
fn pinned_release(
  template_dir: &Path,
  cargo: &str,
  flake: &str,
) -> Result<String, Verdict> {
  let release = |rev: &str| {
    release_tag(template_dir, rev).map_err(|reason| Verdict::Error {
      detail: format!(
        "no release found for the foundation pin {rev}: {reason}.  Fetch \
         the template's commits and tags."
      ),
    })
  };
  release(cargo).and_then(|cargo_release| {
    release(flake).and_then(|flake_release| {
      if cargo_release == flake_release {
        Ok(cargo_release)
      } else {
        Err(Verdict::Fail {
          detail: format!(
            "the Cargo.lock pin belongs to {cargo_release}; the flake.lock \
             pin belongs to {flake_release}"
          ),
        })
      }
    })
  })
}

fn agreement(calls: &[WorkflowCall], release: &str) -> Verdict {
  let strays = calls
    .iter()
    .filter(|call| call.git_ref != release)
    .map(|call| {
      format!(
        "{} job {} calls {} at \"{}\"",
        call.file, call.job, call.workflow, call.git_ref
      )
    })
    .collect::<Vec<_>>();
  if strays.is_empty() {
    Verdict::Pass
  } else {
    Verdict::Fail {
      detail: format!(
        "the foundation pins belong to {release}, but {}",
        strays.join("; ")
      ),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::pins::fixture::{git_missing, template_repo};

  /// Writes a spawn whose lock files pin the two revisions.  With a ref it
  /// also gets one caller at that ref.
  fn write_spawn(dir: &Path, cargo: &str, flake: &str, git_ref: Option<&str>) {
    std::fs::write(
      dir.join("Cargo.lock"),
      format!(
        "[[package]]\nname = \"rust-template-foundation\"\nversion = \
         \"0.1.0\"\nsource = \
         \"git+https://github.com/LoganBarnett/rust-template.git#{cargo}\"\n"
      ),
    )
    .unwrap();
    std::fs::write(
      dir.join("flake.lock"),
      format!(
        "{{\"nodes\": {{\"foundation\": {{\"locked\": {{\"rev\": \
         \"{flake}\"}}}}}}}}\n"
      ),
    )
    .unwrap();
    if let Some(git_ref) = git_ref {
      let workflows = dir.join(".github/workflows");
      std::fs::create_dir_all(&workflows).unwrap();
      std::fs::write(
        workflows.join("ci.yml"),
        format!(
          "jobs:\n  ci:\n    uses: \
           LoganBarnett/rust-template/.github/workflows/reusable-ci.\
           yml@{git_ref}\n"
        ),
      )
      .unwrap();
    }
  }

  #[test]
  fn a_call_names_its_workflow_and_ref() {
    assert_eq!(
      reusable_call(
        "LoganBarnett/rust-template/.github/workflows/reusable-ci.yml@v0.9.0"
      ),
      Some(("reusable-ci.yml", "v0.9.0"))
    );
    // A fork calls its own copy.
    assert_eq!(
      reusable_call(
        "fork/rust-template/.github/workflows/reusable-ci.yml@main"
      ),
      Some(("reusable-ci.yml", "main"))
    );
    assert_eq!(
      reusable_call("fork/rust-template/.github/workflows/reusable-ci.yml"),
      Some(("reusable-ci.yml", ""))
    );
    assert_eq!(reusable_call("./.github/workflows/reusable-ci.yml"), None);
    assert_eq!(reusable_call("other/repo/.github/workflows/x.yml@v1"), None);
  }

  #[test]
  fn only_jobs_that_call_rust_template_are_collected() {
    let text = r#"
on:
  push:
    branches: [main]
jobs:
  ci:
    uses: LoganBarnett/rust-template/.github/workflows/reusable-ci.yml@v0.9.0
  elsewhere:
    uses: other/repo/.github/workflows/x.yml@v1
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: LoganBarnett/rust-template/.github/actions/setup-nix@main
"#;
    assert_eq!(
      calls_in("ci.yml", text),
      Ok(vec![WorkflowCall {
        file: "ci.yml".to_string(),
        job: "ci".to_string(),
        workflow: "reusable-ci.yml".to_string(),
        git_ref: "v0.9.0".to_string(),
      }])
    );
  }

  #[test]
  fn a_workflow_with_no_jobs_makes_no_calls() {
    assert_eq!(calls_in("ci.yml", "name: CI\n"), Ok(Vec::new()));
  }

  #[test]
  fn invalid_yaml_names_its_file() {
    let error = calls_in("ci.yml", "jobs: [unclosed").unwrap_err();
    assert!(error.starts_with("ci.yml: invalid YAML"), "{error}");
  }

  #[test]
  fn callers_at_the_pinned_release_pass() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    let spawn = tempfile::tempdir().unwrap();
    // The pin a spawn copies is the parent of the release commit.
    write_spawn(
      spawn.path(),
      &repo.second_merge,
      &repo.second_merge,
      Some("v0.10.0"),
    );
    assert!(matches!(
      workflow_pins_agree(spawn.path(), repo.dir.path()),
      Verdict::Pass
    ));
  }

  #[test]
  fn a_spawn_emitted_past_the_newest_release_passes_at_that_release() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    let spawn = tempfile::tempdir().unwrap();
    write_spawn(
      spawn.path(),
      &repo.unreleased,
      &repo.unreleased,
      Some("v0.10.0"),
    );
    assert!(matches!(
      workflow_pins_agree(spawn.path(), repo.dir.path()),
      Verdict::Pass
    ));
  }

  #[test]
  fn a_caller_at_another_ref_fails_and_names_the_release() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    let spawn = tempfile::tempdir().unwrap();
    write_spawn(
      spawn.path(),
      &repo.second_merge,
      &repo.second_merge,
      Some("main"),
    );
    match workflow_pins_agree(spawn.path(), repo.dir.path()) {
      Verdict::Fail { detail } => assert_eq!(
        detail,
        "the foundation pins belong to v0.10.0, but .github/workflows/ci.yml \
         job ci calls reusable-ci.yml at \"main\""
      ),
      other => panic!("expected a failure, got {other:?}"),
    }
  }

  #[test]
  fn pins_in_different_releases_fail() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    let spawn = tempfile::tempdir().unwrap();
    write_spawn(
      spawn.path(),
      &repo.first_merge,
      &repo.second_merge,
      Some("v0.10.0"),
    );
    match workflow_pins_agree(spawn.path(), repo.dir.path()) {
      Verdict::Fail { detail } => assert_eq!(
        detail,
        "the Cargo.lock pin belongs to v0.9.0; the flake.lock pin belongs to \
         v0.10.0"
      ),
      other => panic!("expected a failure, got {other:?}"),
    }
  }

  #[test]
  fn a_pin_the_template_checkout_lacks_is_an_error() {
    if git_missing() {
      return;
    }
    let repo = template_repo();
    let spawn = tempfile::tempdir().unwrap();
    let absent = "0123456789abcdef0123456789abcdef01234567";
    write_spawn(spawn.path(), absent, absent, Some("v0.10.0"));
    assert!(matches!(
      workflow_pins_agree(spawn.path(), repo.dir.path()),
      Verdict::Error { .. }
    ));
  }

  #[test]
  fn a_spawn_with_no_callers_skips() {
    let spawn = tempfile::tempdir().unwrap();
    let rev = "0123456789abcdef0123456789abcdef01234567";
    write_spawn(spawn.path(), rev, rev, None);
    // The template checkout is never read, so it need not exist.
    assert!(matches!(
      workflow_pins_agree(spawn.path(), Path::new("/nonexistent")),
      Verdict::Skip { .. }
    ));
  }

  #[test]
  fn a_spawn_with_no_foundation_pins_skips() {
    let spawn = tempfile::tempdir().unwrap();
    assert!(matches!(
      workflow_pins_agree(spawn.path(), Path::new("/nonexistent")),
      Verdict::Skip { .. }
    ));
  }
}
