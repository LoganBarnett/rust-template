#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TEMPLATE_DIR="$SCRIPT_DIR/template"

# shellcheck source=scripts/script-common.sh
source "$SCRIPT_DIR/scripts/script-common.sh"

CRATE_TYPE=""
PROJECT_DIR=""
CRATE_NAME=""
PROJECT_NAME=""

usage() {
  cat << EOF
Usage: $(basename "$0") --type <cli|lib|server> --project-dir <path> [options]

  --type          Crate archetype: cli, lib, or server (required).
  --project-dir   Path to the project workspace root (required).
  --name          Crate name; defaults to the type name. Combined with the
                  project name to form the package name: <project>-<name>.
  --project-name  Project name for substitution. Auto-detected from the
                  workspace Cargo.toml if omitted (reads existing member
                  package name patterns). Required when called before any
                  crate exists (i.e. from new-project.sh).

Examples:
  $(basename "$0") --type cli --project-dir ~/dev/my-app
  $(basename "$0") --type server --project-dir ~/dev/my-app --name api
  $(basename "$0") --type cli --project-dir ~/dev/my-app --name worker --project-name my-app
EOF
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --type)
      CRATE_TYPE="$2"
      shift 2
      ;;
    --project-dir)
      PROJECT_DIR="$2"
      shift 2
      ;;
    --name)
      CRATE_NAME="$2"
      shift 2
      ;;
    --project-name)
      PROJECT_NAME="$2"
      shift 2
      ;;
    -h | --help) usage ;;
    *)
      echo "Unknown option: $1" >&2
      usage
      ;;
  esac
done

# Validate required arguments.
[[ -z "$CRATE_TYPE" ]] && {
  echo "Error: --type is required." >&2
  usage
}
[[ -z "$PROJECT_DIR" ]] && {
  echo "Error: --project-dir is required." >&2
  usage
}

case "$CRATE_TYPE" in
  cli | lib | server) ;;
  *)
    echo "Error: --type must be cli, lib, or server." >&2
    exit 1
    ;;
esac

# Default --name to the type.
[[ -z "$CRATE_NAME" ]] && CRATE_NAME="$CRATE_TYPE"

# Auto-detect project name from workspace Cargo.toml if not provided.
if [[ -z "$PROJECT_NAME" ]]; then
  if [[ -f "$PROJECT_DIR/Cargo.toml" ]]; then
    # Look for an existing crate member and extract the project name from
    # its package name (e.g. "my-app-cli" → "my-app").
    existing_member=$(grep -o '"crates/[^"]*"' "$PROJECT_DIR/Cargo.toml" | head -1 | sed 's/"crates\///; s/"//' || true)
    if [[ -n "$existing_member" && -f "$PROJECT_DIR/crates/$existing_member/Cargo.toml" ]]; then
      pkg_name=$(grep '^name = ' "$PROJECT_DIR/crates/$existing_member/Cargo.toml" | head -1 | sed 's/name = "//; s/"//')
      # Strip the crate suffix to get the project name.
      PROJECT_NAME="${pkg_name%-"$existing_member"}"
    fi
  fi
  if [[ -z "$PROJECT_NAME" ]]; then
    echo "Error: --project-name is required (could not auto-detect)." >&2
    exit 1
  fi
fi

PROJECT_NAME_UNDERSCORE="${PROJECT_NAME//-/_}"
CRATE_NAME_UNDERSCORE="${CRATE_NAME//-/_}"

# Fail if the crate directory already exists.
if [[ -d "$PROJECT_DIR/crates/$CRATE_NAME" ]]; then
  echo "Error: crate directory already exists: $PROJECT_DIR/crates/$CRATE_NAME" >&2
  exit 2
fi

# Step 3: Copy the crate template.
echo "  Adding crate: $CRATE_NAME (type: $CRATE_TYPE)"
mkdir -p "$PROJECT_DIR/crates"
# cp short flags (no long forms on BSD cp, so they cannot be spelled out):
#   -R  recurse into directories
#   -P  preserve symlinks instead of dereferencing them, matching the
#       symlink-preserving copy used in new-project.sh.
cp -RP "$TEMPLATE_DIR/crates/$CRATE_TYPE/" "$PROJECT_DIR/crates/$CRATE_NAME/"

# Remove the workspace-deps.toml from the copied crate — it is metadata for
# this script, not a project file.
rm -f "$PROJECT_DIR/crates/$CRATE_NAME/workspace-deps.toml"

