#!/usr/bin/env python3
"""Tests against a running NuvoraOS: the real API, helper, systemd units and apps.

  api.py --base http://IP --state FILE basic
  api.py --base http://IP --state FILE app ID          install, check, back up, restore, restart
  api.py --base http://IP --state FILE after-reboot ID…  apps came back by themselves
  api.py --base http://IP --state FILE remove ID
Uses only the standard library, so it also runs against the board from any computer."""
import argparse, json, pathlib, sys, time, urllib.error, urllib.request

p = argparse.ArgumentParser()
p.add_argument("--base", required=True)
p.add_argument("--state", required=True, help="keeps the session cookie between calls")
p.add_argument("--code", default="")
p.add_argument("what")
p.add_argument("ids", nargs="*")
a = p.parse_args()
state = pathlib.Path(a.state)
cookie = state.read_text() if state.exists() else ""
failed = []

def call(method, path, body=None, raw=None, timeout=60):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(a.base + path, data=data, method=method, headers={"Content-Type": "application/json", "Cookie": cookie})
    try:
        with urllib.request.urlopen(r, timeout=timeout) as f:
            b, code, head = f.read(), f.status, f.headers
    except urllib.error.HTTPError as e:
        b, code, head = e.read(), e.code, e.headers
    try:
        b = json.loads(b)
    except ValueError:
        pass
    return code, b, head

def ok(name, good, why=""):
    print(("PASS  " if good else "FAIL  ") + name + ("" if good else f"  {str(why)[:900]}"), flush=True)
    if not good:
        failed.append(name)
    return good

def job(name, r, limit=900):
    code, b, _ = r
    if code != 200 or "job" not in b:
        return ok(name, False, b)
    end = time.time() + limit
    while time.time() < end:
        j = next((j for j in call("GET", "/api/jobs")[1] if j["id"] == b["job"]), None)
        if j and j["state"] != "running":
            return ok(name, j["state"] == "done", j["message"])
        time.sleep(1)
    return ok(name, False, "timed out")

def app(i):
    return next(x for x in call("GET", "/api/apps")[1] if x["id"] == i)

def basic():
    global cookie
    for _ in range(90):
        try:
            if call("GET", "/api/health", timeout=3)[0] == 200:
                break
        except OSError:
            pass
        time.sleep(1)
    ok("health answers", call("GET", "/api/health")[0] == 200)
    ok("private pages need a login", call("GET", "/api/overview")[0] == 401)
    ok("a wrong setup code is refused", call("POST", "/api/setup", {"code": "wrong", "name": "owner", "password": "test password"})[0] == 403)
    code, b, h = call("POST", "/api/setup", {"code": a.code, "name": "owner", "password": "test password"})
    if not ok("setup with the one-time code", code == 200, b):
        return
    cookie = h["Set-Cookie"].split(";")[0]
    state.write_text(cookie)
    time.sleep(5)
    o = call("GET", "/api/overview")[1]
    ok("overview has real readings", o.get("memory", {}).get("total", 0) > 0 and o["point"]["time"] > 0, o)
    for path in ["hardware", "history", "services", "storage", "alerts", "settings", "network", "apps", "logs", "accounts", "audit", "updates", "backups", "files", "files?path=library", "sites", "deployments", "documents", "cameras", "cluster", "inbox", "ai", "routines", "wol", "ddns", "terminal", "jobs"]:
        code, b, _ = call("GET", "/api/" + path)
        # The container has no NuvoraOS boot slot or block devices of its own.
        ok(f"GET {path}", code == 200, b)
    ok("no failed services", not [s for s in call("GET", "/api/services")[1] if s["state"] == "failed" and s["unit"].startswith(("nuvora", "ssh", "nft"))], [s["unit"] for s in call("GET", "/api/services")[1] if s["state"] == "failed"])
    ok("dashboard page", b"<html" in (call("GET", "/")[1] if isinstance(call("GET", "/")[1], bytes) else b""))
    ok("firewall accepts a rule", call("PUT", "/api/firewall", {"rules": [{"action": "deny", "source": "203.0.113.9"}], "forwards": []})[0] == 200)
    ok("firewall refuses a bad rule", call("PUT", "/api/firewall", {"rules": [{"action": "allow", "source": "x"}], "forwards": []})[0] == 400)
    ok("set the time zone", call("POST", "/api/settings", {"timezone": "Europe/Berlin"})[0] == 200)
    ok("unknown unit refused", call("POST", "/api/services/dbus.service/restart")[0] == 400)
    body = bytes(range(256)) * 4096
    ok("upload a file", call("PUT", "/api/files/content?path=library/test.bin", raw=body)[0] == 200)
    ok("read it back", call("GET", "/api/files/content?path=library/test.bin")[1] == body)
    ok("download a folder as ZIP", call("GET", "/api/files/zip?path=library")[1][:2] == b"PK" if isinstance(call("GET", "/api/files/zip?path=library")[1], bytes) else False)
    ok("dns tool", call("POST", "/api/nettools", {"tool": "dns", "host": "example.com"})[1].get("ok"))
    ok("ping tool", "packets transmitted" in str(call("POST", "/api/nettools", {"tool": "ping", "host": "127.0.0.1"})[1]))
    ok("diagnostics report", "== System" in str(call("GET", "/api/diagnostics", timeout=90)[1]))

