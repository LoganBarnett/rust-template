# mkDarwinService — generate a Darwin (launchd) module for a service.
#
# Usage in a spawned project's flake.nix:
#
#   darwinModules.server = inputs.foundation.lib.mkDarwinService {
#     appName = inputs.foundation.lib.appNameOf manifest "server";
#     self = self;
#   };
#
# `manifest` is the project's parsed rust-template.json.  The app name is also
# the services.<name> key and the binary name.  An entry without app-name
# names its binary after its key.
#
# Then in a nix-darwin configuration:
#
#   imports = [ inputs.my-app.darwinModules.server ];
#
#   services.my-app-server = {
#     enable = true;
#   };
#
# Generates: launchd service with all of the trimmings (e.g. health checks, the
# user/group, log rotation)..
{
  # The binary's app name from rust-template.json.
  appName,
  self,
}: {
  config,
  lib,
  options,
  pkgs,
  ...
}: let
  name = appName;
  cfg = config.services.${name};

  # nix-darwin needs a static id and cannot allocate one, so the default comes
  # from the service name.  The range is an arbitrary choice between two
  # bounds.  Login accounts start at 501 and nix-darwin's own daemons hold 530
  # to 533.  Directory accounts usually start at 1000.
  idRangeStart = 600;
  idRangeSize = 400;
  derivedId =
    idRangeStart
    + lib.mod
    # Seven hex digits are an arbitrary width.  They spread names evenly over
    # the range and stay far inside a Nix integer.
    (lib.fromHexString
      (builtins.substring 0 7 (builtins.hashString "sha256" name)))
    idRangeSize;

  # A collision is only a mistake while the id is still the default.  An id the
  # host set is the host's choice, so it is never reported.
  idAssertion = {
    field,
    own,
    managed,
    accounts,
  }: let
    isDefault =
      options.services.${name}.${field}.highestPrio
      == (lib.mkOptionDefault null).priority;
    # nix-darwin reads an id only from an account it manages.  Any other
    # account may have none.
    holders = lib.pipe accounts [
      lib.attrValues
      (lib.filter (account:
        lib.elem account.name managed
        && account.name != own
        && account.${field} == cfg.${field}))
      (map (account: account.name))
    ];
    id = toString cfg.${field};
    heldBy = lib.concatStringsSep ", " holders;
  in {
    assertion = !isDefault || holders == [];
    message = ''
      services.${name}: the default ${field} ${id} is also held by ${heldBy}.
      Set services.${name}.${field} to an id no other account on this host uses.
    '';
  };

  # The env-var prefix comes from the app name.  The Rust MergeConfig macro
  # reads the same input from rust-template.json.  POSIX restricts env-var
  # names to letters, digits, and underscore.  See the Environment variables
  # section of crates/foundation/USAGE.org for the naming rule and the POSIX
  # 8.1 citation.
  envPrefix = lib.replaceStrings ["-"] ["_"] (lib.toLower appName);

  listenArg =
    if cfg.socket != null
    then "--listen ${cfg.socket}"
    else "--listen ${cfg.host}:${toString cfg.port}";

  execLine =
    "${cfg.package}/bin/${name}"
    + " ${listenArg}";

  healthProbe =
    # 10 is just arbitrary under the 30 second interval.
    "/usr/bin/curl --fail --silent --max-time 10"
    + lib.optionalString (cfg.socket != null) " --unix-socket ${cfg.socket}"
    + " ${cfg.healthCheck.url}";

  sharedOptions = import ./service-options.nix {
    inherit name self cfg lib pkgs;
  };

  # Shared tail for every log path description.  Each option renders on its
  # own in the generated docs, so the caveat has to appear in all of them; it
  # is bound once here rather than copied four times.
  logPathCaveat = ''
    Beware using directories that aren't ensured by macOS.  The directories
    cannot be created by the LaunchDaemon declaration nor by the user it runs
    under.  The convention of writing to files directly under `/var/log` is
    quite standard in the ecosystem.  The typical `/var/log/<service-name>` you
    might expect from a Linux systemd unit will not persist beyond OS cleanup
    events (restarts, and maybe reboots).
  '';
