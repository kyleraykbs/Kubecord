#!/usr/bin/env python3
"""Puts Kubecord.app together on Linux: the program with every library it and
its plugins need, from nixpkgs' Mac packages, signed.

    nix develop .#macos -c python3 packaging/macos/bundle.py \\
        target/aarch64-apple-darwin/release/kubecord target/macos [--zip]

The shell sets where the libraries are (MACOS_*). Only libraries something here
really links are copied, so nothing has to be listed by hand.
"""
import os, pathlib, plistlib, re, shutil, stat, struct, subprocess, sys, tomllib, zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
APP = "io.github.kyleraykbs.Kubecord"
# As in packaging/windows/bundle.py: never used here, and pull in a lot.
SKIP_PLUGINS = {
    "opencv", "python", "validate", "validatetracer", "vulkan", "qml6", "gtk", "gtk3", "cacasink", "aasink", "zbar",
    "ladspa", "lv2", "wpe", "aws", "spotify", "whisper", "burn", "analytics", "onnx", "tflite", "elevenlabs",
    "speechmatics", "deepgram", "sdl2", "openal", "rtmp2", "rtmp", "srt", "srtp", "sctp", "webrtc", "webrtchttp",
    "rswebrtc", "rsrtsp", "rsrtp", "ndi", "reqwest", "quinn", "raptorq", "decklink", "x265", "svtav1", "rav1e", "nice",
    "jack",
}
# Apple's own, which macOS has too: nixpkgs' look for their data in /nix.
SYSTEM = {"libiconv.2.dylib", "libcharset.1.dylib"}
LC_ID = 0xD
LINKS = {0xC, LC_ID, 0x80000018, 0x8000001F, 0x20, 0x80000023}


class Bundle:
    def __init__(self, contents):
        self.contents, self.libraries, self.files = contents, {}, []

    def code(self, source, relative):
        """Copies a program or library, and what it links."""
        source = pathlib.Path(source).resolve()
        target = self.contents / relative
        data = bytearray(source.read_bytes())
        if data[:4] != b"\xcf\xfa\xed\xfe":
            sys.exit(f"{source}: not a 64-bit Mac library")
        up = "../" * (len(pathlib.PurePath(relative).parts) - 1)
        linked, at = [], 32
        for _ in range(struct.unpack_from("<I", data, 16)[0]):
            command, size = struct.unpack_from("<II", data, at)
            if command in LINKS:
                start = at + struct.unpack_from("<I", data, at + 8)[0]
                old = bytes(data[start : at + size]).split(b"\0")[0].decode()
                name = os.path.basename(old)
                new = None
                if command == LC_ID:
                    new = f"@rpath/{target.name}"
                elif name in SYSTEM and b"_libiconv_open" not in pathlib.Path(old).read_bytes():
                    new = f"/usr/lib/{name}"
                elif old.startswith(("/nix/", "@rpath/", "@loader_path/")):
                    path = pathlib.Path(old)
                    if old[0] == "@":
                        path = source.parent / name
                        if not path.exists():
                            sys.exit(f"{source} links {old}, which is not beside it")
                    # With our patches (nix/macos), in place of nixpkgs'.
                    if name == "libgtk-4.1.dylib":
                        path = places("MACOS_GTK")[0] / "lib" / name
                    # GNU's, which has the same name and other functions.
                    if name in SYSTEM:
                        name = f"gnu-{name}"
                    linked.append((name, path))
                    new = f"@loader_path/{up}Frameworks/{name}"
                elif not old.startswith(("/usr/lib/", "/System/")):
                    sys.exit(f"{source} links {old}")
                # Written over the old name, so it has to fit; /nix/store
                # names are long enough.
                if new:
                    room = at + size - start
                    if len(new) >= room:
                        sys.exit(f"{source}: no room to rename {old}")
                    data[start : at + size] = new.encode().ljust(room, b"\0")
            at += size
        # What it opens by name as it runs, as GStreamer's HTTP source does
        # libsoup. Left as it is, that brings a GLib of its own along where
        # there is a Nix store, and is not found where there is none.
        for match in re.finditer(rb"/nix/store/[\w.+-]+/[\w./+-]+\.(?:dylib|so)(?=\0)", bytes(data[at:])):
            path = pathlib.Path(match[0].decode())
            linked.append((path.name, path))
            new = f"@executable_path/../Frameworks/{path.name}".encode()
            if len(new) > len(match[0]):
                sys.exit(f"{source}: no room to rename {path}")
            data[at + match.start() : at + match.end()] = new.ljust(len(match[0]), b"\0")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        target.chmod(0o755)
        self.files.append(target)
        for name, path in linked:
            real = path.resolve()
            there = self.libraries.setdefault(name, real)
            # The same version built twice is fine.
            if there.name != real.name or there.parts[3][33:] != real.parts[3][33:]:
                print(f"two of {name}: {there} is used, not {real}")
            if not (self.contents / "Frameworks" / name).exists():
                self.code(real, f"Frameworks/{name}")

    def data(self, source, relative):
        # File by file: folders from the Nix store are read-only.
        for path in pathlib.Path(source).rglob("*"):
            if path.is_file():
                target = self.contents / relative / path.relative_to(source)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, target)


