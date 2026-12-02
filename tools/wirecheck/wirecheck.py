#!/usr/bin/env python3
"""Compare what Kubecord sends Discord with what Chrome on discord.com sends.

Inputs are turned into one event format (JSON lines) first:

  extract  captures/04-messaging.har            -> HTTP requests, gateway
                                                   messages (Chrome's HAR)
  extract  captures/kc-04.pcap --keys kc-04.keys -> the same, plus TLS
                                                   ClientHellos and HTTP/2
                                                   connection settings,
                                                   decrypted from a packet
                                                   capture (needs tshark)

then compared:

  compare  --ref chrome.jsonl... --ours kubecord.jsonl... -o report.md
  coverage --ref chrome.jsonl... [--src crates]  -o coverage.md
  run      [captures]   all of the above for every capture in the folder:
                        NN-name.har + chrome-NN-name.pcap vs kc-NN-name.pcap,
                        reports in captures/reports/

`coverage` lists every Discord route in Kubecord's source and whether a
reference capture has it, so what has not been checked yet is visible.

Standard library only. Run it with `python3 -I`; captures are untrusted
input and nothing here executes them.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import datetime as dt
import json
import os
import re
import shutil
import subprocess
import sys
import zlib
from collections import Counter, OrderedDict, defaultdict
from urllib.parse import parse_qsl, urlsplit

# --------------------------------------------------------------------------
# Normalising paths, headers and bodies
# --------------------------------------------------------------------------

SNOWFLAKE = re.compile(r"^\d{15,21}$")
UUID = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$", re.I)
HASH = re.compile(r"^(a_)?[0-9a-f]{32}(\.\w+)?$")
API_PREFIX = re.compile(r"^/api(/v\d+)?")


def host_class(host: str) -> str:
    host = (host or "").lower().split(":")[0]
    host = re.sub(r"^images-ext-\d+", "images-ext-N", host)
    host = re.sub(r"^[a-z0-9-]+\.discord\.media$", "VOICE.discord.media", host)
    host = re.sub(r"^\d+\.discordsays\.com$", "APP.discordsays.com", host)
    return host


def template(path: str) -> str:
    """`/api/v9/channels/123.../messages?limit=50` -> `/channels/{id}/messages`."""
    path = urlsplit(path).path if "://" in path else path.split("?")[0]
    path = API_PREFIX.sub("", path) or "/"
    path = path.replace("%40", "@")
    m = re.match(r"^/assets/.*?(\.\w+)$", path)
    if m:
        return "/assets/{bundle}" + m.group(1)
    parts = path.split("/")
    out = []
    for i, seg in enumerate(parts):
        prev = parts[i - 1] if i else ""
        if SNOWFLAKE.match(seg):
            out.append("{id}")
        elif UUID.match(seg):
            out.append("{uuid}")
        elif HASH.match(seg):
            out.append("{hash}" + (HASH.match(seg).group(2) or ""))
        elif prev in ("invites", "invite") and seg:
            out.append("{code}")
        elif prev == "activities" and re.match(r"^(gc|pc|dc)-", seg):
            out.append("{instance_location}")
        elif prev == "streams" and seg:
            out.append("{stream_key}")
        elif prev == "answers" and seg.isdigit():
            out.append("{answer_id}")
        elif prev == "reactions" and seg not in ("", "@me"):
            out.append("{emoji}")
        elif prev == "attachments" and i >= 3 and out[-1] == "{id}":
            out.append("{file}")
        elif i >= 2 and out[-1] == "{id}" and out[-2] == "{id}" and "." in seg:
            out.append("{file}")
        else:
            out.append(seg)
    return "/".join(out) or "/"


# Headers whose value is per-session or per-request: compared by presence
# (and by shape where it has one), not by value.
DYNAMIC_HEADERS = {
    "authorization", "content-length", "sec-websocket-key", "x-fingerprint",
    "if-none-match", "if-modified-since", "x-captcha-key", "x-captcha-rqtoken",
    "x-captcha-session-id", "x-installation-id", "x-discord-timezone",
    ":path", ":authority", "host", "referer", "x-debug-options",
}
BASE64_JSON_HEADERS = {"x-super-properties", "x-context-properties"}

# Chrome on Linux vs the Windows identity Kubecord claims: rewrite the
# reference's platform strings so only real differences show.
PLATFORM_REWRITES = [
    ("X11; Linux x86_64", "Windows NT 10.0; Win64; x64"),
    ('"Linux"', '"Windows"'),
]


def platform_normalise(value: str) -> str:
    for a, b in PLATFORM_REWRITES:
        value = value.replace(a, b)
    return value


def version_normalise(value: str) -> str:
    value = re.sub(r"Chrome/\d+(\.\d+){3}", "Chrome/N", value)
    if '";v="' in value:
        brands = [b.strip() for b in value.split(",")]
        brands = [re.sub(r'v="[\d.]+"', 'v="N"', b) for b in brands if "Brand" not in b]
        value = ", ".join(sorted(brands)) + " (+GREASE)"
    return value


def decode_b64_json(value: str):
    try:
        return json.loads(base64.b64decode(value + "=" * (-len(value) % 4)))
    except (binascii.Error, ValueError):
        return None


def shape(value, depth=0):
    """A value's structure: key order and types, not contents."""
    if depth > 12:
        return "…"
    if isinstance(value, dict):
        return OrderedDict((k, shape(v, depth + 1)) for k, v in value.items())
    if isinstance(value, list):
        return [shape(value[0], depth + 1)] if value else []
    if value is None:
        return "null"
    return type(value).__name__


def parse_multipart(content_type: str, body: bytes):
    m = re.search(r'boundary="?([^";]+)"?', content_type or "")
    if not m:
        return None
    boundary = ("--" + m.group(1)).encode()
    parts = []
    for chunk in body.split(boundary)[1:]:
        if chunk.startswith(b"--"):
            break
        head, _, payload = chunk.partition(b"\r\n\r\n")
        headers = {}
        for line in head.decode("utf-8", "replace").strip().split("\r\n"):
            if ":" in line:
                k, v = line.split(":", 1)
                headers[k.strip().lower()] = v.strip()
        disp = headers.get("content-disposition", "")
        name = re.search(r'\bname="([^"]*)"', disp)
        filename = re.search(r'filename="([^"]*)"', disp)
        part = {"name": name.group(1) if name else None,
                "filename": bool(filename), "content_type": headers.get("content-type"),
                "header_order": list(headers)}
        if not filename and part["name"] == "payload_json":
            try:
                part["json"] = json.loads(payload.rstrip(b"\r\n"))
            except ValueError:
                pass
        parts.append(part)
    return parts


