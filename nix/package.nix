{ lib, aws-lc, pkg-config, rustPlatform, sqlite }:
let
  version = (lib.importTOML ../rust/Cargo.toml).workspace.package.version;
in
rustPlatform.buildRustPackage {
  pname = "kx-bridge";
  inherit version;
  src = lib.fileset.toSource {
    root = ../rust;
    fileset = lib.fileset.unions [ ../rust/Cargo.toml ../rust/Cargo.lock ../rust/crates ../rust/fixtures ];
  };
  cargoLock.lockFile = ../rust/Cargo.lock;
  # nixpkgs makes the crates use these instead of compiling their own.
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ aws-lc sqlite ];
  cargoBuildFlags = [ "--package" "kx-server" ];
  env.KX_INSTALL_MODE = "nix";
  # CI runs the tests. They would double the compile time on the home server.
  doCheck = false;
  postInstall = ''
    mkdir -p $out/share/kx-bridge
    cp -r ${../rust/presets} $out/share/kx-bridge/presets
  '';
  meta = {
    description = "Bridge between an Anycubic Kobra X, OrcaSlicer, a web UI and MCP";
    license = lib.licenses.gpl3Only;
    mainProgram = "kx-bridge";
    platforms = [ "x86_64-linux" ];
  };
}
