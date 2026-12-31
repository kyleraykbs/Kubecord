{
  description = "kubecord — a Discord client";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    systems.url = "github:nix-systems/default";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
  };

  outputs =
    inputs@{ flake-parts, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = import inputs.systems;

      # programs.kubecord for NixOS and Home Manager (see docs/nix.md).
      flake =
        let
          defaultPackage = system: inputs.self.packages.${system}.default;
        in
        {
          nixosModules.default = import ./nix/nixos-module.nix { inherit defaultPackage; };
          homeManagerModules.default = import ./nix/home-manager-module.nix { inherit defaultPackage; };
        };

      perSystem =
        {
          system,
          lib,
          ...
        }:
        let
          pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [ (import inputs.rust-overlay) ];
          };

          rustToolchain = pkgs.rust-bin.stable.latest.default.override {
            extensions = [
              "rust-src"
              "rust-analyzer"
              "clippy"
              "rustfmt"
            ];
          };

          craneLib = (inputs.crane.mkLib pkgs).overrideToolchain rustToolchain;
          # Cargo sources plus the bundled asset files (e.g. the spell-check
          # word list), which cleanCargoSource would otherwise drop.
          src = lib.cleanSourceWith {
            src = ./.;
            filter =
              path: type:
              # .cargo sends tests to a hidden display; a build has no
              # display to hide them from, nor what the script needs.
              baseNameOf path != ".cargo"
              && (
                (builtins.match ".*/assets/.*" path != null)
                || (builtins.match ".*/data(/.*)?" path != null)
                # DeepFilterNet's network.
                || (builtins.match ".*/vendor/deep_filter/.*" path != null)
                # What is new in this version, shown in Settings.
                || (builtins.match ".*/docs(/releases(/.*)?)?" path != null)
                || (craneLib.filterCargoSources path type)
              );
          };

          gstPlugins = with pkgs.gst_all_1; [
            gstreamer
            gst-plugins-base
            gst-plugins-good
            gst-plugins-bad
            gst-plugins-ugly
            gst-libav
            gst-plugins-rs
          ];

          nativeBuildInputs = with pkgs; [
            clang
            pkg-config
            wrapGAppsHook4
            # BoringSSL (wreq's TLS, Chrome's library) is built from source
            # by btls-sys: CMake, and git to apply its patches.
            cmake
            git
          ];

          # rlottie at the commit the Flatpak builds: later snapshots draw
          # the first half of some of Discord's stickers without their
          # outlines and faces.
          rlottie = pkgs.rlottie.overrideAttrs (_: {
            version = "0.2-unstable-2026-07-03";
            src = pkgs.fetchFromGitHub {
              owner = "Samsung";
              repo = "rlottie";
              rev = "f487eff2f8086b84ae1c7faa0418abec909e874b";
              hash = "sha256-/Sv5qX1V6VltJN0+bkKU2utaj8Yw1owb0KjJFWv41Js=";
            };
          });

          # GTK with our patch, for the program alone: libadwaita and WebKit are
          # built against the stock one, and use whichever is loaded first.
          gtkPatched = pkgs.gtk4.overrideAttrs (old: {
            patches = (old.patches or [ ]) ++ [
              ./nix/gtk/hover-stays.patch
              ./nix/gtk/save-shaders-aside.patch
              ./nix/gtk/popover-outline.patch
              ./nix/gtk/share-styles.patch
            ]
            # The leak came with 4.24; a system may build with an older one.
            ++ pkgs.lib.optional (pkgs.lib.versionAtLeast old.version "4.23") ./nix/gtk/spaces-let-their-font-go.patch;
            doCheck = false;
          });

          buildInputs = with pkgs; [
            gtk4
            libadwaita
            opus
            pipewire
            # The in-app captcha view (the `captcha` feature); WebKit needs
            # glib-networking for TLS.
            webkitgtk_6_0
            glib-networking
            # Discord's own (Lottie) stickers.
            rlottie
            # Echo cancellation, noise suppression and gain (WebRTC's audio
            # processing, called directly: the `webrtc-apm` feature).
            webrtc-audio-processing
          ] ++ gstPlugins;

          commonArgs = {
            inherit src nativeBuildInputs buildInputs;
            pname = "kubecord";
            strictDeps = true;
            GIT_HASH = inputs.self.shortRev or "dirty";
            GST_PLUGIN_SYSTEM_PATH_1_0 = lib.makeSearchPath "lib/gstreamer-1.0" gstPlugins;
            LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
            # CMake is only for the BoringSSL build script, not this package.
            dontUseCmakeConfigure = true;
            # Echo cancellation through WebRTC's library directly.
            cargoExtraArgs = "--locked --features webrtc-apm";
          };

          # Crane builds the dependencies from a copy of the source with every
          # crate in it stubbed out. What is in vendor/ are some of those
          # dependencies, so it keeps its real source there.
          # Only that folder is named: with all of `src`, every change to
          # Kubecord rebuilt every dependency.
          # Without the commit: with it, every commit rebuilt every dependency.
          cargoArtifacts = craneLib.buildDepsOnly (builtins.removeAttrs commonArgs [ "src" "GIT_HASH" ] // {
            dummySrc = craneLib.mkDummySrc {
              inherit src;
              extraDummyScript = ''
                rm -rf $out/vendor/http2
                cp -r ${./vendor/http2} $out/vendor/http2
                chmod -R u+w $out/vendor/http2
                rm -rf $out/vendor/deep_filter
                cp -r ${./vendor/deep_filter} $out/vendor/deep_filter
                chmod -R u+w $out/vendor/deep_filter
              '';
            };
          });

          windows = import ./nix/windows {
            inherit pkgs;
            rustToolchain = pkgs.rust-bin.stable.latest.default.override {
              targets = [ "x86_64-pc-windows-gnullvm" ];
            };
            rlottieSrc = rlottie.src;
          };

          macos = import ./nix/macos {
            inherit pkgs;
            macPkgs = import inputs.nixpkgs { system = "aarch64-darwin"; };
            rustToolchain = pkgs.rust-bin.stable.latest.default.override {
              targets = [ "aarch64-apple-darwin" ];
            };
          };

          kubecord = craneLib.buildPackage (
            commonArgs
            // {
              inherit cargoArtifacts;
              pname = "kubecord";
              version = "3.0.2";
              # It must build on any computer, however slow: no test decides
              # whether it does. They are `checks.tests`.
              doCheck = false;
              # Arguments for the launcher wrapGAppsHook writes. (Set as an
              # attribute they are ignored; the hook's own list is added to.)
              # Go Live sound uses pw-cli, pw-dump and pw-link; the system's
              # own come first, matching its PipeWire. yt-dlp plays videos
              # from websites (YouTube and others) in the chat: a newer one
              # on the system's PATH wins, as YouTube breaks old ones.
              preFixup = ''
                gappsWrapperArgs+=(
                  --prefix GST_PLUGIN_SYSTEM_PATH_1_0 : "${lib.makeSearchPath "lib/gstreamer-1.0" gstPlugins}"
                  --suffix PATH : "${lib.makeBinPath [ pkgs.pipewire pkgs.yt-dlp ]}"
                  # Reads the captions of favourite GIFs; English alone (every
                  # language is over a gigabyte).
                  --set-default KUBECORD_TESSERACT "${lib.getExe' (pkgs.tesseract.override { enableLanguages = [ "eng" ]; }) "tesseract"}"
                  # GdkPixbuf needs its loaders cache to decode animated GIFs
                  # (librsvg bundles a full cache: gif, svg and the rest). Without
                  # it the GIF loader is not found and GIFs render as a still.
                  --set GDK_PIXBUF_MODULE_FILE "${pkgs.librsvg}/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache"
                )
              '';
              # The launcher entry and its icon, in every size.
              postInstall = ''
                patchelf --set-rpath "${lib.getLib gtkPatched}/lib:$(patchelf --print-rpath $out/bin/kubecord)" $out/bin/kubecord
                install -Dm644 data/io.github.kyleraykbs.Kubecord.desktop -t $out/share/applications
                install -Dm644 data/io.github.kyleraykbs.Kubecord.metainfo.xml -t $out/share/metainfo
                mkdir -p $out/share/icons
                cp -r data/icons/hicolor $out/share/icons/
              '';
              meta = {
                description = "A Discord client";
                license = lib.licenses.gpl3Only;
                platforms = lib.platforms.linux;
                mainProgram = "kubecord";
              };
            }
          );
        in
        {
          packages.default = kubecord;

          devShells.default = pkgs.mkShell {
            inputsFrom = [ kubecord ];
            packages = [
              rustToolchain
              pkgs.cargo-nextest
              pkgs.grim
              pkgs.nixfmt
              # A headless compositor for the scroll audit tests.
              pkgs.weston
            ];
            shellHook = ''
              export RUST_BACKTRACE=1
              export XDG_DATA_DIRS="${pkgs.libadwaita}/share:${pkgs.gtk4}/share:${pkgs.gsettings-desktop-schemas}/share:$XDG_DATA_DIRS"
              export GST_PLUGIN_SYSTEM_PATH_1_0="${lib.makeSearchPath "lib/gstreamer-1.0" gstPlugins}:$GST_PLUGIN_SYSTEM_PATH_1_0"
              export LIBCLANG_PATH="${pkgs.llvmPackages.libclang.lib}/lib"
              # TLS for the captcha view's WebKit (the package's wrapper adds it).
              export GIO_EXTRA_MODULES="${pkgs.glib-networking}/lib/gio/modules:$GIO_EXTRA_MODULES"
            '';
          };

          # Building for Android: `nix develop .#android`. Its own nixpkgs, as
          # Google's SDK is unfree and its licence has to be accepted.
          devShells.android =
            let
              androidPkgs = import inputs.nixpkgs {
                inherit system;
                overlays = [ (import inputs.rust-overlay) ];
                config = {
                  allowUnfree = true;
                  android_sdk.accept_license = true;
                };
              };
              sdk =
                (androidPkgs.androidenv.composeAndroidPackages {
                  platformVersions = [ "36" ];
                  buildToolsVersions = [ "36.0.0" ];
                  includeNDK = true;
                  abiVersions = [ "arm64-v8a" ];
                }).androidsdk;
              sdkRoot = "${sdk}/libexec/android-sdk";
              ndkBin = "${sdkRoot}/ndk-bundle/toolchains/llvm/prebuilt/linux-x86_64/bin";
            in
            androidPkgs.mkShell {
              packages = [
                (androidPkgs.rust-bin.stable.latest.default.override {
                  extensions = [ "rust-src" ];
                  targets = [ "aarch64-linux-android" ];
                })
                sdk
                androidPkgs.gradle
                androidPkgs.jdk21
                # BoringSSL and Opus are built from source for the phone.
                androidPkgs.cmake
                androidPkgs.ninja
                androidPkgs.git
                androidPkgs.pkg-config
              ];
              ANDROID_HOME = sdkRoot;
              ANDROID_NDK_HOME = "${sdkRoot}/ndk-bundle";
              ANDROID_NDK_ROOT = "${sdkRoot}/ndk-bundle";
              LIBCLANG_PATH = "${androidPkgs.llvmPackages.libclang.lib}/lib";
              # What cargo-ndk would set, but for bindgen's target: the NDK's
              # headers want the Android version in it, which cargo-ndk leaves
              # out (29: Android 10, the oldest supported).
              CARGO_BUILD_TARGET = "aarch64-linux-android";
              CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "${ndkBin}/aarch64-linux-android29-clang";
              # Plain clang with the target as a flag: the per-version wrappers
              # disagree with the compiler the NDK's CMake toolchain picks, and
              # BoringSSL's second configure then loses its settings.
              CC_aarch64_linux_android = "${ndkBin}/clang";
              CXX_aarch64_linux_android = "${ndkBin}/clang++";
              CFLAGS_aarch64_linux_android = "--target=aarch64-linux-android29";
              CXXFLAGS_aarch64_linux_android = "--target=aarch64-linux-android29";
              AR_aarch64_linux_android = "${ndkBin}/llvm-ar";
              BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android = "--target=aarch64-linux-android29";
              JAVA_HOME = "${androidPkgs.jdk21}";
              # Gradle's own copy of aapt2 is not built for NixOS.
              GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdkRoot}/build-tools/36.0.0/aapt2";
            };

          # Building for Windows: `nix develop .#windows` (nix/windows).
          devShells.windows = windows.shell;
          packages.gtk-windows = windows.gtk;
          packages.pango-windows = windows.pango;

          # Building for macOS, on Linux: `nix develop .#macos` (nix/macos).
          devShells.macos = macos.shell;
          packages.gtk-macos = macos.gtk;

          formatter = pkgs.nixfmt;

          checks = {
            inherit kubecord;
            clippy = craneLib.cargoClippy (
              commonArgs
              // {
                inherit cargoArtifacts;
                cargoClippyExtraArgs = "--workspace --all-targets -- -D warnings";
              }
            );
            fmt = craneLib.cargoFmt { inherit src; };
            tests = craneLib.cargoTest (commonArgs // { inherit cargoArtifacts; });
          };
        };
    };
}