def parse_body(content_type: str | None, raw: bytes | None):
    """(kind, value) for a request body."""
    if not raw:
        return None, None
    ct = (content_type or "").lower()
    if "multipart/form-data" in ct:
        return "multipart", parse_multipart(content_type, raw)
    text = raw.decode("utf-8", "replace")
    if "json" in ct or text[:1] in "{[":
        try:
            return "json", json.loads(text)
        except ValueError:
            pass
    if "x-www-form-urlencoded" in ct:
        return "form", parse_qsl(text, keep_blank_values=True)
    return "text", text[:2000]


def header_list(pairs):
    return [[n.lower(), v] for n, v in pairs]


def get_header(headers, name):
    for n, v in headers:
        if n == name:
            return v
    return None


def http_event(src, t, proto, method, url, headers, body_ct, body_raw, status=None,
               resource_type=None, conn=None):
    parts = urlsplit(url)
    kind, body = parse_body(body_ct, body_raw)
    return {
        "src": src, "kind": "http", "t": t, "proto": proto, "conn": conn,
        "method": method, "host": host_class(parts.hostname or ""),
        "path": parts.path + (("?" + parts.query) if parts.query else ""),
        "template": template(parts.path),
        "query": parse_qsl(parts.query, keep_blank_values=True),
        "headers": headers, "body_kind": kind, "body": body,
        "status": status, "resource_type": resource_type,
    }


# --------------------------------------------------------------------------
# Gateway frames
# --------------------------------------------------------------------------

ZLIB_SUFFIX = b"\x00\x00\xff\xff"


class Inflater:
    """One decompressor per connection, as `zlib-stream` and `zstd-stream`
    run one stream for the whole connection."""

    def __init__(self, url: str):
        self.mode = "zstd" if "zstd-stream" in url else "zlib" if "zlib-stream" in url else None
        self.buf = b""
        self.error = None
        if self.mode == "zlib":
            self.d = zlib.decompressobj()
        elif self.mode == "zstd":
            try:
                from compression import zstd  # Python 3.14+
                self.d = zstd.ZstdDecompressor()
            except ImportError:
                self.d = None
                self.error = "zstd-stream needs Python 3.14+ to decode"

    def feed(self, data: bytes):
        if self.mode is None:
            return data
        if self.d is None:
            return None
        if self.mode == "zlib":
            self.buf += data
            if not self.buf.endswith(ZLIB_SUFFIX):
                return None
            data, self.buf = self.buf, b""
            return self.d.decompress(data)
        return self.d.decompress(data)


def gateway_message(src, t, url, direction, payload, conn=None):
    try:
        msg = json.loads(payload)
    except ValueError:
        return {"src": src, "kind": "ws_" + direction, "t": t, "url_host": host_class(urlsplit(url).hostname),
                "conn": conn, "undecoded": len(payload)}
    ev = {"src": src, "kind": "ws_" + direction, "t": t, "conn": conn,
          "url_host": host_class(urlsplit(url).hostname),
          "op": msg.get("op"), "name": msg.get("t"), "s": msg.get("s")}
    data = msg.get("d")
    # Everything sent is kept. Of what is received, dispatches keep only
    # their key shape (READY is megabytes); the rest is kept whole.
    if direction == "send" or msg.get("op") != 0:
        ev["d"] = data
    else:
        ev["d_shape"] = shape(data) if isinstance(data, dict) else None
    return ev


# --------------------------------------------------------------------------
# HAR
# --------------------------------------------------------------------------

def har_time(value: str) -> float:
    return dt.datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp()


def extract_har(path: str):
    with open(path, encoding="utf-8") as f:
        har = json.load(f)
    events = []
    for i, entry in enumerate(har["log"]["entries"]):
        req, resp = entry["request"], entry.get("response", {})
        url = req["url"]
        t = har_time(entry["startedDateTime"])
        headers = header_list((h["name"], h["value"]) for h in req.get("headers", []))
        rtype = entry.get("_resourceType")
        if rtype == "websocket" or url.startswith("ws"):
            events.append({"src": "har", "kind": "ws_open", "t": t, "conn": f"har{i}",
                           "url": url, "url_host": host_class(urlsplit(url).hostname),
                           "query": parse_qsl(urlsplit(url).query), "headers": headers,
                           "status": resp.get("status")})
            inflate = Inflater(url)
            for m in entry.get("_webSocketMessages", []):
                direction = "send" if m["type"] == "send" else "recv"
                data = m["data"]
                raw = base64.b64decode(data) if m.get("opcode") == 2 else data.encode()
                if direction == "recv" and m.get("opcode") == 2:
                    raw = inflate.feed(raw)
                    if raw is None:
                        continue
                events.append(gateway_message("har", m["time"], url, direction, raw, f"har{i}"))
            if inflate.error:
                events.append({"src": "har", "kind": "note", "t": t, "text": inflate.error})
            continue
        post = req.get("postData") or {}
        body = post.get("text")
        raw = None
        if body is not None:
            raw = body.encode("utf-8", "surrogateescape")
        elif post.get("params"):
            raw = json.dumps({p["name"]: p.get("value") for p in post["params"]}).encode()
        proto = (resp.get("httpVersion") or req.get("httpVersion") or "").lower()
        events.append(http_event("har", t, proto, req["method"], url, headers,
                                 post.get("mimeType") or get_header(headers, "content-type"),
                                 raw, resp.get("status"), rtype, f"har{i}"))
    return events


# --------------------------------------------------------------------------
# pcap (decrypted with a TLS key log)
# --------------------------------------------------------------------------

def tshark(args):
    exe = shutil.which("tshark")
    if not exe:
        sys.exit("tshark not found: run inside `nix shell nixpkgs#wireshark-cli`")
    return subprocess.run([exe, *args], check=True, capture_output=True).stdout


CH_FIELDS = [
    "frame.time_epoch", "tcp.stream", "udp.stream", "tls.handshake.extensions_server_name",
    "tls.handshake.ja4", "tls.handshake.ja4_r", "tls.handshake.extensions_alpn_str",
    "tls.handshake.extensions_supported_group", "tls.handshake.extensions_key_share_group",
    "tls.handshake.extension.type", "tls.handshake.version",
    "tls.compress_certificate.algorithm",
]


