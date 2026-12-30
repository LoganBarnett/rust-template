#!/usr/bin/env bash
set -euo pipefail

# This is the rust-template checkout.  script-common.sh names it SCRIPT_DIR.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/script-common.sh
source "$SCRIPT_DIR/scripts/script-common.sh"
TMPBASE="$(mktemp -d)"
trap 'rm -rf "$TMPBASE"' EXIT

PASS=0
FAIL=0

# Cargo check requires nix AND network access to the foundation crate.
# Set TEST_CARGO_CHECK=1 to enable cargo check assertions.
RUN_CARGO_CHECK=false
if [[ "${TEST_CARGO_CHECK:-}" == "1" ]] && command -v nix &> /dev/null; then
  RUN_CARGO_CHECK=true
fi

run_test() {
  local name="$1"
  shift
  if "$@"; then
    echo "PASS: $name"
    PASS=$((PASS + 1))
  else
    echo "FAIL: $name"
    FAIL=$((FAIL + 1))
  fi
}

assert_dir_exists() {
  if [[ ! -d "$1" ]]; then
    echo "  assertion failed: directory does not exist: $1" >&2
    return 1
  fi
}

assert_dir_not_exists() {
  if [[ -d "$1" ]]; then
    echo "  assertion failed: directory should not exist: $1" >&2
    return 1
  fi
}

assert_file_exists() {
  if [[ ! -f "$1" ]]; then
    echo "  assertion failed: file does not exist: $1" >&2
    return 1
  fi
}

# The manifest names a cli or server member's app.  A lib carries none, so pass
# "<absent>" for one.
assert_app_name() {
  local actual
  actual="$(jq --raw-output --arg member "$2" '.workspaces[$member]["app-name"] // "<absent>"' "$1/rust-template.json")"
  if [[ "$actual" != "$3" ]]; then
    echo "  assertion failed: workspaces.$2.app-name is '$actual', expected '$3'" >&2
    return 1
  fi
}

assert_file_contains() {
  if ! grep -q "$2" "$1" 2> /dev/null; then
    echo "  assertion failed: '$1' does not contain '$2'" >&2
    return 1
  fi
}

assert_file_not_contains() {
  if grep -q "$2" "$1" 2> /dev/null; then
    echo "  assertion failed: '$1' should not contain '$2'" >&2
    return 1
  fi
}

# Assert that no file in the directory tree contains the given pattern,
# optionally excluding lines that match an exception pattern.
assert_no_occurrence() {
  local dir="$1" pattern="$2" exception="${3:-}"
  local matches
  if [[ -n "$exception" ]]; then
    matches=$(grep -rl "$pattern" "$dir" 2> /dev/null |
      xargs grep -l "$pattern" 2> /dev/null |
      while IFS= read -r f; do
        if grep "$pattern" "$f" | grep -qv "$exception"; then
          echo "$f"
        fi
      done || true)
  else
    matches=$(grep -rl "$pattern" "$dir" 2> /dev/null || true)
  fi
  if [[ -n "$matches" ]]; then
    echo "  assertion failed: pattern '$pattern' found in:" >&2
    echo "$matches" | head -5 | sed 's/^/    /' >&2
    return 1
  fi
}

assert_exit_code() {
  local expected="$1"
  shift
  local actual=0
  "$@" || actual=$?
  if [[ "$actual" -ne "$expected" ]]; then
    echo "  assertion failed: expected exit code $expected, got $actual" >&2
    return 1
  fi
}

