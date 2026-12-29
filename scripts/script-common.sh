#!/usr/bin/env bash
# Shared helpers for the generation scripts (new-project.sh, crate-add.sh) and
# the emission test scripts (test-crate-add.sh, test-formatters.sh).

# Detect whether the sed in PATH is GNU (supports -i without an extension
# argument) or BSD (requires -i '').
if sed --version 2> /dev/null | grep -q GNU; then
  sed_inplace() { sed -i "$@"; }
else
  sed_inplace() { sed -i '' "$@"; }
fi

# The name the template gives a spawn's project.  The generation scripts
# replace this name and nothing else.  The template is then free to write
# rust-template wherever it means the upstream.
PLACEHOLDER_NAME="rust-template-spawn"

# Write one name over another in every file under a directory.  Both names are
# given with hyphens, and their underscore spellings are replaced too.
# Arguments: the directory, the old name, then the new name.
replace_name() {
  local dir="$1" old="$2" new="$3"
  local old_underscore="${old//-/_}" new_underscore="${new//-/_}"
  local files status=0
  files=$(grep --recursive --files-with-matches \
    --regexp "$old" --regexp "$old_underscore" "$dir") || status=$?
  # grep exits 1 when no file holds the old name.  Anything higher is an error.
  if [[ "$status" -gt 1 ]]; then
    echo "Error: could not search $dir for $old." >&2
    return "$status"
  fi
  if [[ -n "$files" ]]; then
    while IFS= read -r file; do
      # -e adds an expression.  BSD sed has no long form for it.
      sed_inplace \
        -e "s/$old/$new/g" \
        -e "s/$old_underscore/$new_underscore/g" \
        "$file"
    done <<< "$files"
  fi
}

# Point a spawn's foundation at the on-disk rust-template it was emitted from —
# both the cargo dependency and the flake input — and relock both so their
# pinned foundation revisions reference the working tree under test.  A feature
# branch is ahead of what is published, so a spawn left at the github URL pins a
# published revision that lags the local HEAD: the pin checks then trip, and the
# emitted flake resolves foundation library functions that only exist on the
# branch (e.g. mkMuslPackages) against the older published lib that lacks them.
# Pointing both edges at the local checkout makes them agree on, and match, the
# revision actually being tested.  Callers set SCRIPT_DIR to the rust-template
# checkout before invoking this.
#
# Best-effort: without nix and cargo the spawn keeps its github refs and the pin
# checks stay dormant — the same posture the flake-eval assertion takes.  On a
# clean checkout (CI) the relock records a concrete revision and the pin checks
# are active; on a dirty working tree nix may omit the flake revision, which
# leaves the pin checks skipped rather than failing.
localize_foundation() {
  local dir="$1"
  if ! command -v nix &> /dev/null || ! command -v cargo &> /dev/null; then
    return 0
  fi
  localize_foundation_cargo "$dir" && localize_foundation_flake "$dir"
}

# The cargo half: the foundation git dependency becomes this checkout, read at
# its committed HEAD.  Owner-agnostic so a fork's emitted refs match too.
localize_foundation_cargo() {
  local dir="$1"
  sed_inplace \
    "s|git = \"https://github.com/[^/]*/rust-template.git\"|git = \"file://$SCRIPT_DIR\"|" \
    "$dir/Cargo.toml"
  if ! (cd "$dir" && cargo generate-lockfile); then
    echo "  localize_foundation: cargo relock failed for $dir" >&2
    return 1
  fi
}

# The flake half: the foundation input becomes this checkout.  Nix reads the
# dirty working tree but not an untracked file, so a new file needs
# git add --intent-to-add first.  ci-test.sh uses this half alone, because
# its cargo dependency is a path that sees uncommitted foundation changes.
localize_foundation_flake() {
  local dir="$1"
  sed_inplace \
    "s|foundation.url = \"github:[^/]*/rust-template\"|foundation.url = \"git+file://$SCRIPT_DIR\"|" \
    "$dir/flake.nix"
  if ! (cd "$dir" && nix flake update foundation); then
    echo "  localize_foundation: flake relock failed for $dir" >&2
    return 1
  fi
}