def walk_dicts(node, key):
    """Every dict under `node` that has `key`."""
    if isinstance(node, dict):
        if key in node:
            yield node
        for v in node.values():
            yield from walk_dicts(v, key)
    elif isinstance(node, list):
        for v in node:
            yield from walk_dicts(v, key)


def as_list(value):
    if value is None:
        return []
    return value if isinstance(value, list) else [value]


def epoch(value) -> float:
    """tshark's frame time: seconds, or (JSON output, 4.6+) an ISO date."""
    try:
        return float(value)
    except ValueError:
        return har_time(value[:26].rstrip("Z") + "+00:00" if "." in value else value)


def hexbytes(value: str) -> bytes:
    return bytes.fromhex(value.replace(":", ""))


def is_grease(value: int) -> bool:
    return (value & 0x0F0F) == 0x0A0A and (value >> 8) == (value & 0xFF)


def extract_pcap(path: str, keys: str):
    common = ["-r", path, "-o", f"tls.keylog_file:{keys}"]
    events = []

    # ClientHellos: what every connection looked like before encryption.
    out = tshark(common + ["-Y", "tls.handshake.type==1", "-T", "fields", "-E", "occurrence=a",
                           "-E", "aggregator=|", *sum((["-e", f] for f in CH_FIELDS), [])])
    hellos = {}
    for line in out.decode().splitlines():
        cols = dict(zip(CH_FIELDS, line.split("\t")))
        stream = cols["tcp.stream"]
        if not stream:
            # QUIC (HTTP/3): its requests aren't decoded here, but which
            # hosts Chrome reached over it is itself worth comparing.
            events.append({"src": "pcap", "kind": "quic_hello", "t": epoch(cols["frame.time_epoch"]),
                           "conn": "udp" + cols["udp.stream"],
                           "sni": cols["tls.handshake.extensions_server_name"],
                           "host": host_class(cols["tls.handshake.extensions_server_name"]),
                           "ja4": cols["tls.handshake.ja4"]})
            continue
        exts = [int(x, 0) if x.startswith("0x") else int(x) for x in cols["tls.handshake.extension.type"].split("|") if x]
        groups = [int(x, 16) for x in cols["tls.handshake.extensions_supported_group"].split("|") if x]
        hellos[stream] = {
            "src": "pcap", "kind": "tls_hello", "t": epoch(cols["frame.time_epoch"]), "conn": stream,
            "sni": cols["tls.handshake.extensions_server_name"],
            "host": host_class(cols["tls.handshake.extensions_server_name"]),
            "ja4": cols["tls.handshake.ja4"], "ja4_r": cols["tls.handshake.ja4_r"],
            "alpn": cols["tls.handshake.extensions_alpn_str"].split("|"),
            "groups": ["GREASE" if is_grease(g) else g for g in groups],
            "key_shares": ["GREASE" if is_grease(int(g)) else int(g)
                           for g in cols["tls.handshake.extensions_key_share_group"].split("|") if g],
            "extensions_sorted": sorted(e for e in exts if not is_grease(e)),
            "cert_compression": cols["tls.compress_certificate.algorithm"].split("|"),
            "decrypted": False,
        }
        _r = cols["tls.handshake.ja4_r"].split("_")
        if len(_r) == 4:
            sigs = [x for x in _r[3].split(",") if x and not is_grease(int(x, 16))]
            hellos[stream]["ja4_stable"] = "_".join(_r[:3] + [",".join(sigs)]).replace(",0029", "")
            hellos[stream]["resumed"] = "0029" in _r[2].split(",")

    # HTTP/2, through tshark's dissector (HPACK included).
    raw = tshark(common + ["-Y", "http2", "-T", "json", "--no-duplicate-keys", "-J", "frame tcp http2"])
    packets = json.loads(raw or b"[]")
    streams = {}  # (tcp stream, h2 stream) -> request being built
    conns = {}
    for pkt in packets:
        layers = pkt["_source"]["layers"]
        t = epoch(layers["frame"]["frame.time_epoch"])
        tcp = layers.get("tcp", {})
        conn = tcp.get("tcp.stream")
        from_client = tcp.get("tcp.dstport") == "443"
        if conn in hellos:
            hellos[conn]["decrypted"] = True
        c = conns.setdefault(conn, {"src": "pcap", "kind": "h2_conn", "conn": conn, "t": t,
                                    "settings": None, "window_update": None,
                                    "priority_frames": 0, "first_headers": None})
        for frame in walk_dicts(layers.get("http2"), "http2.type"):
            ftype = int(frame["http2.type"])
            sid = frame.get("http2.streamid")
            if from_client and ftype == 4 and c["settings"] is None and frame.get("http2.flags") == "0x00":
                c["settings"] = []
                for s in as_list(frame.get("http2.settings")):
                    sid_ = s.get("http2.settings.id")
                    val = next((v for k, v in s.items() if k != "http2.settings.id"), None)
                    c["settings"].append([int(sid_), int(val) if str(val).isdigit() else val])
            elif from_client and ftype == 8 and sid == "0" and c["window_update"] is None:
                c["window_update"] = int(frame.get("http2.window_update.window_size_increment", 0))
            elif from_client and ftype == 2:
                c["priority_frames"] += 1
            elif ftype == 1:
                hdrs = [[h.get("http2.header.name"), h.get("http2.header.value", "")]
                        for h in as_list(frame.get("http2.header"))]
                reprs = [h.get("http2.header.repr") for h in as_list(frame.get("http2.header"))]
                key = (conn, sid)
                if from_client:
                    flags = frame.get("http2.flags_tree", {})
                    if c["first_headers"] is None:
                        c["first_headers"] = {
                            "pseudo_order": [n for n, _ in hdrs if n.startswith(":")],
                            "priority": flags.get("http2.flags.priority") == "1",
                            "weight": frame.get("http2.headers.weight"),
                            "exclusive": frame.get("http2.headers.exclusive"),
                            "depends_on": frame.get("http2.headers.dependency"),
                        }
                    streams[key] = {"t": t, "headers": hdrs, "reprs": reprs, "data": b"", "status": None,
                                    "priority": [frame.get("http2.headers.weight"),
                                                 frame.get("http2.headers.exclusive"),
                                                 frame.get("http2.headers.dependency")]
                                    if flags.get("http2.flags.priority") == "1" else None}
                elif key in streams:
                    streams[key]["status"] = next((v for n, v in hdrs if n == ":status"), None)
            elif ftype == 0 and from_client and (conn, sid) in streams and "http2.data.data" in frame:
                streams[(conn, sid)]["data"] += hexbytes(frame["http2.data.data"])
    for (conn, sid), s in streams.items():
        h = dict(s["headers"])
        url = f"https://{h.get(':authority', '')}{h.get(':path', '')}"
        ev = http_event("pcap", s["t"], "h2", h.get(":method"), url, s["headers"],
                        h.get("content-type"), s["data"],
                        int(s["status"]) if s["status"] else None, None, conn)
        ev["hpack_reprs"] = s["reprs"]
        ev["h2_priority"] = s["priority"]
        events.append(ev)
    events.extend(c for c in conns.values() if c["settings"] is not None)

    # Everything else decrypted (HTTP/1.1: WebSockets, anything without
    # h2) is parsed from the TLS byte stream.
    h2_conns = set(conns)
    others = [s for s in hellos if s not in h2_conns]
    for i in range(0, len(others), 50):
        batch = others[i:i + 50]
        out = tshark(common + ["-q", *sum((["-z", f"follow,tls,yaml,{s}"] for s in batch), [])])
        for stream, chunks in zip(batch, split_follow_yaml(out.decode())):
            if chunks:
                hellos[stream]["decrypted"] = True
                events.extend(parse_http1_stream(stream, chunks))
    events.extend(hellos.values())
    return events


