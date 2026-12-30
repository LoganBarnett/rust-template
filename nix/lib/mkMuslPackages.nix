# mkMuslPackages — statically-linked musl variants of a workspace's binaries
# for one system.
#
# A binary dynamically linked against glibc only runs where a compatible glibc
# is present, which excludes musl-based distributions and older releases.  A
# musl build links the C runtime statically, producing an artifact that runs on
# any Linux system with no runtime libc dependency.  This helper builds such a
# variant for every binary the workspace produces and names it `<name>-musl`.
#
# Only Linux systems have a musl target; for any other system the helper returns
# an empty set, so a caller can merge its result unconditionally.
#
# The musl build skips the test phase: the same sources are already exercised by
# the native build and the workspace test check in the same release, so this is
# a repackage for a different libc rather than new code to gate.
#
# Usage (mirrors mkRustPackages — the caller already has these in scope):
#
#   packages =
#     rustPackages.packages
#     // mkMuslPackages {inherit self pkgs system crates crane commonArgs;}
#     // {default = ...;};
#
# Returns a single-system attrset of `<name>-musl` packages (empty on
# non-Linux).
{
  # Flake `self` — forwarded to mkRustPackages for `cleanCargoSource` and
  # per-crate override resolution.
  self,
  # Per-system nixpkgs with the rust-overlay applied (for `rust-bin`).
  pkgs,
  # The Nix system being built for; selects the musl target triple.
  system,
  # Workspace crate map, the same value passed to mkRustPackages.
  crates,
  # The crane flake input, used to build a musl-targeted crane lib.
  crane,
  # The caller's crane commonArgs (such as buildInputs, nativeBuildInputs, or
  # env), threaded through so a project's native dependencies reach the musl
  # build the same way they reach mkRustPackages; the musl target-specifics
  # below are overlaid on top.  Defaults to empty for callers that pass none.
  commonArgs ? {},
}: let
  mkRustPackages = import ./mkRustPackages.nix;
  zigCcWrappers = import ./zigCcWrappers.nix;
  # The musl target triple for each Linux system.  Systems absent here have no
  # musl variant.
  muslTargetFor = {
    x86_64-linux = "x86_64-unknown-linux-musl";
    aarch64-linux = "aarch64-unknown-linux-musl";
  };
in
  if !(muslTargetFor ? ${system})
  then {}
  else let
    muslTarget = muslTargetFor.${system};
    craneLib =
      (crane.mkLib pkgs).overrideToolchain
      (p: p.rust-bin.stable.latest.default.override {targets = [muslTarget];});
    # zig names the architecture alone, the first field of the triple.
    zigArch = pkgs.lib.head (pkgs.lib.splitString "-" muslTarget);
    # The host `cc` compiles against glibc headers.  A C dependency that calls
    # libc then asks the musl link for glibc-only symbols.  aws-lc-sys does, and
    # fails on `__isoc23_sscanf` and `__memcpy_chk`.
    zigWrappers = zigCcWrappers {
      inherit pkgs;
      target = muslTarget;
      # zig turns on UBSan for unoptimized C, and aws-lc-sys builds its
      # jitterentropy at -O0.  The host linker has no UBSan runtime to link.
      # `-target` is single-dash because cargo-zigbuild drops `--target=`.
      args = "-fno-sanitize=all -target ${zigArch}-linux-musl";
    };
    ccEnvTarget = pkgs.lib.replaceStrings ["-"] ["_"] muslTarget;
    muslArgs =
      commonArgs
      // {
        # A source the caller assembled wins, since it may keep files crane's
        # Cargo-only filter would drop; the filter is the default otherwise.
        src = commonArgs.src or (craneLib.cleanCargoSource self);
        CARGO_BUILD_TARGET = muslTarget;
        # musl targets link the C runtime statically by default; state it
        # explicitly so the intent survives a toolchain default change.
        CARGO_BUILD_RUSTFLAGS = "-C target-feature=+crt-static";
        "CC_${ccEnvTarget}" = "${zigWrappers.cc}";
        "CXX_${ccEnvTarget}" = "${zigWrappers.cxx}";
        # cargo-zigbuild caches under $HOME/.cache and zig under its own cache
        # dir.  crane's HOME is read-only, so both point at the build tree.
        preBuild =
          (commonArgs.preBuild or "")
          + ''
            export HOME="$TMPDIR"
            export ZIG_GLOBAL_CACHE_DIR="$TMPDIR/zig-cache"
          '';
        doCheck = false;
      };
    muslPackages =
      (mkRustPackages {
        inherit self pkgs craneLib crates;
        commonArgs = muslArgs;
      }).packages;
  in
    pkgs.lib.mapAttrs'
    (name: pkg: pkgs.lib.nameValuePair "${name}-musl" pkg)
    muslPackages
