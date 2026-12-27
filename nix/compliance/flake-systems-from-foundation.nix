# Compare the systems a spawn's flake output is keyed by against the supported
# list its foundation input publishes.
#
# Backs the `flake-systems-from-foundation` compliance check.  A flake that
# iterates nixpkgs.lib.systems.flakeExposed fails `nix flake check
# --all-systems` on the hosts the toolchains do not cover.  The check asserts
# the outcome.  The output is keyed by exactly
# foundation.lib.systemsSupportedForDevelopment.  Whether the name appears in
# flake.nix is not asked.
#
# Invoked as:
#
#   nix-instantiate --eval --strict --json \
#     --extra-experimental-features "nix-command flakes" \
#     nix/compliance/flake-systems-from-foundation.nix \
#     --argstr spawn /path/to/spawn \
#     --argstr output packages
#
# Prints a JSON string: "ok" when the systems match, or "fail: ..." naming the
# drift.
#
# The list comes from the spawn's own locked foundation, not from the template
# checkout running the check.  A stale lock is the pins-current check's
# finding, so it is not repeated here.
{
  spawn,
  output,
}: let
  flake = builtins.getFlake ("path:" + spawn);
  nixpkgs = flake.inputs.foundation.inputs.nixpkgs;
  lib = nixpkgs.lib;
  outputPath = lib.splitString "." output;
  supported = flake.inputs.foundation.lib.systemsSupportedForDevelopment or null;
  shown = lib.concatStringsSep ", ";
in
  if !(flake.inputs ? foundation)
  then "fail: flake has no foundation input"
  else if supported == null
  then
    "fail: the locked foundation has no lib.systemsSupportedForDevelopment, "
    + "run nix flake update foundation"
  else if !(lib.hasAttrByPath outputPath flake)
  then "fail: flake exposes no ${output}"
  else let
    # attrNames forces only the keys of the per-system set.  No package is
    # evaluated, so an unsupported host never reaches a toolchain assertion.
    systems = builtins.attrNames (lib.getAttrFromPath outputPath flake);
    want = lib.sort (a: b: a < b) supported;
  in
    if systems == want
    then "ok"
    else
      "fail: ${output} is keyed by ${shown systems}, "
      + "foundation.lib.systemsSupportedForDevelopment is ${shown want}"