def split_follow_yaml(text: str):
    """Each `follow,tls,yaml` block as [(peer, timestamp, bytes)], in order."""
    blocks = []
    for block in text.split("peers:")[1:]:
        chunks = []
        cur = None
        b64 = []
        for line in block.splitlines():
            s = line.strip()
            if s.startswith("- packet:"):
                if cur:
                    chunks.append((cur[0], cur[1], base64.b64decode("".join(b64))))
                cur, b64 = [None, None], []
            elif cur is not None and s.startswith("peer:"):
                cur[0] = int(s.split(":")[1])
            elif cur is not None and s.startswith("timestamp:"):
                cur[1] = float(s.split(":")[1])
            elif cur is not None and s.startswith("data:"):
                continue
            elif cur is not None and re.fullmatch(r"[A-Za-z0-9+/=]+", s or "-"):
                b64.append(s)
        if cur:
            chunks.append((cur[0], cur[1], base64.b64decode("".join(b64))))
        blocks.append(chunks)
    return blocks


def parse_http1_stream(conn, chunks):
    """HTTP/1.1 requests, and a WebSocket's messages after an upgrade."""
    client_peer = next((p for p, _, d in chunks if re.match(rb"^[A-Z]+ \S+ HTTP/1", d)), None)
    if client_peer is None:
        return []
    events = []
    up = b"".join(d for p, _, d in chunks if p == client_peer)
    down_chunks = [(t, d) for p, t, d in chunks if p != client_peer]
    up_chunks = [(t, d) for p, t, d in chunks if p == client_peer]
    head, _, rest = up.partition(b"\r\n\r\n")
    lines = head.decode("latin-1").split("\r\n")
    method, target, _ = lines[0].split(" ", 2)
    headers = [[k.strip().lower(), v.strip()] for k, v in (l.split(":", 1) for l in lines[1:] if ":" in l)]
    host = get_header(headers, "host") or ""
    t0 = up_chunks[0][0]
    if (get_header(headers, "upgrade") or "").lower() == "websocket":
        url = f"wss://{host}{target}"
        down = b"".join(d for _, d in down_chunks)
        resp_head, _, _ = down.partition(b"\r\n\r\n")
        status = int(resp_head.split(b" ", 2)[1]) if resp_head else None
        events.append({"src": "pcap", "kind": "ws_open", "t": t0, "conn": conn, "url": url,
                       "url_host": host_class(host), "query": parse_qsl(urlsplit(url).query),
                       "headers": headers, "status": status,
                       "header_case": [l.split(":", 1)[0] for l in lines[1:] if ":" in l]})
        events.extend(ws_messages(conn, url, "send", up_chunks, len(head) + 4))
        events.extend(ws_messages(conn, url, "recv", down_chunks, len(resp_head) + 4))
        return events
    # Plain HTTP/1.1 (one request per connection is enough to compare).
    length = int(get_header(headers, "content-length") or 0)
    events.append(http_event("pcap", t0, "http/1.1", method, f"https://{host}{target}", headers,
                             get_header(headers, "content-type"), rest[:length] if length else None,
                             None, None, conn))
    return events


def ws_messages(conn, url, direction, chunks, skip):
    """Frames from one direction of a WebSocket, each stamped with the time
    of the chunk its first byte arrived in."""
    data, times, pos = b"", [], 0
    for t, d in chunks:
        times.append((pos, t))
        data += d
        pos += len(d)
    def time_at(offset):
        best = times[0][1] if times else None
        for p, t in times:
            if p <= offset:
                best = t
        return best
    i, events, inflate, frag = skip, [], Inflater(url), b""
    while i + 2 <= len(data):
        start = i
        b0, b1 = data[i], data[i + 1]
        opcode, masked, n = b0 & 0x0F, b1 & 0x80, b1 & 0x7F
        i += 2
        if n == 126:
            n = int.from_bytes(data[i:i + 2], "big"); i += 2
        elif n == 127:
            n = int.from_bytes(data[i:i + 8], "big"); i += 8
        mask = data[i:i + 4] if masked else None
        if masked:
            i += 4
        payload = data[i:i + n]
        if len(payload) < n:
            break
        i += n
        if mask:
            payload = bytes(b ^ mask[j % 4] for j, b in enumerate(payload))
        if opcode == 8:
            code = int.from_bytes(payload[:2], "big") if len(payload) >= 2 else None
            events.append({"src": "pcap", "kind": f"ws_{direction}_close", "t": time_at(start),
                           "conn": conn, "code": code})
            continue
        if opcode in (9, 10):
            continue
        frag += payload
        if not b0 & 0x80:
            continue
        message, frag = frag, b""
        if direction == "recv" and (opcode == 2 or (opcode == 0 and inflate.mode)):
            message = inflate.feed(message)
            if message is None:
                continue
        events.append(gateway_message("pcap", time_at(start), url, direction, message, conn))
    return events


# --------------------------------------------------------------------------
# Comparing
# --------------------------------------------------------------------------

def load(paths):
    events = []
    for p in paths:
        with open(p, encoding="utf-8") as f:
            for line in f:
                if line.strip():
                    ev = json.loads(line)
                    ev["file"] = os.path.basename(p)
                    if ev["kind"] == "http":
                        ev["template"] = template(ev["path"])
                    events.append(ev)
    return events


