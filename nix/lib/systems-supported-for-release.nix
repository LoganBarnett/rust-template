# The systems release binaries ship for, as Nix system doubles.  A release
# builds every binary crate for each of these and attaches the result to the
# GitHub release.  ABI variants such as the Linux gnu and musl builds or the
# opt-in Windows MSVC build are flavors of one system here, not entries.
#
# This list is wider than systems-supported-for-development.nix because the
# darwin and Windows binaries are cross-compiled from x86_64-linux.  A system
# can therefore leave the development list and stay here.  x86_64-darwin did
# when nixpkgs 26.11 dropped it.
#
# mkDarwinCrossPackages and mkWindowsCrossPackages assert their targets are in
# this list.  The release workflow's matrix is still written by hand and names
# the same systems.
[
  "x86_64-linux"
  "aarch64-linux"
  "x86_64-darwin"
  "aarch64-darwin"
  "x86_64-windows"
  "aarch64-windows"
]
