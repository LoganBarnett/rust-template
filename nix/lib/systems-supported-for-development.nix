# The hosts Nix builds and develops on.  Both the foundation flake and the
# emitted flake key their per-system outputs by this list in place of
# nixpkgs.lib.systems.flakeExposed, so it decides where `nix develop`, `nix
# build`, and `nix flake check` work.  The systems release binaries ship for
# are a different list, systems-supported-for-release.nix.
#
# Four things bound it:
#
# 1. llvm-mingw.nix carries a toolchain only for these three hosts, and
#    mkWindowsCrossPackages refuses any other.
# 2. The Elm toolchain behind the devShells and the server's frontend build is
#    Haskell, and GHC does not bootstrap on the remaining Linux systems
#    flakeExposed names.
# 3. nixpkgs itself fails to evaluate on x86_64-freebsd.
# 4. nixpkgs 26.11 dropped x86_64-darwin and throws on any evaluation for it.
#    Intel Macs still get a release binary, cross-compiled from Linux.
#
# Adding a host here without a matching llvm-mingw release fails the assertion
# in llvm-mingw.nix.
[
  "x86_64-linux"
  "aarch64-linux"
  "aarch64-darwin"
]
