# Confirm a file ships in the source a spawn's package builds from.
#
# Backs the `build-source-has-file` compliance check.  Crane's default source
# filter keeps Cargo sources alone.  A file the build reads at compile time
# must survive the flake's filter or the Nix build fails.  The
# rust-template.json the MergeConfig derive reads is one.  The package's `src`
# carries that filter, so the check asks the filter about the file and judges
# its effect rather than its text.
#
# Invoked as:
#
#   nix-instantiate --eval --strict --json \
#     --extra-experimental-features "nix-command flakes" \
#     nix/compliance/package-source-has-file.nix \
#     --argstr spawn /path/to/spawn \
#     --argstr package cli \
#     --argstr path rust-template.json
#
# `package` is a workspace member that builds a binary.  `mkRustPackages` keys
# its package by that name, and every package shares the flake's one source.
#
# Prints a JSON string: "ok" when the file is in the source, or "fail: ..."
# naming what is missing.
{
  spawn,
  package,
  path,
}: let
  flake = builtins.getFlake ("path:" + spawn);
  system = builtins.currentSystem;
  packages = flake.packages.${system} or {};
  attr = "packages.${system}.${package}";
in
  if !(packages ? ${package})
  then "fail: flake exposes no ${attr}"
  else if !(packages.${package} ? src)
  then "fail: ${attr} has no src to judge"
  else let
    src = packages.${package}.src;
    # A filtered source is judged through its filter, asked about the file
    # under the unfiltered tree.  The filtered tree itself is not realized
    # during evaluation, so it cannot be inspected.  An unfiltered source is
    # inspected directly.
    kept =
      if src ? filter && src ? origSrc
      then src.filter "${toString src.origSrc}/${path}" "regular"
      else builtins.pathExists (src + "/${path}");
  in
    if kept
    then "ok"
    else "fail: the source ${attr} builds from lacks ${path}"