def is_discord(host: str) -> bool:
    return any(host.endswith(d) for d in ("discord.com", "discord.gg", "discordapp.com",
                                          "discordapp.net", "discord.media", "discordsays.com",
                                          "discordcdn.com"))


def endpoint_key(ev):
    return (ev["host"], ev["method"], ev["template"])


def compare_header_values(name, ref, ours):
    if name in BASE64_JSON_HEADERS:
        a, b = decode_b64_json(ref), decode_b64_json(ours)
        if a is None or b is None:
            return None if (a is None) == (b is None) else "one side is not base64 JSON"
        return diff_json(platform_json(a), b, f"{name}")
    if name in DYNAMIC_HEADERS:
        return None
    if name == "cookie":
        ra = [c.split("=")[0].strip() for c in ref.split(";")]
        oa = [c.split("=")[0].strip() for c in ours.split(";")]
        return None if ra == oa else f"cookie names: chrome {ra} vs kubecord {oa}"
    ref = platform_normalise(ref)
    if name in ("user-agent", "sec-ch-ua", "sec-ch-ua-full-version-list"):
        # The reference may be a Chrome version behind (Linux stable lags
        # Windows); the GREASE brand follows the version too.
        ref, ours = version_normalise(ref), version_normalise(ours)
    if ref != ours:
        return f"`{ref}` vs `{ours}`"
    return None


VOLATILE_JSON = {"client_launch_id", "client_heartbeat_session_id", "client_build_number",
                 "browser_version", "browser_user_agent", "nonce", "token", "session_id",
                 "launch_signature", "client_app_state", "system_locale", "os_version",
                 "location_message_id", "location_channel_id", "location_guild_id"}


def platform_json(value):
    if isinstance(value, dict):
        out = {}
        for k, v in value.items():
            if k == "os" and v == "Linux":
                v = "Windows"
            out[k] = platform_json(v)
        return out
    if isinstance(value, list):
        return [platform_json(v) for v in value]
    if isinstance(value, str):
        return platform_normalise(value)
    return value


def diff_json(ref, ours, path="body", out=None, values=True):
    """Differences in keys, key order, types and (for small static values)
    values between two JSON values."""
    out = [] if out is None else out
    if isinstance(ref, dict) and isinstance(ours, dict):
        rk, ok = list(ref), list(ours)
        missing = [k for k in rk if k not in ours]
        extra = [k for k in ok if k not in ref]
        if missing:
            out.append(f"`{path}`: kubecord lacks {missing}")
        if extra:
            out.append(f"`{path}`: kubecord adds {extra}")
        common_r = [k for k in rk if k in ours]
        common_o = [k for k in ok if k in ref]
        if common_r != common_o:
            out.append(f"`{path}`: key order chrome {common_r} vs kubecord {common_o}")
        for k in common_r:
            diff_json(ref[k], ours[k], f"{path}.{k}", out, values and k not in VOLATILE_JSON)
    elif isinstance(ref, list) and isinstance(ours, list):
        if ref and ours:
            diff_json(ref[0], ours[0], f"{path}[0]", out, values)
        elif bool(ref) != bool(ours):
            out.append(f"`{path}`: chrome {'non-empty' if ref else 'empty'} list, kubecord {'non-empty' if ours else 'empty'}")
    elif type(ref) is not type(ours) and not (isinstance(ref, (int, float)) and isinstance(ours, (int, float))
                                               and not isinstance(ref, bool) and not isinstance(ours, bool)):
        out.append(f"`{path}`: chrome {type(ref).__name__} `{short(ref)}` vs kubecord {type(ours).__name__} `{short(ours)}`")
    elif values and isinstance(ref, (bool, type(None))) and ref != ours:
        out.append(f"`{path}`: chrome `{short(ref)}` vs kubecord `{short(ours)}`")
    elif values and isinstance(ref, (int, str)) and ref != ours and is_static(path, ref):
        out.append(f"`{path}`: chrome `{short(ref)}` vs kubecord `{short(ours)}` (check: may be per-message)")
    return out


def is_static(path, value):
    if isinstance(value, str):
        return len(value) <= 24 and not SNOWFLAKE.match(value) and not UUID.match(value) \
            and not path.endswith((".content", ".name", ".query", ".value", ".bio", ".text", ".filename"))
    return isinstance(value, int) and abs(value) < 100_000


def short(value, n=80):
    s = json.dumps(value) if not isinstance(value, str) else value
    return s if len(s) <= n else s[:n] + "…"


def compare_requests(ref_evs, our_evs):
    """Differences between the first request of an endpoint on each side,
    and between the other samples of the same side when they disagree."""
    r, o = ref_evs[0], our_evs[0]
    issues = []
    same_wire = r["src"] == o["src"] == "pcap"
    def names(ev, pseudo):
        return [n for n, _ in ev["headers"] if pseudo or not n.startswith(":")]
    rn, on = names(r, same_wire), names(o, same_wire)
    missing = [n for n in rn if n not in on]
    extra = [n for n in on if n not in rn]
    if missing:
        issues.append(f"headers kubecord lacks: {missing}")
    if extra:
        issues.append(f"headers kubecord adds: {extra}")
    cr, co = [n for n in rn if n in on], [n for n in on if n in rn]
    if cr != co:
        issues.append(f"header order differs:\n    chrome:   {cr}\n    kubecord: {co}")
    rh, oh = dict(r["headers"]), dict(o["headers"])
    for n in cr:
        d = compare_header_values(n, rh[n], oh[n])
        if isinstance(d, list):
            issues.extend(f"header {x}" for x in d)
        elif d:
            issues.append(f"header `{n}`: {d}")
    if same_wire and r.get("hpack_reprs") and o.get("hpack_reprs"):
        rr = dict(zip(rn, r["hpack_reprs"]))
        orr = dict(zip(on, o["hpack_reprs"]))
        diffs = [n for n in cr if rr.get(n) and orr.get(n) and
                 rr[n].split(" - ")[0] != orr[n].split(" - ")[0]]
        if diffs:
            issues.append("HPACK indexing differs for " + ", ".join(
                f"`{n}` ({rr[n]} vs {orr[n]})" for n in diffs))
    if same_wire and r.get("h2_priority") != o.get("h2_priority"):
        issues.append(f"HTTP/2 priority [weight, exclusive, depends on]: chrome {r.get('h2_priority')} "
                      f"vs kubecord {o.get('h2_priority')}")
    rq, oq = [k for k, _ in r["query"]], [k for k, _ in o["query"]]
    if rq != oq:
        issues.append(f"query params: chrome {rq} vs kubecord {oq}")
    else:
        for (k, a), (_, b) in zip(r["query"], o["query"]):
            if a != b and not SNOWFLAKE.match(a) and is_static(k, a):
                issues.append(f"query `{k}`: chrome `{a}` vs kubecord `{b}` (check)")
    if r["body_kind"] != o["body_kind"]:
        issues.append(f"body kind: chrome {r['body_kind']} vs kubecord {o['body_kind']}")
    elif r["body_kind"] == "json":
        issues.extend(diff_json(r["body"], o["body"]))
    elif r["body_kind"] == "multipart":
        rp = [(p["name"], p["filename"], p["content_type"]) for p in r["body"] or []]
        op = [(p["name"], p["filename"], p["content_type"]) for p in o["body"] or []]
        if [x[0] for x in rp] != [x[0] for x in op]:
            issues.append(f"multipart parts: chrome {rp} vs kubecord {op}")
        for a, b in zip(r["body"] or [], o["body"] or []):
            if a.get("json") is not None and b.get("json") is not None:
                issues.extend(diff_json(a["json"], b["json"], f"multipart.{a['name']}"))
            if a["header_order"] != b["header_order"]:
                issues.append(f"multipart `{a['name']}` part headers: chrome {a['header_order']} vs kubecord {b['header_order']}")
    if r["proto"] and o["proto"] and normalise_proto(r["proto"]) != normalise_proto(o["proto"]):
        issues.append(f"protocol: chrome {r['proto']} vs kubecord {o['proto']}")
    return issues


