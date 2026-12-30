#!/usr/bin/env python3
"""Puts Kubecord for Windows together: the program with every DLL it and its
plugins need, laid out like the MSYS2 folder they come from (the libraries
find their plugins and data relative to themselves).

    nix develop .#windows -c python3 packaging/windows/bundle.py \\
        target/x86_64-pc-windows-gnullvm/release/kubecord.exe target/windows

Needs WINDOWS_SYSROOT, and WINDOWS_GTK and WINDOWS_PANGO, our own builds of
those (the shell sets them). Only DLLs something here really
links are copied, so nothing has to be listed by hand.
"""
import os, pathlib, shutil, subprocess, sys, tomllib, zipfile

SYSROOT = pathlib.Path(os.environ["WINDOWS_SYSROOT"])
GTK = pathlib.Path(os.environ["WINDOWS_GTK"])
PANGO = pathlib.Path(os.environ["WINDOWS_PANGO"])
OBJDUMP = "x86_64-w64-mingw32-objdump"
ROOT = pathlib.Path(__file__).resolve().parents[2]
APP = "io.github.kyleraykbs.Kubecord"

# GStreamer plugins that are never used here and pull in a lot (or, like
# python, cannot load). Everything else is kept: which decoder a video in a
# chat needs is not known ahead.
SKIP_PLUGINS = {
    "opencv", "python", "validate", "validatetracer", "vulkan", "qt6d3d11", "qml6", "gtk", "gtk3", "cacasink",
    "aasink", "zbar", "ladspa", "lv2", "webview2", "wpe", "aws", "spotify", "whisper", "burn", "analytics", "onnx",
    "tflite", "elevenlabs", "speechmatics", "deepgram", "sdl2", "openal", "rtmp2", "rtmp", "srt", "srtp", "sctp",
    "webrtc", "webrtchttp", "rswebrtc", "rsrtsp", "rsrtp", "ndi", "reqwest", "quinn", "raptorq", "decklink",
    "directsoundsrc", "x265", "svtav1", "rav1e", "svthevcenc", "mlaudiofx", "nice",
}
MODULES = {  # folder: file name patterns
    "lib/gstreamer-1.0": ["*.dll"],
    "lib/gdk-pixbuf-2.0/2.10.0/loaders": ["*.dll"],
    "lib/gio/modules": ["libgiognutls.dll"],
}
HELPERS = [
    "bin/gspawn-win64-helper.exe",
    "bin/gspawn-win64-helper-console.exe",
    "libexec/gstreamer-1.0/gst-plugin-scanner.exe",
    # Reads the captions of GIFs (gif_captions.rs runs the one beside it).
    "bin/tesseract.exe",
]
DATA = ["share/icons/Adwaita", "share/icons/hicolor", "share/gtk-4.0", "share/glib-2.0/schemas"]


def imports(path):
    out = subprocess.run([OBJDUMP, "-p", str(path)], capture_output=True, text=True, check=True).stdout
    return [line.split(":", 1)[1].strip() for line in out.splitlines() if line.strip().startswith("DLL Name:")]


def check_private(files, folder):
    """Stops if a file names the folders of whoever builds this."""
    homes = {pathlib.Path.home(), pathlib.Path.home().resolve(), ROOT}
    names = {str(home) for home in homes if len(home.parts) > 1}
    names |= {name.replace("/", "\\") for name in names}
    needles = {name: (name.encode(), name.encode("utf-16-le")) for name in names}
    found = []
    for path in files:
        data = path.read_bytes()
        count = sum(data.count(needle) for forms in needles.values() for needle in forms)
        if count:
            found.append(f"  {path.relative_to(folder)}: {count} times")
    if found:
        sys.exit("Not packaged: these files contain the builder's own folder. Build in"
                 " `nix develop .#windows`, which leaves it out.\n" + "\n".join(found))