SETTINGS = {"accept": "yes"}
def test_app(i):
    x = app(i)
    while any(j["state"] == "running" and j["subject"] == i for j in call("GET", "/api/jobs")[1]):
        time.sleep(2)
    if x["installed"]:
        remove(i)
    if i == "llama":  # needs a model first; the AI page does the same
        m = call("GET", "/api/ai")[1]["local"]["suggested"][0]
        job(f"{i}: download {m['name']}", call("POST", "/api/ai/models", {"url": m["url"]}))
    extra = json.loads(pathlib.Path(__file__).with_name("settings.json").read_text()).get(i, {})
    if not job(f"{i}: install and answer", call("POST", f"/api/apps/{i}/install", {"settings": {**SETTINGS, **extra}}), x["wait"] + 900 if "wait" in x else 1200):
        print(json.dumps([l["text"] for l in call("GET", f"/api/logs?app={i}&lines=12")[1]], indent=1))
        return
    if i == "llama":
        r = call("POST", "/v1/chat/completions", {"messages": [{"role": "user", "content": "Say hello."}], "max_tokens": 16}, timeout=180)
        ok(f"{i}: answers a question", r[0] == 200 and r[1]["choices"][0]["message"]["content"], r[1])
    x = app(i)
    ok(f"{i}: running", x["state"] == "running", x["services"])
    print(f"INFO  {i}: {x['memory'] >> 20} MB of memory after start")
    if x["has_login"]:
        ok(f"{i}: login", len(call("POST", f"/api/apps/{i}/login")[1].get("password", "")) > 8)
    if x["has_data"]:
        if job(f"{i}: back up", call("POST", "/api/backups", {"id": i})):
            f = next(f for f in call("GET", "/api/backups")[1]["files"] if f["app"] == i)
            job(f"{i}: restore", call("POST", "/api/backups/restore", {"id": i, "file": f["file"]}))
            wait_running(i, "after restore")
    job(f"{i}: turn off", call("POST", f"/api/apps/{i}/disable"))
    ok(f"{i}: stopped", app(i)["state"] == "stopped", app(i)["services"])
    job(f"{i}: turn on", call("POST", f"/api/apps/{i}/enable"))
    wait_running(i, "again")

def wait_running(i, when, limit=180):
    port = None
    for _ in range(limit):
        x = app(i)
        if x["state"] == "running":
            break
        time.sleep(1)
    ok(f"{i}: running {when}", x["state"] == "running", x["services"])

def remove(i):
    ok(f"{i}: data is kept without the typed word", call("POST", f"/api/apps/{i}/remove", {"delete_data": True})[0] == 400)
    job(f"{i}: remove with data", call("POST", f"/api/apps/{i}/remove", {"delete_data": True, "confirm": "delete"}))
    ok(f"{i}: gone", app(i)["installed"] is None and app(i)["state"] == "available")

if a.what == "basic":
    basic()
else:
    for i in a.ids:
        {"app": test_app, "after-reboot": lambda i: wait_running(i, "after a restart of the system"), "remove": remove}[a.what](i)
print(f"{len(failed)} failed" if failed else "all passed")
sys.exit(bool(failed))
