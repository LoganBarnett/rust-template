//! Confirm a spawn's Elm frontend follows the compiler its nixpkgs ships.

use super::{nix_helper, Verdict};
use crate::provenance::{CrateRole, Provenance};
use std::ffi::OsStr;
use std::path::Path;

/// Evaluate the server package's `frontend` passthru with the
/// `elm-frontend-tracks-compiler.nix` helper.  The package attribute is the
/// workspace member declaring the server role, because `mkRustPackages` keys
/// packages by crate directory.
pub(super) fn elm_frontend_tracks_compiler(
  dir: &Path,
  template_dir: &Path,
  provenance: &Provenance,
) -> Verdict {
  provenance.role_member(CrateRole::Server).map_or_else(
    || Verdict::Skip {
      reason: "no workspace member declares the server role".to_string(),
    },
    |member| {
      nix_helper(
        template_dir,
        "elm-frontend-tracks-compiler.nix",
        &format!("the {member} package's Elm frontend"),
        &[("spawn", dir.as_os_str()), ("package", OsStr::new(member))],
      )
    },
  )
}
