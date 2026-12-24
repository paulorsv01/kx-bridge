# The interface, one HTML file. It is not part of the bridge's package, so that
# changing it neither compiles nor restarts the bridge.
{ lib, buildNpmPackage }:
buildNpmPackage {
  pname = "kx-bridge-ui";
  version = (lib.importTOML ../rust/Cargo.toml).workspace.package.version;
  src = lib.fileset.toSource {
    root = ../ui;
    fileset = lib.fileset.difference ../ui (lib.fileset.unions [
      (lib.fileset.maybeMissing ../ui/node_modules)
      (lib.fileset.maybeMissing ../ui/dist)
    ]);
  };
  npmDepsHash = "sha256-UHSEsnNDrlNwGog2wYQDzPqa9iwGURigk4MqALjzWUo=";
  installPhase = "install -D dist/index.html $out/index.html";
  meta = {
    description = "Web interface of KX-Bridge";
    license = lib.licenses.gpl3Only;
  };
}