# Assert that the emitted project's flake.nix evaluates cleanly against
# the *current* state of the rust-template foundation library.
#
# Spawned projects normally pin foundation via flake.lock to a historical
# commit, so they may continue to eval even when the template's emitted
# flake.nix drifts out of sync with foundation's `lib.mkFlake` API.
# That drift only bites users when they run `nix flake update`.  Override
# foundation to the rust-template git tree under test so this assertion
# catches the drift before it ships.
#
# Uses `git+file:` (not `path:`) so the import is scoped to tracked
# files only — target/ and .direnv/ are gitignored and would otherwise
# bloat the store import with gigabytes of build artifacts.  Uncommitted
# changes to tracked files are still picked up (with a "Git tree is
# dirty" warning from nix), so iterative test-driven changes work.
#
# Skips cleanly on hosts without nix; CI installs nix and runs this.
assert_flake_eval() {
  local dir="$1"
  if ! command -v nix &> /dev/null; then
    echo "  (skipping flake-eval — nix not on PATH)"
    return 0
  fi
  local nix_args=(
    --extra-experimental-features 'nix-command flakes'
  )
  local show_args=(
    --override-input foundation "git+file://$SCRIPT_DIR"
    --no-update-lock-file
    --all-systems
    "$dir"
  )
  if ! nix "${nix_args[@]}" flake show "${show_args[@]}" \
    > /dev/null 2>&1; then
    echo "  assertion failed: nix flake show failed for $dir" >&2
    # The output tree precedes the error, so the tail holds the message.
    nix "${nix_args[@]}" flake show "${show_args[@]}" 2>&1 |
      sed 's/^/    /' | tail --lines=30 >&2
    return 1
  fi
}

# Assert every `-aarch64-darwin` output the emitted spawn exposes carries the
# expected `appleSdkWired` marker: `true` for a framework-linking (auth) spawn,
# `false` otherwise.  This reads back the passthru mkDarwinCrossPackages
# attaches to each darwin package, proving the emitted flake's flag-driven
# wiring actually reaches the SDK argument — the class of surprise the repo's
# own fixture cannot catch, since it is handed `appleSdk` directly.  Evaluated
# for x86_64-linux
# (where the darwin cross outputs exist) against the on-disk foundation, from
# whatever host runs the test; eval-only, so no darwin build is realized.
assert_apple_sdk_wired() {
  local dir="$1" expected="$2"
  if ! command -v nix &> /dev/null; then
    echo "  (skipping appleSdk-wired eval — nix not on PATH)"
    return 0
  fi
  # Every `-aarch64-darwin` package must report the expected marker, and there
  # must be at least one (an empty match would vacuously pass).
  local apply="p: let names = builtins.filter (n: builtins.match \".*-aarch64-darwin\" n != null) (builtins.attrNames p); in names != [] && builtins.all (n: p.\${n}.appleSdkWired == $expected) names"
  local got
  got=$(nix \
    --extra-experimental-features 'nix-command flakes' \
    eval \
    --override-input foundation "git+file://$SCRIPT_DIR" \
    --no-update-lock-file \
    "$dir#packages.x86_64-linux" \
    --apply "$apply" 2> /dev/null)
  if [[ "$got" != "true" ]]; then
    echo "  assertion failed: expected all -aarch64-darwin appleSdkWired == $expected for $dir (eval result: '${got:-<empty>}')" >&2
    return 1
  fi
}

# Assert the emitted project's flake builds exactly the given binary crates.
# The flake reads its crate map from rust-template.json, so this proves the
# inventory crate-add.sh writes reaches the outputs.
assert_flake_crates() {
  local dir="$1" expected="$2"
  if ! command -v nix &> /dev/null; then
    echo "  (skipping flake-crates eval, nix not on PATH)"
    return 0
  fi
  # The system in the probe is arbitrary.  The app names do not vary by system.
  local got
  got=$(nix \
    --extra-experimental-features 'nix-command flakes' \
    eval \
    --raw \
    --override-input foundation "git+file://$SCRIPT_DIR" \
    --no-update-lock-file \
    "$dir#apps.x86_64-linux" \
    --apply 'apps: builtins.concatStringsSep " " (builtins.attrNames apps)' \
    2> /dev/null)
  if [[ "$got" != "$expected" ]]; then
    echo "  assertion failed: expected the flake of $dir to build the crates '$expected' (eval result: '${got:-<empty>}')" >&2
    return 1
  fi
}

# Assert the emitted project's flake exports no service module.  The module
# files ship in every spawn, so only the manifest says there is no server.
assert_no_service_modules() {
  local dir="$1"
  if ! command -v nix &> /dev/null; then
    echo "  (skipping service-module eval, nix not on PATH)"
    return 0
  fi
  local output got
  for output in nixosModules darwinModules; do
    # A failed eval prints nothing, which would pass for an empty set.
    if ! got=$(nix \
      --extra-experimental-features 'nix-command flakes' \
      eval \
      --raw \
      --override-input foundation "git+file://$SCRIPT_DIR" \
      --no-update-lock-file \
      "$dir#$output" \
      --apply 'set: builtins.concatStringsSep " " (builtins.attrNames set)' \
      2> /dev/null); then
      echo "  assertion failed: the $output of $dir did not evaluate" >&2
      return 1
    fi
    if [[ -n "$got" ]]; then
      echo "  assertion failed: $dir exports the $output '$got'" >&2
      return 1
    fi
  done
}

