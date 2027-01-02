# Building Kubecord for Windows from Linux.
#
# The Windows libraries (GTK, libadwaita, GStreamer, ...) are MSYS2's own
# CLANG64 packages, pinned in packages.json (lock.py updates it): nixpkgs
# cannot cross-compile libadwaita or most GStreamer plugins, and MSYS2's are
# what other GTK programs for Windows ship. Clang and Rust come from Nix, for
# Rust's x86_64-pc-windows-gnullvm target, which uses the same C runtime and
# C++ library (UCRT, libc++) as those packages.
{
  pkgs,
  rustToolchain,
  rlottieSrc,
}:
let
  inherit (pkgs) lib;
  llvm = pkgs.llvmPackages_latest;
  target = "x86_64-pc-windows-gnullvm";
  target_ = builtins.replaceStrings [ "-" ] [ "_" ] target;
  triple = "x86_64-w64-windows-gnu";

  fetched = map (
    package:
    pkgs.fetchurl {
      # "~" is not allowed in a store path's name.
      name = builtins.replaceStrings [ "~" ] [ "-" ] package.file;
      urls = [
        "https://repo.msys2.org/mingw/clang64/${package.file}"
        "https://mirror.msys2.org/mingw/clang64/${package.file}"
      ];
      inherit (package) sha256;
    }
  ) (lib.importJSON ./packages.json);

  # Everything unpacked together, as in C:\msys64\clang64.
  sysroot =
    pkgs.runCommand "kubecord-windows-sysroot"
      {
        nativeBuildInputs = [ pkgs.zstd ];
        # Windows programs: nothing in here for Nix to patch.
        dontFixup = true;
      }
      ''
        mkdir -p unpacked $out
        for package in ${lib.concatStringsSep " " fetched}; do
          # Not the package's own records (.PKGINFO, .MTREE, ...).
          tar --zstd -xf $package -C unpacked --anchored --exclude='.[A-Z]*'
        done
        # Manuals and the like: half the files, never used.
        rm -rf unpacked/clang64/share/{doc,man,info,gtk-doc,gir-1.0,vala}
        mv unpacked/clang64/* $out/
      '';

  # Clang's own headers with MSYS2's Windows build of its runtime library.
  resourceDir = pkgs.runCommand "clang-windows-resources" { } ''
    mkdir -p $out
    cp -rL ${lib.getLib llvm.clang-unwrapped}/lib/clang/*/include $out/include
    cp -rL ${sysroot}/lib/clang/*/lib $out/lib
  '';

  flags = "--target=${triple} --sysroot=${sysroot} -resource-dir=${resourceDir}";
  linkFlags = "-fuse-ld=lld -rtlib=compiler-rt -unwindlib=libunwind -stdlib=libc++ -lwinpthread";

  tools = pkgs.runCommand "windows-cross-tools" { } ''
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
    compiler x86_64-w64-mingw32-clang ${llvm.clang-unwrapped}/bin/clang ""
    compiler x86_64-w64-mingw32-clang++ ${llvm.clang-unwrapped}/bin/clang++ "-stdlib=libc++"
    # The same under GCC's names: the `cmake` crate finds the resource
    # compiler by replacing "gcc" with "windres" in the compiler's name.
    ln -s x86_64-w64-mingw32-clang $out/bin/x86_64-w64-mingw32-gcc
    ln -s x86_64-w64-mingw32-clang++ $out/bin/x86_64-w64-mingw32-g++
    for tool in ar ranlib nm strip objdump objcopy dlltool readobj; do
      ln -s ${lib.getBin llvm.llvm}/bin/llvm-$tool $out/bin/x86_64-w64-mingw32-$tool
    done
    # Resource files (the program's icon and version).
    cat > $out/bin/x86_64-w64-mingw32-windres <<END
    #!${pkgs.runtimeShell}
    exec ${lib.getBin llvm.llvm}/bin/llvm-windres --target=${triple} --preprocessor-arg=--sysroot=${sysroot} --preprocessor=$out/bin/x86_64-w64-mingw32-clang --preprocessor-arg=-E --preprocessor-arg=-xc --preprocessor-arg=-DRC_INVOKED "\$@"
    END
    # The packages were built for /clang64: take the prefix from where the
    # .pc files are.
    cat > $out/bin/x86_64-w64-mingw32-pkg-config <<END
    #!${pkgs.runtimeShell}
    export PKG_CONFIG_LIBDIR=\''${KUBECORD_WINDOWS_PC:+\$KUBECORD_WINDOWS_PC:}${sysroot}/lib/pkgconfig:${sysroot}/share/pkgconfig
    unset PKG_CONFIG_PATH
    exec ${pkgs.pkg-config-unwrapped}/bin/pkg-config --define-prefix "\$@"
    END
    chmod +x $out/bin/*-{windres,pkg-config}
  '';

  # CMake passes the compiler's -pthread on to the assembler as well, which
  # reads it as "include the file thread".
  nasm = pkgs.writeShellScriptBin "nasm" ''
    for argument in "$@"; do
      shift
      [ "$argument" = -pthread ] || set -- "$@" "$argument"
    done
    exec ${pkgs.nasm}/bin/nasm "$@"
  '';

  cmakeToolchain = pkgs.writeText "windows-toolchain.cmake" ''
    set(CMAKE_SYSTEM_NAME Windows)
    set(CMAKE_SYSTEM_PROCESSOR x86_64)
    set(CMAKE_C_COMPILER ${tools}/bin/x86_64-w64-mingw32-gcc)
    set(CMAKE_CXX_COMPILER ${tools}/bin/x86_64-w64-mingw32-g++)
    set(CMAKE_RC_COMPILER ${tools}/bin/x86_64-w64-mingw32-windres)
    set(CMAKE_AR ${tools}/bin/x86_64-w64-mingw32-ar CACHE FILEPATH "")
    set(CMAKE_RANLIB ${tools}/bin/x86_64-w64-mingw32-ranlib CACHE FILEPATH "")
    set(CMAKE_FIND_ROOT_PATH ${sysroot})
    set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
    set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
    set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
  '';

  # Lottie stickers: MSYS2 has no rlottie. The same commit as on Linux,
  # linked into the program.
  rlottie = pkgs.stdenvNoCC.mkDerivation {
    pname = "rlottie-windows";
    version = "0.2";
    src = rlottieSrc;
    nativeBuildInputs = [
      pkgs.cmake
      pkgs.ninja
      tools
    ];
    cmakeFlags = [
      "-DCMAKE_TOOLCHAIN_FILE=${cmakeToolchain}"
      "-DCMAKE_BUILD_TYPE=Release"
      "-DLIB_INSTALL_DIR=${placeholder "out"}/lib"
      "-DBUILD_SHARED_LIBS=OFF"
      "-DLOTTIE_MODULE=OFF"
      "-DLOTTIE_THREAD=ON"
      "-DLOTTIE_TEST=OFF"
      "-DCMAKE_POLICY_VERSION_MINIMUM=3.5"
    ];
    # Nix's CMake hook hands these on.
    env.AR = "${tools}/bin/x86_64-w64-mingw32-ar";
    env.RANLIB = "${tools}/bin/x86_64-w64-mingw32-ranlib";
    env.STRIP = "${tools}/bin/x86_64-w64-mingw32-strip";
    # Headers it gets by chance from Linux's C++ library.
    env.CXXFLAGS = "-include memory -include iterator -include functional -include cstdlib -include cstring";
    postInstall = ''
      sed -i 's|^Libs:.*|& -lc++|' $out/lib/pkgconfig/rlottie.pc
    '';
    # Its Windows branches are written for Microsoft's compiler.
    # And without unwind tables Windows cannot follow the jump (longjmp) out of
    # drawing a very detailed shape: it ended the program (0xC00000FF).
    postPatch = ''
      sed -i 's|-fno-asynchronous-unwind-tables||; s|-fno-unwind-tables||' CMakeLists.txt
      ! grep -n 'unwind' CMakeLists.txt
      sed -i 's|/MT[d]\?||g; s|/EHs-c-||g; s|/GR-||g; s|/W3||g; /add_subdirectory(example)/d' CMakeLists.txt
    '';
    dontFixup = true;
  };

  mesonCross = pkgs.writeText "windows-cross.ini" ''
    [host_machine]
    system = 'windows'
    cpu_family = 'x86_64'
    cpu = 'x86_64'
    endian = 'little'
    [binaries]
    c = '${tools}/bin/x86_64-w64-mingw32-clang'
    cpp = '${tools}/bin/x86_64-w64-mingw32-clang++'
    ar = '${tools}/bin/x86_64-w64-mingw32-ar'
    strip = '${tools}/bin/x86_64-w64-mingw32-strip'
    windres = '${tools}/bin/x86_64-w64-mingw32-windres'
    dlltool = '${tools}/bin/x86_64-w64-mingw32-dlltool'
    pkg-config = '${tools}/bin/x86_64-w64-mingw32-pkg-config'
    glslc = '${pkgs.shaderc.bin}/bin/glslc'
    glib-compile-resources = '${pkgs.glib.dev}/bin/glib-compile-resources'
    glib-compile-schemas = '${pkgs.glib.dev}/bin/glib-compile-schemas'
    glib-mkenums = '${pkgs.glib.dev}/bin/glib-mkenums'
    glib-genmarshal = '${pkgs.glib.dev}/bin/glib-genmarshal'
    [built-in options]
    c_args = ['-I${pkgs.vulkan-headers}/include', '-I${sysroot}/include/freetype2']
    cpp_args = ['-I${pkgs.vulkan-headers}/include', '-I${sysroot}/include/freetype2']
  '';

  # MSYS2's Pango (which has no patches of its own) with ours: only the two
  # DLLs that find fonts are taken from here (bundle.py). Same version as the
  # package in the sysroot.
  pango = pkgs.stdenvNoCC.mkDerivation {
    pname = "pango-windows";
    version = "1.59.0";
    src = pkgs.fetchurl {
      url = "https://download.gnome.org/sources/pango/1.59/pango-1.59.0.tar.xz";
      sha256 = "83e24a8cb7fa42c7a679789bd9793179c9f1777524f25e301b77efd7d1f2bbc0";
    };
    patches = [ ./pango/fonts-found-at-once.patch ];
    nativeBuildInputs = [
      pkgs.meson
      pkgs.ninja
      pkgs.python3
      pkgs.glib.dev
      tools
    ];
    postPatch = "patchShebangs .";
    dontUseMesonConfigure = true;
    buildPhase = ''
      meson setup build --cross-file ${mesonCross} --prefix=$out --buildtype=release \
        --default-library=shared --wrap-mode=nodownload --auto-features=enabled \
        -Dxft=disabled -Dintrospection=disabled -Ddocumentation=false -Dman-pages=false \
        -Dbuild-testsuite=false -Dbuild-examples=false || { tail -60 build/meson-logs/meson-log.txt; exit 1; }
      ninja -C build -j4 pango/libpangowin32-1.0-0.dll pango/libpangocairo-1.0-0.dll
    '';
    installPhase = "install -Dm644 -t $out/bin build/pango/libpangowin32-1.0-0.dll build/pango/libpangocairo-1.0-0.dll";
    dontFixup = true;
  };

  # MSYS2's GTK with our patches: only its DLL is taken from here
  # (bundle.py). Same version and options as the package in the sysroot.
  gtk = pkgs.stdenvNoCC.mkDerivation {
    pname = "gtk-windows";
    version = "4.24.2";
    src = pkgs.fetchurl {
      url = "https://download.gnome.org/sources/gtk/4.24/gtk-4.24.2.tar.xz";
      sha256 = "05561abc25d1b1400136bf79ab68830cb4b053d1922ae97e551b3f19755bf3cb";
    };
    patches = [
      # MSYS2's own: font hinting.
      ./gtk/font-rendering.patch
      ./gtk/fractional-scale.patch
      ./gtk/glass-to-the-edge.patch
      ./gtk/draw-on-the-card.patch
      ./gtk/room-between-frames.patch
      ./gtk/native-frame.patch
      ./gtk/title-without-a-bar.patch
      ./gtk/title-and-pointer.patch
      ./gtk/no-title-bar-at-all.patch
      ./gtk/no-bar-when-unfocused.patch
      ./gtk/drag-let-go-once.patch
      ./gtk/paint-while-resizing.patch
      ./gtk/time-the-swap.patch
      ./gtk/time-the-paint.patch
      ../gtk/hover-stays.patch
      ../gtk/popover-outline.patch
      ../gtk/share-styles.patch
      ../gtk/spaces-let-their-font-go.patch
      ./gtk/tooltip-at-once.patch
      ./gtk/only-what-changed.patch
      ./gtk/drag-where-the-pointer-is.patch
      ./gtk/say-when-a-popup-jumps.patch
      ./gtk/read-clicks-again.patch
      ./gtk/popup-moves-once.patch
      ./gtk/maximized-keeps-its-size.patch
      ./gtk/popup-stays-where-it-is.patch
    ];
    nativeBuildInputs = [
      pkgs.meson
      pkgs.ninja
      pkgs.python3
      pkgs.sassc
      pkgs.gettext
      pkgs.glib.dev
      tools
    ];
    # The build runs its own Python and shell helpers.
    postPatch = "patchShebangs build-aux gdk gsk gtk";
    dontUseMesonConfigure = true;
    buildPhase = ''
      meson setup build --cross-file ${mesonCross} --prefix=$out --buildtype=release \
        --wrap-mode=nodownload --auto-features=enabled \
        -Dbuild-demos=false -Dbuild-examples=false -Dbuild-tests=false -Dbuild-testsuite=false \
        -Dman-pages=false -Ddocumentation=false -Dintrospection=disabled \
        -Dmacos-backend=false -Dx11-backend=false -Dwayland-backend=false -Dwin32-backend=true \
        -Dmedia-gstreamer=enabled -Dvulkan=enabled || { tail -60 build/meson-logs/meson-log.txt; exit 1; }
      ninja -C build -j4 gtk/libgtk-4-1.dll
    '';
    installPhase = "install -Dm644 build/gtk/libgtk-4-1.dll $out/bin/libgtk-4-1.dll";
    dontFixup = true;
  };
in
{
  inherit
    gtk
    pango
    sysroot
    rlottie
    tools
    target
    ;

  shell = pkgs.mkShellNoCC {
    packages = [
      rustToolchain
      tools
      # For the build scripts and macros, which run here.
      pkgs.stdenv.cc
      pkgs.cmake
      pkgs.ninja
      nasm
      pkgs.git
      pkgs.python3
      # glib-compile-schemas, for the package.
      pkgs.glib.dev
      # makensis, for the installer.
      pkgs.nsis
    ];
    CARGO_BUILD_TARGET = target;
    "CARGO_TARGET_${lib.toUpper target_}_LINKER" = "${tools}/bin/x86_64-w64-mingw32-clang";
    "CC_${target_}" = "${tools}/bin/x86_64-w64-mingw32-gcc";
    "CXX_${target_}" = "${tools}/bin/x86_64-w64-mingw32-g++";
    "AR_${target_}" = "${tools}/bin/x86_64-w64-mingw32-ar";
    "CMAKE_TOOLCHAIN_FILE_${target_}" = "${cmakeToolchain}";
    CMAKE_GENERATOR = "Ninja";
    PKG_CONFIG = "${tools}/bin/x86_64-w64-mingw32-pkg-config";
    PKG_CONFIG_ALLOW_CROSS = "1";
    KUBECORD_WINDOWS_PC = "${rlottie}/lib/pkgconfig";
    LIBCLANG_PATH = "${lib.getLib llvm.libclang}/lib";
    "BINDGEN_EXTRA_CLANG_ARGS_${target_}" = flags;
    WINDOWS_SYSROOT = "${sysroot}";
    WINDOWS_GTK = "${gtk}";
    WINDOWS_PANGO = "${pango}";

    # The compilers write source paths into the program (panic messages,
    # __FILE__). These would name whoever builds it, so they are shortened;
    # bundle.py refuses a program that still has them. The home folder comes
    # first, as the least exact: of several that fit, the last is taken.
    # Cargo adds the target's own flags to others, unlike RUSTFLAGS.
    shellHook = ''
      hide() {
        [ -n "$1" ] && [ "$1" != / ] || return 0
        export CARGO_TARGET_${lib.toUpper target_}_RUSTFLAGS="''${CARGO_TARGET_${lib.toUpper target_}_RUSTFLAGS:-} --remap-path-prefix=$1=$2"
        export CFLAGS_${target_}="''${CFLAGS_${target_}:-} -ffile-prefix-map=$1=$2"
        export CXXFLAGS_${target_}="''${CXXFLAGS_${target_}:-} -ffile-prefix-map=$1=$2"
      }
      repository=$(git rev-parse --show-toplevel 2> /dev/null || pwd)
      hide "$HOME" /home
      hide "''${CARGO_TARGET_DIR:-}" /target
      hide "''${CARGO_HOME:-$HOME/.cargo}" /cargo
      hide "$(realpath "$repository")" /kubecord
      hide "$repository" /kubecord
      unset -f hide
      unset repository
    '';
  };
}
