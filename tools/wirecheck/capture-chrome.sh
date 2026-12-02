#!/usr/bin/env bash
# Runs stock Google Chrome (current Linux stable, built from Google's .deb)
# in its own network namespace (pasta, no root) and records everything it
# sends: captures/chrome-NAME.pcap plus the TLS keys that decrypt it
# (captures/chrome-NAME.keys). Export the HAR from DevTools as usual; the
# pcap adds what a HAR can't show (TLS handshake, HTTP/2 settings, frame
# priorities, header encoding, exact header order).
#
#   tools/wirecheck/capture-chrome.sh 02-startup-warm
#
# The browser profile lives in captures/.chrome-profile and is kept between
# runs, so the first run is a cold start and later runs are warm. Delete it
# for another cold start.
#
# Why not the Flathub Chrome: its sandbox starts the network process through
# the Flatpak portal, outside the captured namespace.
#
# Keys and pcaps decrypt to your session token. Never share them.
set -euo pipefail
name=${1:?usage: capture-chrome.sh NAME}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
out="$repo/captures"
mkdir -p "$out/.chrome-profile"

version=$(curl -fsS 'https://versionhistory.googleapis.com/v1/chrome/platforms/linux/channels/stable/versions?pageSize=1' |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["versions"][0]["version"])')
url="https://dl.google.com/linux/chrome/deb/pool/main/g/google-chrome-stable/google-chrome-stable_${version}-1_amd64.deb"
hash=$(nix store prefetch-file --json "$url" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["hash"])')
chrome=$(nix build --impure --no-link --print-out-paths -f "$here/chrome.nix" \
    --argstr version "$version" --argstr hash "$hash")/bin/google-chrome-stable
echo "$("$chrome" --version) (current Linux stable)"

tools=$(nix build --no-link --print-out-paths nixpkgs#passt nixpkgs#util-linux | tr '\n' ' ')
pasta=$(for p in $tools; do [[ -x $p/bin/pasta ]] && echo "$p/bin/pasta"; done)
unshare=$(for p in $tools; do [[ -x $p/bin/unshare ]] && echo "$p/bin/unshare"; done)

echo "Capturing to $out/chrome-$name.pcap; close Chrome to stop."
rm -f "$out/chrome-$name.keys"
# pasta runs its command as root in a new user namespace; Chrome refuses to
# run as root with its sandbox on, so map back to your own user first.
SSLKEYLOGFILE="$out/chrome-$name.keys" "$pasta" --config-net --quiet \
    --pcap "$out/chrome-$name.pcap" -- \
    "$unshare" --user --map-user="$(id -u)" --map-group="$(id -g)" \
    "$chrome" \
        --user-data-dir="$out/.chrome-profile" \
        --no-first-run --no-default-browser-check \
        --auto-open-devtools-for-tabs \
        about:blank