in {
  options.services.${name} =
    sharedOptions
    // {
      socket = lib.mkOption {
        type = lib.types.nullOr lib.types.path;
        default = "/var/run/${name}/${name}.sock";
        description = ''
          Path for the Unix domain socket used by the service.  When
          set, the server binds its own socket (no launchd socket
          activation) and the host/port options are ignored.  Set to
          null to use TCP instead.
        '';
      };

      logPathStdout = lib.mkOption {
        type = lib.types.path;
        default = "/var/log/${name}-stdout.log";
        description = ''
          File launchd writes the service's captured stdout to.

          ${logPathCaveat}
        '';
      };

      logPathStderr = lib.mkOption {
        type = lib.types.path;
        default = "/var/log/${name}-stderr.log";
        description = ''
          File launchd writes the service's captured stderr to.

          ${logPathCaveat}
        '';
      };

      user = lib.mkOption {
        type = lib.types.str;
        default = "_${name}";
        description = ''
          System user account the service runs as.  The leading
          underscore follows the macOS convention for daemon accounts.
        '';
      };

      group = lib.mkOption {
        type = lib.types.str;
        default = "_${name}";
        description = ''
          System group the service runs as.  The leading underscore
          follows the macOS convention for daemon groups.
        '';
      };

      uid = lib.mkOption {
        type = lib.types.int;
        default = derivedId;
        defaultText =
          lib.literalMD "an id in 600-999 derived from the service name";
        description = ''
          UID for the service user.  nix-darwin cannot allocate one, so the
          default is derived from the service name.  It falls in 600-999.  That
          is above the login accounts and below where directory accounts
          usually begin.  Two names can derive the same id.  The module then
          fails evaluation and names both accounts.  Set this option on one of
          them to resolve it.
        '';
      };

      gid = lib.mkOption {
        type = lib.types.int;
        default = cfg.uid;
        defaultText = lib.literalExpression "config.services.${name}.uid";
        description = ''
          GID for the service group.  It follows the UID unless set.
        '';
      };

      healthCheck = {
        enable = lib.mkOption {
          type = lib.types.bool;
          default = true;
          description = ''
            Run the periodic health-check daemon.  On by default: every server
            serves `/healthz`, and one that cannot answer it is restarted
            rather than left running.
          '';
        };

        url = lib.mkOption {
          type = lib.types.str;
          default =
            if cfg.socket != null
            then "http://localhost/healthz"
            else "http://127.0.0.1:${toString cfg.port}/healthz";
          defaultText = lib.literalExpression ''
            if cfg.socket != null
            then "http://localhost/healthz"
            else "http://127.0.0.1:''${toString cfg.port}/healthz"
          '';
          example = "http://127.0.0.1:3000/healthz";
          description = ''
            URL the health-check daemon probes every 30 seconds.  When the
            service listens on a Unix socket the request goes over that socket
            and the URL's host is ignored.  A failed probe restarts the
            service through launchd.
          '';
        };

        logPathStdout = lib.mkOption {
          type = lib.types.path;
          default = "/var/log/${name}-healthcheck-stdout.log";
          description = ''
            File launchd writes the health-check agent's captured stdout to.

            ${logPathCaveat}
          '';
        };

        logPathStderr = lib.mkOption {
          type = lib.types.path;
          default = "/var/log/${name}-healthcheck-stderr.log";
          description = ''
            File launchd writes the health-check agent's captured stderr to.
            This is where an unhealthy service that could not be killed accounts
            for itself.

            ${logPathCaveat}
          '';
        };
      };
    };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = let
          oidcFields = [cfg.oidcIssuer cfg.oidcClientId cfg.oidcClientSecretFile];
          setCount = lib.count (x: x != null) oidcFields;
        in
          setCount == 0 || setCount == 3;
        message = ''
          services.${name}: OIDC configuration is partial.
          Set all three of oidcIssuer, oidcClientId, and oidcClientSecretFile,
          or leave all three null for unauthenticated admin mode.
        '';
      }
      {
        assertion = cfg.oidcIssuer == null || cfg.baseUrl != null;
        message = ''
          services.${name}: OIDC needs baseUrl.  The provider redirects the
          browser to "<baseUrl>/auth/callback", and only the deployment knows
          that address.
        '';
      }
      (idAssertion {
        field = "uid";
        own = cfg.user;
        managed = config.users.knownUsers;
        accounts = config.users.users;
      })
      (idAssertion {
        field = "gid";
        own = cfg.group;
        managed = config.users.knownGroups;
        accounts = config.users.groups;
      })
    ];

    users.users.${cfg.user} = {
      uid = cfg.uid;
      gid = cfg.gid;
      home = "/var/empty";
      shell = "/usr/bin/false";
      description = "${name} service user";
      isHidden = true;
    };

    users.groups.${cfg.group} = {
      gid = cfg.gid;
      members = [cfg.user];
    };

    users.knownUsers = [cfg.user];
    users.knownGroups = [cfg.group];

    # Rotate launchd-captured logs via newsyslog.  Without this, stdout
    # and stderr grow without bound — launchd does not rotate the files
    # it opens for StandardOutPath / StandardErrorPath.  Flags:
    #   N — no signal.  The service is not syslogd and does not handle
    #       SIGHUP for log re-open; launchd owns the file descriptors
    #       and continues writing to the rotated file's inode until the
    #       service restarts.  Acceptable for low-volume launchd logs;
    #       high-volume services should restart on rotation or write
    #       their own logs via a rotating sink.
    #   J — bzip2-compress archived rotations.
    # size is in KB (10240 = 10 MB); count is archives retained.
    environment.etc."newsyslog.d/${name}.conf".text = let
      rotateLine = file: "${file} ${cfg.user}:${cfg.group} 640 5 10240 * NJ";
    in
      lib.concatStringsSep "\n" (
        [
          "# logfilename [owner:group] mode count size when flags"
          (rotateLine cfg.logPathStdout)
          (rotateLine cfg.logPathStderr)
        ]
        ++ lib.optionals cfg.healthCheck.enable [
          (rotateLine cfg.healthCheck.logPathStdout)
          (rotateLine cfg.healthCheck.logPathStderr)
        ]
      )
      + "\n";

    # Every scalar serviceConfig value is wrapped in lib.mkDefault so a
    # downstream module can override one field with plain assignment
    # instead of mkForce.  KeepAlive is wrapped too.  It is one restart
    # policy rather than a list of contributions, so a replacement is the
    # natural override.  EnvironmentVariables is per-key mkDefault'd via
    # mapAttrs so the attrset itself still accepts additive contributions.
    #
    # Configuration does not go through the launch script.  A setting has
    # its <app>_<flag> environment variable.  A rendered config file goes
    # through the configFile option.  Replace `script` only to change how
    # the process is launched.
    launchd.daemons.${name} = {
      # A missing package fails at exec and lands in the stderr log.
      # nix-darwin turns `script` into ProgramArguments that wait for the
      # Nix store to mount and then exec the script.  Waiting on the
      # package path instead would block in wait4path with nothing logged.
      script = lib.mkDefault ''
        set -euo pipefail
        ${lib.optionalString (cfg.socket != null) ''
          # BSD mkdir has no long form of -p.
          /bin/mkdir -p ${dirOf cfg.socket}
          /usr/sbin/chown ${cfg.user}:${cfg.group} ${dirOf cfg.socket}
          /bin/chmod 0750 ${dirOf cfg.socket}
        ''}
        # The daemon has no UserName or GroupName, so launchd starts it as
        # root.  Root can set up a socket directory first.  The service runs
        # as its own user.
        exec /usr/bin/sudo --preserve-env --user ${cfg.user} ${execLine}
      '';
      serviceConfig = {
        RunAtLoad = lib.mkDefault true;
        KeepAlive = lib.mkDefault {
          Crashed = true;
          SuccessfulExit = false;
        };
        ThrottleInterval = lib.mkDefault 30;
        ProcessType = lib.mkDefault "Background";
        EnvironmentVariables = lib.mapAttrs (_: lib.mkDefault) (
          {
            "${envPrefix}_log_level" = cfg.logLevel;
            "${envPrefix}_log_format" = cfg.logFormat;
          }
          // lib.optionalAttrs (cfg.baseUrl != null) {
            "${envPrefix}_base_url" = cfg.baseUrl;
          }
          // lib.optionalAttrs (cfg.oidcIssuer != null) {
            "${envPrefix}_oidc_issuer" = cfg.oidcIssuer;
            "${envPrefix}_oidc_client_id" = cfg.oidcClientId;
            "${envPrefix}_oidc_client_secret_file" = cfg.oidcClientSecretFile;
          }
          // lib.optionalAttrs (cfg.configFile != null) {
            "${envPrefix}_config" = toString cfg.configFile;
          }
        );
        StandardOutPath = lib.mkDefault cfg.logPathStdout;
        StandardErrorPath = lib.mkDefault cfg.logPathStderr;
      };
    };

    # Probe the health check, and restart on failure.
    launchd.daemons."${name}-healthcheck" =
      lib.mkIf cfg.healthCheck.enable
      {
        serviceConfig = {
          ProgramArguments = lib.mkDefault [
            "/bin/sh"
            "-c"
            "${healthProbe} || /bin/launchctl kickstart -k system/${
              config.launchd.daemons.${name}.serviceConfig.Label
            }"
          ];
          StartInterval = lib.mkDefault 30;
          RunAtLoad = lib.mkDefault false;
          ProcessType = lib.mkDefault "Background";
          StandardOutPath = lib.mkDefault cfg.healthCheck.logPathStdout;
          StandardErrorPath = lib.mkDefault cfg.healthCheck.logPathStderr;
        };
      };
  };
}
