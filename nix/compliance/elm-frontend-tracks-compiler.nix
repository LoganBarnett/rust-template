# Confirm a spawn's Elm frontend follows the compiler its nixpkgs ships.
#
# Backs the `elm-frontend-tracks-compiler` compliance check.  The Elm compiler
# reads its package cache from `$ELM_HOME/<version>/`, and `elm make` refuses
# an application whose `elm.json` names another version.  The layout the
# frontend derivation builds and the `elm.json` it builds from must therefore
# both name `pkgs.elmPackages.elm.version`.  The expected version comes from
# the nixpkgs the spawn builds with, so the check follows the pin instead of
# carrying a literal that moves with it.
#
# Invoked as:
#
#   nix-instantiate --eval --strict --json \
#     --extra-experimental-features "nix-command flakes" \
#     nix/compliance/elm-frontend-tracks-compiler.nix \
#     --argstr spawn /path/to/spawn \
#     --argstr package server
#
# `package` is the workspace member declaring the server role.  `mkRustPackages`
# keys its package by that name.  The server package exposes its frontend
# derivation as the `frontend` passthru, and the frontend exposes the version
# it laid the registry out under as `elmVersion`.
#
# Prints a JSON string: "ok" when both agree with the compiler, or "fail: ..."
# naming what disagrees.
{
  spawn,
  package,
}: let
  flake = builtins.getFlake ("path:" + spawn);
  nixpkgs = flake.inputs.foundation.inputs.nixpkgs;
  system = builtins.currentSystem;
  # Plain nixpkgs for the checker's system.  The spawn's own `pkgs` adds
  # overlays, and none of them touches the Elm compiler.
  pkgs = nixpkgs.legacyPackages.${system};
  compiler = pkgs.elmPackages.elm.version;
  packages = flake.packages.${system} or {};
  attr = "packages.${system}.${package}";
in
  if !(packages ? ${package})
  then "fail: flake exposes no ${attr}"
  else if !(packages.${package} ? frontend)
  then "fail: ${attr} exposes no frontend passthru"
  else let
    frontend = packages.${package}.frontend;
    outline =
      builtins.fromJSON (builtins.readFile (frontend.src + "/elm.json"));
    declared = outline."elm-version";
  in
    if !(frontend ? elmVersion)
    then "fail: ${attr}.frontend exposes no elmVersion passthru"
    else if frontend.elmVersion != compiler
    then
      "fail: ${attr}.frontend lays its registry out under Elm "
      + "${frontend.elmVersion}, but nixpkgs ships ${compiler}"
    else if declared != compiler
    then
      "fail: elm.json declares elm-version ${declared}, but nixpkgs ships "
      + compiler
    else "ok"
