# mkFlake builds the whole flake of a spawned project from one call.
#
# A spawn declares the foundation as its only input.  Nixpkgs, crane, the Rust
# overlay, and the rest come from the foundation's own lock.  One bump of the
# foundation then moves a set that was tested together.  A spawn that needs a
# different nixpkgs sets `inputs.foundation.inputs.nixpkgs.follows`.
#
# Usage:
#
#   outputs = {self, foundation}:
#     foundation.lib.mkFlake {
#       inherit self;
#       name = "my-app";
#     };
#
# Every other argument is optional.  The result is a plain attribute set, so a
# spawn adds top-level outputs of its own with `//`.  The `mk*` helpers this
# calls stay exported for a project the wrapper cannot express.
{
  # The foundation flake.  It supplies the helpers and the tool packages.
  foundation,
  # The foundation's inputs, which every spawn builds against.  They are passed
  # apart from `foundation` because the foundation calls this for its own
  # flake.  Reading `self.inputs` there recurses while its outputs are still
  # being assembled.
  inputs,
}: {
  # The spawn's own flake.
  self,
  # The project name.  It names the whole-workspace package and the dev shell
  # banner.
  name,
  # Adjusts the crate map derived from rust-template.json.  It receives the
  # derived map and returns the one to build.
  crates ? (derived: derived),
  # Crane arguments for every build, given `{pkgs, system, craneLib}`.  They
  # merge over the defaults, so a `src` here replaces the default source.  A
  # replacement must keep rust-template.json, which the MergeConfig derive
  # reads.  The build inputs and `env` also reach both dev shells.
  commonArgs ? (_: {}),
  # Crane arguments for one release variant, given the same set.  The keys are
  # `musl`, `gnu`, `darwin`, `windows`, and `windowsMsvc`.  Each merges over
  # `commonArgs` for that variant alone.
  variantArgs ? (_: {}),
  # The Rust toolchain for native builds and the dev shells, given `pkgs`.
  toolchain ? (pkgs: pkgs.rust-bin.stable.latest.default),
  # Additions to the default dev shell, given `{pkgs, system, craneLib}`.
  # `buildInputs`, `nativeBuildInputs`, `packages`, and `shellHook` append to
  # the baseline, and `env` merges over it.  Any other attribute reaches
  # `mkShell` as it is.
  devShell ? (_: {}),
  # Additions to the `ci` dev shell, given the same set.  `buildInputs` and
  # `nativeBuildInputs` append to the baseline, and `env` merges over it.  Any
  # other attribute reaches `foundation.lib.mkCiShell` as it is, so one can
  # replace a baseline tool or export a variable.
  ciShell ? (_: {}),
  # Extra per-system outputs, given `{pkgs, system, craneLib, packages}`.  That
  # `packages` is the baseline set, so an entry here can wrap one of them.  The
  # result may hold `packages`, `apps`, `checks`, and `devShells`.  Each merges
  # over the baseline, so an entry here wins.  The signature, smoke, and
  # release checks cover the extra packages too.
  perSystem ? (_: {}),
}: let
  inherit (inputs) nixpkgs rust-overlay crane changelog-roller nix-darwin;
  inherit (nixpkgs) lib;
  inherit (foundation.lib) appNameOf systemsSupportedForDevelopment;

  manifestFile = self + "/rust-template.json";
  manifest =
    if builtins.pathExists manifestFile
    then builtins.fromJSON (builtins.readFile manifestFile)
    else
      throw (
        "mkFlake found no rust-template.json at the root of ${name}.  "
        + "That file names the crates to build."
      );
  workspaces =
    manifest.workspaces
    or (throw (
      "The rust-template.json of ${name} has no workspaces map.  "
      + "mkFlake reads the crates to build from it."
    ));
  typeOf = key: workspace:
    workspace.type
    or (throw (
      "The rust-template.json of ${name} gives the workspace ${key} "
      + "no type.  mkFlake builds each one whose type is not lib."
    ));

  # Cargo names the executable after the package unless a `[[bin]]` table says
  # otherwise.  A crate with several such tables yields the first.  The
  # `crates` argument can name another.
  crateFor = key: let
    cargo =
      builtins.fromTOML
      (builtins.readFile (self + "/crates/${key}/Cargo.toml"));
    bins = (cargo.bin or []) ++ [{inherit (cargo.package) name;}];
  in {
    inherit (cargo.package) name;
    binary = (builtins.head bins).name;
  };
  crateMap = crates (lib.mapAttrs (key: _: crateFor key)
    (lib.filterAttrs (key: workspace: typeOf key workspace != "lib")
      workspaces));

  hasFrontend = builtins.pathExists (self + "/frontend/elm.json");

  # The server's app name is the service name.
  serverMember =
    lib.findFirst
    (key: typeOf key workspaces.${key} == "server")
    null
    (lib.attrNames workspaces);
  serverAppName = appNameOf manifest serverMember;

  # A spawn keeps its service modules under nix/modules.  The files ship in
  # every spawn, so the manifest says whether there is a server to run.  A
  # project without one exports an empty set, and gets no eval check for it.
  modulesFrom = file: let
    path = self + "/nix/modules/${file}";
    server = import path {
      inherit self foundation;
      appName = serverAppName;
    };
  in
    lib.optionalAttrs (serverMember != null && builtins.pathExists path) {
      inherit server;
      default = server;
    };
  nixosModules = modulesFrom "nixos-server.nix";
  darwinModules = modulesFrom "darwin-server.nix";

  suffixed = suffixes:
    lib.filterAttrs
    (key: _: lib.any (suffix: lib.hasSuffix suffix key) suffixes);

  systemOutputs = lib.genAttrs systemsSupportedForDevelopment (system: let
    # The quarantined unfree instance below takes the same overlays, so it
    # stays consistent with this build `pkgs`.
    overlays = [(import rust-overlay)];
    pkgs = import nixpkgs {inherit system overlays;};
    craneLib = (crane.mkLib pkgs).overrideToolchain toolchain;
    hookArgs = {inherit pkgs system craneLib;};
    rust = (toolchain pkgs).override {
      extensions = [
        # rust-analyzer reads the standard library source.
        "rust-src"
        "rust-analyzer"
        "rustfmt"
      ];
    };

    baseArgs =
      {
        # Crane's own filter keeps Cargo sources alone.  The MergeConfig derive
        # reads rust-template.json for each binary's app name, so the manifest
        # ships with the source too.  Every build variant takes this source.
        src = lib.cleanSourceWith {
          src = lib.cleanSource self;
          filter = path: type:
            craneLib.filterCargoSources path type
            || baseNameOf path == "rust-template.json";
          name = "source";
        };
        # This scopes the whole-workspace package and the shared dependency
        # build.  mkRustPackages sets the scope of each crate's own build.
        # Integration tests under tests/ may need services the sandbox lacks,
        # so only unit tests run.
        cargoTestExtraArgs = "--lib --bins";
      }
      // commonArgs hookArgs;
    variants = variantArgs hookArgs;
    helperArgs = variant: {
      inherit self pkgs system crane;
      crates = crateMap;
      commonArgs = baseArgs // (variants.${variant} or {});
    };

    rustPackages = foundation.lib.mkRustPackages {
      inherit self pkgs craneLib;
      crates = crateMap;
      commonArgs = baseArgs;
    };
    # Evaluating the SDK accepts Apple's licence.  The manifest flag is that
    # consent.  The unfree instance keeps it out of the build `pkgs`.
    appleSdk =
      if manifest.apple-frameworks or false
      then
        (foundation.lib.pkgsUnfreeFor {
          inherit nixpkgs system overlays;
        }).apple-sdk.src
      else null;
    darwinCrossPackages =
      foundation.lib.mkDarwinCrossPackages
      (helperArgs "darwin" // {inherit appleSdk;});
    windowsCrossPackages =
      foundation.lib.mkWindowsCrossPackages (helperArgs "windows");
    # Evaluating the SDK accepts Microsoft's licence.  The manifest flag is
    # that consent.
    xwinSdk =
      if manifest.windows-msvc or false
      then foundation.lib.xwinSdk {inherit pkgs;}
      else null;
    windowsMsvcCrossPackages =
      foundation.lib.mkWindowsMsvcCrossPackages
      (helperArgs "windowsMsvc" // {inherit xwinSdk;});
    baselinePackages =
      rustPackages.packages
      // foundation.lib.mkMuslPackages (helperArgs "musl")
      // foundation.lib.mkGnuPortablePackages (helperArgs "gnu")
      // darwinCrossPackages
      // windowsCrossPackages
      // windowsMsvcCrossPackages
      // {
        default = craneLib.buildPackage (baseArgs // {pname = name;});
      };

    # Only arm64 macOS enforces signatures, so only those outputs are checked.
    # The set is empty off x86_64-linux, where no darwin output is built.
    aarch64DarwinPackages = suffixed ["-aarch64-darwin"] packages;
    checks =
      rustPackages.checks
      // lib.optionalAttrs (aarch64DarwinPackages != {}) {
        darwinSignatures = foundation.lib.mkDarwinSignatureCheck {
          inherit pkgs;
          darwinPackages = aarch64DarwinPackages;
        };
      }
      # wine runs a win64 PE reliably on x86_64-linux alone.  That host also
      # builds every release output, so both checks are gated to it.
      // lib.optionalAttrs (system == "x86_64-linux") {
        windowsSmoke = foundation.lib.mkWindowsSmokeCheck {
          inherit pkgs;
          windowsPackages = suffixed ["-x86_64-windows"] packages;
        };
        releaseOutputs = foundation.lib.mkReleaseOutputsCheck {
          inherit pkgs;
          releasePackages =
            suffixed ["-gnu" "-musl" "-darwin" "-windows" "-windows-msvc"]
            packages;
        };
      }
      // lib.optionalAttrs (darwinModules ? server) {
        darwinServiceEvaluates = foundation.lib.mkDarwinServiceEvalCheck {
          inherit pkgs nix-darwin;
          name = serverAppName;
          module = darwinModules.server;
        };
      }
      // lib.optionalAttrs (nixosModules ? server) {
        nixosServiceEvaluates = foundation.lib.mkNixosServiceEvalCheck {
          inherit pkgs nixpkgs;
          name = serverAppName;
          module = nixosModules.server;
        };
      };

    # A project with native dependencies needs them in the shells too, or
    # `cargo build` and the CI test job fail outside the Nix build.
    buildInputs = baseArgs.buildInputs or [];
    nativeBuildInputs = baseArgs.nativeBuildInputs or [];
    env = baseArgs.env or {};
    shellExtra = devShell hookArgs;
    ciExtra = ciShell hookArgs;
    devShells = {
      default = pkgs.mkShell (builtins.removeAttrs shellExtra [
          "buildInputs"
          "env"
          "nativeBuildInputs"
          "packages"
          "shellHook"
        ]
        // {
          buildInputs =
            [
              # The Rust toolchain: compiler, cargo, rustfmt, rust-analyzer.
              rust
              # Prunes stale per-profile artifacts from target/.
              pkgs.cargo-sweep
              # Parses the cargo metadata the shellHook lists.
              pkgs.jq
            ]
            # The compiler for frontend/, and the bridge that pins its
            # dependencies for the Nix build.
            ++ lib.optionals hasFrontend [
              pkgs.elmPackages.elm
              pkgs.elm2nix
            ]
            ++ [
              # Runs the project's justfile recipes.
              pkgs.just
              # Rolls the changelog on release.  The CI changelog job runs it.
              changelog-roller.packages.${system}.default
              # The bumper the scheduled workflow runs, for `just
              # dependency-bump`.
              foundation.packages.${system}.dependency-bump
              # The on-demand code review behind `just review`.
              foundation.packages.${system}.review
              # The formatter the pre-commit hook runs.
              foundation.packages.${system}.format-staged
              # The ABI check the CI job runs.  Upstream's snapshot tests were
              # recorded on x86_64 and fail on aarch64-darwin, so they are
              # skipped.
              (pkgs.cargo-semver-checks.overrideAttrs (_: {doCheck = false;}))
            ]
            ++ buildInputs
            ++ (shellExtra.buildInputs or []);
          nativeBuildInputs =
            nativeBuildInputs ++ (shellExtra.nativeBuildInputs or []);
          packages =
            foundation.lib.formatters {inherit pkgs system;}
            ++ (shellExtra.packages or []);
          env = env // (shellExtra.env or {});
          shellHook =
            ''
              ${foundation.lib.cargoHuskyHookSnippet pkgs}
              echo "${name} development environment"
              echo ""
              echo "Available Cargo packages (use 'cargo build -p <name>'):"
              cargo metadata --no-deps --format-version 1 2>/dev/null | \
                jq --raw-output '.packages[].name' | \
                sort | \
                sed 's/^/  - /' || echo "  Run 'cargo init' to get started"
            ''
            + lib.optionalString hasFrontend ''

              echo ""
              echo "Elm frontend (frontend/):"
              echo "  Build:   pushd frontend &&" \
                "{ elm make src/Main.elm --output public/elm.js; popd; }"
              echo "  Format:  treefmt"
              echo "  After changing elm.json dependency versions," \
                "regenerate Nix files:"
              echo "    pushd frontend"
              echo "    elm2nix convert > elm-srcs.nix"
              echo "    elm2nix snapshot"
              echo "    git add elm-srcs.nix registry.dat"
              echo "    popd"
            ''
            + (shellExtra.shellHook or "");
          # A compliance check reads this back to confirm the shell evaluates.
          RUST_TEMPLATE_SHELL = "default";
        });
      # The shell the reusable CI workflow enters.  It omits the interactive
      # tools, so it is cheaper to realize.
      ci = foundation.lib.mkCiShell (ciExtra
        // {
          inherit pkgs system;
          toolchain = rust;
          buildInputs = buildInputs ++ (ciExtra.buildInputs or []);
          nativeBuildInputs =
            nativeBuildInputs ++ (ciExtra.nativeBuildInputs or []);
          env = env // (ciExtra.env or {});
        });
    };

    extra = perSystem (hookArgs // {packages = baselinePackages;});
    packages = baselinePackages // (extra.packages or {});
  in {
    inherit packages;
    apps = rustPackages.apps // (extra.apps or {});
    checks = checks // (extra.checks or {});
    devShells = devShells // (extra.devShells or {});
  });
in {
  packages = lib.mapAttrs (_: outputs: outputs.packages) systemOutputs;
  apps = lib.mapAttrs (_: outputs: outputs.apps) systemOutputs;
  checks = lib.mapAttrs (_: outputs: outputs.checks) systemOutputs;
  devShells = lib.mapAttrs (_: outputs: outputs.devShells) systemOutputs;
  # The names of a flake's outputs cannot depend on its own files.  Nix needs
  # the names before it can hand the flake its path.  So both sets are always
  # exported, and a project without modules exports them empty.
  inherit nixosModules darwinModules;
}
