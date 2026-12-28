#!/usr/bin/env bash
# ci-test.sh — emit a fresh project and run the same build, lint, and test
# gates its own CI (reusable-ci.yml) runs, so archetype breakage that only
# surfaces on a real compile is caught here rather than in a spawned repo.
#
# The other emission tests evaluate the flake and exercise the formatters but
# never compile the spawn's crates, so drift between an archetype and the
# foundation library it builds against accumulates silently.  This test closes
# that gap.  It also proves the service modules and the server binary agree on
# their environment variable names.  That needs the evaluated modules and the
# compiled binary side by side.  Only this test has both.
#
# The spawn is pointed at the on-disk rust-template it was emitted from rather
# than a published release: a feature branch is ahead of what is published, so
# building against the working tree is the only way to test the archetypes and
# foundation as they actually are.  The cargo dependency takes a path, so
# uncommitted foundation changes are seen.  The flake input takes this checkout
# as a git source, so the service modules evaluate against the branch's helpers.

set -euo pipefail

# This is the rust-template checkout.  script-common.sh names it SCRIPT_DIR.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$SCRIPT_DIR/scripts/script-common.sh"
TMPBASE="$(mktemp --directory)"
SPAWN="$TMPBASE/ci-coverage-test"
SPAWN_NAME="ci-coverage-test"
CONFIG="$SCRIPT_DIR/config.json"

# Cleanup mirrors test-formatters.sh: drop the registry entry new-project.sh
# adds to config.json, then remove the temp tree.  Both best-effort so a
# cleanup failure can't mask a real test failure.
cleanup() {
  set +e
  if [[ -f "$CONFIG" ]] && command -v jq > /dev/null 2>&1; then
    jq --arg name "$SPAWN_NAME" \
      'del(.templateSpawns[$name])' \
      "$CONFIG" > "$CONFIG.tmp" && mv "$CONFIG.tmp" "$CONFIG"
  fi
  rm --recursive --force "$TMPBASE"
}
trap cleanup EXIT

# nix is required: the gates run inside `nix develop` for a toolchain that
# matches the spawn's.  Skip cleanly where it is absent (the same posture the
# other emission tests take) so a developer without nix is not blocked.
if ! command -v nix > /dev/null 2>&1; then
  echo "  (skipping CI gate — nix not on PATH)"
  exit 0
fi

echo "Spawning test project (cli + server) at $SPAWN ..."
"$SCRIPT_DIR/new-project.sh" \
  --name "$SPAWN_NAME" \
  --output "$SPAWN" \
  --crates cli,server \
  --description "CI coverage test scratch" \
  > /dev/null

# The spawn must build against foundation changes that are not yet committed.
# Don't use git source, because that requires any changes to be committed.  We
# do make changes to do local plumbing (don't look at current versions, look at
# our version).
echo "Pointing foundation at the on-disk rust-template ..."
sed --in-place \
  "s|git = \"https://github.com/LoganBarnett/rust-template.git\"|path = \"$SCRIPT_DIR/crates/foundation\"|" \
  "$SPAWN/Cargo.toml"
localize_foundation_flake "$SPAWN"
(cd "$SPAWN" && nix develop "$SCRIPT_DIR" --command cargo generate-lockfile)

# Render the service modules' environments before cargo fills target/.  The
# spawn is not a git repository, so every nix build copies its whole tree.
echo "Rendering the service module environments ..."
system="$(nix eval --raw --impure --expr builtins.currentSystem)"
nixos_env_json="$(cd "$SPAWN" && nix build --no-link --print-out-paths ".#checks.$system.nixosServiceEvaluates")"
darwin_env_json="$(cd "$SPAWN" && nix build --no-link --print-out-paths ".#checks.$system.darwinServiceEvaluates")"

# Run the build-gating CI jobs from reusable-ci.yml against the spawn.  The
# changelog and ABI jobs are skipped: they gate on a published baseline and a
# changelog diff that a day-zero spawn has neither of.  Formatting is covered by
# test-formatters.sh.
run_gate() {
  local label="$1"
  shift
  echo "── $label ──"
  if "$@"; then
    echo "  PASS $label"
    return 0
  fi
  echo "  FAIL $label"
  return 1
}

# Run a command inside the spawn with this repo's devShell toolchain.
in_spawn() {
  (cd "$SPAWN" && nix develop "$SCRIPT_DIR" --command "$@")
}

# The environment variable names the server binary reads.  Clap prints each as
# `[env: NAME=]` in its help.
binary_env_names() {
  in_spawn cargo run --quiet --package "$SPAWN_NAME-server" -- --help |
    grep --only-matching --extended-regexp '\[env: [A-Za-z_][A-Za-z0-9_]*=' |
    sed --expression='s/^\[env: //' --expression='s/=$//' |
    sort --unique
}

# The lowercase environment variable names a rendered module sets.  NixOS adds
# uppercase variables of its own, such as PATH.  The binary never reads those.
module_env_names() {
  jq --raw-output "$2 | keys[] | select(test(\"^[a-z]\"))" "$1" | sort --unique
}

# Every variable the service modules set is one the server binary reads.
# Nothing here filters on the prefix.  A prefix mismatch is the drift this
# gate exists to catch.
env_names_agree() {
  local read_by_binary set_by_module unread spec label json selector
  read_by_binary="$(binary_env_names)" || return 1
  local failed=0
  for spec in "NixOS|$nixos_env_json|.environment" \
    "darwin|$darwin_env_json|.server.EnvironmentVariables"; do
    # read has no long forms.  -r keeps backslashes literal.
    IFS='|' read -r label json selector <<< "$spec"
    set_by_module="$(module_env_names "$json" "$selector")"
    if [[ -z "$set_by_module" ]]; then
      echo "  $label module rendered no environment variables" >&2
      failed=1
      continue
    fi
    # comm has no long forms.  -2 -3 keep the lines only the first file has.
    unread="$(comm -23 <(printf '%s\n' "$set_by_module") <(printf '%s\n' "$read_by_binary"))"
    if [[ -n "$unread" ]]; then
      echo "  $label module sets variables the server never reads:" >&2
      sed --expression='s/^/    /' <<< "$unread" >&2
      failed=1
    fi
  done
  return "$failed"
}

failed=0
run_gate "clippy (warnings denied)" in_spawn \
  cargo clippy --workspace --all-targets --all-features -- --deny warnings ||
  failed=1
run_gate "test" in_spawn \
  cargo test --workspace --all-features ||
  failed=1
run_gate "service env names" env_names_agree || failed=1

echo
if [[ "$failed" -eq 0 ]]; then
  echo "Summary: spawn passes the build/lint/test CI gates."
else
  echo "Summary: spawn FAILED a CI gate — an archetype no longer compiles or"
  echo "passes its own CI, or its service modules set a variable the server"
  echo "does not read.  Fix it under template/ or nix/lib/ (compare against"
  echo "the tests/example-* references), not in a spawned project."
fi
[[ "$failed" -eq 0 ]]
