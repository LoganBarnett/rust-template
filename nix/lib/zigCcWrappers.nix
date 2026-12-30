# zigCcWrappers — `zig cc` and `zig c++` wrapper scripts pinned to one target.
#
# A build script that compiles C through the `cc` crate runs in every cargo
# phase.  Pointing CC and CXX at these wrappers keeps one C toolchain in all of
# them.  They mirror the wrappers cargo-zigbuild writes internally.  It honours
# ours because it only sets its own when the variable is unset.
{
  # Per-system nixpkgs, for zig and cargo-zigbuild.
  pkgs,
  # The rustc target triple.  It only names the scripts.
  target,
  # Arguments for zig's driver, such as `-target x86_64-linux-musl`.  The
  # target stays single-dash.  cargo-zigbuild drops `--target=`.  The objects
  # then come out built for the host.
  args,
}: let
  # zig is forced onto PATH so the wrapper works under a build script that
  # scrubs it.
  wrapper = name: driver:
    pkgs.writeShellScript "${name}-${target}" ''
      export PATH="${pkgs.zig}/bin:$PATH"
      exec ${pkgs.cargo-zigbuild}/bin/cargo-zigbuild zig ${driver} \
        -- ${args} "$@"
    '';
in {
  cc = wrapper "zigcc" "cc";
  cxx = wrapper "zigcxx" "c++";
}
