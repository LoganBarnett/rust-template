//! The `no-placeholder-name` kind, and the rename behind it.  The template
//! spells a spawn's project `rust-template-spawn`.  `new-project.sh` writes the
//! project's name over that and over nothing else, so `rust-template` always
//! names the upstream.

use super::{read_file, relative_display, walk_files, FileRead, Verdict};
use std::path::Path;

/// The template's name for a spawn's project.  `scripts/script-common.sh`
/// holds the same name for the generation scripts.
const PLACEHOLDER: &str = "rust-template-spawn";

/// The file types the template emits the project's name into.
const SCANNED: [&str; 9] = [
  "rs", "toml", "nix", "yml", "yaml", "json", "org", "elm", "html",
];

/// `text` as `new-project.sh` emits it for `project`.  The placeholder becomes
/// the project's name, in its hyphen and its underscore spelling.
pub(super) fn renamed(text: &str, project: &str) -> String {
  text
    .replace(PLACEHOLDER, project)
    .replace(&underscored(PLACEHOLDER), &underscored(project))
}

/// Pass when no scanned file under `dir` still holds the placeholder.  A file
/// that cannot be read may hold it, so that is an error and not a pass.
pub(super) fn no_placeholder_name(dir: &Path) -> Verdict {
  placeholder_files(dir).map_or_else(
    |detail| Verdict::Error { detail },
    |offenders| {
      if offenders.is_empty() {
        Verdict::Pass
      } else {
        Verdict::Fail {
          detail: format!(
            "the placeholder name {PLACEHOLDER} remains in: {}",
            offenders.join(", ")
          ),
        }
      }
    },
  )
}

fn underscored(name: &str) -> String {
  name.replace('-', "_")
}

/// The scanned files under `dir` that hold the placeholder in either
/// spelling.  The error names the first file that could not be read.
fn placeholder_files(dir: &Path) -> Result<Vec<String>, String> {
  walk_files(dir)
    .into_iter()
    .filter(|path| scanned(path))
    .map(|path| {
      holds_placeholder(&path)
        .map(|holds| holds.then(|| relative_display(dir, &path)))
    })
    .collect::<Result<Vec<_>, _>>()
    .map(|found| found.into_iter().flatten().collect())
}

/// Whether `path` is a file type the check reads.  A review record is not.
/// It quotes the reviewer's prose, and it is machine-local state the spawn
/// never commits.  The name pairs with `RECORD_PREFIX` in
/// `crates/review-lib/src/worktree.rs`.
fn scanned(path: &Path) -> bool {
  let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
  let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
  SCANNED.contains(&extension) && !name.starts_with("review.json")
}

fn holds_placeholder(path: &Path) -> Result<bool, String> {
  match read_file(path) {
    FileRead::Found(text) => {
      Ok(text.contains(PLACEHOLDER) || text.contains(&underscored(PLACEHOLDER)))
    }
    // The walk listed the file, so it has been removed since.
    FileRead::Missing => Ok(false),
    FileRead::Error(detail) => Err(detail),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn both_spellings_are_renamed() {
    assert_eq!(
      renamed("use rust_template_spawn_lib in rust-template-spawn", "my-app"),
      "use my_app_lib in my-app"
    );
  }

  #[test]
  fn the_upstream_name_is_left_alone() {
    let text = "rust_template_foundation comes from rust-template";
    assert_eq!(renamed(text, "my-app"), text);
  }

  #[test]
  fn either_spelling_is_flagged() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.toml"), "name = \"rust-template-spawn\"")
      .unwrap();
    std::fs::write(dir.path().join("b.rs"), "use rust_template_spawn_lib;")
      .unwrap();
    let mut flagged = placeholder_files(dir.path()).unwrap();
    flagged.sort();
    assert_eq!(flagged, vec!["a.toml".to_string(), "b.rs".to_string()]);
  }

  #[test]
  fn the_upstream_name_is_not_flagged() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
      dir.path().join("llms.org"),
      "This project was generated from rust-template.\n",
    )
    .unwrap();
    assert!(matches!(no_placeholder_name(dir.path()), Verdict::Pass));
  }

  #[test]
  fn a_file_that_cannot_be_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    // Bytes that are not UTF-8 fail the read.
    std::fs::write(dir.path().join("a.toml"), [0xff, 0xfe]).unwrap();
    assert!(matches!(no_placeholder_name(dir.path()), Verdict::Error { .. }));
  }

  #[test]
  fn the_review_record_is_skipped_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let prose = "{\"fix\": \"rename rust-template-spawn here\"}\n";
    for name in ["review.json", "review.json.tmp1", "other.json"] {
      std::fs::write(dir.path().join(name), prose).unwrap();
    }
    assert_eq!(
      placeholder_files(dir.path()).unwrap(),
      vec!["other.json".to_string()]
    );
  }
}