# Assert the emitted project's shared dependency build carries a real name.
# Crane names it `cargo-package-deps` and warns when it finds no name.  A
# virtual workspace root has none to find.
assert_deps_named() {
  local dir="$1"
  if ! command -v nix &> /dev/null; then
    echo "  (skipping deps-name eval — nix not on PATH)"
    return 0
  fi
  # The system in the probe is arbitrary.  The name does not vary by system.
  local got
  got=$(nix \
    --extra-experimental-features 'nix-command flakes' \
    eval \
    --raw \
    --override-input foundation "git+file://$SCRIPT_DIR" \
    --no-update-lock-file \
    "$dir#checks.x86_64-linux.workspace-tests.cargoArtifacts.pname" \
    2> /dev/null)
  if [[ "$got" != "workspace-deps" ]]; then
    echo "  assertion failed: expected the shared dependency build of $dir to be named workspace-deps (eval result: '${got:-<empty>}')" >&2
    return 1
  fi
}

# Assert that a freshly emitted project passes every compliance check — that
# "the template emits a compliant project" actually holds.
#
# Registers the emission as a single spawn in a throwaway config.json, then
# runs the compliance checker against it and fails on any `fail` or `error`
# outcome.  The role-conditional checks read the emission's own
# rust-template.json, so the registry carries only the location.  Nothing is
# tolerated.
#
# Each caller localizes the foundation first.  On a clean checkout both pins
# are then HEAD.  The workflow pin check holds the emitted callers to the newest
# release HEAD descends from, so a release that skipped stamping them fails
# here.  On a dirty tree nix may record no revision.  The pin checks then skip.
#
# The spawn is registered under its project name, as new-project.sh registers a
# real one.  The paragraph checks need that name to undo the rename.
#
# Gated on the checker having been built (which is gated on cargo); hosts
# without a Rust toolchain skip cleanly, as with the cargo-check assertion.
assert_compliant() {
  local name="$1" dir="$2"
  if [[ -z "$COMPLIANCE_BIN" || ! -x "$COMPLIANCE_BIN" ]]; then
    echo "  (skipping compliance check — checker not built)"
    return 0
  fi
  local config="$TMPBASE/compliance-registry-$(basename "$dir").json"
  jq --null-input --arg name "$name" --arg dir "$dir" \
    '{templateSpawns: {($name): {dir: $dir, archived: false}}}' \
    > "$config" || return 1
  # The checker's exit code is authoritative: non-zero iff a check failed or
  # errored (or the run could not start at all).  Trust it for the pass/fail
  # decision; the JSON report is only for showing *which* checks failed.
  # The checker's stderr goes to a file that is shown only on failure.  A
  # passing run stays quiet, and a failing one keeps its logs and any startup
  # error.
  local report exit_code=0
  local stderr_log="$TMPBASE/compliance-stderr-$(basename "$dir").log"
  report=$("$COMPLIANCE_BIN" \
    --registry "$config" \
    --manifest "$SCRIPT_DIR/compliance-checks.toml" \
    --template-dir "$SCRIPT_DIR" \
    --format json 2> "$stderr_log") || exit_code=$?
  if [[ "$exit_code" -ne 0 ]]; then
    echo "  assertion failed: fresh emission is not compliant:" >&2
    if [[ -n "$report" ]]; then
      printf '%s' "$report" |
        jq --raw-output '.spawns[].checks[]
                         | select(.status == "fail" or .status == "error")
                         | "    [\(.id)] \(.detail // "")"' >&2
    else
      echo "    (checker exited $exit_code without a JSON report)" >&2
    fi
    sed 's/^/    /' "$stderr_log" >&2
    return 1
  fi
}

