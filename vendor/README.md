# Vendored crates

## http2 0.5.20

The HTTP/2 library under wreq (crates.io `http2`, MIT, from
https://github.com/0x676e67/http2), patched so Kubecord's HTTP/2 frames match
Chrome's on the wire. Every change is marked `Kubecord:` in the source:

- `src/hpack/header.rs` `skip_value_index`: Chrome's HPACK policy. Every
  regular header is added to the dynamic table (upstream never indexes
  `authorization`, `cookie`, `content-length` and a few others); of the
  pseudo-headers only `:authority` is.
- `src/proto/streams/streams.rs` `send_request` (with
  `Store::last_open_local` and two `StreamDependency` getters): each request
  depends exclusively on the last request still open, or on stream 0, as
  Chrome builds its priority tree for requests of one priority. Upstream
  always depends on the configured stream.
- Two encoder tests now assert Chrome's policy. The hpack fixture tests need
  data files the crates.io package doesn't ship.

Both were checked against Chrome 158's own traffic with `tools/wirecheck`.
When updating wreq, re-apply these to the http2 version it uses.

## deep_filter 0.5.6 (DeepFilterNet3)

The noise suppression DeepFilterNet (MIT or Apache-2.0, from
https://github.com/Rikorose/DeepFilterNet, commit 7b14b89), only what runs its
model: `libDF/src/lib.rs`, `libDF/src/tract.rs` and
`models/DeepFilterNet3_onnx.tar.gz`. The rest (training, a C interface, a
command line tool) and the features that chose it are left out, and a loud
sound is no longer a warning in the log for each frame.