def normalise_proto(p):
    p = p.lower()
    return {"http/2.0": "h2", "h2": "h2", "h3": "h3", "http/3": "h3"}.get(p, p)


def compare_gateway(ref, ours, lines):
    def by(evs, kind):
        return [e for e in evs if e["kind"] == kind]
    for side_name, evs in (("chrome", ref), ("kubecord", ours)):
        for e in evs:
            if e["kind"] == "note":
                lines.append(f"- note ({side_name}): {e['text']}")
    ro = [e for e in by(ref, "ws_open") if e["url_host"] == "gateway.discord.gg"]
    oo = [e for e in by(ours, "ws_open") if e["url_host"] == "gateway.discord.gg"]
    lines.append("\n## Gateway\n")
    if not ro or not oo:
        lines.append(f"- gateway connections: chrome {len(ro)}, kubecord {len(oo)} (need both to compare)")
        return
    r, o = ro[0], oo[0]
    if r["query"] != o["query"]:
        lines.append(f"- URL query: chrome `{r['query']}` vs kubecord `{o['query']}`")
    rn = [n for n, _ in r["headers"] if not n.startswith(":")]
    on = [n for n, _ in o["headers"] if not n.startswith(":")]
    if rn != on:
        lines.append(f"- handshake headers:\n    chrome:   {rn}\n    kubecord: {on}")
    rh, oh = dict(r["headers"]), dict(o["headers"])
    for n in rn:
        if n in oh:
            d = compare_header_values(n, rh[n], oh[n])
            if d and not isinstance(d, list):
                lines.append(f"- handshake `{n}`: {d}")
    if r.get("header_case") and o.get("header_case") and r["header_case"] != o["header_case"]:
        lines.append(f"- handshake header capitalisation: chrome {r['header_case']} vs kubecord {o['header_case']}")
    rs = [e for e in by(ref, "ws_send") if e.get("url_host") == "gateway.discord.gg"]
    os_ = [e for e in by(ours, "ws_send") if e.get("url_host") == "gateway.discord.gg"]
    rc, oc = Counter(e.get("op") for e in rs), Counter(e.get("op") for e in os_)
    lines.append(f"- ops sent: chrome {dict(sorted(rc.items(), key=str))} | kubecord {dict(sorted(oc.items(), key=str))}")
    for op in sorted(set(rc) | set(oc), key=str):
        ra = [e for e in rs if e.get("op") == op]
        oa = [e for e in os_ if e.get("op") == op]
        if not ra:
            lines.append(f"- op {op}: only kubecord sends it")
            continue
        if not oa:
            lines.append(f"- op {op}: only chrome sends it (in these captures)")
            continue
        diffs = diff_json(ra[0].get("d"), oa[0].get("d"), f"op{op}.d")
        # Shapes that vary between sends on the same side are noted once.
        for d in diffs:
            lines.append(f"- {d}")
    for name, evs in (("chrome", rs), ("kubecord", os_)):
        hb = [e["t"] for e in evs if e.get("op") == 1]
        if len(hb) > 2:
            gaps = [round(b - a, 1) for a, b in zip(hb, hb[1:])]
            lines.append(f"- heartbeat gaps ({name}): min {min(gaps)}s, max {max(gaps)}s, first {gaps[:6]}")
    lines.append("\n### Opening sequence (first 30 s after HELLO; op or op:event)\n")
    for name, evs in (("chrome", ref), ("kubecord", ours)):
        gw = [e for e in evs if e.get("url_host") == "gateway.discord.gg" and e["kind"] in ("ws_send", "ws_recv")]
        if not gw:
            continue
        start = gw[0]["t"]
        seq = []
        for e in gw:
            if e["t"] - start > 30:
                break
            arrow = "→" if e["kind"] == "ws_send" else "←"
            seq.append(f"{arrow}{e.get('op')}{':' + e['name'] if e.get('name') else ''}@{e['t'] - start:.1f}")
        lines.append(f"- {name}: " + " ".join(seq[:80]))