# ---------------------------------------------------------------------------
# Test 1: new-project.sh with cli+server (default)
# ---------------------------------------------------------------------------
test_new_project_default() {
  local dir="$TMPBASE/test-default"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --description "Test application"

  assert_dir_exists "$dir/crates/lib"
  assert_dir_exists "$dir/crates/cli"
  assert_dir_exists "$dir/crates/server"

  # Cargo.toml members list contains all three crates.
  assert_file_contains "$dir/Cargo.toml" '"crates/lib"'
  assert_file_contains "$dir/Cargo.toml" '"crates/cli"'
  assert_file_contains "$dir/Cargo.toml" '"crates/server"'

  # The flake builds both binary crates.
  assert_flake_crates "$dir" "cli server" || return 1

  # The flake carries the project's name and description.
  assert_file_contains "$dir/flake.nix" 'name = "test-app";' || return 1
  assert_file_contains "$dir/flake.nix" \
    'description = "Test application";' || return 1

  # Neither spelling of the placeholder survives.  Nor does the placeholder
  # description, which --description replaces.
  assert_no_occurrence "$dir" "rust-template-spawn" || return 1
  assert_no_occurrence "$dir" "rust_template_spawn" || return 1
  assert_no_occurrence "$dir" "Rust Template Spawn" || return 1

  # rust-template names the upstream, so it reaches the spawn as written.  Each
  # pattern is one token.  No formatter can wrap a token.
  assert_file_contains "$dir/llms.org" \
    '\[\[https://github.com/LoganBarnett/rust-template\]\[rust-template\]\]' ||
    return 1
  assert_file_contains "$dir/llms.org" "rust-template's" || return 1
  assert_file_contains "$dir/.github/workflows/dependency-bump.yml" \
    "rust-template's" || return 1
  assert_no_occurrence "$dir" "LoganBarnett/test-app" || return 1
  # The manifest keeps its file name in every spawn.
  assert_no_occurrence "$dir" "test-app\.json" || return 1

  # Package names match test-app-{cli,server,lib}.
  assert_file_contains "$dir/crates/cli/Cargo.toml" 'name = "test-app-cli"'
  assert_file_contains "$dir/crates/server/Cargo.toml" 'name = "test-app-server"'
  assert_file_contains "$dir/crates/lib/Cargo.toml" 'name = "test-app-lib"'

  # A server spawn enables foundation auth, which links Apple frameworks, so
  # the emission sets the apple-frameworks opt-in that wires the darwin SDK.
  assert_file_contains "$dir/rust-template.json" '"apple-frameworks": true'

  assert_app_name "$dir" cli test-app-cli
  assert_app_name "$dir" server test-app-server
  assert_app_name "$dir" lib "<absent>"

  # Point foundation at the on-disk template and relock so every check runs
  # against the template that emitted this spawn, not the stale revision the
  # emitted flake ships pinned.
  localize_foundation "$dir" || return 1

  # Compliance: a fresh emission must pass every check.
  assert_compliant "test-app" "$dir" || return 1

  # Flake-eval assertion: catches API drift between template and foundation.
  assert_flake_eval "$dir" || return 1

  # Crane warns on every build when the shared dependency build has no name.
  assert_deps_named "$dir" || return 1

  # An auth spawn's darwin cross outputs must actually receive the Apple SDK —
  # proves the emitted flag-driven wiring reaches mkDarwinCrossPackages.
  assert_apple_sdk_wired "$dir" true || return 1

  # Cargo check (nix-gated).
  if [[ "$RUN_CARGO_CHECK" == true ]]; then
    (cd "$dir" && nix develop --command cargo check) || return 1
  else
    echo "  (skipping cargo check — set TEST_CARGO_CHECK=1 to enable)"
  fi
}

# ---------------------------------------------------------------------------
# Test 2: new-project.sh with cli only
# ---------------------------------------------------------------------------
test_new_project_cli_only() {
  local dir="$TMPBASE/test-cli-only"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --crates cli

  assert_dir_exists "$dir/crates/cli"
  assert_dir_not_exists "$dir/crates/server"
  assert_dir_exists "$dir/crates/lib"

  assert_file_contains "$dir/Cargo.toml" '"crates/cli"'
  assert_file_not_contains "$dir/Cargo.toml" '"crates/server"'

  assert_flake_crates "$dir" "cli" || return 1
  assert_no_service_modules "$dir" || return 1

  # The publish workflow ships in private spawns too, not just public ones.
  assert_file_exists "$dir/.github/workflows/publish.yml"

  # Private spawns keep an empty publish list — nothing reaches crates.io.
  assert_file_not_contains "$dir/crates/lib/Cargo.toml" 'crates-io'

  # A cli/lib-only spawn links no Apple frameworks, so the opt-in stays false
  # and no unfree Apple SDK licence is accepted.
  assert_file_contains "$dir/rust-template.json" '"apple-frameworks": false'
  assert_app_name "$dir" cli test-app-cli

  localize_foundation "$dir" || return 1
  assert_compliant "test-app" "$dir" || return 1

  assert_flake_eval "$dir" || return 1

  # A cli/lib-only spawn links no frameworks, so its darwin outputs must
  # report the SDK unwired — the licence-free path.
  assert_apple_sdk_wired "$dir" false || return 1
}

