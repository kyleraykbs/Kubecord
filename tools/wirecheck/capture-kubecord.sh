#!/usr/bin/env bash
# Runs Kubecord in its own network namespace (pasta, no root) and records
# everything it sends: captures/kc-NAME.pcap plus the TLS keys that decrypt
# its connections (captures/kc-NAME.keys, written because KUBECORD_KEYLOG is
# set). Connections made by anything other than Kubecord's own HTTP stack
# (GStreamer, WebKitGTK) can't be decrypted; the report lists them.
#
#   tools/wirecheck/capture-kubecord.sh 04-messaging
#
# Uses target/release/kubecord from this checkout (KUBECORD_BIN to override):
# the key log switch is only in builds from this tree.
#
# Keys and pcaps decrypt to your session token. Never share them.
set -euo pipefail
name=${1:?usage: capture-kubecord.sh NAME}
repo=$(cd "$(dirname "$0")/../.." && pwd)
out="$repo/captures"
bin=${KUBECORD_BIN:-$repo/target/release/kubecord}
mkdir -p "$out"
[[ -x $bin ]] || { echo "no $bin: build it with: nix develop -c cargo build --release -p kubecord" >&2; exit 1; }

tools=$(nix build --no-link --print-out-paths nixpkgs#passt nixpkgs#util-linux | tr '\n' ' ')
pasta=$(for p in $tools; do [[ -x $p/bin/pasta ]] && echo "$p/bin/pasta"; done)
unshare=$(for p in $tools; do [[ -x $p/bin/unshare ]] && echo "$p/bin/unshare"; done)

echo "Capturing to $out/kc-$name.pcap; quit Kubecord to stop."
rm -f "$out/kc-$name.keys"
# pasta runs its command as root in a new user namespace; map back to your
# own user so Kubecord runs as it normally does.
KUBECORD_KEYLOG="$out/kc-$name.keys" "$pasta" --config-net --quiet \
    --pcap "$out/kc-$name.pcap" -- \
    "$unshare" --user --map-user="$(id -u)" --map-group="$(id -g)" "$bin"
