# Stock Google Chrome at a given version: nixpkgs' package with Google's own
# .deb swapped in, so the reference is current stable rather than whatever
# version nixpkgs is at. capture-chrome.sh passes the version and hash.
{ version, hash }:
let
  pkgs = import (builtins.getFlake "nixpkgs") {
    system = "x86_64-linux";
    config.allowUnfree = true;
  };
in
pkgs.google-chrome.overrideAttrs (old: {
  inherit version;
  src = pkgs.fetchurl {
    url = "https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_${version}-1_amd64.deb";
    inherit hash;
  };
  # Chrome 158 stopped shipping ANGLE's libGLESv2/libEGL as separate
  # files, which nixpkgs' install step patches unconditionally.
  installPhase =
    builtins.replaceStrings
      [ "patchelf --set-rpath $rpath $out/share/google/$appname/lib*GL*" ]
      [
        "for f in $out/share/google/$appname/lib*GL*; do [ -f \"$f\" ] && patchelf --set-rpath $rpath \"$f\" || true; done"
      ]
      old.installPhase;
})