# Step 4: Name substitution within the copied crate only.
# Order matters: most-specific patterns first to avoid partial matches.
crate_dir="$PROJECT_DIR/crates/$CRATE_NAME"

# 4a: rust-template-$TYPE → $PROJECT_NAME-$NAME (package/binary names)
grep -rl "rust-template-${CRATE_TYPE}" "$crate_dir" 2> /dev/null | while IFS= read -r f; do
  sed_inplace "s/rust-template-${CRATE_TYPE}/${PROJECT_NAME}-${CRATE_NAME}/g" "$f"
done || true

# 4b: rust_template_$TYPE → ${PROJECT_NAME_UNDERSCORE}_${NAME_UNDERSCORE} (Rust identifiers)
grep -rl "rust_template_${CRATE_TYPE}" "$crate_dir" 2> /dev/null | while IFS= read -r f; do
  sed_inplace "s/rust_template_${CRATE_TYPE}/${PROJECT_NAME_UNDERSCORE}_${CRATE_NAME_UNDERSCORE}/g" "$f"
done || true

# 4c: rust-template → $PROJECT_NAME (project-level refs like config file name)
grep -rl 'rust-template' "$crate_dir" 2> /dev/null | while IFS= read -r f; do
  sed_inplace "s/rust-template/${PROJECT_NAME}/g" "$f"
done || true

# 4d: rust_template → $PROJECT_NAME_UNDERSCORE (project-level Rust identifiers)
grep -rl 'rust_template' "$crate_dir" 2> /dev/null | while IFS= read -r f; do
  sed_inplace "s/rust_template/${PROJECT_NAME_UNDERSCORE}/g" "$f"
done || true

# 4e: Restore foundation crate references mangled by the substitutions above.
grep -rl "${PROJECT_NAME}-foundation" "$crate_dir" 2> /dev/null | while IFS= read -r f; do
  sed_inplace "s/${PROJECT_NAME}-foundation/rust-template-foundation/g" "$f"
done || true
grep -rl "${PROJECT_NAME_UNDERSCORE}_foundation" "$crate_dir" 2> /dev/null | while IFS= read -r f; do
  sed_inplace "s/${PROJECT_NAME_UNDERSCORE}_foundation/rust_template_foundation/g" "$f"
done || true

# Step 5: Insert member into Cargo.toml workspace members list.
sed_inplace "/# CRATE_MEMBERS/i\\
    \"crates/${CRATE_NAME}\"," "$PROJECT_DIR/Cargo.toml"

# Step 6: For binary crates, insert a sentinel-marked block into flake.nix.
if [[ "$CRATE_TYPE" != "lib" ]]; then
  # Determine the description based on the type.
  case "$CRATE_TYPE" in
    cli) crate_description="CLI application" ;;
    server) crate_description="Server process" ;;
  esac

  # Sniff the sentinel's leading whitespace from the template's flake.nix so the
  # inserted block matches the surrounding indentation regardless of how the
  # template happens to be structured.  This insulates the script from future
  # template refactors that move the sentinel to a different nesting depth.  The
  # inserted block must be alejandra-clean so spawned projects pass `treefmt
  # --ci` out of the box.  The formatter-coverage test in test-formatters.sh
  # enforces this.
  sentinel_indent=$(awk '/# CRATE_ENTRIES/ {
        match($0, /^[ \t]*/);
        print substr($0, 1, RLENGTH);
        exit;
    }' "$PROJECT_DIR/flake.nix")
  inner_indent="${sentinel_indent}  "

  sed_inplace "/# CRATE_ENTRIES/i\\
${sentinel_indent}# CRATE:${CRATE_NAME}:begin\\
${sentinel_indent}${CRATE_NAME} = {\\
${inner_indent}name = \"${PROJECT_NAME}-${CRATE_NAME}\";\\
${inner_indent}binary = \"${PROJECT_NAME}-${CRATE_NAME}\";\\
${inner_indent}description = \"${crate_description}\";\\
${sentinel_indent}};\\
${sentinel_indent}# CRATE:${CRATE_NAME}:end" "$PROJECT_DIR/flake.nix"
fi

# Step 7: Record the crate in rust-template.json's workspace inventory.  Every
# member gets an entry.  The release-binary flag is true for the binary
# archetypes, cli and server, and false for libs.  The type field names the
# archetype role.  The compliance checker reads it to follow a role crate under
# a custom name.  Its provenance-schema check asserts every member is listed
# with a type.  The release-binary workflow reads this inventory to decide what
# to build.
if [[ "$CRATE_TYPE" == "lib" ]]; then
  release_binary=false