def main():
    program, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    folder = out / "Kubecord"
    # What an earlier run made must not pass for this one's.
    for old in ("Kubecord-windows-x86_64.zip", "Kubecord-Setup.exe"):
        (out / old).unlink(missing_ok=True)
    if folder.exists():
        shutil.rmtree(folder)
    (folder / "bin").mkdir(parents=True)

    def put(source, relative):
        target = folder / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        return target

    def put_all(source, relative):
        # File by file: folders from the Nix store are read-only, and
        # copying them whole would keep that.
        for path in source.rglob("*"):
            if path.is_file() and not path.name.endswith(".dll.a"):
                put(path, f"{relative}/{path.relative_to(source)}")

    todo = [put(program, "bin/kubecord.exe")]
    for helper in HELPERS:
        todo.append(put(SYSROOT / helper, helper))
    for module, patterns in MODULES.items():
        for pattern in patterns:
            for source in sorted((SYSROOT / module).glob(pattern)):
                name = source.stem.removeprefix("libgst")
                if module.endswith("gstreamer-1.0") and name in SKIP_PLUGINS:
                    continue
                todo.append(put(source, f"{module}/{source.name}"))
    available = {path.name.lower(): path for path in (SYSROOT / "bin").glob("*.dll")}
    # GTK with our patches (nix/windows/gtk) in place of MSYS2's.
    available |= {path.name.lower(): path for path in (GTK / "bin").glob("*.dll")}
    # And the DLLs of Pango that find fonts (nix/windows/pango).
    available |= {path.name.lower(): path for path in (PANGO / "bin").glob("*.dll")}
    seen, system = set(), set()
    while todo:
        for name in imports(todo.pop()):
            key = name.lower()
            if key in seen:
                continue
            seen.add(key)
            if key in available:
                todo.append(put(available[key], f"bin/{available[key].name}"))
            else:
                system.add(key)

    # Where Tesseract looks first: a folder beside itself.
    put(SYSROOT / "share/tessdata/eng.traineddata", "bin/tessdata/eng.traineddata")
    put(ROOT / "packaging/windows/loaders.cache", "lib/gdk-pixbuf-2.0/2.10.0/loaders.cache")
    for data in DATA:
        put_all(SYSROOT / data, data)
    put_all(ROOT / "data/icons/hicolor", "share/icons/hicolor")
    # Only the pictures GTK looks for by name; the cursors are Windows' own.
    shutil.rmtree(folder / "share/icons/Adwaita/cursors", ignore_errors=True)
    subprocess.run(["glib-compile-schemas", str(folder / "share/glib-2.0/schemas")], check=True)
    for schema in (folder / "share/glib-2.0/schemas").glob("*.xml"):
        schema.unlink()
    shutil.copyfile(ROOT / "LICENSE", folder / "LICENSE.txt")
    put_all(SYSROOT / "share/licenses", "licenses")

    print("from Windows itself:", " ".join(sorted(system)))
    files = [path for path in folder.rglob("*") if path.is_file()]
    print(f"{len(files)} files, {sum(path.stat().st_size for path in files) / 1e6:.0f} MB")
    check_private(files, folder)
    if "--zip" in sys.argv:
        archive = out / "Kubecord-windows-x86_64.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as target:
            for path in files:
                target.write(path, path.relative_to(out))
        print(archive, f"{archive.stat().st_size / 1e6:.0f} MB")
    if "--installer" in sys.argv:
        with open(ROOT / "Cargo.toml", "rb") as manifest:
            version = tomllib.load(manifest)["workspace"]["package"]["version"]
        setup = (out / "Kubecord-Setup.exe").resolve()
        subprocess.run(
            ["makensis", "-V2", f"-DOUT={setup}", f"-DFOLDER={folder.resolve()}", f"-DVERSION={version}",
             str(ROOT / "packaging/windows/installer.nsi")],
            check=True,
        )
        print(setup, f"{setup.stat().st_size / 1e6:.0f} MB")


main()
