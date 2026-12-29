{
  description = "A Rust repository template.";
  inputs = {
    # LLM: Do NOT change this URL unless explicitly directed.  The bare
    # `26.11` ref is a frozen release tag that never receives backports.
    # `nixos-26.11` is the maintained release branch.
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
    rust-overlay.url = "github:oxalica/rust-overlay";
    crane.url = "github:ipetkov/crane";
    changelog-roller.url = "github:LoganBarnett/changelog-roller";
    changelog-roller.inputs.nixpkgs.follows = "nixpkgs";
    org-fmt.url = "github:LoganBarnett/org-fmt";
    org-fmt.inputs.nixpkgs.follows = "nixpkgs";
    org-fmt.inputs.rust-overlay.follows = "rust-overlay";
    org-fmt.inputs.crane.follows = "crane";
    # Pull in nix-darwin so we can do evaluations of service configs on
    # darwin.
    nix-darwin = {
      url = "github:nix-darwin/nix-darwin/nix-darwin-26.11";
      # nix-darwin refuses to evaluate against a nixpkgs of another release, so
      # this branch tracks the nixpkgs pin above and the two bump together.
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    rust-overlay,
    crane,
    changelog-roller,
    org-fmt,
    nix-darwin,
  } @ inputs: let
    # Reusable helpers for spawned projects.  A spawn reaches the whole set
    # through `foundation.lib.mkFlake`.  The rest stay exported for a project
    # the wrapper cannot express.
    foundationLib = {
      # The whole flake of a spawn from one call.  This repo's own flake is
      # built by the same call below.
      mkFlake = import ./nix/lib/mkFlake.nix {
        inherit inputs;
        foundation = self;
      };
      appNameOf = import ./nix/lib/appNameOf.nix;
      mkNixosService = import ./nix/lib/mkNixosService.nix;
      mkDarwinService = import ./nix/lib/mkDarwinService.nix;
      mkRustPackages = import ./nix/lib/mkRustPackages.nix;
      mkMuslPackages = import ./nix/lib/mkMuslPackages.nix;
      mkGnuPortablePackages = import ./nix/lib/mkGnuPortablePackages.nix;
      mkDarwinCrossPackages = import ./nix/lib/mkDarwinCrossPackages.nix;
      pkgsUnfreeFor = import ./nix/lib/pkgsUnfreeFor.nix;
      mkDarwinSignatureCheck = import ./nix/lib/mkDarwinSignatureCheck.nix;
      mkWindowsCrossPackages = import ./nix/lib/mkWindowsCrossPackages.nix;
      mkWindowsSmokeCheck = import ./nix/lib/mkWindowsSmokeCheck.nix;
      mkReleaseOutputsCheck = import ./nix/lib/mkReleaseOutputsCheck.nix;
      mkDarwinServiceEvalCheck = import ./nix/lib/mkDarwinServiceEvalCheck.nix;
      mkNixosServiceEvalCheck = import ./nix/lib/mkNixosServiceEvalCheck.nix;
      mkWindowsMsvcCrossPackages = import ./nix/lib/mkWindowsMsvcCrossPackages.nix;
      xwinSdk = import ./nix/lib/xwin-sdk.nix;
      # Symlinks .cargo-husky/hooks into .git/hooks on entering the dev shell.
      cargoHuskyHookSnippet = import ./nix/lib/cargoHuskyHookSnippet.nix;
      formatters = import ./nix/lib/formatters.nix {inherit org-fmt;};
      # The baseline CI and release shell, with this flake's changelog-roller
      # and org-fmt inputs bound.
      mkCiShell = import ./nix/lib/mkCiShell.nix {inherit changelog-roller org-fmt;};
      systemsSupportedForDevelopment = import ./nix/lib/systems-supported-for-development.nix;
      systemsSupportedForRelease = import ./nix/lib/systems-supported-for-release.nix;
    };
    # A build-only regression fixture guarding the zig-linked build paths the
    # release crates never hit: cross-compiled with the Apple SDK for the two
    # darwin paths (a C-compiling dependency compiled via zig in crane's
    # deps-only phase, and Apple framework linking), and gnu-portable-built to
    # link a modern-glibc host shared library (libasound), the case that forced
    # mkGnuPortablePackages' --allow-shlib-undefined flag.  The `crates`
    # argument below keeps it out of the crate map, so it is never built native
    # or musl, and never shipped as a release artifact.  Only the fixture
    # outputs reference it.
    fixtureCrates = {
      cross-fixture = {
        name = "rust-template-cross-fixture";
        binary = "rust-template-cross-fixture";
      };
    };
    # A spawn names its service after its server crate.  This repo has no server
    # crate, so the template's names the service here.
    templateServerCargo =
      builtins.fromTOML
      (builtins.readFile ./template/crates/server/Cargo.toml);
    templateAppName = templateServerCargo.package.name;
    # The service modules a spawn is emitted with, bound to this flake as their
    # foundation.  The eval checks below prove they still evaluate.
    templateModule = file:
      import (./template/nix/modules + "/${file}") {
        inherit self;
        foundation = self;
        appName = templateAppName;
      };
    outputs = foundationLib.mkFlake {
      inherit self;
      name = "rust-template";
      crates = derived: builtins.removeAttrs derived ["cross-fixture"];
      commonArgs = {
        pkgs,
        craneLib,
        ...
      }: {
        # Crane's own filter keeps Cargo sources alone.  The review engine
        # embeds its reviewer prompt from a Markdown file with `include_str!`.
        # That filter would drop the file, and the compiler would fail to find
        # it.  The MergeConfig derive reads rust-template.json for each
        # binary's app name, so the manifest ships too.
        src = pkgs.lib.cleanSourceWith {
          src = pkgs.lib.cleanSource self;
          filter = path: type:
            craneLib.filterCargoSources path type
            || pkgs.lib.hasSuffix ".md" path
            || baseNameOf path == "rust-template.json";
          name = "source";
        };
        nativeBuildInputs = [
          # Include curl since crane uses it.
          pkgs.curl
          # The shell provides git because the macOS shim cannot find one.
          # /usr/bin/git looks for the real git under DEVELOPER_DIR.  This shell
          # points DEVELOPER_DIR at the Nix Apple SDK.  That SDK has no git.
          # The format-staged tests and `git commit` then fail with "tool 'git'
          # not found".
          pkgs.git
        ];
      };
      devShell = {pkgs, ...}: {
        buildInputs = [
          # For calling APIs such as crates.io.
          pkgs.curl
        ];
      };
      perSystem = {
        pkgs,
        system,
        packages,
        ...
      }: let
        # The fixture links Apple frameworks, so it needs the Apple SDK and a
        # nixpkgs that accepts its licence.  The acceptance stays visible here,
        # matching what CONTRIBUTING.org tells consumers whose crates link
        # Apple frameworks.
        pkgsUnfree = foundationLib.pkgsUnfreeFor {
          inherit nixpkgs system;
          overlays = [(import rust-overlay)];
        };
        fixtureArgs = {
          inherit self crane system pkgs;
          crates = fixtureCrates;
        };
        # The native package is wrapped so `just` is on its PATH.  The cross
        # variants stay bare builds.  See nix/compliance-cli.nix.
        complianceCli = pkgs.callPackage ./nix/compliance-cli.nix {
          inherit (packages) compliance-cli;
        };
      in {
        packages =
          # Empty except on x86_64-linux, like the other darwin cross outputs.
          foundationLib.mkDarwinCrossPackages (fixtureArgs
            // {
              pkgs = pkgsUnfree;
              appleSdk = pkgsUnfree.apple-sdk.src;
            })
          # Builds the fixture's `<name>-gnu` variant linking libasound.  A
          # regression in the helper's --allow-shlib-undefined handling then
          # fails the build.  libasound is in buildInputs so it is realized in
          # the sandbox.  Its lib directory reaches the fixture's build.rs
          # through CROSS_FIXTURE_ASOUND_LIBDIR.  The build script emits the
          # `-lasound` link only when that variable is set, so no other build
          # pulls the library.
          // foundationLib.mkGnuPortablePackages (fixtureArgs
            // {
              commonArgs = {
                buildInputs = [pkgs.alsa-lib];
                CROSS_FIXTURE_ASOUND_LIBDIR = "${pkgs.alsa-lib}/lib";
              };
            })
          # The fixture's auth stack links aws-lc-sys, a C library.  The static
          # musl toolchain has to compile and link it like every other target.
          // foundationLib.mkMuslPackages fixtureArgs
          # A regression in the llvm-mingw C toolchain or its import-library
          # wiring fails this build.  The fixture's windows `ring` dependency
          # and its winmm link exercise both.
          // foundationLib.mkWindowsCrossPackages fixtureArgs
          # The MSVC analogue, via clang-cl and lld-link against the xwin SDK.
          // foundationLib.mkWindowsMsvcCrossPackages (fixtureArgs
            // {
              xwinSdk = foundationLib.xwinSdk {inherit pkgs;};
            })
          // {
            compliance-cli = complianceCli;
            default = complianceCli;
            # The daily dependency bumper, wrapped with its runtime tools on
            # PATH.  Spawns pull it from here, so they carry no copy that
            # drifts.  The scheduled workflow runs this same attribute.
            dependency-bump = pkgs.callPackage ./nix/dependency-bump.nix {
              inherit (packages) dependency-bump-cli;
              rustToolchain = pkgs.rust-bin.stable.latest.default;
              changelog-roller = changelog-roller.packages.${system}.default;
              org-fmt = org-fmt.packages.${system}.default;
            };
            # The on-demand code review.  The name carries no `rust-template`
            # literal, so a spawn can pull it into its dev shell unrenamed.
            review = pkgs.callPackage ./nix/review.nix {
              inherit (packages) review-cli;
            };
            # The pre-commit formatter.
            format-staged = pkgs.callPackage ./nix/format-staged.nix {
              inherit (packages) format-staged-cli;
            };
          };
        apps = {
          # The baseline app points at the bare build.  The wrapped package is
          # the one that carries `just`.
          compliance-cli = {
            type = "app";
            program = "${self.packages.${system}.compliance-cli}/bin/rust-template-compliance-cli";
          };
        };
        checks = {
          darwinServiceEvaluates = foundationLib.mkDarwinServiceEvalCheck {
            inherit pkgs nix-darwin;
            name = templateAppName;
            module = templateModule "darwin-server.nix";
          };
          darwinServiceIds = import ./nix/lib/darwinServiceIdsCheck.nix {
            inherit pkgs nix-darwin self;
          };
          nixosServiceEvaluates = foundationLib.mkNixosServiceEvalCheck {
            inherit pkgs nixpkgs;
            name = templateAppName;
            module = templateModule "nixos-server.nix";
          };
        };
      };
    };
  in
    # This repo ships no service of its own, so it drops the two empty module
    # sets the wrapper always exports.
    builtins.removeAttrs outputs ["nixosModules" "darwinModules"]
    // {
      lib = foundationLib;
    };
}