else
  release_binary=true
fi
provenance="$PROJECT_DIR/rust-template.json"
# A server crate enables foundation's `auth` feature, whose TLS stack links
# the macOS Security / SystemConfiguration / CoreFoundation frameworks, so
# adding one turns on the `apple-frameworks` opt-in that wires the Apple SDK
# into the darwin cross-build (via foundation.lib.pkgsUnfreeFor).  The flag is
# always written explicitly so rust-template.json never leaves it absent: a
# server forces it true, any other archetype preserves an already-true value,
# and otherwise writes false — so a project that already links frameworks
# stays opted in, and one that does not carries an explicit false.
if [[ "$CRATE_TYPE" == "server" ]]; then
  apple_frameworks_expr='true'
else
  apple_frameworks_expr='(.["apple-frameworks"] // false)'
fi
# jq has no in-place edit, so write a sibling temp and move it back — the same
# idiom new-project.sh uses for config.json.  A missing provenance file is the
# normal case for spawns created before this inventory existed, so seed a fresh
# object; a malformed existing file is left to fail loudly rather than be
# silently replaced.
if [[ -f "$provenance" ]]; then
  jq --arg name "$CRATE_NAME" --arg type "$CRATE_TYPE" \
    --argjson release "$release_binary" \
    ".workspaces[\$name] = {\"release-binary\": \$release, \"type\": \$type} | .[\"apple-frameworks\"] = $apple_frameworks_expr" \
    "$provenance" > "$provenance.tmp"
else
  jq --null-input --arg name "$CRATE_NAME" --arg type "$CRATE_TYPE" \
    --argjson release "$release_binary" \
    "{workspaces: {(\$name): {\"release-binary\": \$release, \"type\": \$type}}} | .[\"apple-frameworks\"] = $apple_frameworks_expr" \
    > "$provenance.tmp"
fi
# The move stands alone so a failed jq stops the script.  `set -e` ignores a
# failure in any member of an `&&` list but the last.
mv "$provenance.tmp" "$provenance"

# Step 8: Merge workspace dependencies from workspace-deps.toml.  An entry
# spans several lines once taplo expands its features array, so the file is
# read one entry at a time rather than one line at a time.
deps_file="$TEMPLATE_DIR/crates/$CRATE_TYPE/workspace-deps.toml"

# Insert one dependency entry before the WORKSPACE_DEPS marker, unless the
# project's Cargo.toml already names that dependency.
merge_workspace_dep() {
  local entry="$1"
  local dep_name
  dep_name=$(printf '%s\n' "$entry" | head --lines=1 | sed 's/[[:space:]]*=.*//')
  local substituted_dep_name="${dep_name//rust-template/$PROJECT_NAME}"
  if grep --quiet "^${dep_name}[[:space:]]*=" "$PROJECT_DIR/Cargo.toml" 2> /dev/null ||
    grep --quiet "^${substituted_dep_name}[[:space:]]*=" "$PROJECT_DIR/Cargo.toml" 2> /dev/null; then
    return 0
  fi
  # awk inserts the entry because sed's `i` takes one line at a time.  The
  # entry travels through the environment so no quote inside it can break
  # the program.
  ENTRY="${entry//rust-template/$PROJECT_NAME}" awk '
    /# WORKSPACE_DEPS/ { print ENVIRON["ENTRY"] }
    { print }
  ' "$PROJECT_DIR/Cargo.toml" > "$PROJECT_DIR/Cargo.toml.tmp"
  mv "$PROJECT_DIR/Cargo.toml.tmp" "$PROJECT_DIR/Cargo.toml"
}

if [[ -f "$deps_file" ]]; then
  entry=""
  while IFS= read -r line; do
    if [[ -z "$line" || "$line" =~ ^[[:space:]]*# || "$line" =~ ^[[:space:]]*\[ ]]; then
      # A blank line, comment, or section header ends the open entry.
      [[ -n "$entry" ]] && merge_workspace_dep "$entry"
      entry=""
    elif [[ "$line" =~ ^[A-Za-z0-9_-]+[[:space:]]*= ]]; then
      # A `name =` line starts a new entry.
      [[ -n "$entry" ]] && merge_workspace_dep "$entry"
      entry="$line"
    else
      # Any other line continues the open entry.
      entry+=$'\n'"$line"
    fi
  done < "$deps_file"
  [[ -n "$entry" ]] && merge_workspace_dep "$entry"
fi

echo "  Crate $CRATE_NAME added successfully."
