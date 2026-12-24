{
  description = "KX-Bridge: runs an Anycubic Kobra X from a home server";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs = { self, nixpkgs }:
    let
      # OrcaSlicer-KX exists only for x86_64.
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system} = {
        default = pkgs.callPackage ./nix/package.nix { };
        ui = pkgs.callPackage ./nix/ui.nix { };
        orca-slicer-kx = pkgs.callPackage ./nix/orca-slicer-kx.nix { };
      };
      nixosModules.default = import ./nix/module.nix self;
      checks.${system}.service = pkgs.testers.runNixOSTest (import ./nix/test.nix self);
    };
}
