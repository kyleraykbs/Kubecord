# Building Kubecord for macOS (Apple silicon) from Linux.
#
# The Mac libraries (GTK, libadwaita, GStreamer, ...) and Apple's SDK are
# nixpkgs' own aarch64-darwin packages: Linux cannot build those, but it can
# download them from the binary cache, as nothing here changes them. Clang,
# LLD and Rust run on Linux and build for aarch64-apple-darwin.
{
  pkgs,
  # The same nixpkgs for aarch64-darwin. Only unchanged packages from it: an
  # override would need a Mac to build.
  macPkgs,
  rustToolchain,
}:
let
  inherit (pkgs) lib;
  llvm = pkgs.llvmPackages;
  target = "aarch64-apple-darwin";
  target_ = builtins.replaceStrings [ "-" ] [ "_" ] target;
  # The oldest macOS the libraries run on.
  oldest = macPkgs.stdenv.hostPlatform.darwinMinVersion;
  sdk = "${macPkgs.apple-sdk}/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk";

  gstPlugins = with macPkgs.gst_all_1; [
    gstreamer
    gst-plugins-base
    gst-plugins-good
    gst-plugins-bad
    gst-plugins-ugly
    gst-libav
    gst-plugins-rs
  ];

  # Plays videos of websites in the chat. Their own build, with a Python in it:
  # nixpkgs' needs one beside it. In a folder, not the single file, which
  # unpacks itself for 8 seconds at every start.
  ytDlp = pkgs.fetchzip {
    url = "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp_macos.zip";
    hash = "sha256-GboU2RQ+e7m/8j53RcqmmerFtm/F2U9Hnqw2IrtCFV4=";
    stripRoot = false;
  };

  libraries =
    with macPkgs;
    [
      gtk4
      libadwaita
      libopus
      rlottie
      webrtc-audio-processing
      librsvg
    ]
    ++ gstPlugins;

  # Every .pc file the libraries refer to, in one folder.
  pkgConfigFiles =
    pkgs.runCommand "macos-pkg-config"
      {
        closure = pkgs.closureInfo { rootPaths = map lib.getDev libraries ++ map lib.getLib libraries; };
      }
      ''
        mkdir -p $out
        while read -r path; do
          for folder in lib share; do
            for file in $path/$folder/pkgconfig/*.pc; do
              [ -e "$file" ] && ln -sf "$file" $out/
            done
          done
        done < $closure/store-paths
        true
      '';

  # Clang finds its own headers beside itself, except when unwrapped by Nix.
  # nixpkgs keeps the C++ library apart from the SDK. WebRTC's headers use
  # Abseil's, and its crate does not look for those.
  flags = "--target=arm64-apple-macos${oldest} -isysroot ${sdk} -resource-dir=${lib.getLib llvm.clang-unwrapped}/lib/clang/${lib.versions.major llvm.clang-unwrapped.version}";
  cxxFlags = "-stdlib++-isystem ${lib.getDev macPkgs.libcxx}/include/c++/v1 ${lib.concatMapStringsSep " " (used: "-idirafter ${lib.getDev used}/include") macPkgs.webrtc-audio-processing.propagatedBuildInputs}";
  linkFlags = "-fuse-ld=lld -Wl,-headerpad_max_install_names -L${lib.getLib macPkgs.libcxx}/lib -L${lib.getLib macPkgs.libiconv}/lib";

  tools = pkgs.runCommand "macos-cross-tools" { } ''
    mkdir -p $out/bin
    compiler() {
      cat > $out/bin/$1 <<END
    #!${pkgs.runtimeShell}
    export PATH=${lib.getBin llvm.lld}/bin:\$PATH
    # Link flags only when linking: clang warns about unused ones.
    for argument in "\$@"; do
      case "\$argument" in
        -c | -E | -S | -M | -MM | -fsyntax-only) exec $2 ${flags} $3 "\$@" ;;
      esac
    done
    exec $2 ${flags} ${linkFlags} $3 "\$@"
    END
      chmod +x $out/bin/$1
    }
    compiler ${target}-clang ${llvm.clang-unwrapped}/bin/clang ""
    compiler ${target}-clang++ ${llvm.clang-unwrapped}/bin/clang++ "-Wno-unused-command-line-argument ${cxxFlags}"
    for tool in ar ranlib nm strip objdump otool lipo install-name-tool; do
      ln -s ${lib.getBin llvm.llvm}/bin/llvm-$tool $out/bin/${target}-$tool
    done
    cat > $out/bin/${target}-pkg-config <<END
    #!${pkgs.runtimeShell}
    export PKG_CONFIG_LIBDIR=\''${KUBECORD_MACOS_PC:+\$KUBECORD_MACOS_PC:}${pkgConfigFiles}
    unset PKG_CONFIG_PATH
    exec ${pkgs.pkg-config-unwrapped}/bin/pkg-config "\$@"
    END
    # Rust asks Apple's tool where the SDK is.
    cat > $out/bin/xcrun <<END
    #!${pkgs.runtimeShell}
    case "\$*" in
      *--show-sdk-path*) echo ${sdk} ;;
      *--show-sdk-version*) echo ${macPkgs.apple-sdk.version} ;;
      *) echo "xcrun \$*: not on Linux" >&2; exit 1 ;;
    esac
    END
    chmod +x $out/bin/${target}-pkg-config $out/bin/xcrun
  '';

  cmakeToolchain = pkgs.writeText "macos-toolchain.cmake" ''
    set(CMAKE_SYSTEM_NAME Darwin)
    set(CMAKE_SYSTEM_PROCESSOR arm64)
    set(CMAKE_OSX_ARCHITECTURES arm64)
    set(CMAKE_OSX_DEPLOYMENT_TARGET ${oldest})
    set(CMAKE_OSX_SYSROOT ${sdk})
    set(CMAKE_C_COMPILER ${tools}/bin/${target}-clang)
    set(CMAKE_CXX_COMPILER ${tools}/bin/${target}-clang++)
    set(CMAKE_AR ${tools}/bin/${target}-ar CACHE FILEPATH "")
    set(CMAKE_RANLIB ${tools}/bin/${target}-ranlib CACHE FILEPATH "")
    set(CMAKE_INSTALL_NAME_TOOL ${tools}/bin/${target}-install-name-tool CACHE FILEPATH "")
    set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
  '';

  # What GTK itself is built against, beyond what it asks of its users.
  gtkPkgConfigFiles = pkgs.symlinkJoin {
    name = "macos-gtk-pkg-config";
    paths = [ pkgConfigFiles ];
    postBuild = ''
      while read -r path; do
        for file in $path/lib/pkgconfig/*.pc $path/share/pkgconfig/*.pc; do
          [ -e "$file" ] && ln -sf "$file" $out/
        done
      done < ${
        pkgs.closureInfo {
          rootPaths = map lib.getDev (
            lib.filter lib.isDerivation (macPkgs.gtk4.buildInputs ++ macPkgs.gtk4.propagatedBuildInputs)
          );
        }
      }/store-paths
      true
    '';
  };

  mesonCross = pkgs.writeText "macos-cross.ini" ''
    [host_machine]
    system = 'darwin'
    subsystem = 'macos'
    cpu_family = 'aarch64'
    cpu = 'arm64'
    endian = 'little'
    [binaries]
    c = '${tools}/bin/${target}-clang'
    cpp = '${tools}/bin/${target}-clang++'
    objc = '${tools}/bin/${target}-clang'
    ar = '${tools}/bin/${target}-ar'
    strip = '${tools}/bin/${target}-strip'
    install_name_tool = '${tools}/bin/${target}-install-name-tool'
    pkg-config = '${tools}/bin/${target}-pkg-config'
    glib-compile-resources = '${pkgs.glib.dev}/bin/glib-compile-resources'
    glib-compile-schemas = '${pkgs.glib.dev}/bin/glib-compile-schemas'
    glib-mkenums = '${pkgs.glib.dev}/bin/glib-mkenums'
    glib-genmarshal = '${pkgs.glib.dev}/bin/glib-genmarshal'
    [built-in options]
    c_args = ['-I${lib.getDev macPkgs.libintl}/include', '-I${lib.getDev macPkgs.fontconfig}/include']
    objc_args = ['-I${lib.getDev macPkgs.libintl}/include', '-I${lib.getDev macPkgs.fontconfig}/include']
    c_link_args = ['-L${lib.getLib macPkgs.libintl}/lib']
    objc_link_args = ['-L${lib.getLib macPkgs.libintl}/lib']
  '';

  # nixpkgs' GTK with our patches: only its library is taken from here
  # (bundle.py). A release build: with GTK's own checks on, as nixpkgs builds
  # it, one that fails ends Kubecord.
  gtk = pkgs.stdenvNoCC.mkDerivation {
    pname = "gtk-macos";
    inherit (macPkgs.gtk4) version src;
    patches = [
      ../gtk/hover-stays.patch
      ../gtk/crossing-cut-short.patch
      ../gtk/popover-outline.patch
      ../gtk/share-styles.patch
      ../gtk/coast-along.patch
      ../gtk/keep-shaders.patch
      ../gtk/clicks-land.patch
      ../gtk/menu-clicks-count.patch
    ];
    nativeBuildInputs = [
      pkgs.meson
      pkgs.ninja
      pkgs.python3
      pkgs.sassc
      pkgs.gettext
      pkgs.libxml2
      pkgs.glib.dev
      # Meson builds small programs to run here.
      pkgs.stdenv.cc
      tools
    ];
    KUBECORD_MACOS_PC = "${gtkPkgConfigFiles}";
    # The build runs its own Python and shell helpers.
    postPatch = "patchShebangs build-aux gdk gsk gtk";
    dontUseMesonConfigure = true;
    buildPhase = ''
      meson setup build --cross-file ${mesonCross} --prefix=$out --buildtype=release \
        --wrap-mode=nodownload \
        -Dbuild-demos=false -Dbuild-examples=false -Dbuild-tests=false -Dbuild-testsuite=false \
        -Dman-pages=false -Ddocumentation=false -Dintrospection=disabled \
        -Dmacos-backend=true -Dx11-backend=false -Dwayland-backend=false -Dbroadway-backend=false \
        -Dmedia-gstreamer=enabled -Dvulkan=disabled -Dprint-cups=disabled -Dtracker=disabled \
        || { tail -60 build/meson-logs/meson-log.txt; exit 1; }
      ninja -C build -k 0 -j8 gtk/libgtk-4.1.dylib
    '';
    installPhase = "install -Dm755 build/gtk/libgtk-4.1.dylib $out/lib/libgtk-4.1.dylib";
    dontFixup = true;
  };
in
{
  inherit gtk tools target;

  shell = pkgs.mkShellNoCC {
    packages = [
      rustToolchain
      tools
      # For the build scripts and macros, which run here.
      pkgs.stdenv.cc
      pkgs.cmake
      pkgs.ninja
      pkgs.git
      pkgs.python3
      # Signs the program, for which Apple's own tool needs a Mac.
      pkgs.rcodesign
      # glib-compile-schemas, for the app.
      pkgs.glib.dev
    ];
    CARGO_BUILD_TARGET = target;
    "CARGO_TARGET_${lib.toUpper target_}_LINKER" = "${tools}/bin/${target}-clang";
    "CC_${target_}" = "${tools}/bin/${target}-clang";
    "CXX_${target_}" = "${tools}/bin/${target}-clang++";
    "AR_${target_}" = "${tools}/bin/${target}-ar";
    "CMAKE_TOOLCHAIN_FILE_${target_}" = "${cmakeToolchain}";
    CMAKE_GENERATOR = "Ninja";
    PKG_CONFIG = "${tools}/bin/${target}-pkg-config";
    PKG_CONFIG_ALLOW_CROSS = "1";
    LIBCLANG_PATH = "${lib.getLib llvm.libclang}/lib";
    "BINDGEN_EXTRA_CLANG_ARGS_${target_}" = "${flags} ${cxxFlags}";
    MACOSX_DEPLOYMENT_TARGET = oldest;
    # For packaging/macos/bundle.py.
    MACOS_GTK = "${gtk}";
    MACOS_GSTREAMER = lib.concatStringsSep ":" (map lib.getLib gstPlugins);
    MACOS_YT_DLP = "${ytDlp}";
    MACOS_GIO = "${lib.getLib macPkgs.glib-networking}";
    MACOS_LOADERS = "${lib.getLib macPkgs.librsvg}";
    MACOS_ICONS = "${macPkgs.adwaita-icon-theme}:${macPkgs.hicolor-icon-theme}";
    MACOS_SCHEMAS = "${macPkgs.gtk4}:${macPkgs.gsettings-desktop-schemas}";
    SDKROOT = sdk;
  };
}
