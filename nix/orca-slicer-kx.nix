# The slicer whose Kobra X support the presets were made for. Its version goes
# together with rust/presets/manifest.json: run the golden test of kx-slicer
# before changing it.
{ lib, stdenv, appimageTools, autoPatchelfHook, fetchurl, makeWrapper
, cairo, dbus, fontconfig, gdk-pixbuf, glib, gst_all_1, gtk3, libGL, libGLU, libsecret
, libsoup_3, libxkbcommon, pango, udev, wayland, webkitgtk_4_1, xorg, zlib }:
let
  pname = "orca-slicer-kx";
  version = "2.4.2-kx1";
  contents = appimageTools.extract {
    inherit pname version;
    src = fetchurl {
      url = "https://gitea.it-drui.de/viewit/OrcaSlicer-KX/releases/download/v${version}/OrcaSlicer-KX-Linux-x86_64.AppImage";
      sha256 = "2ae23f2f2fd312a1597609bc9b3e8e8f3a54156b05a4cb51bae5f6efb4d6f81d";
    };
  };
in
stdenv.mkDerivation {
  inherit pname version;
  src = contents;
  nativeBuildInputs = [ autoPatchelfHook makeWrapper ];
  buildInputs = [
    cairo dbus fontconfig gdk-pixbuf glib gst_all_1.gstreamer gst_all_1.gst-plugins-base gtk3 libGL libGLU
    libsecret libsoup_3 libxkbcommon pango stdenv.cc.cc.lib udev wayland webkitgtk_4_1 xorg.libX11 zlib
  ];
  # AppRun only looks for these libraries on other distributions.
  installPhase = ''
    mkdir -p $out/opt/orca
    cp -r bin resources $out/opt/orca
    makeWrapper $out/opt/orca/bin/orca-slicer $out/bin/orca-slicer --set LC_ALL C
  '';
  meta = {
    description = "OrcaSlicer with Kobra X patches, used here only as a command line slicer";
    homepage = "https://gitea.it-drui.de/viewit/OrcaSlicer-KX";
    license = lib.licenses.agpl3Only;
    mainProgram = "orca-slicer";
    platforms = [ "x86_64-linux" ];
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
  };
}
