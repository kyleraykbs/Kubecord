# Kubecord on macOS

For Apple silicon, macOS 14.2 and later. Built and packaged on Linux; a Mac is
only needed to try it.

    nix develop .#macos -c cargo build --release --no-default-features \
        --features webrtc-apm -p kubecord
    nix develop .#macos -c python3 packaging/macos/bundle.py \
        target/aarch64-apple-darwin/release/kubecord target/macos

This makes `target/macos/Kubecord.app`.

- **Libraries** are nixpkgs' ready-made ones for the Mac, which Linux cannot
  build. GTK is our own, patched (`nix/macos/default.nix`, `nix/gtk`).
- **The app opens nothing from outside it.** `bundle.py` stops where something
  would. With a second GLib from `/nix/store` beside ours, videos never
  started.
- **The signature** comes from `~/.local/share/kubecord-signing/macos.pem`, or
  the file `KUBECORD_MACOS_KEY` names. macOS ties what a program was allowed
  (notifications, microphone, camera) to it: with another key, or none, it all
  has to be allowed again. The key never goes into the repository. Apple does
  not know it, so on another Mac the first start has to be allowed by hand.
- **Tests:** `packaging/macos/tests` has small GTK programs, one for each fault
  that was found: the crash as the pointer leaves what goes away, lost clicks, clicks on a menu that only closed it,
  shaders made anew. They are bundled and run as Kubecord is.
  `cargo test --no-run --lib -p kc-media` makes the media tests for the Mac.

Not yet tried in real use: calls, the camera, screen sharing, the captcha view
and notifications. Not there yet: Activities, hardware decoding, a `.dmg`.
