# Code and other document formatters.  `rustfmt` is absent because it ships in
# the project's Rust toolchain.
{org-fmt}: {
  pkgs,
  system,
  orgFmt ? org-fmt.packages.${system}.default,
}: [
  # Formats Nix files.
  pkgs.alejandra
  # Formats Elm files.  treefmt.toml lists it unconditionally, so a project
  # without an Elm frontend still needs it on PATH.
  pkgs.elmPackages.elm-format
  # Formats org-mode files.
  orgFmt
  # Formats CSS, HTML, JSON, and YAML files.
  pkgs.prettier
  # Formats shell scripts.
  pkgs.shfmt
  # Formats TOML files.
  pkgs.taplo
  # Dispatches each file to the formatters listed here.  It fails when a
  # formatter that treefmt.toml names is missing from PATH.
  pkgs.treefmt
]
