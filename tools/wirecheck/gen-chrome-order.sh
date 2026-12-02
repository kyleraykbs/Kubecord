#!/usr/bin/env bash
# Regenerates crates/kc-http/src/chrome_order.rs: the order current stable
# Chrome sends a page's fetch() headers in, for every header combination
# Kubecord sends. Runs headless Chrome in its own network namespace (pasta,
# no root), sends ~150 requests to a path on discord.com that doesn't exist
# (each a 404, no account involved) and reads the order off the decrypted
# wire traffic. Run it when Chrome's major version changes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

version=$(curl -fsS 'https://versionhistory.googleapis.com/v1/chrome/platforms/linux/channels/stable/versions?pageSize=1' |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["versions"][0]["version"])')
url="https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_${version}-1_amd64.deb"
hash=$(nix store prefetch-file --json "$url" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["hash"])')
chrome=$(nix build --impure --no-link --print-out-paths -f "$here/chrome.nix" \
    --argstr version "$version" --argstr hash "$hash")/bin/google-chrome-stable
echo "Chrome $version"

nix shell nixpkgs#passt nixpkgs#util-linux nixpkgs#wireshark-cli -c bash -c '
    set -euo pipefail
    SSLKEYLOGFILE="$1/order.keys" pasta --config-net --quiet --pcap "$1/order.pcap" -- \
        unshare --user --map-user="$(id -u)" --map-group="$(id -g)" \
        python3 -I "$2/chrome_order_probe.py" "$3" "$1/profile" "$1/cases.json"
    python3 -I "$2/wirecheck.py" extract "$1/order.pcap" --keys "$1/order.keys" -o "$1/order.jsonl"
' _ "$work" "$here" "$chrome"
python3 -I "$here/chrome_order_emit.py" "$work/order.jsonl" "$version" "$repo/crates/kc-http/src/chrome_order.rs"