def compare_connections(ref, ours, lines):
    rt = [e for e in ref if e["kind"] == "tls_hello"]
    ot = [e for e in ours if e["kind"] == "tls_hello"]
    lines.append("\n## Connections\n")
    if ot:
        undec = Counter(e["sni"] for e in ot if not e["decrypted"])
        if undec:
            lines.append("Kubecord connections that were not decrypted, so they did not go through "
                         "its Chrome connection (another library made them):\n")
            for sni, n in undec.most_common():
                ja4s = sorted({e["ja4"] for e in ot if e["sni"] == sni and not e["decrypted"]})
                lines.append(f"- `{sni}` ×{n}: JA4 {ja4s}")
    rq = Counter(e["host"] for e in ref if e["kind"] == "quic_hello" and is_discord(e["host"]))
    oq = Counter(e["host"] for e in ours if e["kind"] == "quic_hello" and is_discord(e["host"]))
    rtcp = Counter(e["host"] for e in rt if is_discord(e["host"]))
    if rq or oq:
        lines.append("HTTP/3 (QUIC) connections to Discord hosts; Kubecord has no HTTP/3:\n")
        for host in sorted(set(rq) | set(oq)):
            lines.append(f"- `{host}`: chrome {rq[host]} QUIC / {rtcp[host]} TCP, kubecord {oq[host]} QUIC")
        lines.append("")
    if not rt or not ot:
        lines.append("\n(TLS: needs a Chrome pcap as well to compare handshakes.)")
    else:
        for host in sorted({e["host"] for e in ot if is_discord(e["host"])}):
            a = [e for e in rt if e["host"] == host] or [e for e in rt if is_discord(e["host"])]
            b = [e for e in ot if e["host"] == host and e["decrypted"]]
            if not a or not b:
                continue
            ra, ob = a[0], b[0]
            fallback = ra["host"] != ob["host"]
            for field in ("ja4_stable", "alpn", "groups", "key_shares", "cert_compression"):
                a_, b_ = ra.get(field), ob.get(field)
                if fallback and field == "alpn":
                    continue
                if fallback and field == "ja4_stable" and a_ and b_:
                    a_, b_ = a_[:8] + a_[10:], b_[:8] + b_[10:]  # ALPN differs by host
                if a_ != b_:
                    lines.append(f"- `{host}` {field}: chrome `{ra[field]}` vs kubecord `{ob[field]}`"
                                 + (f" (no Chrome capture of {host}; compared with {ra['host']})" if fallback else ""))
        lines.append(f"- TLS hosts compared: {sorted({e['host'] for e in ot if is_discord(e['host'])})} "
                     "(JA4 without GREASE and session resumption, which vary per connection)")
        rr = [e for e in rt if is_discord(e["host"])]
        orr = [e for e in ot if is_discord(e["host"]) and e["decrypted"]]
        lines.append(f"- TLS session resumption: chrome {sum(e.get('resumed', False) for e in rr)}/{len(rr)} "
                     f"connections, kubecord {sum(e.get('resumed', False) for e in orr)}/{len(orr)}")
    rh = [e for e in ref if e["kind"] == "h2_conn"]
    oh = [e for e in ours if e["kind"] == "h2_conn"]
    if rh and oh:
        a, b = rh[0], oh[0]
        a = dict(a, first_headers=(a["first_headers"] or {}).get("pseudo_order"))
        b = dict(b, first_headers=(b["first_headers"] or {}).get("pseudo_order"))
        for field in ("settings", "window_update", "priority_frames", "first_headers"):
            if a[field] != b[field]:
                lines.append(f"- HTTP/2 {field}: chrome `{a[field]}` vs kubecord `{b[field]}`")
        lines.append("- HTTP/2 connection preface (SETTINGS, WINDOW_UPDATE, PRIORITY frames, pseudo-header "
                     "order) compared on the first connection each side")


def cmd_compare(args):
    ref = load(args.ref)
    ours = load(args.ours)
    lines = ["# Kubecord vs Chrome", "",
             f"Reference: {', '.join(sorted({e['file'] for e in ref}))}",
             f"Kubecord: {', '.join(sorted({e['file'] for e in ours}))}", ""]
    def reqs(evs):
        out = defaultdict(list)
        for e in evs:
            if e["kind"] == "http" and is_discord(e["host"]) and e.get("method") not in (None, "OPTIONS"):
                out[endpoint_key(e)].append(e)
        return out
    rr, orr = reqs(ref), reqs(ours)
    # The wire (pcap) is exact; a HAR is DevTools' account of it.
    for evs in rr.values():
        evs.sort(key=lambda e: e["src"] != "pcap")
    both = sorted(set(rr) & set(orr))
    only_ours = sorted(set(orr) - set(rr))
    only_ref = sorted(set(rr) - set(orr))
    results = {k: compare_requests(rr[k], orr[k]) for k in both}
    clean = [k for k in both if not results[k]]
    lines.append(f"Endpoints in both: {len(both)} ({len(clean)} identical, {len(both) - len(clean)} with "
                 f"differences). Kubecord only: {len(only_ours)}. Chrome only: {len(only_ref)}.")
    compare_connections(ref, ours, lines)
    compare_gateway(ref, ours, lines)
    lines.append("\n## Requests with differences\n")
    for k in both:
        if results[k]:
            lines.append(f"### {k[1]} {k[0]}{k[2]}  (chrome ×{len(rr[k])}, kubecord ×{len(orr[k])})\n")
            lines.extend(f"- {i}" for i in results[k])
            lines.append("")
    lines.append("\n## Identical\n")
    lines.extend(f"- {k[1]} {k[0]}{k[2]}" for k in clean)
    lines.append("\n## Kubecord sends these; no Chrome capture has them (not validated)\n")
    lines.extend(f"- {k[1]} {k[0]}{k[2]} ×{len(orr[k])}" for k in only_ours)
    lines.append("\n## Chrome sends these; Kubecord did not in these captures\n")
    lines.extend(f"- {k[1]} {k[0]}{k[2]} ×{len(rr[k])} ({rr[k][0].get('resource_type') or ''})" for k in only_ref)
    write_out(args.o, "\n".join(lines) + "\n")


# --------------------------------------------------------------------------
# Coverage: Kubecord's routes against the reference captures
# --------------------------------------------------------------------------

ROUTE_ROOTS = ("channels", "guilds", "users", "auth", "applications", "invites", "gifs",
               "interactions", "stage-instances", "sticker-packs", "soundboard-default-sounds",
               "read-states", "apex", "experiments", "gateway", "activities", "oauth2",
               "voice", "store", "entitlements", "outbound-promotions", "attachments", "science",
               "user-profile-effects", "collectibles-categories", "emojis", "stickers")


def source_routes(src_dir):
    routes = defaultdict(set)
    pat = re.compile(r'"(/(?:' + "|".join(re.escape(r) for r in ROUTE_ROOTS) + r')(?:/[^"\s]*)?)"')
    for root, _, files in os.walk(src_dir):
        if "target" in root or "reference-projects" in root:
            continue
        for f in files:
            if not f.endswith(".rs"):
                continue
            path = os.path.join(root, f)
            text = open(path, encoding="utf-8", errors="replace").read()
            # Tests use made-up ids; skip `mod tests` blocks.
            text = text.split("#[cfg(test)]")[0]
            for m in pat.finditer(text):
                route = m.group(1).split("?")[0].rstrip("/")
                if re.search(r"/\d{1,3}(/|$)", route):
                    continue
                line = text[:m.start()].count("\n") + 1
                routes[route].add(f"{os.path.relpath(path, src_dir)}:{line}")
    return routes


