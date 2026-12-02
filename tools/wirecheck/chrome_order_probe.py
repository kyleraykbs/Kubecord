#!/usr/bin/env python3
"""Asks headless Chrome how it orders a page's fetch() headers.

Chrome sends a page's request headers in an order of its own, which depends
on the whole set of headers (it isn't a ranking by name). This drives
Chrome over its DevTools pipe: it opens discord.com and runs one fetch()
for every combination of headers Kubecord can send, adding them in the
order Discord's own code does (read from the web client captures), each to
a path that doesn't exist. Run it inside a packet capture with a key log
(see gen-chrome-order.sh); the order is read from the wire, not from
DevTools.

    chrome_order_probe.py CHROME PROFILE_DIR CASES_JSON_OUT
"""

import itertools
import json
import os
import subprocess
import sys
import time

chrome, profile, cases_out = sys.argv[1:4]

# Discord's insertion order (web client captures, 2026-12-02). Optional
# headers slot in where Discord puts them.
SP = "eyJvcyI6IldpbmRvd3MifQ=="


def author_headers(c):
    h = []
    if c["body"] == "json":
        h.append(("Content-Type", "application/json"))
    if c["md5"]:
        h.append(("X-Discord-Original-MD5", "0123456789abcdef0123456789abcdef"))
    if c["audit"]:
        h.append(("X-Audit-Log-Reason", "probe"))
    if c["context"]:
        h.append(("X-Context-Properties", "eyJsb2NhdGlvbiI6IlByb2JlIn0="))
    if c["auth"]:
        h.append(("Authorization", "dummy.token.value"))
    h.append(("X-Super-Properties", SP))
    if c["fingerprint"]:
        h.append(("X-Fingerprint", "123.abc"))
    if c["install"]:
        h.append(("X-Installation-ID", "1234567890123456789.abcdefghijklmnopqrstuvwxyz0"))
    if c["captcha"]:
        h += [("X-Captcha-Key", "k"), ("X-Captcha-Rqtoken", "r"), ("X-Captcha-Session-Id", "s")]
    h += [("X-Discord-Locale", "en-US"), ("X-Discord-Timezone", "America/Los_Angeles"),
          ("X-Debug-Options", "bugReporterEnabled")]
    return h


cases = []
for auth, install, context, captcha, body in itertools.product(
        (True, False), (True, False), (True, False), (True, False), ("none", "json", "multipart")):
    extras = [("audit", "md5")] if auth else [("fingerprint",)]
    for flags in itertools.product((False, True), repeat=len(extras[0])):
        c = {"auth": auth, "install": install, "context": context, "captcha": captcha, "body": body,
             "audit": False, "md5": False, "fingerprint": False}
        for name, on in zip(extras[0], flags):
            c[name] = on
        c["method"] = "POST"
        c["name"] = f"case{len(cases)}"
        cases.append(c)
# The method only decides content-length and origin, which Chrome adds
# outside the reordered set; a few GETs and DELETEs check that.
for i in (0, 3, 6, 9):
    for method in ("GET", "DELETE"):
        c = dict(cases[i], method=method, name=f"case{len(cases)}")
        if c["body"] == "none":
            cases.append(c)

r_in, w_in = os.pipe()
r_out, w_out = os.pipe()


def child():
    os.dup2(r_in, 3)
    os.dup2(w_out, 4)
    os.set_inheritable(3, True)
    os.set_inheritable(4, True)


proc = subprocess.Popen(
    [chrome, "--headless=new", "--disable-quic", "--remote-debugging-pipe",
     f"--user-data-dir={profile}", "about:blank"],
    preexec_fn=child, close_fds=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.close(r_in)
os.close(w_out)
buf, mid = b"", 0


def send(method, params=None, session=None):
    global mid
    mid += 1
    msg = {"id": mid, "method": method, "params": params or {}}
    if session:
        msg["sessionId"] = session
    os.write(w_in, json.dumps(msg).encode() + b"\0")
    return mid


def wait(i, timeout=60):
    global buf
    end = time.time() + timeout
    while time.time() < end:
        while b"\0" in buf:
            raw, buf = buf.split(b"\0", 1)
            m = json.loads(raw)
            if m.get("id") == i:
                return m
        buf += os.read(r_out, 65536)
    raise TimeoutError(i)


target = wait(send("Target.createTarget", {"url": "about:blank"}))["result"]["targetId"]
session = wait(send("Target.attachToTarget", {"targetId": target, "flatten": True}))["result"]["sessionId"]
wait(send("Page.enable", session=session))
wait(send("Page.navigate", {"url": "https://discord.com/login"}, session=session))
time.sleep(8)

js_cases = [{"name": c["name"], "method": c["method"], "headers": author_headers(c), "body": c["body"]}
            for c in cases]
js = """
(async () => {
  const cases = %s;
  const out = [];
  for (const c of cases) {
    const headers = new Headers();
    for (const [k, v] of c.headers) headers.append(k, v);
    let body;
    if (c.method !== "GET" && c.body === "json") body = "{}";
    if (c.method !== "GET" && c.body === "multipart") {
      body = new FormData();
      body.append("payload_json", "{}");
      body.append("files[0]", new Blob(["x"], {type: "text/plain"}), "a.txt");
    }
    const r = await fetch("/api/v9/kubecord-order-probe/" + c.name, {method: c.method, headers, body});
    out.push(r.status);
    await new Promise(r => setTimeout(r, 150));
  }
  return JSON.stringify(out);
})()
""" % json.dumps(js_cases)
result = wait(send("Runtime.evaluate", {"expression": js, "awaitPromise": True, "returnByValue": True},
                   session=session), 300)
print("statuses:", result.get("result", {}).get("result", {}).get("value", result)[:200])
time.sleep(1)
proc.terminate()
proc.wait(10)
with open(cases_out, "w") as f:
    json.dump(cases, f)
