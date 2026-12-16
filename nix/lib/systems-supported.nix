# The build hosts the template supports.  Both the foundation flake and the
# emitted flake iterate this list in place of nixpkgs.lib.systems.flakeExposed.
#
# Three things bound it:
#
# 1. llvm-mingw.nix carries a toolchain only for these four hosts, and
#    mkWindowsCrossPackages refuses any other.
# 2. The Elm toolchain behind the devShells and the server's frontend build is
#    Haskell, and GHC does not bootstrap on the remaining Linux systems
#    flakeExposed names.
# 3. nixpkgs itself fails to evaluate on x86_64-freebsd.
#
# Adding a host here without a matching llvm-mingw release fails the assertion
# in llvm-mingw.nix.
[
  "x86_64-linux"
  "aarch64-linux"
  "x86_64-darwin"
  "aarch64-darwin"
]