# ---------------------------------------------------------------------------
# Test 3: new-project.sh with server only
# ---------------------------------------------------------------------------
test_new_project_server_only() {
  local dir="$TMPBASE/test-server-only"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --crates server

  assert_dir_exists "$dir/crates/server"
  assert_dir_not_exists "$dir/crates/cli"
  assert_dir_exists "$dir/crates/lib"

  assert_file_contains "$dir/Cargo.toml" '"crates/server"'
  assert_file_not_contains "$dir/Cargo.toml" '"crates/cli"'

  assert_flake_crates "$dir" "server" || return 1

  # A server spawn enables foundation auth (framework-linking), so it carries
  # the apple-frameworks opt-in.
  assert_file_contains "$dir/rust-template.json" '"apple-frameworks": true'
  assert_app_name "$dir" server test-app-server

  localize_foundation "$dir" || return 1
  assert_compliant "test-app" "$dir" || return 1
}

# ---------------------------------------------------------------------------
# Test 3b: new-project.sh --public — exercises the public-only behavior, namely
# pointing the library crate's publish destination at crates.io.  The publish
# workflow itself ships in every spawn, so its presence is asserted in the
# private emissions too.
# ---------------------------------------------------------------------------
test_new_project_public() {
  local dir="$TMPBASE/test-public"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --public

  # The publish workflow ships in every spawn; public toggles its destination,
  # not its presence.
  assert_file_exists "$dir/.github/workflows/publish.yml"

  # Public spawns point the library's publish destination at crates.io.
  assert_file_contains "$dir/crates/lib/Cargo.toml" 'crates-io'

  # Point foundation at the on-disk rust-template and relock so the foundation
  # pin checks run against a real, agreeing revision rather than skipping on
  # the stale path placeholder the template ships.  This is the one spawn that
  # exercises the pins; they are an emission-invariant property, so verifying
  # them here covers the others.
  localize_foundation "$dir" || return 1
  assert_file_contains "$dir/Cargo.lock" 'source = "git+file://'

  # Compliance: a fresh public emission must pass every check.
  assert_compliant "test-app" "$dir" || return 1
}

# ---------------------------------------------------------------------------
# Test 4: Standalone crate-add.sh — add server to cli-only project
# ---------------------------------------------------------------------------
test_add_server_to_cli_project() {
  local dir="$TMPBASE/test-add-server"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --crates cli

  # Verify server does not exist yet.
  assert_dir_not_exists "$dir/crates/server"

  # Add server crate.
  "$SCRIPT_DIR/crate-add.sh" \
    --type server \
    --project-dir "$dir"

  assert_dir_exists "$dir/crates/server"
  assert_file_contains "$dir/crates/server/Cargo.toml" 'name = "test-app-server"'
  assert_file_contains "$dir/Cargo.toml" '"crates/server"'
  assert_flake_crates "$dir" "cli server" || return 1

  # Workspace deps for server (axum, tokio) are present.
  assert_file_contains "$dir/Cargo.toml" 'axum'
  assert_file_contains "$dir/Cargo.toml" 'tokio'

  # Cargo check (nix-gated).
  if [[ "$RUN_CARGO_CHECK" == true ]]; then
    (cd "$dir" && nix develop --command cargo check) || return 1
  else
    echo "  (skipping cargo check — set TEST_CARGO_CHECK=1 to enable)"
  fi
}

