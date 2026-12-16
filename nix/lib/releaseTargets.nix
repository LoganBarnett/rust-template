# Return a cross helper's targets once the release list names them all.  Every
# target a cross helper builds ships in a release, so
# systems-supported-for-release.nix must name each one.  The assertion sits on
# the returned set because the helper forces it as soon as the result is
# listed.  `nix flake show` and `nix flake check` therefore report it before
# any derivation is instantiated.
{
  lib,
  # The calling helper's name, for the message.
  helper,
  # rustc target triple keyed by the package-name suffix.  The suffix is the
  # Nix system double.
  targetTriples,
}: let
  systemsSupportedForRelease = import ./systems-supported-for-release.nix;
  missing =
    lib.filter (target: !(lib.elem target systemsSupportedForRelease))
    (builtins.attrNames targetTriples);
in
  assert lib.assertMsg (missing == []) ''
    ${helper}: foundation.lib.systemsSupportedForRelease lacks
    ${lib.concatStringsSep ", " missing}.  It names
    ${lib.concatStringsSep ", " systemsSupportedForRelease}.
  ''; targetTriples
