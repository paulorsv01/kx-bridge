{ lib, aws-lc, buildNpmPackage, pkg-config, rustPlatform, sqlite }:
let
  version = (lib.importTOML ../rust/Cargo.toml).workspace.package.version;
  ui = buildNpmPackage {
    pname = "kx-bridge-ui";
    inherit version;
    src = lib.fileset.toSource {
      root = ../ui;
      fileset = lib.fileset.difference ../ui (lib.fileset.unions [
        (lib.fileset.maybeMissing ../ui/node_modules)
        (lib.fileset.maybeMissing ../ui/dist)
      ]);
    };
    npmDepsHash = "sha256-UHSEsnNDrlNwGog2wYQDzPqa9iwGURigk4MqALjzWUo=";
    installPhase = "install -D dist/index.html $out/index.html";
  };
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
    install -D ${ui}/index.html $out/share/kx-bridge/index.html
    cp -r ${../rust/presets} $out/share/kx-bridge/presets
  '';
  meta = {
    description = "Bridge between an Anycubic Kobra X, OrcaSlicer, a web UI and MCP";
    license = lib.licenses.gpl3Only;
    mainProgram = "kx-bridge";
    platforms = [ "x86_64-linux" ];
  };
}