# ---------------------------------------------------------------------------
# Test 5: Custom crate name
# ---------------------------------------------------------------------------
test_custom_crate_name() {
  local dir="$TMPBASE/test-custom-name"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --crates cli

  "$SCRIPT_DIR/crate-add.sh" \
    --type cli \
    --project-dir "$dir" \
    --name worker

  # Directory is crates/worker/, not crates/cli/ (a second one).
  assert_dir_exists "$dir/crates/worker"

  # Package name is test-app-worker.
  assert_file_contains "$dir/crates/worker/Cargo.toml" 'name = "test-app-worker"'

  # Binary name is test-app-worker.
  assert_file_contains "$dir/crates/worker/Cargo.toml" 'name = "test-app-worker"'

  # Rust module name uses underscores.
  # The cli template does not have a [lib] section, so check the [[bin]] section.
  assert_file_not_contains "$dir/crates/worker/Cargo.toml" 'rust_template'

  # The flake builds the worker beside the cli, under its own key.
  assert_flake_crates "$dir" "cli worker" || return 1

  assert_app_name "$dir" worker test-app-worker
  if [[ "$(jq --raw-output '.workspaces.worker.type' "$dir/rust-template.json")" != "cli" ]]; then
    echo "  assertion failed: worker workspaces entry does not declare type cli" >&2
    return 1
  fi

  # Compliance must hold with a custom-named role crate beside the
  # archetype-named one.  The role-conditional checks and crates/<role> paths
  # resolve through the role declarations, not the directory names.
  localize_foundation "$dir" || return 1
  assert_compliant "test-app" "$dir" || return 1
}

# ---------------------------------------------------------------------------
# Test 6: Duplicate crate rejection
# ---------------------------------------------------------------------------
test_duplicate_crate_rejection() {
  local dir="$TMPBASE/test-duplicate"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir" \
    --crates cli

  # First add should succeed (exit 0).
  "$SCRIPT_DIR/crate-add.sh" \
    --type server \
    --project-dir "$dir" || return 1

  # Second add of the same crate should fail with exit code 2.
  assert_exit_code 2 \
    "$SCRIPT_DIR/crate-add.sh" \
    --type server \
    --project-dir "$dir"
}

# ---------------------------------------------------------------------------
# Test 7: Foundation refs preserved
# ---------------------------------------------------------------------------
test_foundation_refs_preserved() {
  local dir="$TMPBASE/test-foundation"
  "$SCRIPT_DIR/new-project.sh" \
    --name test-app \
    --output "$dir"

  # rust-template-foundation should appear in Cargo.toml deps.
  assert_file_contains "$dir/Cargo.toml" 'rust-template-foundation'

  # The mangled form (test-app-foundation) should NOT appear anywhere.
  assert_no_occurrence "$dir" "test-app-foundation"

  # The lock names no project, so it arrives byte for byte.  Nix discards the
  # foundation pin of a lock whose repository was renamed.
  if ! cmp --silent "$SCRIPT_DIR/template/flake.lock" "$dir/flake.lock"; then
    echo "  assertion failed: flake.lock differs from the template's" >&2
    return 1
  fi
}

# Build the compliance checker once so each emission test can run it against
# its output.  Gated on cargo, mirroring the cargo-check gating above.
COMPLIANCE_BIN=""
if command -v cargo &> /dev/null; then
  echo "Building the compliance checker..."
  if cargo build --quiet --manifest-path "$SCRIPT_DIR/Cargo.toml" \
    --package rust-template-compliance-cli; then
    COMPLIANCE_BIN="$(cargo metadata --format-version 1 --no-deps \
      --manifest-path "$SCRIPT_DIR/Cargo.toml" 2> /dev/null |
      jq -r '.target_directory')/debug/rust-template-compliance-cli"
  else
    echo "  (compliance checker failed to build — checks will skip)" >&2
  fi
fi

# ---------------------------------------------------------------------------
# Run all tests.
# ---------------------------------------------------------------------------
echo "Running crate-add integration tests..."
echo ""

run_test "new-project-default" test_new_project_default
run_test "new-project-cli-only" test_new_project_cli_only
run_test "new-project-server-only" test_new_project_server_only
run_test "new-project-public" test_new_project_public
run_test "add-server-to-cli-project" test_add_server_to_cli_project
run_test "custom-crate-name" test_custom_crate_name
run_test "duplicate-crate-rejection" test_duplicate_crate_rejection
run_test "foundation-refs-preserved" test_foundation_refs_preserved

echo ""
echo "$PASS passed, $FAIL failed"
[[ $FAIL -eq 0 ]]
