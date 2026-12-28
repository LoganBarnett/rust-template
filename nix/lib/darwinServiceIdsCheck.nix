# Darwin has no auto-assigned user IDs for services.  Or nix-darwin doesn't.
# Either way that leaves assignment to us.  We default to using a hash over the
# service name but collisions are not as rare as we'd like and potentially
# catastrophic when they happen.
#
# So we need an assertion to check that these collisions do not happen.
# Fortunately we can build one here using `highestPrio` so we know if an
# override took it.  If a flake author wants to re-use UIDs, then we allow that
# with no error.  This is just for the hashed collisions.
#
# This `nix flake check` derivation proves how mkDarwinService assigns account
# ids.  Two services share one host without setting an id.  Only a default id
# is ever reported as a collision.
{
  pkgs,
  nix-darwin,
  # The service modules default their packages to this flake.
  self,
}: let
  lib = nix-darwin.inputs.nixpkgs.lib;
  mkDarwinService = import ./mkDarwinService.nix;
  # The names are arbitrary.  They only have to derive different ids.
  first = "ids-first-server";
  second = "ids-second-server";
  hostConfig = modules:
    (nix-darwin.lib.darwinSystem {
      modules =
        [
          (mkDarwinService {
            appName = first;
            inherit self;
          })
          (mkDarwinService {
            appName = second;
            inherit self;
          })
          {
            nixpkgs.hostPlatform = "aarch64-darwin";
            system.stateVersion = 6;
          }
        ]
        ++ modules;
    })
    .config;
  failedAssertions = config:
    map (assertion: assertion.message)
    (lib.filter (assertion: !assertion.assertion) config.assertions);

  shared = hostConfig [
    {
      services.${first}.enable = true;
      services.${second}.enable = true;
    }
  ];
  # nix-darwin keys these maps by id, so forcing them forces every id.
  sharedIds = {inherit (shared.users) uids gids;};

  # The squatter takes the id the first service derives.  Reading it from the
  # evaluation keeps the check independent of the hash.
  firstId = shared.services.${first}.uid;
  squatter = {
    users.users._squatter = {
      uid = firstId;
      gid = firstId;
    };
    users.groups._squatter.gid = firstId;
    users.knownUsers = ["_squatter"];
    users.knownGroups = ["_squatter"];
  };
  squatted = failedAssertions (hostConfig [
    {services.${first}.enable = true;}
    squatter
  ]);
  pinned = failedAssertions (hostConfig [
    {
      services.${first} = {
        enable = true;
        uid = firstId;
        gid = firstId;
      };
    }
    squatter
  ]);

  reportsSquatter = field:
    lib.any
    (message:
      lib.hasInfix "services.${first}.${field}" message
      && lib.hasInfix "_squatter" message)
    squatted;
  problems =
    lib.optional (failedAssertions shared != [])
    "two services with default ids fail an assertion on one host"
    ++ lib.optional (!(reportsSquatter "uid"))
    "a default uid held by another account is not reported"
    ++ lib.optional (!(reportsSquatter "gid"))
    "a default gid held by another account is not reported"
    ++ lib.optional (pinned != [])
    "an id the host set explicitly is reported as a collision";
in
  # Forcing the id maps first lets nix-darwin's own conflict error through.
  builtins.deepSeq sharedIds (
    if problems == []
    then pkgs.writeText "darwin-service-ids.json" (builtins.toJSON sharedIds)
    else throw "mkDarwinService ids: ${lib.concatStringsSep ", " problems}"
  )
