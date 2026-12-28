//! Confirm a file ships in the source a spawn's packages build from.

use super::{nix_helper, Verdict};
use crate::provenance::{CrateRole, Provenance};
use std::ffi::OsStr;
use std::path::Path;

/// Evaluate a binary package's `src` with the `package-source-has-file.nix`
/// helper.  Every package shares the flake's one source, so the first member
/// that builds a binary stands for all of them.
pub(super) fn build_source_has_file(
  dir: &Path,
  template_dir: &Path,
  provenance: &Provenance,
  path: &str,
) -> Verdict {
  provenance
    .workspaces
    .iter()
    .find(|(_, config)| config.crate_type != CrateRole::Lib)
    .map_or_else(
      || Verdict::Skip {
        reason: "no workspace member builds a binary".to_string(),
      },
      |(member, _)| {
        nix_helper(
          template_dir,
          "package-source-has-file.nix",
          &format!("the {member} package's source"),
          &[
            ("spawn", dir.as_os_str()),
            ("package", OsStr::new(member)),
            ("path", OsStr::new(path)),
          ],
        )
      },
    )
}
