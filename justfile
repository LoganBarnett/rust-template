# -*- mode: just; just-indent-offset: 2; indent-tabs-mode: nil; -*-
# Run the entire test suite.
#
# The developer entry point: runs every test script locally.  CI runs the
# same scripts as a matrix in .github/workflows/ci.yml rather than through
# this recipe, so a new script must be added in both places to gate
# everywhere — here for local runs and there for CI.
test: test-integration test-formatters ci-test test-runner-labels \
  test-merge-when-green test-template-lock

# Crate-add and project-emission integration tests.
#
# Emits projects into temporary directories and asserts on file
# layout, sentinel markers, name substitution, and (when nix is
# available) flake-evaluation cleanliness.  The flake-eval check
# catches API drift between the template's emitted flake.nix and
# the foundation library it depends on.
test-integration:
  ./scripts/test-crate-add.sh

# Formatter-coverage test.
#
# Spawns a fresh project and verifies that every formatter declared
# in template/treefmt.toml is on PATH inside the devShell and
# actually rewrites known-malformed files.
test-formatters:
  ./scripts/test-formatters.sh

# Full-CI emission test.
#
# Emits a fresh cli+server project, points its foundation dependency at the
# on-disk rust-template, and runs the same clippy and test gates the spawn's
# own CI runs.  Catches archetype drift that only surfaces on a real compile —
# the other emission tests evaluate the flake but never build the crates.
ci-test:
  ./scripts/ci-test.sh

# Floating-runner-label guard.
#
# Fails when any workflow selects a GitHub-hosted runner by a `-latest`
# label.  The labels are pinned so the image changes only through the
# scheduled dependency bump's CI-gated pull request, never under every
# branch at once.
test-runner-labels:
  ./scripts/test-runner-labels.sh

# Tests the merge-when-green verdict against crafted pull request facts.
test-merge-when-green:
  ./scripts/test-merge-when-green.sh

# Stale-template-lock guard.
#
# Fails when template/flake.lock pins a foundation older than the one the
# latest release shipped.  The publish workflow re-locks it on every release,
# and no other test notices a release that skipped it.
test-template-lock:
  ./scripts/test-template-lock.sh

# Audit every registered spawn against the compliance manifest.
#
# Runs the Rust compliance checker (crates/compliance-cli) against the
# spawns in config.json, reporting per-check results (each with a stable
# id) and exiting non-zero when any check fails.  This is a fleet audit,
# deliberately not part of `test`: the template repo's build must not gate
# on whether other repositories are currently in compliance.  Arguments
# pass through, e.g. `just compliance --project my-app --format json`.
compliance *ARGS:
  cargo run --quiet --package rust-template-compliance-cli -- {{ARGS}}

# Bump every dependency the workspace's constraints allow, with changelog.
#
# The working-tree half of the scheduled dependency-bump flow: runs `cargo
# update` across the workspace, classifies each bump against `cargo audit`,
# advances the pinned GitHub-hosted runner labels in the workflows, and
# composes the CHANGELOG entries — then stops.  Nothing is committed or
# pushed; review the diff and commit yourself.  The scheduled workflow
# (.github/workflows/dependency-bump.yml) runs the same engine and owns the
# branch/PR/merge half.  Runs from source (like `just compliance`) so local
# changes to the crates are exercised directly.  Pass --dry-run true to
# preview.
dependency-bump *args:
  cargo run --quiet --package rust-template-dependency-bump-cli -- {{args}}

# Review the current change set against the project's conventions.
#
# Sends only the files it has not already judged to a nested reviewer and
# reports what stands, recording its verdicts per file in review.json at the
# repository root so addressing one file does not re-review the rest.  Runs
# from source (like `just compliance`) so local changes to the crates are
# exercised directly; `--help` documents the flags.
#
# Exit code 1 means the review ran and found something; 2 means it could not
# judge the tree in full.  `just` reports either as a failed recipe, so read
# the code: a 1 with findings printed above it is the tool working, not
# breaking.
review *args:
  cargo run --quiet --package rust-template-review-cli -- {{args}}
