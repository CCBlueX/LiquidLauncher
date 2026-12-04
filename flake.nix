{
  description = "A custom Minecraft launcher for LiquidBounce";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      forAllSystems = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        rec {
          liquidlauncher-unwrapped = pkgs.callPackage ./packaging/nix/liquidlauncher-unwrapped.nix { };
          liquidlauncher = pkgs.callPackage ./packaging/nix/liquidlauncher.nix { inherit liquidlauncher-unwrapped; };
          default = liquidlauncher;
        }
      );
    };
}
