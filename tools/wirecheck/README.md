# wirecheck

Checks Kubecord's traffic against Chrome on discord.com, from the TLS
handshake up to each request body and gateway message.

## What it compares

| Layer | Source |
| --- | --- |
| TLS ClientHello (JA4 without GREASE, groups, key shares, cert compression, session resumption) | pcaps |
| HTTP/2 connection (SETTINGS, WINDOW_UPDATE, PRIORITY frames, pseudo-header order) | pcaps |
| Per request: header names, order, values, HPACK indexing, HTTP/2 priority | pcaps (HAR for header names and values) |
| Per request: query parameters, JSON and multipart body keys, key order, types, static values | HAR or pcap |
| Gateway: handshake, ops sent, identify and every other payload, heartbeat timing, opening sequence | HAR or pcap |
| HTTP/3 use, and Kubecord connections not made by its own HTTP stack (GStreamer, WebKitGTK) | pcaps |
| Which of Kubecord's routes have no reference capture yet | source + any reference |

Header values that differ only because the reference is Chrome on Linux
(user agent platform, `sec-ch-ua-platform`, `os` in super properties) or a
Chrome version behind are normalised away.

## Capturing

Follow `captures/CHECKLIST.md`. In short, for each scenario:

    tools/wirecheck/capture-chrome.sh   04-messaging   # then export captures/04-messaging.har
    tools/wirecheck/capture-kubecord.sh 04-messaging

Both scripts run the program in its own network namespace with
[pasta](https://passt.top) (no root) and save a pcap plus the TLS keys that
decrypt it. Kubecord writes keys only when `KUBECORD_KEYLOG` is set
(`kc-http/src/browser.rs`).

## Reports

    nix shell nixpkgs#wireshark-cli -c python3 -I tools/wirecheck/wirecheck.py run

writes `captures/reports/NN-name.md` for each scenario captured on both
sides, and `captures/reports/coverage.md`. `extract`, `compare` and
`coverage` run the steps one at a time (`--help`).

Everything in `captures/` decrypts to a session token. It is gitignored;
never share it.