def thin(path):
    """Leaves only what is for Apple silicon in a file for both kinds of Mac.
    Each part has a signature of its own, which stays."""
    data = path.read_bytes()
    if data[:4] != b"\xca\xfe\xba\xbe":
        return
    for n in range(struct.unpack_from(">I", data, 4)[0]):
        kind, _, start, size, _ = struct.unpack_from(">5I", data, 8 + 20 * n)
        if kind == 0x0100000C:
            path.write_bytes(data[start : start + size])


def icon(target):
    """An .icns: PNGs one after another, each with its kind and length."""
    kinds = {b"icp4": 16, b"icp5": 32, b"icp6": 64, b"ic07": 128, b"ic08": 256, b"ic09": 512}
    parts = b""
    for kind, size in kinds.items():
        png = (ROOT / f"data/icons/hicolor/{size}x{size}/apps/{APP}.png").read_bytes()
        parts += kind + struct.pack(">I", len(png) + 8) + png
    target.write_bytes(b"icns" + struct.pack(">I", len(parts) + 8) + parts)


def places(name):
    return [pathlib.Path(path) for path in os.environ[name].split(":")]


def main():
    program, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    app = out / "Kubecord.app"
    if app.exists():
        shutil.rmtree(app)
    contents = app / "Contents"
    resources = contents / "Resources"
    resources.mkdir(parents=True)
    bundle = Bundle(contents)

    bundle.code(program, "MacOS/kubecord")
    for package in places("MACOS_GSTREAMER"):
        for plugin in sorted((package / "lib/gstreamer-1.0").glob("libgst*.dylib")):
            if plugin.stem.removeprefix("libgst") not in SKIP_PLUGINS:
                bundle.code(plugin, f"Frameworks/gstreamer/{plugin.name}")
        for scanner in package.glob("libexec/gstreamer-1.0/*gst-plugin-scanner*"):
            if scanner.read_bytes()[:4] == b"\xcf\xfa\xed\xfe":
                bundle.code(scanner, "Helpers/gst-plugin-scanner")
    for module in (places("MACOS_GIO")[0] / "lib/gio/modules").glob("libgiognutls.*"):
        bundle.code(module, f"Frameworks/gio/{module.name}")

    # The loaders and the list that names them.
    listed = next(places("MACOS_LOADERS")[0].glob("lib/gdk-pixbuf-2.0/*/loaders.cache")).read_text()
    for path in sorted(set(re.findall(r'^"(/nix/[^"]+)"', listed, re.M))):
        name = os.path.basename(path)
        bundle.code(path, f"Frameworks/pixbuf/{name}")
        listed = listed.replace(f'"{path}"', f'"@LOADERS@/{name}"')
    (resources / "loaders.cache").write_text(re.sub(r"^#.*\n", "", listed, flags=re.M))

    helper = resources / "yt-dlp"
    shutil.copytree(places("MACOS_YT_DLP")[0], helper, symlinks=True)
    # Read-only, as all in the Nix store: each folder before what is in it.
    helper.chmod(0o755)
    for path in helper.rglob("*"):
        path.is_symlink() or path.chmod(0o755)
    (helper / "yt-dlp_macos").rename(helper / "yt-dlp")
    for path in helper.rglob("*"):
        if path.is_file() and not path.is_symlink():
            thin(path)

    for package in places("MACOS_ICONS"):
        bundle.data(package / "share/icons", "Resources/share/icons")
    shutil.rmtree(resources / "share/icons/Adwaita/cursors", ignore_errors=True)
    bundle.data(ROOT / "data/icons/hicolor", "Resources/share/icons/hicolor")
    schemas = resources / "share/glib-2.0/schemas"
    schemas.mkdir(parents=True)
    for package in places("MACOS_SCHEMAS"):
        for path in package.glob("share/gsettings-schemas/*/glib-2.0/schemas/*.xml"):
            shutil.copyfile(path, schemas / path.name)
    subprocess.run(["glib-compile-schemas", str(schemas)], check=True)
    for path in schemas.glob("*.xml"):
        path.unlink()
    shutil.copyfile(ROOT / "LICENSE", resources / "LICENSE.txt")

    icon(resources / "Kubecord.icns")
    with open(ROOT / "Cargo.toml", "rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
    with open(contents / "Info.plist", "wb") as info:
        plistlib.dump(
            {
                "CFBundleIdentifier": APP,
                "CFBundleName": "Kubecord",
                "CFBundleDisplayName": "Kubecord",
                "CFBundleExecutable": "kubecord",
                "CFBundleIconFile": "Kubecord",
                "CFBundlePackageType": "APPL",
                "CFBundleInfoDictionaryVersion": "6.0",
                "CFBundleShortVersionString": version,
                "CFBundleVersion": version,
                # Recording what programs play is there from 14.2 on.
                "LSMinimumSystemVersion": "14.2",
                "LSApplicationCategoryType": "public.app-category.social-networking",
                "NSHighResolutionCapable": True,
                "NSMicrophoneUsageDescription": "So people can hear you in calls and voice messages.",
                "NSAudioCaptureUsageDescription": "So people can hear the sound of what you share.",
                "NSCameraUsageDescription": "So people can see you in calls.",
            },
            info,
        )

    for path in bundle.files:
        if left := re.search(rb"/nix/store/[\w./+-]+\.(?:dylib|so)\b", path.read_bytes()):
            sys.exit(f"{path} would open {left[0].decode()}")

    # Each library first, then the whole app. By a key of our own, macOS takes
    # the next version for the same program, and what it was allowed (to
    # notify, the microphone) stays. Without
    # one, each build is another program to it.
    key = pathlib.Path(os.environ.get("KUBECORD_MACOS_KEY") or "~/.local/share/kubecord-signing/macos.pem").expanduser()
    by = ["--pem-file", str(key)] if key.exists() else []
    if not by:
        print(f"signed by nobody: there is no {key} (rcodesign generate-self-signed-certificate)")
    for path in [*bundle.files, app]:
        done = subprocess.run(["rcodesign", "sign", *by, str(path)], capture_output=True, text=True)
        if done.returncode:
            sys.exit(f"could not sign {path}:\n{done.stderr[-1500:]}")
    files = [path for path in app.rglob("*") if path.is_file()]
    print(f"{app}: {len(files)} files, {sum(path.stat().st_size for path in files) / 1e6:.0f} MB")
    if "--zip" in sys.argv:
        if not by:
            sys.exit("not for others: it is signed by nobody")
        archive = out / "Kubecord-macOS.zip"
        with zipfile.ZipFile(
            archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9, strict_timestamps=False
        ) as target:
            for path in sorted(app.rglob("*")):
                name = str(path.relative_to(out))
                if path.is_symlink():
                    link = zipfile.ZipInfo(name)
                    link.create_system = 3
                    link.external_attr = (stat.S_IFLNK | 0o755) << 16
                    target.writestr(link, os.readlink(path))
                elif path.is_file():
                    target.write(path, name)
        print(archive, f"{archive.stat().st_size / 1e6:.0f} MB")


main()
