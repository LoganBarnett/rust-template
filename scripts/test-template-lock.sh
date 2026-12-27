#!/usr/bin/env bash
# Guard the foundation pin in template/flake.lock against going stale.
#
# A spawn copies that lock.  Its flake.nix calls the foundation helpers of the
# release it was copied at, so a pin older than that release fails to evaluate.
# The publish workflow re-locks the pin on every release.  The emission tests
# cannot see a release that skipped it, because they override the foundation
# input with the working tree.
#
# The pin must be no older than the commit the latest release shipped.  That is
# the parent of the tagged release commit, since a commit cannot pin itself.

set -euo pipefail

# This is the rust-template checkout.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$SCRIPT_DIR"

# `--exit-status` turns a missing revision into a failure, not a "null" pin.
if ! pin=$(jq --exit-status --raw-output '.nodes.foundation.locked.rev' \
  template/flake.lock); then
  echo "FAIL: template/flake.lock has no foundation revision"
  exit 1
fi

# A shallow clone has no tag to describe from.  CI fetches full history for it.
if ! release=$(git describe --tags --abbrev=0 --match 'v[0-9]*' HEAD); then
  echo "FAIL: no release tag is reachable from HEAD"
  echo "  Fetch the tags and the full history, then run this again."
  exit 1
fi
shipped=$(git rev-parse --verify "${release}~1")

# `--is-ancestor` exits 0 for an ancestor and 1 for none.  Anything else means
# git could not compare, as when the pin is a commit this clone lacks.
git merge-base --is-ancestor "$shipped" "$pin" && status=0 || status=$?

case $status in
  0)
    echo "ok: template/flake.lock pins foundation at or after $release"
    ;;
  1)
    echo "FAIL: template/flake.lock pins foundation at $pin"
    echo "  That is older than $shipped, the commit $release shipped."
    echo "  The publish workflow re-locks it on every release.  See the"
    echo "  foundation-relock-dir input of reusable-publish.yml."
    exit 1
    ;;
  *)
    echo "FAIL: git could not compare the pin $pin with $shipped (exit $status)"
    exit 1
    ;;
esac
