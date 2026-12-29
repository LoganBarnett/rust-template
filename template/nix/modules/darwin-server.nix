# Darwin (macOS/launchd) module for the rust-template-spawn-server service.
# Thin wrapper around the foundation's mkDarwinService helper.  See
# mkNixosService for the Linux/systemd equivalent.  Cross-platform
# declarations live in `./common.nix`, which is imported below so
# anything added there merges into both platform modules via the
# module-merge system.
#
# This file is the seam where nix-darwin-only declarations (e.g.
# launchd drop-ins, defaults.NSGlobalDomain entries) belong.  Adding
# to the `imports` list or declaring `config.launchd.…` here merges
# with the foundation-generated service module — no restructuring
# needed to introduce a platform-specific bit.
#
# Minimal usage (defaults to Unix domain socket):
#
#   inputs.rust-template-spawn.darwinModules.server
#
#   services.rust-template-spawn-server = {
#     enable = true;
#   };
#
# To use TCP instead:
#
#   services.rust-template-spawn-server = {
#     enable = true;
#     socket = null;
#     port   = 8080;
#   };
#
# To hand the service a config file rendered by Nix:
#
#   services.rust-template-spawn-server = {
#     enable = true;
#     configFile = (pkgs.formats.toml {}).generate "config.toml" {
#       greeting = "hello";
#     };
#   };
#
# The module passes the path through the binary's `<app>_config`
# environment variable.  A setting with a flag of its own goes in the
# service environment instead, so configFile is for nested configuration.
#
# The health check is on by default and probes /healthz over the service's
# listener.  To point it elsewhere:
#
#   services.rust-template-spawn-server = {
#     enable = true;
#     healthCheck.url = "http://127.0.0.1:3000/healthz";
#   };
#
# The account ids are derived from the service name.  A host whose account
# already exists under another id pins them:
#
#   services.rust-template-spawn-server = {
#     enable = true;
#     uid = 401;
#     gid = 401;
#   };
{
  self,
  foundation,
  # The server's app name.  mkFlake reads it from rust-template.json.
  appName,
}: {
  imports = [
    ./common.nix
    (foundation.lib.mkDarwinService {
      inherit appName self;
    })
  ];
}
