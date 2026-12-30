#!/usr/bin/env python3
"""Pins the MSYS2 packages the Windows build links against and ships.

Reads MSYS2's CLANG64 package list, follows the dependencies of WANTED and
writes packages.json (file name and SHA-256 of each), which windows.nix
downloads. Run it to update them: `python3 nix/windows/lock.py`. With `--keep`
those pinned already stay as they are, and only what is missing is added.
"""
import io, json, pathlib, re, subprocess, sys, tarfile, urllib.request

REPO = "https://repo.msys2.org/mingw/clang64/"
P = "mingw-w64-clang-x86_64-"
WANTED = [
    "gtk4", "libadwaita", "adwaita-icon-theme", "opus", "librsvg",
    "gstreamer", "gst-plugins-base", "gst-plugins-good", "gst-plugins-bad",
    "gst-plugins-ugly", "gst-plugins-rs", "gst-libav",
    "glib-networking", "webview2-loader",
    # Reads the captions of GIFs.
    "tesseract-ocr", "tesseract-data-eng",
    # The C runtime, its headers and the C++ library.
    "crt", "headers", "winpthreads", "libc++", "compiler-rt", "libunwind",
]
# Only needed to develop or script with the libraries, never by them.
UNWANTED = {
    "python", "clang", "llvm", "lld", "gcc-compat", "tcl", "tk",
    "gobject-introspection", "vala", "cmake", "ninja", "meson",
}


def fields(text):
    out = {}
    for block in text.split("\n\n"):
        lines = block.strip().split("\n")
        if lines and lines[0].startswith("%"):
            out[lines[0].strip("%")] = lines[1:]
    return out


def bare(dep):
    return re.split(r"[<>=]", dep)[0]


def main():
    raw = urllib.request.urlopen(REPO + "clang64.db").read()
    if raw[:4] == b"\x28\xb5\x2f\xfd":
        raw = subprocess.run(["zstd", "-dc"], input=raw, stdout=subprocess.PIPE, check=True).stdout
    packages, provides = {}, {}
    with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
        for member in tar:
            if member.name.endswith("/desc"):
                info = fields(tar.extractfile(member).read().decode())
                name = info["NAME"][0]
                packages[name] = info
                for other in info.get("PROVIDES", []):
                    provides.setdefault(bare(other), name)
    todo, picked, why = [P + name for name in WANTED], {}, {}
    while todo:
        name = todo.pop()
        name = name if name in packages else provides.get(name, name)
        if name in picked or name.removeprefix(P) in UNWANTED:
            continue
        if name not in packages:
            sys.exit(f"MSYS2 has no package {name} (wanted by {why.get(name)})")
        picked[name] = info = packages[name]
        for dep in map(bare, info.get("DEPENDS", [])):
            why.setdefault(dep, name)
            todo.append(dep)
    out = [
        {"file": info["FILENAME"][0], "sha256": info["SHA256SUM"][0]}
        for _, info in sorted(picked.items())
    ]
    path = pathlib.Path(__file__).with_name("packages.json")
    if "--keep" in sys.argv:
        # "name-version-release-any.pkg.tar.zst"
        name = lambda package: package["file"].rsplit("-", 3)[0]
        kept = {name(package): package for package in json.loads(path.read_text())}
        print("added:", *(package["file"] for package in out if name(package) not in kept))
        kept = {name(package): package for package in out} | kept
        out = [kept[key] for key in sorted(kept)]
    path.write_text(json.dumps(out, indent=1) + "\n")
    size = lambda key: sum(int(i[key][0]) for i in picked.values()) / 1e6
    print(f"{len(out)} packages, {size('CSIZE'):.0f} MB to download, {size('ISIZE'):.0f} MB installed")
    if "-v" in sys.argv:
        for name, info in sorted(picked.items(), key=lambda p: -int(p[1]["ISIZE"][0]))[:45]:
            print(f"{int(info['ISIZE'][0]) / 1e6:7.0f} {name.removeprefix(P)}  <- {(why.get(name) or '').removeprefix(P)}")


main()
