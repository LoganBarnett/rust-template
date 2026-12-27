{
  description = "Rust Template Spawn - Best-in-class Rust project setup";
  inputs = {
    # The foundation is the only input.  Nixpkgs, crane, and the Rust toolchain
    # come from its lock, so `nix flake update foundation` moves a set that was
    # tested together.  The Elm compiler comes from that nixpkgs and
    # `frontend/elm.json` names its version, so the two move together.
    foundation.url = "github:LoganBarnett/rust-template";
  };

  # The foundation builds every output.  The crates come from
  # rust-template.json and each crate's Cargo.toml.  The arguments of
  # `foundation.lib.mkFlake` cover native dependencies, extra dev shell tools,
  # and extra outputs.
  outputs = {
    self,
    foundation,
  }:
    foundation.lib.mkFlake {
      inherit self;
      name = "rust-template-spawn";
    };
}