def route_regex(route):
    parts = []
    for seg in route.strip("/").split("/"):
        if re.fullmatch(r"\{[^}]*\}", seg) or seg == "{}":
            parts.append(r"[^/]+")
        elif "{" in seg:
            parts.append(re.sub(r"\\\{[^}]*\\\}", "[^/]+", re.escape(seg)))
        else:
            parts.append(re.escape(seg))
    return re.compile("^/" + "/".join(parts) + "$")


def cmd_coverage(args):
    ref = load(args.ref)
    seen = defaultdict(set)
    for e in ref:
        if e["kind"] == "http" and e["host"] == "discord.com":
            seen[e["template"]].add(e["method"])
            seen[API_PREFIX.sub("", urlsplit(e["path"]).path)].add(e["method"])
    routes = source_routes(args.src)
    covered, missing = [], []
    for route, where in sorted(routes.items()):
        rx = route_regex(route)
        hits = sorted({m for p, ms in seen.items() if rx.match(p) for m in ms})
        (covered if hits else missing).append((route, hits, sorted(where)))
    lines = ["# Capture coverage of Kubecord's routes", "",
             f"{len(covered)} of {len(routes)} routes appear in the reference captures. A route "
             "counts as covered when any method on it was captured; check the methods listed.", "",
             "## No reference capture yet\n"]
    lines.extend(f"- `{r}` — {', '.join(w[:3])}" for r, _, w in missing)
    lines.append("\n## Captured\n")
    lines.extend(f"- `{r}` ({', '.join(h)})" for r, h, _ in covered)
    write_out(args.o, "\n".join(lines) + "\n")


# --------------------------------------------------------------------------

def write_out(path, text):
    if path in (None, "-"):
        sys.stdout.write(text)
    else:
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        print(f"wrote {path}", file=sys.stderr)


def cmd_run(args):
    """Everything in a captures folder: extract (cached), compare each
    Chrome capture with the Kubecord capture of the same name, coverage."""
    d = args.dir
    ev_dir, rep_dir = os.path.join(d, "events"), os.path.join(d, "reports")
    os.makedirs(ev_dir, exist_ok=True)
    os.makedirs(rep_dir, exist_ok=True)
    groups = defaultdict(lambda: {"ref": [], "ours": []})
    for f in sorted(os.listdir(d)):
        path = os.path.join(d, f)
        if f.endswith(".har"):
            groups[f[:-4]]["ref"].append(path)
        elif f.startswith("chrome-") and f.endswith((".pcap", ".pcapng")):
            groups[re.sub(r"\.pcap(ng)?$", "", f[7:])]["ref"].append(path)
        elif f.startswith("kc-") and f.endswith((".pcap", ".pcapng")):
            groups[re.sub(r"\.pcap(ng)?$", "", f[3:])]["ours"].append(path)
    def events_for(path):
        out = os.path.join(ev_dir, os.path.basename(path) + ".jsonl")
        keys = re.sub(r"\.pcap(ng)?$", ".keys", path)
        newest = max(os.path.getmtime(p) for p in (path, keys) if os.path.exists(p))
        if not os.path.exists(out) or os.path.getmtime(out) < newest:
            cmd_extract(argparse.Namespace(inputs=[path], keys=None, o=out))
        return out
    all_ref = []
    for name, g in sorted(groups.items()):
        ref = [events_for(p) for p in g["ref"]]
        ours = [events_for(p) for p in g["ours"]]
        all_ref += ref
        if ref and ours:
            cmd_compare(argparse.Namespace(ref=ref, ours=ours, o=os.path.join(rep_dir, f"{name}.md")))
        else:
            print(f"{name}: {'no Kubecord capture' if ref else 'no Chrome capture'} yet", file=sys.stderr)
    if all_ref:
        cmd_coverage(argparse.Namespace(ref=all_ref, src=args.src, o=os.path.join(rep_dir, "coverage.md")))


def cmd_extract(args):
    events = []
    for path in args.inputs:
        if path.endswith(".har"):
            events.extend(extract_har(path))
        elif path.endswith((".pcap", ".pcapng")):
            keys = args.keys or re.sub(r"\.pcap(ng)?$", ".keys", path)
            if not os.path.exists(keys):
                sys.exit(f"no key log for {path} (looked for {keys}; pass --keys)")
            events.extend(extract_pcap(path, keys))
        else:
            sys.exit(f"don't know how to read {path}")
    events.sort(key=lambda e: e.get("t") or 0)
    out = sys.stdout if args.o in (None, "-") else open(args.o, "w", encoding="utf-8")
    for e in events:
        out.write(json.dumps(e, ensure_ascii=False) + "\n")
    if out is not sys.stdout:
        out.close()
        kinds = Counter(e["kind"] for e in events)
        print(f"wrote {args.o}: {dict(kinds)}", file=sys.stderr)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("extract", help="HAR or pcap -> events (JSON lines)")
    e.add_argument("inputs", nargs="+")
    e.add_argument("--keys", help="TLS key log for a pcap (default: same name, .keys)")
    e.add_argument("-o", help="output .jsonl (default stdout)")
    c = sub.add_parser("compare", help="Chrome events vs Kubecord events -> report")
    c.add_argument("--ref", nargs="+", required=True)
    c.add_argument("--ours", nargs="+", required=True)
    c.add_argument("-o")
    v = sub.add_parser("coverage", help="Kubecord's source routes vs reference captures")
    v.add_argument("--ref", nargs="+", required=True)
    v.add_argument("--src", default=os.path.join(os.path.dirname(__file__), "..", "..", "crates"))
    v.add_argument("-o")
    r = sub.add_parser("run", help="extract, compare and cover everything in a captures folder")
    r.add_argument("dir", nargs="?", default=os.path.join(os.path.dirname(__file__), "..", "..", "captures"))
    r.add_argument("--src", default=os.path.join(os.path.dirname(__file__), "..", "..", "crates"))
    args = p.parse_args()
    {"extract": cmd_extract, "compare": cmd_compare, "coverage": cmd_coverage, "run": cmd_run}[args.cmd](args)


if __name__ == "__main__":
    main()
