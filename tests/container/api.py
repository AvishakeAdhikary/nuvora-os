#!/usr/bin/env python3
"""Tests against a running NuvoraOS: the real API, helper, systemd units and apps.

  api.py --base http://IP --state FILE basic
  api.py --base http://IP --state FILE app ID          install, check, back up, restore, restart
  api.py --base http://IP --state FILE after-reboot ID…  apps came back by themselves
  api.py --base http://IP --state FILE remove ID
  api.py … platform            sites, documents, routines, cameras, MCP, accounts
  api.py … deploy RUNTIME…     deploy a small app from a ZIP file, redeploy it by hook, go back after a bad build
  api.py … --shell CMD agent    the agent with stand-in models; advanced: devices, limits, kernel values, files
  api.py … --shell CMD machine  drives, remote drives, disk memory, small display
  api.py … --shell CMD people   accounts in the system: private files, terminal, SSH, network drives
  api.py … --shell CMD app-update ID   update, failed update and rollback (CMD runs its argument as root there)
Uses only the standard library, so it also runs against the board from any computer."""
import argparse, hashlib, io, json, pathlib, shlex, socket, ssl, subprocess, sys, time, urllib.error, urllib.parse, urllib.request, zipfile

p = argparse.ArgumentParser()
p.add_argument("--base", required=True)
p.add_argument("--state", required=True, help="keeps the session cookie between calls")
p.add_argument("--code", default="")
p.add_argument("--shell", default="", help="command that runs one shell line as root on the machine under test")
p.add_argument("--second", default="", help="address,setup code of another new NuvoraOS machine, for the cluster test")
p.add_argument("what")
p.add_argument("ids", nargs="*")
a = p.parse_args()
state = pathlib.Path(a.state)
cookie = state.read_text() if state.exists() else ""

def trust(base):
    """The HTTPS address of a machine, and a check that trusts nothing but its own certificate."""
    c = ssl.create_default_context()
    for _ in range(90):
        try:
            with urllib.request.urlopen(base + "/nuvora-ca.crt", timeout=3) as f:
                c.load_verify_locations(cadata=f.read().decode())
            # The dashboard's own port. On 443 a restart of Caddy would cut the tests off.
            # After a restart it takes a few seconds until the certificate has the new address.
            safe = base.replace("http://", "https://") + ":8443"
            urllib.request.urlopen(safe + "/api/health", timeout=3, context=c).close()
            return safe, c
        except (OSError, ssl.SSLError):
            time.sleep(1)
    sys.exit("no certificate from " + base)

if a.base.startswith("http://"):
    PLAIN = a.base
    a.base, TLS = trust(a.base)
failed = []

def call(method, path, body=None, raw=None, timeout=60, token=None, session=None):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(a.base + path, data=data, method=method, headers={"Content-Type": "application/json", **({"Authorization": "Bearer " + token} if token else {"Cookie": session or cookie})})
    try:
        with urllib.request.urlopen(r, timeout=timeout, context=TLS) as f:
            b, code, head = f.read(), f.status, f.headers
    except urllib.error.HTTPError as e:
        b, code, head = e.read(), e.code, e.headers
    try:
        b = json.loads(b)
    except ValueError:
        pass
    # After 15 minutes the server asks for the password again before some changes, as it would ask a person.
    if code == 403 and isinstance(b, dict) and b.get("confirm") and not token and not session and path != "/api/confirm":
        r = call("POST", "/api/confirm", {"password": "test password"})
        print(f"INFO  asked again before {method} {path}: {r[0]}", flush=True)
        if r[0] == 200:
            return call(method, path, body, raw, timeout)
    return code, b, head

def ok(name, good, why=""):
    print(("PASS  " if good else "FAIL  ") + name + ("" if good else f"  {str(why)[:1600]}"), flush=True)
    if not good:
        failed.append(name)
    return good

def job(name, r, limit=900):
    code, b, _ = r
    if code != 200 or "job" not in b:
        return ok(name, False, b)
    start, seen = time.time(), []
    while time.time() < start + limit:
        j = next((j for j in call("GET", "/api/jobs")[1] if j["id"] == b["job"]), None)
        if not j:  # A new list means that the service was started again. Say why instead of waiting for nothing.
            why = sh("systemctl show -p NRestarts -p Result -p ExecMainStartTimestamp nuvorad; journalctl -b -u nuvorad -u nuvora-helper -n 60 --no-pager -o short-precise", 6000) if a.shell else ""
            print(why, flush=True)
            return ok(name, False, f"the job is gone after {time.time() - start:.0f} s: nuvorad was started again")
        if j and j["state"] != "running":
            return ok(name, j["state"] == "done", j["message"])
        # What it said and when, to tell a slow connection from something that is stuck
        if j and (not seen or seen[-1][1] != j["message"]):
            seen.append((round(time.time() - start), j["message"]))
        time.sleep(1)
    return ok(name, False, f"timed out after {limit} s; first and last messages: {seen[:3]} ... {seen[-4:]}")

def app(i):
    return next((x for x in call("GET", "/api/apps")[1] if x["id"] == i), None)

def add_server(name, url, token):
    """Add another server after comparing its fingerprint, as a person would."""
    r = call("POST", "/api/cluster", {"name": name, "url": url, "token": token})
    if r[0] == 200 and "fingerprint" in r[1]:
        r = call("POST", "/api/cluster", {"name": name, "url": url, "token": token, "fingerprint": r[1]["fingerprint"]})
    return r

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
    https("the dashboard itself")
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
    z = call("GET", "/api/files/zip?path=library")
    ok("download a folder as ZIP", z[0] == 200 and z[1][:2] == b"PK", z[:2])
    ok("dns tool", call("POST", "/api/nettools", {"tool": "dns", "host": "example.com"})[1].get("ok"))
    ok("ping tool", "packets transmitted" in str(call("POST", "/api/nettools", {"tool": "ping", "host": "127.0.0.1"})[1]))
    ok("diagnostics report", "== System" in str(call("GET", "/api/diagnostics", timeout=90)[1]))

SETTINGS = {"accept": "yes"}
def drive(share, user, password, write=""):
    """What an ordinary client of a network folder sees. A program, because the kernel's client would look outside the container."""
    prog = ("import sys; from samba.samba3 import libsmb_samba_internal as l, param; from samba.credentials import Credentials as C; p = param.get_context(); p.load('/etc/samba/smb.conf'); "
            "c = C(); c.guess(p); c.set_domain('WORKGROUP'); c.set_username(sys.argv[2]); c.set_password(sys.argv[3]); s = l.Conn('127.0.0.1', sys.argv[1], p, c)\n"
            "if sys.argv[4]: s.savefile(sys.argv[4], b'over the network')\n"
            "print([e['name'] for e in s.list('')])")
    return sh(shlex.join(["python3", "-c", prog, share, user, password, write]) + " 2>&1")

def shares():
    """Network folders, opened as another computer would."""
    before = call("GET", "/api/storage")[1]["shares"]
    r = call("PUT", "/api/storage/shares", {"shares": [{"name": "library", "path": "/data/media", "writable": True, "smb": True, "nfs": ""}, {"name": "look", "path": "/data/media", "writable": False, "smb": True, "nfs": ""}], "password": "share password"})
    ok("network folders: share the library", r[0] == 200, r[1]); time.sleep(1)
    r = drive("library", "admin", "share password", "from-a-computer.txt"); ok("network folders: open, write and list", "from-a-computer.txt" in r, r)
    ok("network folders: the file is in the library", sh("cat /data/media/from-a-computer.txt") == "over the network")
    r = drive("look", "admin", "share password"); ok("network folders: read only: look", "from-a-computer.txt" in r, r)
    r = drive("look", "admin", "share password", "no.txt"); ok("network folders: read only: no changes", "DENIED" in r.upper() and sh("ls /data/media/no.txt") == "", r)
    r = drive("library", "admin", "wrong password"); ok("network folders: not with a wrong password", "from-a-computer" not in r and "LOGON" in r.upper(), r)
    sh("rm -f /data/media/from-a-computer.txt"); call("PUT", "/api/storage/shares", {"shares": before, "password": None})

def held(service):
    """How often a service came to its memory limit, and the most it ever held. Nothing without a shell."""
    r = sh(f"cd /sys/fs/cgroup/system.slice/{service}.service && cat memory.events && echo peak $(cat memory.peak)").split() if a.shell else []
    return {k: int(v) for k, v in zip(r[::2], r[1::2])}
def test_app(i):
    x = app(i)
    while any(j["state"] == "running" and j["subject"] == i for j in call("GET", "/api/jobs")[1]):
        time.sleep(2)
    if x["installed"]:
        remove(i)
    if i == "llama":  # needs a model first; the AI page does the same
        m = call("GET", "/api/ai")[1]["local"]["suggested"][0]
        before = held("nuvorad")
        job(f"{i}: download {m['name']}", call("POST", "/api/ai/models", {"url": m["url"]}), 2400)
        if before:
            # What waits for the disk counts as memory. At the limit the kernel may end the service, but only sometimes.
            after = held("nuvorad")
            ok(f"{i}: a large download stays away from the memory limit", after["max"] == before["max"] and after["oom_kill"] == 0, (before, after))
            print(f"INFO  {i}: the service held {after['peak'] >> 20} MB at most", flush=True)
    extra = json.loads(pathlib.Path(__file__).with_name("settings.json").read_text()).get(i, {})
    if not job(f"{i}: install and answer", call("POST", f"/api/apps/{i}/install", {"settings": {**SETTINGS, **extra}}), max(2400, x.get("wait", 0) + 900)):
        print(json.dumps([l["text"] for l in call("GET", f"/api/logs?app={i}&lines=12")[1]], indent=1))
        return
    if i == "samba": shares()
    if i == "llama":
        t = call("POST", "/api/tokens", {"name": "test-ai", "scope": "ai"})[1]["token"]
        r = call("POST", "/v1/chat/completions", {"messages": [{"role": "user", "content": "Say hello."}], "max_tokens": 16}, timeout=180, token=t)
        ok(f"{i}: answers a question", r[0] == 200 and r[1]["choices"][0]["message"]["content"], r[1])
    if i == "npu-vision":
        code, r = see(bus())
        found = [o["label"] for o in r.get("objects", [])]
        ok(f"{i}: finds the people and the bus", found.count("person") >= 3 and "bus" in found, r)
        print(f"INFO  {i}: runs on the {r.get('engine')}, {r.get('ms')} ms per picture")
    if i == "flaresolverr":
        r = sh("""curl -s -m 170 -H 'content-type: application/json' -d '{"cmd":"request.get","url":"https://example.com","maxTimeout":150000}' http://127.0.0.1:8191/v1""")
        ok(f"{i}: opens a page in its browser", "Example Domain" in r, r[:500])
    if i in ("jellyfin", "immich"):
        l = call("POST", f"/api/apps/{i}/login")[1]
        b = {"Username": l["username"], "Pw": l["password"]} if i == "jellyfin" else {"email": l["username"], "password": l["password"]}
        u = "/Users/AuthenticateByName" if i == "jellyfin" else "/api/auth/login"
        q = urllib.request.Request(f"http://{HOST}:{app(i)['port']}{u}", json.dumps(b).encode(), {"content-type": "application/json", "Authorization": 'MediaBrowser Client="test", Device="test", DeviceId="test", Version="1"'})
        try:
            with urllib.request.urlopen(q, timeout=60) as f: r = f.status
        except urllib.error.HTTPError as e: r = e.code
        ok(f"{i}: the account made for the owner works", r in (200, 201), r)
    if i in ("navidrome", "holyarrs"):
        def enter(password):
            u, k = ("/auth/login", "username") if i == "navidrome" else ("/api/v1/auth/login", "name")
            q = urllib.request.Request(f"http://{HOST}:{app(i)['port']}{u}", json.dumps({k: l["username"], "password": password}).encode(), {"content-type": "application/json"})
            try:
                with urllib.request.urlopen(q, timeout=30) as f: return f.status
            except urllib.error.HTTPError as e: return e.code
        l = call("POST", f"/api/apps/{i}/login")[1]
        r = enter(l["password"]), enter("not the password")
        ok(f"{i}: the account made for the owner works", r == (200, 401), r)
    if i == "holyarrs":
        call("POST", f"/api/apps/{i}/settings", {"settings": {"offline": "on"}})
        t0, line = time.time(), ""
        while "offline" not in line.lower() and time.time() - t0 < 40:
            time.sleep(3); line = sh("journalctl -u nuvora-app-holyarrs-server -o cat -n 14 --no-pager", 3000)
        ok(f"{i}: the switch stops contact with its maker", "offline" in line.lower() and "the HolyArrs metadata server at" not in line[line.lower().rfind("low-memory"):], line)
    x = app(i)
    if not ok(f"{i}: running", x["state"] == "running", x["services"]):
        print(json.dumps([l["text"] for l in call("GET", f"/api/logs?app={i}&lines=60")[1]], indent=1))
    print(f"INFO  {i}: {x['memory'] >> 20} MB of memory after start")
    if x["has_login"]:
        ok(f"{i}: login", len(call("POST", f"/api/apps/{i}/login")[1].get("password", "")) > 8)
    for d in (call("GET", f"/api/apps/{i}/databases")[1] or [])[:1]:
        p = d["path"] if isinstance(d, dict) else d
        r = call("POST", f"/api/apps/{i}/query", {"path": p, "sql": "SELECT count(*) FROM sqlite_master"})
        ok(f"{i}: read its database", r[0] == 200, r[1])
        ok(f"{i}: its database cannot be changed here", call("POST", f"/api/apps/{i}/query", {"path": p, "sql": "CREATE TABLE x(y)"})[0] >= 400)
    if x["has_data"]:
        if job(f"{i}: back up", call("POST", "/api/backups", {"id": i})):
            f = next(f for f in call("GET", "/api/backups")[1]["files"] if f["app"] == i)
            job(f"{i}: restore", call("POST", "/api/backups/restore", {"id": i, "file": f["file"]}))
            wait_running(i, "after restore")
    job(f"{i}: turn off", call("POST", f"/api/apps/{i}/disable"))
    ok(f"{i}: stopped", app(i)["state"] == "stopped", app(i)["services"])
    job(f"{i}: turn on", call("POST", f"/api/apps/{i}/enable"))
    wait_running(i, "again")

def bus():
    """The example picture of the model's publisher."""
    f = pathlib.Path("/tmp/nuvora-test-bus.jpg")
    if not f.exists():
        f.write_bytes(urllib.request.urlopen("https://raw.githubusercontent.com/airockchip/rknn_model_zoo/v2.3.2/examples/yolov8/model/bus.jpg", timeout=60).read())
    b = f.read_bytes()
    assert hashlib.sha256(b).hexdigest() == "fb4914d123d97c440cd127ef0e98d4bdc68cd88e2683657528928b4a34014e16"
    return b
def see(b):
    return call("POST", "/api/ai/vision", raw=b, timeout=90)[:2]

def cameras():
    """A film played as a network camera: nothing at first, then people and a bus. Needs go2rtc and npu-vision."""
    call("PUT", "/api/files/content?path=library/test-bus.jpg", raw=bus())
    # A second go2rtc plays the film over RTSP, as a real camera does.
    out = sh("""cd /run; G=$(ls -d /data/apps/go2rtc/releases/* | tail -1); F=$G/ffmpeg/ffmpeg; L=$(dirname $(find /data -name test-bus.jpg | head -1))
$F -loglevel error -y -f lavfi -i color=gray:s=640x480:r=10:d=25 -loop 1 -r 10 -t 65 -i $L/test-bus.jpg -filter_complex '[1]scale=640:480,setsar=1[b];[0][b]concat=n=2:v=1' -c:v libx264 -preset ultrafast -tune zerolatency -pix_fmt yuv420p -g 10 -b:v 400k testcam.mp4 2>&1
printf 'api:\\n  listen: "127.0.0.1:1994"\\nrtsp:\\n  listen: "127.0.0.1:8654"\\nwebrtc:\\n  listen: ""\\nstreams:\\n  cam: "exec:%s -hide_banner -loglevel error -re -stream_loop -1 -i /run/testcam.mp4 -c copy -rtsp_transport tcp -f rtsp {output}"\\n' $F > testcam.yaml
systemctl stop testcam testview 2>/dev/null; systemd-run -q --collect -u testcam $G/go2rtc -config /run/testcam.yaml; sleep 2
systemd-run -q --collect -u testview $F -loglevel error -rtsp_transport tcp -i rtsp://127.0.0.1:8654/cam -c copy -f null -; sleep 2; systemctl is-active testview; journalctl -u testcam -u testview -o cat -n 8 --no-pager""")
    t0 = [time.time()]
    if not ok("cameras: play a test film", "\nactive" in "\n" + out, out): return
    ok("cameras: add", call("POST", "/api/cameras", {"name": "door", "source": "rtsp://127.0.0.1:8654/cam"})[0] == 200)
    code, b, _ = call("GET", "/api/cameras/door/still.jpg", timeout=40)
    ok("cameras: a still picture from H.264", code == 200 and b[:2] == b"\xff\xd8", (code, b[:200]))
    ok("cameras: watch for people", call("PUT", "/api/camera-watch/door", {"on": True, "labels": ["person"], "keep_days": 3})[0] == 200)
    ev = []
    while time.time() - t0[0] < 85:
        ev = [e for e in call("GET", "/api/camera-watch")[1]["events"] if e["camera"] == "door"]
        if ev and ev[0]["film"]: break
        time.sleep(2)
    if ok("cameras: a person makes one event with picture and film", len(ev) == 1 and ev[0]["film"] and "person" in ev[0]["name"], ev):
        f = "/api/files/content?path=" + urllib.parse.quote(f"library/Cameras/door/{ev[0]['name']}.")
        m = call("GET", f + "mp4")[1]
        ok("cameras: the picture and film can be opened", call("GET", f + "jpg")[1][:2] == b"\xff\xd8" and m[4:8] == b"ftyp" and len(m) > 50000, len(m))
        ok("cameras: message in the inbox", any(x["title"] == "door: person" for x in call("GET", "/api/inbox")[1]))
    call("DELETE", "/api/cameras/door")
    ok("cameras: removing one ends the watch", "door" not in call("GET", "/api/camera-watch")[1]["watch"])
    sh("systemctl stop testview testcam; rm -f /run/testcam.*; rm -rf $(find /data -path '*Cameras/door' -type d) $(find /data -name 'test-bus.jpg')")

def here():
    """This machine's address, seen from the tested one."""
    import socket
    c = socket.create_connection((HOST, 80)); me = c.getsockname()[0]; c.close()
    return me

def https(who):
    """The dashboard's certificate is right on both ports, and without encryption nothing opens."""
    for port in ("", ":8443"):
        try:
            with urllib.request.urlopen(f"https://{HOST}{port}/api/health", timeout=10, context=TLS) as f:
                ok(f"https: {who}, port {port or ':443'}", json.loads(f.read())["ok"])
        except OSError as e:
            ok(f"https: {who}, port {port or ':443'}", False, e)
    try:
        urllib.request.urlopen(f"https://{HOST}/", timeout=10, context=ssl.create_default_context())
        ok(f"https: {who}, unknown without the certificate", False)
    except OSError as e:
        ok(f"https: {who}, unknown without the certificate", "CERTIFICATE_VERIFY_FAILED" in str(e), e)
    bad = []
    for m, u in (("GET", "/api/me"), ("POST", "/api/login"), ("GET", "/api/overview"), ("GET", "/v1/models"), ("POST", "/mcp")):
        r = urllib.request.Request(PLAIN + u, b"{}" if m == "POST" else None, {"Content-Type": "application/json", "Cookie": cookie, "X-Forwarded-Proto": "https", "X-Nuvora-Near": "1"}, method=m)
        try:
            with urllib.request.urlopen(r, timeout=10) as f: bad.append((u, f.status))
        except urllib.error.HTTPError as e:
            if e.code != 403: bad.append((u, e.code))
    ok(f"https: {who}, nothing opens without encryption", not bad, bad)

def slow():
    """Connections that never finish a request must not keep others out, and must go away."""
    import socket, select
    port = 80
    held = []
    for _ in range(150):
        s = socket.create_connection((HOST, port), timeout=10); held.append(s)
        try: s.sendall(b"GET /api/health HTTP/1.1\r\nHost: x\r\n")
        except OSError: pass
    time.sleep(2)
    left = lambda: len(held) - len(select.select(held, [], [], 0)[0])
    n = left()
    ok("slow connections: one address gets its share and no more", 0 < n <= 64, n)
    r = sh("curl -s -m 5 http://127.0.0.1/api/health")
    ok("slow connections: others still get an answer", '"ok":true' in r, r[:300])
    time.sleep(32)
    ok("slow connections: they are closed after half a minute", left() == 0, left())
    ok("slow connections: this address is welcome again", call("GET", "/api/health")[0] == 200)
    for s in held: s.close()

def load():
    """Many people at once: everybody gets their own answers, none is lost, and the system stays quick."""
    from concurrent.futures import ThreadPoolExecutor
    PEOPLE, ROUNDS, pw = 24, 25, "load test 1234"
    groups = {g["name"]: g["id"] for g in call("GET", "/api/accounts")[1]["groups"]}
    ids = []
    for n in range(PEOPLE):
        r = call("POST", "/api/accounts", {"name": f"load{n}", "password": pw, "groups": [groups["Manager"]]}); ids.append(r[1].get("id"))
    ok("load: accounts for many people", all(ids), r)
    # Hashing a password takes a while on purpose, and only two run at once.
    with ThreadPoolExecutor(6) as x: sessions = list(x.map(lambda n: call("POST", "/api/login", {"name": f"load{n}", "password": pw})[2]["Set-Cookie"].split(";")[0], range(PEOPLE)))
    before = memory = int(sh("systemctl show -P MemoryCurrent nuvorad"))
    paths = ["/api/overview", "/api/apps", "/api/jobs", "/api/me", "/api/files", "/api/ai/places"]
    def one(n):
        bad, times = [], []
        for i in range(ROUNDS):
            doc, value = f"/api/documents/load{n}/{i % 5}", {"n": n, "i": i}
            for m, p, b in [("PUT", doc, value), ("GET", doc, None), ("GET", paths[i % len(paths)], None)]:
                t = time.time(); r = call(m, p, b, session=sessions[n]); times.append(time.time() - t)
                if r[0] != 200 or p == doc and m == "GET" and r[1] != value: bad.append((m, p, r[0], str(r[1])[:80]))
        me = call("GET", "/api/me", session=sessions[n])[1]
        if me.get("user") != f"load{n}": bad.append(("me", me))
        return bad, times
    start = time.time()
    with ThreadPoolExecutor(PEOPLE) as x: done = list(x.map(one, range(PEOPLE)))
    took, bad, times = time.time() - start, [b for d in done for b in d[0]], sorted(t for d in done for t in d[1])
    ok(f"load: {len(times)} requests from {PEOPLE} people at once, {len(times) / took:.0f} a second, half within {times[len(times) // 2] * 1000:.0f} ms, 99 of 100 within {times[len(times) * 99 // 100] * 1000:.0f} ms", not bad, bad[:5])
    ok("load: nobody waits long", times[-1] < 10, times[-3:])
    memory = int(sh("systemctl show -P MemoryCurrent nuvorad"))
    ok(f"load: memory stays in bounds ({before >> 20} to {memory >> 20} MB)", memory < 250 << 20)
    ok("load: nothing crashed", sh("systemctl show -P NRestarts nuvorad nuvora-helper | sort -u").split() == ["0"], sh("journalctl -u nuvorad -n 20 --no-pager"))
    log = call("GET", "/api/audit/check")[1]
    ok("load: the log is whole", log.get("altered_at", "?") is None, str(log)[:200])
    for i in ids: call("DELETE", f"/api/accounts/{i}?files=delete")
    ok("load: everybody is gone again", not [u for u in call("GET", "/api/accounts")[1]["users"] if u["name"].startswith("load")])

def extras():
    """Mail in routines, and the log in memory."""
    import socketserver, threading
    said = []
    class M(socketserver.StreamRequestHandler):
        def handle(s):
            s.wfile.write(b"* OK ready\r\n")
            for l in s.rfile:
                said.append(l.decode()); tag, _, c = l.decode().partition(" ")
                if c.startswith("LOGIN") and "right" not in c: s.wfile.write(f"{tag} NO wrong\r\n".encode()); continue
                if "SEARCH" in c: s.wfile.write(b"* SEARCH 4\r\n")
                if "FETCH" in c: s.wfile.write(b"* 1 FETCH (UID 4 BODY[HEADER] {68}\r\nFrom: =?utf-8?Q?J=C3=BCrgen?= <j@x.test>\r\nSubject: Your parcel is here\r\n)\r\n")
                s.wfile.write(f"{tag} OK\r\n".encode())
    socketserver.TCPServer.allow_reuse_address = True
    w = socketserver.ThreadingTCPServer(("", 1143), M); w.daemon_threads = True
    threading.Thread(target=w.serve_forever, daemon=True).start()
    box = {"host": here(), "port": 1143, "user": "u", "password": "right one"}
    ok("mail: a wrong password is refused", call("PUT", "/api/mail-account", {**box, "password": "bad"})[0] == 400)
    ok("mail: mailbox saved", call("PUT", "/api/mail-account", box)[0] == 200)
    ok("mail: the password is not shown", "right one" not in json.dumps(call("GET", "/api/mail-account")[1]))
    call("POST", "/api/routines", {"name": "Test mail", "enabled": False, "at": "07:00", "mail": True})
    i = next(r["id"] for r in call("GET", "/api/routines")[1] if r["name"] == "Test mail")
    job("mail: routine", call("POST", f"/api/routines/{i}/run"))
    ok("mail: sender and subject arrive", any("Jürgen: Your parcel is here" in m["body"] for m in call("GET", "/api/inbox")[1]))
    ok("mail: nothing in the mailbox is changed", not any(x in l for l in said for x in ("STORE", "SELECT", "EXPUNGE")) and any("EXAMINE" in l for l in said), said)
    call("DELETE", f"/api/routines/{i}"); call("PUT", "/api/mail-account", {"host": ""}); w.shutdown()
    t = call("GET", "/api/settings")[1]["tuning"]
    ok("log: keep it in memory", call("POST", "/api/settings", {"tuning": {**t, "log_in_memory": True}})[0] == 200)
    word = f"nuvora-memory-{int(time.time())}"
    sh(f"logger {word}; sleep 1")
    where = "journalctl --header 2>/dev/null | grep '^File path' ; systemd-analyze cat-config systemd/journald.conf | grep ^Storage | tail -1"
    kept = f"grep -rl {word} /var/log/journal 2>/dev/null | wc -l"
    ok("log: nothing goes to the card", "volatile" in sh(where) and sh(kept).strip() == "0" and word in sh("journalctl --no-pager -n 50"), sh(where) + sh(kept))
    call("POST", "/api/settings", {"tuning": t})
    sh("logger nuvora-card-test; sleep 1; journalctl --sync")
    ok("log: back on the card", sh("grep -rl nuvora-card-test /var/log/journal | wc -l").strip() != "0")

def cluster(i):
    """Manages a second machine from the first, and moves an installed app there and back with its data."""
    url, code = a.second.split(",")
    url, ctx = trust(url)
    def two(method, path, body=None, auth={}):
        r = urllib.request.Request(url + path, json.dumps(body).encode() if body is not None else None, {"Content-Type": "application/json", **auth}, method=method)
        try:
            with urllib.request.urlopen(r, timeout=60, context=ctx) as f: return f.status, json.loads(f.read()), f.headers
        except urllib.error.HTTPError as e: return e.code, json.loads(e.read() or b"null"), e.headers
    r = two("POST", "/api/setup", {"code": code, "name": "owner", "password": "second password"})
    if r[0] != 200: r = two("POST", "/api/login", {"name": "owner", "password": "second password"})
    if not ok("cluster: the second machine is set up", r[0] == 200, r): return
    c = {"Cookie": r[2]["Set-Cookie"].split(";")[0]}
    t = {s: two("POST", "/api/tokens", {"name": s, "scope": s}, c)[1]["token"] for s in ("read", "admin")}
    ok("cluster: add with a reading token", add_server("two", url, t["read"])[0] == 200)
    ok("cluster: a reading token cannot manage", not call("GET", "/api/cluster")[1][0]["manage"] and call("POST", "/api/cluster/two/node/apps/update-all")[0] == 502)
    ok("cluster: add with an admin token", add_server("two", url, t["admin"])[0] == 200 and call("GET", "/api/cluster")[1][0]["manage"])
    ok("cluster: other addresses are not passed on", call("GET", "/api/cluster/two/node/accounts")[0] == 404 and call("POST", f"/api/cluster/two/node/apps/{i}/login")[0] == 404)
    login = call("POST", f"/api/apps/{i}/login")[1]
    before = sh(f"find /data/apps/{i}/data -type f | wc -l")
    far = lambda: next(x for x in call("GET", "/api/cluster/two/node/apps")[1] if x["id"] == i)
    if job(f"cluster: move {i} to the second machine", call("POST", "/api/cluster-move", {"id": i, "from": "", "to": "two"})):
        ok(f"cluster: {i} runs there", far()["state"] == "running", far())
        ok(f"cluster: {i} is off here", app(i)["state"] == "stopped" and not app(i)["installed"]["enabled"])
        ok(f"cluster: {i} has the same login there", two("POST", f"/api/apps/{i}/login", {}, c)[1] == login and len(login.get("password", "")) > 8, "different")
        ok("cluster: restart it from here", call("POST", f"/api/cluster/two/node/apps/{i}/restart")[0] == 200)
        r = wait_job(call("POST", "/api/cluster-move", {"id": i, "from": "two", "to": ""}))
        ok("cluster: an app that is still here is not replaced", r["state"] == "failed" and "already installed" in r["message"], r)
        remove(i)
        if job(f"cluster: move {i} back", call("POST", "/api/cluster-move", {"id": i, "from": "two", "to": ""})):
            wait_running(i, "after moving back")
            ok(f"cluster: {i} has the same login and files", call("POST", f"/api/apps/{i}/login")[1] == login and int(sh(f"find /data/apps/{i}/data -type f | wc -l")) >= int(before) * 0.8, before)
            ok(f"cluster: {i} is off there", far()["state"] == "stopped", far())
    ok("cluster: no temporary token is left", not any(x["name"] == "moving an app" for x in call("GET", "/api/accounts")[1]["tokens"]))
    call("DELETE", "/api/cluster/two")

def vault(i):
    """Stored passwords are encrypted for this board, and the recovery key opens them on another one."""
    login = call("POST", f"/api/apps/{i}/login")[1]["password"]
    call("PUT", "/api/ai/providers", [])
    ok("passwords: files on the card are encrypted", sh(f"cat /data/nuvora/secrets/{i}/*").startswith("sealed:1:") and login not in sh(f"cat /data/nuvora/secrets/{i}/*"))
    ok("passwords: the API service cannot read the main key", sh("su nuvora -s /bin/sh -c 'cat /data/nuvora/vault.json' 2>&1; ls -l /run/nuvora/key").count("denied") == 1)
    key = call("POST", "/api/vault/key")[1]["key"]
    ok("passwords: recovery key", len(key) == 71, len(key))
    def board(serial):
        sh(f"mkdir -p /run/systemd/system/nuvora-helper.service.d; echo {serial} > /run/test-serial; printf '[Service]\\nEnvironment=NUVORA_BOARD_SERIAL=/run/test-serial\\n' > /run/systemd/system/nuvora-helper.service.d/test.conf; systemctl daemon-reload; rm -f /run/nuvora/key; systemctl restart nuvora-helper; systemctl restart nuvorad")
        up()
    def up():
        # While the passwords are locked, the dashboard shows a temporary certificate.
        global TLS
        time.sleep(1); TLS = trust(PLAIN)[1]
    board("other-board-1")
    ok("passwords: locked on another board", call("GET", "/api/vault")[1]["locked"] and call("POST", f"/api/apps/{i}/login")[0] >= 400, call("GET", "/api/vault"))
    ok("passwords: the dashboard says so", any(x["page"] == "security" for x in call("GET", "/api/alerts")[1]))
    ok("passwords: a wrong key is refused", call("POST", "/api/vault/recover", {"key": "ab" * 32})[0] == 400)
    r = call("POST", "/api/vault/recover", {"key": key}); time.sleep(2); up()
    ok("passwords: the recovery key opens them", r[0] == 200 and not call("GET", "/api/vault")[1]["locked"] and call("POST", f"/api/apps/{i}/login")[1].get("password") == login, r[1])
    sh("systemctl restart nuvora-helper; systemctl restart nuvorad"); up()
    ok("passwords: still open after a restart", not call("GET", "/api/vault")[1]["locked"])
    ok("passwords: a new recovery key is not needed", call("POST", "/api/vault/key")[1]["key"] == key)
    sh("rm -r /run/systemd/system/nuvora-helper.service.d; systemctl daemon-reload; systemctl restart nuvora-helper; systemctl restart nuvorad"); up()
    call("POST", "/api/vault/recover", {"key": key}); time.sleep(2); up()
    wait_running(i, "with its passwords")

def mail():
    """Sets the mail server up for a test domain, sends a message, and takes over the web server's certificate."""
    import imaplib, smtplib
    act = lambda **k: call("POST", "/api/mail", k, timeout=90)
    if app("stalwart")["installed"]: remove("stalwart")
    if not job("mail server: install", call("POST", "/api/apps/stalwart/install", {"settings": SETTINGS})): return
    ok("mail server: a wrong domain is refused", wait_job(act(do="setup", domain="x y", host="mail.x"))["state"] == "failed")
    if not job("mail server: set up a domain", act(do="setup", domain="nuvora.test", host="mail.nuvora.test")): return
    ok("mail server: set up only once", wait_job(act(do="setup", domain="other.test", host="mail.other.test"))["state"] == "failed")
    pw = {n: act(do="add", address=n, name=n.title())[1].get("password", "") for n in ("ann", "bob")}
    ok("mail server: two mailboxes", all(len(p) >= 20 for p in pw.values()))
    m = call("GET", "/api/mail")[1]
    ok("mail server: mailboxes and records are listed", {"ann@nuvora.test", "bob@nuvora.test"} <= {b["address"] for b in m["mailboxes"]} and all(x in m["zone"] for x in ("_domainkey", "v=spf1", "_dmarc", " MX ")), m)
    c = ssl.create_default_context(); c.check_hostname = False; c.verify_mode = ssl.CERT_NONE
    def send():
        with smtplib.SMTP_SSL(HOST, 465, timeout=30, context=c) as s:
            s.login("ann@nuvora.test", pw["ann"]); s.sendmail("ann@nuvora.test", ["bob@nuvora.test"], "From: ann@nuvora.test\r\nTo: bob@nuvora.test\r\nSubject: from ann\r\n\r\nhello\r\n")
    def read(p):
        i = imaplib.IMAP4_SSL(HOST, 993, ssl_context=c, timeout=30); i.login("bob@nuvora.test", p); i.select("INBOX", True)
        for _ in range(20):
            n = i.search(None, "ALL")[1][0].split()
            if n: return i.fetch(n[-1], "(BODY[])")[1][0][1].decode()
            time.sleep(1); i.noop()
        return ""
    send(); t = read(pw["bob"])
    ok("mail server: a message arrives, signed", "from ann" in t and "nuvora.test" in t, t[:800])
    b = next(b for b in m["mailboxes"] if b["address"] == "bob@nuvora.test")
    new = act(do="password", id=b["id"])[1].get("password")
    try: read(pw["bob"]); old = True
    except imaplib.IMAP4.error: old = False
    ok("mail server: new password", new and not old and "from ann" in read(new))
    d = call("GET", "/api/mail/dns", timeout=90)[1]
    ok("mail server: the check finds missing records", len(d["records"]) > 5 and not any(r["ok"] for r in d["records"]) and any(r["needed"] for r in d["records"]), d)
    ok("mail server: ports of the web server stay free", not any(x in sh("ss -ltnp | grep stalwart") for x in (":443 ", ":8080 ", ":80 ")))
    if not app("caddy")["installed"]: job("mail server: install the web server", call("POST", "/api/apps/caddy/install", {"settings": SETTINGS}))
    call("PUT", "/api/sites", {"sites": [{"host": "mail.nuvora.test", "target": "port:8825", "tls": "internal"}], "email": ""}, timeout=120)
    for _ in range(20):
        r = act(do="certificate")
        if r[0] == 200: break
        time.sleep(1)
    seen = subprocess.run(["openssl", "s_client", "-connect", f"{HOST}:993", "-servername", "mail.nuvora.test", "-showcerts"], input="", capture_output=True, text=True, timeout=30).stdout
    ok("mail server: uses the web server's certificate", r[0] == 200 and "Caddy Local Authority" in seen, (r[1], seen[:400]))
    ok("mail server: administrator stays", act(do="remove", id=next(b["id"] for b in m["mailboxes"] if b["admin"]))[0] == 400)
    ok("mail server: delete a mailbox", act(do="remove", id=b["id"])[0] == 200 and "bob@nuvora.test" not in str(call("GET", "/api/mail")[1]["mailboxes"]))
    call("PUT", "/api/sites", {"sites": [], "email": ""}, timeout=120)

def page(port, path="/"):
    """The page of an app behind the dashboard's sign-in, as the owner sees it."""
    import http.client
    c = http.client.HTTPSConnection(HOST, port, timeout=15, context=TLS)
    try:
        c.request("GET", path, headers={"Accept": "text/html", "Cookie": cookie}); return c.getresponse().status
    except OSError: return 0
    finally: c.close()

def wait_running(i, when, limit=180):
    port = None
    for _ in range(limit):
        x = app(i)
        if x["state"] == "running":
            break
        time.sleep(1)
    if not ok(f"{i}: running {when}", x["state"] == "running", x["services"]):
        print("\n".join("INFO    " + l["text"][:300] for l in call("GET", f"/api/logs?app={i}&lines=60")[1]), flush=True)
    if i == "homeassistant":
        for _ in range(limit):
            h = call("GET", "/api/homeassistant")[1]
            if h.get("status"): break
            time.sleep(2)
        ok(f"{i}: Supervisor healthy {when}", h.get("status") and h["status"]["healthy"] and not h["status"]["unhealthy"], h)
    if x["port"] and not x["local"]:
        if x["installed"].get("gate"):  # behind the dashboard's sign-in
            r = 0
            for _ in range(limit):
                r = page(x["port"], x["path"] or "/")
                if r not in (0, 502): break
                time.sleep(1)
            ok(f"{i}: answers {when}", r not in (0, 307, 403, 502), r)
        else: ok(f"{i}: answers {when}", get(f"http://{HOST}:{x['port']}{x['path'] or '/'}", tries=limit)[0], "no answer")

def remove(i):
    ok(f"{i}: data is kept without the typed word", call("POST", f"/api/apps/{i}/remove", {"delete_data": True})[0] == 400)
    job(f"{i}: remove with data", call("POST", f"/api/apps/{i}/remove", {"delete_data": True, "confirm": "delete"}))
    ok(f"{i}: gone", app(i)["installed"] is None and app(i)["state"] == "available")

HOST = a.base.split("//")[1].split(":")[0]
def get(url, host=None, tries=1):
    """A plain request to an app on the machine, not to the dashboard."""
    for _ in range(tries):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={"Host": host} if host else {}), timeout=10) as f:
                return f.status, f.read().decode(errors="replace")
        except urllib.error.HTTPError as e:
            return e.code, ""
        except OSError as e:
            last = 0, str(e)
        time.sleep(1)
    return last

SOURCES = {
    "static": {"index.html": "<h1>VERSION</h1>"},
    "node": {"package.json": '{"scripts":{"start":"node s.js"}}', "s.js": 'require("http").createServer((q,r)=>r.end("VERSION "+process.env.WORD)).listen(process.env.PORT)'},
    "bun": {"package.json": '{"scripts":{"start":"bun s.js"}}', "s.js": 'Bun.serve({port:process.env.PORT,fetch:()=>new Response("VERSION "+process.env.WORD)})'},
    "python": {"requirements.txt": "itsdangerous==2.2.0\n", "main.py": 'import os, itsdangerous\nfrom http.server import *\nclass H(BaseHTTPRequestHandler):\n def do_GET(s): s.send_response(200); s.end_headers(); s.wfile.write(("VERSION "+os.environ["WORD"]).encode())\nHTTPServer(("", int(os.environ["PORT"])), H).serve_forever()\n'},
    "go": {"go.mod": "module x\ngo 1.22\n", "main.go": 'package main\nimport ("net/http"; "os")\nfunc main() { http.ListenAndServe(":"+os.Getenv("PORT"), http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.Write([]byte("VERSION "+os.Getenv("WORD"))) })) }\n'},
    "deno": {"main.ts": 'Deno.serve({port:Number(Deno.env.get("PORT"))},()=>new Response("VERSION "+Deno.env.get("WORD")))'},
    "php": {"index.php": '<?php echo "VERSION ".getenv("WORD");'},
}
def deploy(r):
    n, port = "test-" + r, 4100 + list(SOURCES).index(r)
    def send(version, **more):
        b = io.BytesIO()
        with zipfile.ZipFile(b, "w") as z:
            for f, t in SOURCES[r].items():
                z.writestr("top/" + f, t.replace("VERSION", version))
        up = call("POST", "/api/deployments-upload", raw=b.getvalue())[1]["upload"]
        return call("POST", "/api/deployments", {"name": n, "runtime": r, "port": port, "upload": up, "env": {"WORD": "hidden"}, **more})
    if not job(f"{r}: deploy from a ZIP file", send("one"), 900):
        return
    want = "" if r == "static" else " hidden"
    ok(f"{r}: answers with its variable", "one" + want in get(f"http://{HOST}:{port}/", tries=5)[1], get(f"http://{HOST}:{port}/"))
    d = next(d for d in call("GET", "/api/deployments")[1]["deployments"] if d["name"] == n)
    ok(f"{r}: values are not shown", "hidden" not in json.dumps(d), d)
    job(f"{r}: deploy version two", send("two"))
    ok(f"{r}: version two answers", "two" + want in get(f"http://{HOST}:{port}/", tries=5)[1])
    bad = send("three", subdir="nothere") if r == "static" else send("three", build="exit 3")
    code, b, _ = bad
    while next(j for j in call("GET", "/api/jobs")[1] if j["id"] == b["job"])["state"] == "running":
        time.sleep(1)
    ok(f"{r}: a bad version is reported", next(j for j in call("GET", "/api/jobs")[1] if j["id"] == b["job"])["state"] == "failed")
    ok(f"{r}: version two is back", "two" + want in get(f"http://{HOST}:{port}/", tries=20)[1], get(f"http://{HOST}:{port}/"))
    hook = call("POST", f"/api/deployments/{n}/hook")[1]["path"]
    ok(f"{r}: hook with a wrong token is refused", call("POST", hook[:-3] + "xyz", token="none")[0] == 404)
    ok(f"{r}: hook starts a new run", call("POST", hook, token="none")[0] == 200)
    while any(j["state"] == "running" and j["subject"] == "deploy-" + n for j in call("GET", "/api/jobs")[1]):
        time.sleep(1)
    ok(f"{r}: answers after the hook", "two" + want in get(f"http://{HOST}:{port}/", tries=20)[1])
    ok(f"{r}: remove", call("DELETE", f"/api/deployments/{n}", timeout=120)[0] == 200)
    ok(f"{r}: gone", get(f"http://{HOST}:{port}/")[0] == 0)

def platform():
    # Sites through Caddy
    sites = [{"host": ":8090", "target": "files:Shared"}, {"host": "app.nuvora.test", "target": "port:80", "tls": "internal", "lan_only": True}, {"host": "plain.nuvora.test", "path": "/files", "target": "files:Shared", "tls": "none"}]
    call("PUT", "/api/files/content?path=library/Shared/hello.txt", raw=b"hello from a site")
    r = call("PUT", "/api/sites", {"sites": sites, "email": ""}, timeout=120)
    if ok("sites: save three", r[0] == 200, r[1]):
        time.sleep(2)
        https("while Caddy owns port 443")
        ok("sites: folder on a port", get(f"http://{HOST}:8090/hello.txt", tries=10)[1] == "hello from a site")
        ok("sites: host name and path", get(f"http://{HOST}:8080/files/hello.txt", "plain.nuvora.test")[1] == "hello from a site")
        import socket
        c = ssl.create_default_context(); c.check_hostname = False; c.verify_mode = ssl.CERT_NONE
        try:
            with c.wrap_socket(socket.create_connection((HOST, 443), 10), server_hostname="app.nuvora.test") as s:
                s.sendall(b"GET /api/health HTTP/1.1\r\nHost: app.nuvora.test\r\nConnection: close\r\n\r\n")
                t = s.recv(4096).decode(errors="replace")
        except OSError as e:
            t = str(e)
        ok("sites: HTTPS with the local certificate", " 200 " in t.split("\n")[0], t[:200])
        ok("sites: request log", any(x["path"] == "/hello.txt" for x in call("GET", "/api/sites/requests")[1]))
    ok("sites: configuration cannot be injected", call("PUT", "/api/sites", {"sites": [{"host": "a.test {\n}", "target": "port:80", "tls": "none"}]})[0] == 400)
    call("PUT", "/api/sites", {"sites": [], "email": ""}, timeout=120)
    # A public Git repository
    r = call("POST", "/api/deployments", {"name": "test-git", "runtime": "static", "port": 4120, "git": "https://github.com/octocat/Spoon-Knife.git"})
    if job("git: deploy a public repository", r):
        ok("git: answers", "Fork me" in get(f"http://{HOST}:4120/", tries=5)[1], get(f"http://{HOST}:4120/"))
    call("DELETE", "/api/deployments/test-git", timeout=120)
    # Documents
    ok("documents: write", call("PUT", "/api/documents/test/one", {"a": 1})[0] == 200)
    ok("documents: read", call("GET", "/api/documents/test/one")[1] == {"a": 1})
    call("DELETE", "/api/documents/test/one")
    ok("documents: gone", call("GET", "/api/documents/test/one")[0] == 404)
    # Routine, delivered to the inbox
    call("POST", "/api/routines", {"name": "Test briefing", "enabled": False, "at": "07:00", "health": True})
    i = next(r["id"] for r in call("GET", "/api/routines")[1] if r["name"] == "Test briefing")
    job("routines: run", call("POST", f"/api/routines/{i}/run"))
    ok("routines: result in the inbox", any(m["title"] == "Test briefing" and "processor" in m["body"] for m in call("GET", "/api/inbox")[1]))
    call("DELETE", f"/api/routines/{i}")
    # Tokens and MCP
    def mint(scope):
        return call("POST", "/api/tokens", {"name": "test-" + scope, "scope": scope})[1].get("token", "")
    def mcp(t, method, params=None):
        return call("POST", "/mcp", {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}, token=t)
    ro, act = mint("mcp-read"), mint("mcp-act")
    names = [t["name"] for t in mcp(ro, "tools/list")[1]["result"]["tools"]]
    ok("mcp: a reading token sees no actions", names and not any(n.endswith("_app") for n in names), names)
    ok("mcp: status has readings", "memory" in mcp(ro, "tools/call", {"name": "status"})[1]["result"]["content"][0]["text"])
    ok("mcp: a reading token cannot act", mcp(ro, "tools/call", {"name": "restart_app", "arguments": {"id": "caddy"}})[1]["result"].get("isError"))
    ok("mcp: an acting token can", not mcp(act, "tools/call", {"name": "restart_app", "arguments": {"id": "caddy"}})[1]["result"].get("isError"))
    ok("mcp: tokens do not open the API", call("GET", "/api/apps", token=act)[0] in (401, 403))
    for t in call("GET", "/api/accounts")[1].get("tokens", []):
        if t["name"].startswith("test-"):
            call("DELETE", f"/api/tokens/{t['id']}")
    ok("mcp: a deleted token is refused", mcp(ro, "tools/list")[0] == 401)
    # Cameras: only network addresses
    ok("cameras: programs refused", call("POST", "/api/cameras", {"name": "x", "source": "exec:id"})[0] == 400)
    if app("go2rtc")["installed"]:
        ok("cameras: add", call("POST", "/api/cameras", {"name": "test", "source": "rtsp://user:secretword@127.0.0.1:1/x"})[0] == 200)
        l = call("GET", "/api/cameras")[1]
        ok("cameras: listed without the password", l["cameras"] and "secretword" not in json.dumps(l), l)
        call("DELETE", "/api/cameras/test")
    ok("cluster: public plain HTTP refused", call("POST", "/api/cluster", {"name": "x", "url": "http://example.com", "token": ""})[0] == 400)
    ok("files: no way out of the library", call("GET", "/api/files/content?path=library/../../etc/passwd")[0] in (400, 403, 404))

def schedules():
    """Things that run by themselves, and messages that leave the machine. Needs go2rtc installed."""
    import http.server, socket, threading
    got = []
    class H(http.server.BaseHTTPRequestHandler):
        def do_POST(s):
            got.append(s.rfile.read(int(s.headers["content-length"])).decode()); s.send_response(200); s.end_headers()
        def do_GET(s):
            s.send_response(200); s.end_headers(); s.wfile.write(b"behind the forward")
        def log_message(s, *_): pass
    w = http.server.HTTPServer(("", 0), H)
    threading.Thread(target=w.serve_forever, daemon=True).start()
    c = socket.create_connection((HOST, 80)); me = c.getsockname()[0]; c.close()
    old = call("GET", "/api/settings")[1].get("notify") or {}
    call("POST", "/api/settings", {"notify": {"kind": "webhook", "url": f"http://{me}:{w.server_port}/hook"}})
    call("POST", "/api/inbox/test")
    for _ in range(15):
        if got: break
        time.sleep(1)
    ok("notifications: a webhook receives the test message", got and "title" in got[0], got)
    ok("notifications: only a real Discord address is taken", call("POST", "/api/settings", {"notify": {"kind": "discord", "url": "https://discord.com.example.org/api/webhooks/1/" + "x" * 68}})[0] == 400
       and call("POST", "/api/settings", {"notify": {"kind": "discord", "url": "https://discord.com/api/webhooks/1/" + "x" * 68}})[0] == 200)
    call("POST", "/api/settings", {"notify": old if old.get("url") else {"kind": "webhook", "url": ""}})
    # A port of the machine leads to a program on another one, and closes again
    old_fw = call("GET", "/api/network")[1].get("firewall", {})
    keep = {"rules": old_fw.get("rules", []), "forwards": []}
    r = call("PUT", "/api/firewall", {**keep, "forwards": [{"proto": "tcp", "port": 8099, "to": me, "to_port": w.server_port}]})
    ok("port forward: add", r[0] == 200, r[1])
    ok("port forward: reaches the other machine", get(f"http://{HOST}:8099/", tries=5)[1] == "behind the forward", get(f"http://{HOST}:8099/"))
    ok("port forward: public targets refused", call("PUT", "/api/firewall", {**keep, "forwards": [{"proto": "tcp", "port": 8099, "to": "8.8.8.8", "to_port": 53}]})[0] == 400)
    call("PUT", "/api/firewall", keep)
    ok("port forward: gone after removal", get(f"http://{HOST}:8099/")[0] == 0)
    # The magic packet is caught on this side of the network.
    p = subprocess.Popen(["sudo", "python3", "-c", "import socket;s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);s.setsockopt(1,6,1);s.bind(('',9));s.settimeout(20);print(s.recv(200).hex())"], stdout=subprocess.PIPE, text=True)
    time.sleep(2)
    call("POST", "/api/wol/02:00:00:aa:bb:cc")
    out = p.communicate()[0].strip()
    ok("wake-on-lan: correct packet on the network", out == "ff" * 6 + "020000aabbcc" * 16, out)
    ok("wake-on-lan: a bad address is refused", call("POST", "/api/wol/nonsense")[0] == 400)
    # Another machine, played by this one
    t = call("POST", "/api/tokens", {"name": "test-node", "scope": "read"})[1]["token"]
    r = add_server("itself", f"https://{HOST}:8443", t)
    ok("cluster: add a machine", r[0] == 200, r[1])
    n = call("GET", "/api/cluster")[1]
    ok("cluster: shows its readings, not its token", n and n[0]["status"].get("memory") and t not in json.dumps(n), n)
    ok("cluster: a wrong token is refused", add_server("no", f"https://{HOST}:8443", "wrong")[0] == 400)
    call("DELETE", "/api/cluster/itself")
    for x in call("GET", "/api/accounts")[1].get("tokens", []):
        if x["name"] == "test-node":
            call("DELETE", f"/api/tokens/{x['id']}")
    # Backup and app update at a time of day
    f, v = "/usr/share/nuvora/applications/go2rtc/app.toml", app("go2rtc")["installed"]["version"]
    sh(f"cp {f} /run/go2rtc.toml && sed -i 's/^version = .*/version = \"{v}-night\"/' {f}")
    now, start = sh("date +%H:%M").strip(), time.time()
    skip = [x["id"] for x in call("GET", "/api/apps")[1] if x["installed"] and x["id"] != "go2rtc"]
    call("PUT", "/api/backups/schedule", {"enabled": True, "at": now, "keep": 2, "skip": skip})
    try:
        for _ in range(90):
            last = call("GET", "/api/backups")[1]["last"] or {}
            if last.get("time", 0) >= start - 5: break
            time.sleep(1)
        ok("schedule: backup ran by itself", last.get("time", 0) >= start - 5 and last.get("failed") == [], last)
        call("POST", "/api/apps/go2rtc/settings", {"settings": {}, "auto_update": True})
        call("PUT", "/api/apps-autoupdate", {"enabled": True, "at": now})
        for _ in range(120):
            if app("go2rtc")["installed"]["version"] == v + "-night": break
            time.sleep(1)
        ok("schedule: app update ran by itself", app("go2rtc")["installed"]["version"] == v + "-night")
        wait_running("go2rtc", "after the scheduled update")
        while any(j["state"] == "running" for j in call("GET", "/api/jobs")[1]):
            time.sleep(1)
        job("schedule: roll back", call("POST", "/api/apps/go2rtc/rollback"))
    finally:
        call("PUT", "/api/backups/schedule", {"enabled": False, "at": "03:00", "keep": 3})
        call("PUT", "/api/apps-autoupdate", {"enabled": False, "at": "04:30"})
        sh(f"mv /run/go2rtc.toml {f}")

PA = "PULSE_SERVER=unix:/run/nuvora-audio/pulse/native PIPEWIRE_RUNTIME_DIR=/run/nuvora-audio "
def audio(**a):
    return call("POST", "/api/audio", a)
def sound():
    job("sound: turn on", audio(do="power", on=True))
    st = lambda: call("GET", "/api/audio")[1]
    ok("sound: is on", st().get("on"), st())
    for n in "ab":
        sh(PA + f"pactl load-module module-null-sink sink_name=test_{n} sink_properties=device.description=Speaker-{n}")
    time.sleep(2)  # a new output first gets the volume it had last time
    names = [o["name"] for o in st()["outputs"]]
    ok("sound: outputs are listed", {"test_a", "test_b"} <= set(names), names)
    audio(do="test", name="test_a", seconds=1); time.sleep(2)  # an output reports a new volume once it has played something
    ok("sound: volume", audio(do="volume", name="test_a", percent=70, muted=False)[0] == 200 and next(o for o in st()["outputs"] if o["name"] == "test_a")["volume"] == 70, st())
    audio(do="volume", name="test_a", percent=100, muted=False); audio(do="volume", name="test_b", percent=100, muted=False)
    ok("sound: unknown output refused", audio(do="volume", name="nothing", percent=5, muted=False)[0] == 400)
    ok("sound: a group needs two speakers", audio(do="group", name="One", members=["test_a"])[0] == 400)
    r = audio(do="group", name="Whole House", members=["test_a", "test_b"])
    ok("sound: make a group", r[0] == 200, r[1])
    g = next((o for o in st()["outputs"] if o["name"] == "group_whole_house"), {})
    ok("sound: the group is an output", g.get("members") == ["test_a", "test_b"] and g["label"] == "Whole House", g)
    ok("sound: make it the default", audio(do="default", name="group_whole_house")[0] == 200 and next(o for o in st()["outputs"] if o["name"] == "group_whole_house")["default"])
    # One recording with speaker a on the left and speaker b on the right, while the group plays.
    j = audio(do="test", name="group_whole_house", seconds=8)
    raw = sh(PA + "bash -c 'timeout 6 pw-record --target 0 --channels 2 --rate 48000 --format s16 -P node.name=rec /tmp/rec.wav & sleep 2; pw-link test_a:monitor_FL rec:input_FL; pw-link test_b:monitor_FL rec:input_FR; wait'; base64 -w0 /tmp/rec.wav; rm -f /tmp/rec.wav")
    job("sound: test sound on the group", j)
    import array, base64
    pcm = array.array("h", base64.b64decode(raw.strip().split("\n")[-1] or "")[44:] [: None])
    left, right = pcm[0::2], pcm[1::2]
    # Beats start after silence. The time between the same beat left and right is the error.
    def starts(x):
        out, quiet = [], 0
        for i, v in enumerate(x):
            if abs(v) > 1500:
                if quiet > 9600: out.append(i)
                quiet = 0
            else: quiet += 1
        return out
    l, r = starts(left), starts(right)
    off = [min((abs(i - k) for k in r), default=10**6) / 48 for i in l]
    if ok("sound: both speakers play", len(l) >= 3 and len(r) >= 3, (len(pcm), len(l), len(r))):
        ok("sound: they play in step", max(off) < 5, off)
        print(f"INFO  sound: largest difference between the speakers {max(off):.2f} ms")
    ok("sound: remove the group", audio(do="ungroup", name="group_whole_house")[0] == 200 and not any(o["name"].startswith("group_") for o in st()["outputs"]))
    ok("sound: looking for speakers without an adapter is explained", (lambda b: "USB adapter" in b["message"])(wait_job(audio(do="scan")))) if not st()["adapters"] else None

PEER = """import json,socket,sys
c=socket.create_connection(("127.0.0.1",int(sys.argv[1])),90); d=sys.argv[3].encode()
c.sendall(json.dumps({"type":sys.argv[2],"data_length":len(d)}).encode()+b"\\n"+d); f=c.makefile("rb"); h=json.loads(f.readline() or "{}")
print(json.dumps({"type":h.get("type"),"data":json.loads(f.read(h.get("data_length") or 0) or "{}")}))"""
def wyoming(port, kind, data, user="root"):
    """One message over the protocol Home Assistant uses, from inside the machine."""
    out = sh(f"setpriv --reuid={user} --clear-groups python3 -c {shlex.quote(PEER)} {port} {kind} {shlex.quote(json.dumps(data))} 2>&1")
    try:
        return json.loads(out.strip().split("\n")[-1])
    except ValueError:
        return {"type": None, "data": out[-300:]}

def tiny_jpeg():
    """A grey picture of 64 x 64 dots, made with the tools of the test system."""
    import base64
    return base64.b64decode("/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/yQALCAABAAEBAREA/8wABgAQEAX/2gAIAQEAAD8A0s8g/9k=")

ASK = """import json,socket,sys,wave
f=wave.open("/run/ask.wav"); c=socket.create_connection(("127.0.0.1",10300),120); p=f.readframes(f.getnframes())
def s(k,d,b=b""):
    d=json.dumps(d).encode(); c.sendall(json.dumps({"type":k,"data_length":len(d),"payload_length":len(b)}).encode()+b"\\n"+d+b)
s("transcribe",{"language":sys.argv[1]}); s("audio-chunk",{"rate":f.getframerate(),"width":2,"channels":1},p); s("audio-stop",{})
r=c.makefile("rb"); h=json.loads(r.readline() or "{}"); print(json.loads(r.read(h.get("data_length") or 0) or "{}").get("text"))"""
def own():
    """The owner's own containers: a stand-in shop made of three images, updates, limits, backup and what a container may not do. Needs --shell and the internet."""
    ident = "own-test-shop"
    if app(ident): call("POST", f"/api/apps/{ident}/remove", {"delete_data": True, "confirm": "delete"}); time.sleep(8)
    get = lambda port, path="/": sh(f"curl -s -m 5 -o - -w '|%{{http_code}}' http://127.0.0.1:{port}{path}")
    inside = lambda part, cmd: sh(f"crun --root /run/nuvora-crun exec {ident}-{part} sh -c {shlex.quote(cmd)} 2>&1")
    # Reading what people copy from a web page
    r = call("POST", "/api/own/import", {"text": "docker run -d --name web -p 80:80 --privileged -v ./html:/usr/share/nginx/html:ro nginx:alpine"})
    ok("own: a docker command fills the form", r[0] == 200 and r[1]["app"]["ports"] == [{"host": 8080, "to": 80, "udp": False}] and any("--privileged" in n for n in r[1]["notes"]), r[1])
    ok("own: nonsense is refused", call("POST", "/api/own/import", {"text": "rm -rf /"})[0] == 400)
    text = """name: Test shop
services:
  web:
    image: docker.io/library/nginx:1.29-alpine
    ports: ["18080:80"]
    environment: {SHOP_PASSWORD: 'it$ a "secret"', SHOP_MODE: open}
    volumes: ["pages:/usr/share/nginx/html"]
    depends_on: [store]
  store:
    image: docker.io/library/postgres:17-alpine
    environment: {POSTGRES_PASSWORD: local-test}
    volumes: ["db:/var/lib/postgresql/data"]
  names:
    image: docker.io/library/busybox:1.37
    command: sh -c "umask 002; echo from inside > /library/note.txt; echo own > /pages/own.html; trap 'exit 0' TERM; nc -u -l -p 5353 -e cat & while true; do sleep 1; done"
    ports: ["15353:5353/udp"]
    volumes: ["pages:/pages"]
"""
    r = call("POST", "/api/own/import", {"text": text}); form = r[1]["app"]
    ok("own: a Compose file fills the form", r[0] == 200 and [p["name"] for p in form["parts"]] == ["web", "store", "names"] and form["port"] == 18080, r[1])
    form["parts"][2]["folders"].append({"name": "Shop", "path": "/library", "media": True})
    for what, change in (("a port of the system", lambda f: f["ports"][0].update(host=8443)), ("a folder of the system", lambda f: f["parts"][0]["folders"][0].update(path="/proc")), ("a way out of its data", lambda f: f["parts"][0]["folders"][0].update(name="../../etc")),
                         ("a unit file in the name", lambda f: f.update(name="x\nExecStart=/bin/sh")), ("the id of another app", lambda f: f.update(id="jellyfin")), ("an image that does not exist", lambda f: f["parts"][0].update(image="docker.io/library/nginx:no-such-tag"))):
        bad = json.loads(json.dumps(form)); bad["name"] = "Test refused"; change(bad); r = call("PUT", "/api/own", bad); why = r[1]
        if r[0] == 200 and "job" in r[1]:
            for _ in range(60):
                j = next(j for j in call("GET", "/api/jobs")[1] if j["id"] == r[1]["job"])
                if j["state"] != "running": break
                time.sleep(1)
            r = (400 if j["state"] == "failed" else 200,); why = j["message"]
        ok(f"own: refused: {what}", r[0] == 400 and not app("own-test-refused"), why)
    r = call("PUT", "/api/own", form)
    if not job("own: install three containers", r): return
    ok("own: known as an app", app(ident)["state"] == "running" and app(ident)["method"] == "container", app(ident))
    ok("own: its page", "Welcome to nginx" in get(18080) and get(18080).endswith("|200"), get(18080)[-200:])
    r = inside("web", "env; id -u; cat /proc/1/uid_map; nproc")
    ok("own: variables arrive as they were written", 'SHOP_PASSWORD=it$ a "secret"' in r and "SHOP_MODE=open" in r, r)
    secrets = [sh(c) for c in ("cat /data/nuvora/system/own/*.toml /data/nuvora/system/apps/own-test-shop.json /run/systemd/system/nuvora-app-own-*", "ps axww")]
    ok("own: the secret is in no file and no list of programs", all('a "secret"' not in x and "local-test" not in x for x in secrets) and "sealed:" in secrets[0])
    r = call("GET", f"/api/own/{ident}")[1]; ok("own: and is not shown again", r["app"]["parts"][0]["env"] == {"SHOP_PASSWORD": "", "SHOP_MODE": "open"} and "web.SHOP_PASSWORD" in r["hidden"], r)
    r = inside("web", "nc -z store 5432 && echo reached; wget -qO- http://localhost | head -c 60")
    ok("own: containers find each other by name", "reached" in r and "<!DOCTYPE" in r, r)
    import socket
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as c:
        c.settimeout(5); c.sendto(b"over udp", (HOST, 15353))
        try: back = c.recv(100)
        except OSError as e: back = e
    ok("own: UDP from the network", back == b"over udp", back)
    with socket.socket() as c:
        c.settimeout(3); ok("own: what was not opened stays closed", c.connect_ex((HOST, 5432)) != 0)
    # Nothing here belongs to root outside, and nothing outside can be reached.
    r = sh("ps -eo user:20,uid,args | grep -E 'nginx: |postgres|nc -u' | grep -v grep")
    ok("own: root inside is nobody outside", r and all(int(l.split()[1]) >= 600000000 for l in r.strip().splitlines()), r)
    r = inside("names", "id -u; mount -t tmpfs x /mnt && echo BAD; mknod /tmp/x b 8 0 && echo BAD; chroot /proc/1/root ls /data 2>/dev/null && echo BAD; echo x > /proc/sys/kernel/hostname && echo BAD; cat /proc/kcore 2>/dev/null | head -c1 | grep . && echo BAD; "
               "ls /dev; ls /run/nuvora /data 2>/dev/null && echo BAD; dmesg 2>/dev/null | head -1 | grep . && echo BAD; echo 1 > /sys/kernel/x && echo BAD; unshare -r true 2>/dev/null && echo BAD; ls /sys/class/net")
    ok("own: no way to more rights", "BAD" not in r and r.startswith("0"), r)
    r = inside("names", f"for p in 10300 10301 10302 8990 53; do nc -z -w1 127.0.0.1 $p && echo BAD $p; nc -z -w1 10.213.0.1 $p && echo BAD $p; done; nc -z -w3 1.1.1.1 443 && echo out; nslookup example.com | tail -3")
    ok("own: reaches the internet, but no inner service of this machine", "BAD" not in r and "out" in r and "Address" in r, r)
    ok("own: and the dashboard is only what every device in the network gets", "|401" in inside("web", f"curl -sk -m5 -w '|%{{http_code}}' https://{HOST}:8443/api/apps"), "")
    r = sh("ls -ln /data/media/Shop"); ok("own: files in the media library belong to everybody who shares it", f" {sh('getent group media | cut -d: -f3').strip()} " in r and "rw-rw" in r and "note.txt" in r, r)
    call("PUT", f"/api/apps/{ident}/gate", {"gate": "change"}); time.sleep(2)
    def outside(head):
        import http.client
        c = http.client.HTTPSConnection(HOST, 18080, timeout=10, context=TLS); c.request("GET", "/", headers=head); r = c.getresponse(); return r.status, r.read()
    r = (outside({}), outside({"Cookie": cookie})); ok("own: its page can ask for a sign-in", r[0][0] == 401 and r[1][0] == 200 and app(ident)["installed"]["gate"] == 2, r)
    call("PUT", f"/api/apps/{ident}/gate", {"gate": "off"})
    ok("own: a shared folder", get(18080, "/own.html").startswith("own"))
    # Changes
    form = call("GET", f"/api/own/{ident}")[1]["app"]; form["parts"][0]["env"]["SHOP_MODE"] = "closed"; form["parts"][0]["memory_mb"] = 200; form["ports"][0]["host"] = 18081; form["port"] = 18081
    job("own: change it", call("PUT", "/api/own", form))
    r = inside("web", "env"); ok("own: the secret stays, the rest is new", 'it$ a "secret"' in r and "SHOP_MODE=closed" in r, r)
    ok("own: another port", get(18081).endswith("|200") and get(18080).endswith("|000") and sh("systemctl show -P MemoryMax nuvora-app-own-test-shop-web").strip() == str(200 << 20), (get(18081)[-9:], get(18080)))
    ok("own: another app cannot take its port", call("POST", "/api/deployments", {"name": "clash", "runtime": "static", "git": "https://example.com/x", "port": 18081})[0] in (200, 400))
    # A newer image, one that does not start, and the way back
    old = app(ident)["installed"]["version"]
    form["parts"][0]["image"] = "docker.io/library/nginx:1.30-alpine"
    job("own: a newer image", call("PUT", "/api/own", form)); v = app(ident)["installed"]
    ok("own: another version, the old one is kept", v["version"] != old and v["previous"] == old and "own.html" in inside("web", "ls /usr/share/nginx/html"), v)
    r = call("POST", f"/api/own/{ident}/check"); ok("own: look for newer images", r[0] == 200 and r[1] == {"newer": False}, r[1])
    job("own: go back", call("POST", f"/api/apps/{ident}/rollback")); ok("own: the older image runs", app(ident)["installed"]["version"] == old and get(18081).endswith("|200"))
    bad = json.loads(json.dumps(form)); bad["parts"][0]["command"] = ["/bin/false"]; bad["parts"][0]["image"] = "docker.io/library/nginx:1.29-alpine-slim"
    r = call("PUT", "/api/own", bad)
    for _ in range(400):
        j = next(j for j in call("GET", "/api/jobs")[1] if j["id"] == r[1]["job"])
        if j["state"] != "running": break
        time.sleep(1)
    ok("own: an image that does not start is undone", j["state"] == "failed" and get(18081).endswith("|200"), j)
    # Backup, and a machine that has never seen this app
    inside("store", "psql -U postgres -c 'create table t(x int); insert into t values (42)'")
    job("own: back up", call("POST", "/api/backups", {"id": ident})); f = next(f for f in call("GET", "/api/backups")[1]["files"] if f["app"] == ident)
    job("own: remove with data", call("POST", f"/api/apps/{ident}/remove", {"delete_data": True, "confirm": "delete"}))
    ok("own: nothing is left", not app(ident) and sh(f"ls /data/apps | grep own-; ip netns; ls /run/systemd/system | grep own-; ls /data/nuvora/system/own").strip() == "", sh("ip netns; ls /run/systemd/system | grep own-"))
    # Another app takes the first range of numbers, so the files have to change hands.
    other = {"name": "Test other", "parts": [{"name": "a", "image": "docker.io/library/busybox:1.37", "command": ["sleep", "100000"]}]}
    job("own: an app without a port", call("PUT", "/api/own", other))
    job("own: restore where it is not known", call("POST", "/api/backups/restore", {"id": ident, "file": f["file"]}))
    r = ""
    for _ in range(20):
        r = inside("store", "psql -U postgres -tc 'select x from t'; stat -c %u /var/lib/postgresql/data")
        if "42" in r: break
        time.sleep(1)
    ok("own: with its data and other numbers", "42" in r and "70" in r and "own" in get(18081, "/own.html") and sh(f"stat -c %u /data/apps/{ident}/data/pages").strip() == str(600000000 + 65536), r)
    ok("own: apps cannot reach each other", "BAD" not in inside("web", "curl -s -m2 telnet://10.213.0.2:80 && echo BAD; true"))
    t0 = time.time(); sh(f"systemctl stop nuvora-app-{ident}.target; for i in $(seq 60); do systemctl is-active -q nuvora-app-{ident}-web nuvora-app-{ident}-store nuvora-app-{ident}-names || break; sleep 0.5; done"); ok("own: programs end when they are asked to", time.time() - t0 < 25 and "timeout" not in sh(f"journalctl -q -o cat -u nuvora-app-{ident}-web -n 5"), time.time() - t0)
    for x in (ident, "own-test-other"): job(f"own: remove {x}", call("POST", f"/api/apps/{x}/remove", {"delete_data": True, "confirm": "delete"}))
    sh("rm -rf /data/media/Shop")

def elsewhere():
    """AI work on other machines: a provider, a Wyoming server, and this server itself in the part of another NuvoraOS."""
    import socket, fake_model, re
    fake, wy = fake_model.Fake(), fake_model.Wyoming()
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as c:
        c.connect((HOST, 80)); my = c.getsockname()[0]
    me = f"http://{my}:{fake.port}/v1"
    put = lambda job, **k: call("PUT", "/api/ai/places", {"job": job, "place": {"kind": "", "to": "", "model": "", "voice": "", "fallback": False, **k}})
    place = lambda job: next(j for j in call("GET", "/api/ai/places")[1]["jobs"] if j["job"] == job)
    runs = lambda: wyoming(10300, "nuvora-status", {})["data"].get("jobs", {})
    # What the program holds itself, without files that the system merely keeps at hand.
    memory = lambda: int(sh("sed -n 's/^anon //p' /sys/fs/cgroup$(systemctl show -P ControlGroup nuvora-app-voice-speech)/memory.stat").strip() or 0) >> 20
    ask = lambda lang="en": sh(f"python3 -c {shlex.quote(ASK)} {lang}").strip()
    r = call("PUT", "/api/ai/providers", [{"name": "One", "url": me, "key": fake_model.KEY, "model": "fake-small", "api": "openai"}, {"name": "Two", "url": me, "key": fake_model.KEY, "model": "fake-large", "api": "anthropic"}])
    ok("elsewhere: two providers", r[0] == 200, r[1])
    r = call("POST", "/api/tokens", {"name": "elsewhere", "scope": "ai"}); t = r[1].get("token", "")
    ok("elsewhere: a token for the other server", bool(t), r)
    # The overview, which adding a server asks for, is open to every account.
    r = add_server("mirror", a.base, t); ok("elsewhere: another NuvoraOS", r[0] == 200, r[1])
    for job, k, why in (("engine_wake", dict(kind="provider", to="One"), "the microphone does not go to providers"), ("engine", dict(kind="provider", to="Two"), "Anthropic has no speech"), ("engine", dict(kind="provider", to="Nobody"), "an unknown provider"),
                        ("engine", dict(kind="wyoming", to="8.8.8.8:10300"), "an open protocol only at home"), ("engine", dict(kind="wyoming", to="nas"), "an address without a port"), ("cleaning", dict(kind="server", to="mirror"), "an unknown job")):
        ok(f"elsewhere: refused: {why}", put(job, **k)[0] == 400)
    # Pictures
    for who in ("One", "Two"):
        put("vision", kind="provider", to=who); r = call("POST", "/api/ai/vision", raw=tiny_jpeg())
        ok(f"elsewhere: provider {who} names what is in a picture", r[0] == 200 and [o["label"] for o in r[1]["objects"]] == ["person", "dog"], (r[1], fake.bad))
    put("vision", kind="server", to="mirror"); r = call("POST", "/api/ai/vision", raw=tiny_jpeg())
    if app("npu-vision")["installed"]: ok("elsewhere: another NuvoraOS looks at a picture", r[0] == 200 and "objects" in r[1], r[1])
    else: ok("elsewhere: the other side says what is wrong", r[0] == 502 and "not running" in r[1]["error"], r[1])
    put("vision")
    # The language model of another server, and this one taking over
    old = call("GET", "/api/agent")[1]["settings"]
    r = call("POST", "/api/ai/chat", {"provider": "server:mirror", "messages": [{"role": "user", "content": "hello"}]})
    r = (r[1] if isinstance(r[1], bytes) else str(r[1]).encode()).decode()
    ok("elsewhere: the language model of another server is asked", '"content"' in r if app("llama").get("state") == "running" else "not running" in r, r[:300])
    ok("elsewhere: no other address gets the key", call("GET", "/api/ai/places")[0] == 200 and t not in json.dumps([call("GET", x)[1] for x in ("/api/ai/places", "/api/ai", "/api/cluster", "/api/devices")]))
    r = wyoming(10302, "nuvora-where", {"job": "engine"}); ok("elsewhere: only the Voice app may hand over sound", r["type"] is None, r)
    r = wyoming(10302, "nuvora-where", {"job": "engine"}, user=2156); ok("elsewhere: and it does", r["type"] == "nuvora-where" and r["data"]["away"] is False, r)
    v1 = lambda path, token=t, **k: call("POST", "/v1/" + path, token=token, **k)
    ok("elsewhere: speech for others needs a token", v1("audio/speech", token="x" * 40, body={"input": "a"})[0] == 401)
    if app("voice")["installed"]:
        spoken("What time is it?", "ask")
        full = ask(); before = memory()
        ok("elsewhere: at first everything runs here", re.search("time", full.lower()) and runs().get("engine", {}).get("on"), (full, runs()))
        put("engine", kind="provider", to="One", model="whisper-x"); r = ask()
        ok("elsewhere: a provider recognises speech", r == "words from the provider" and fake.sound[-1]["language"] == "en" and fake.sound[-1]["model"] == "whisper-x" and fake.sound[-1]["seconds"] > 0.5, (r, fake.sound, fake.bad))
        ok("elsewhere: its model here is gone from memory", "engine" not in runs() and memory() < before - 100, (before, memory(), runs()))
        print(f"INFO  elsewhere: memory of the speech service {before} MB, without its speech recognition {memory()} MB")
        fake.down = True
        r = ask(); ok("elsewhere: without a replacement a failure is a failure", r == "None" and place("engine")["last"]["ok"] is False and "switched off" in place("engine")["last"]["why"], (r, place("engine")))
        put("engine", kind="provider", to="One", fallback=True); r = ask()
        ok("elsewhere: this server takes over", "time" in r.lower() and runs().get("engine", {}).get("on"), r)
        fake.down = False; r = ask(); ok("elsewhere: and gives the work back", r == "words from the provider" and "engine" not in runs(), r)
        put("engine", kind="wyoming", to=f"{my}:{wy.port}"); r = ask()
        ok("elsewhere: a Wyoming server recognises speech", r == "words from wyoming" and wy.heard[-1][1] > 0.5, (r, wy.heard))
        put("engine", kind="server", to="mirror"); r = ask()
        ok("elsewhere: another NuvoraOS recognises speech", "time" in r.lower() and place("engine")["last"]["ok"], (r, place("engine")))
        r = call("POST", "/api/ai/places/test", {"job": "engine"}, timeout=120); ok("elsewhere: the test button", r[0] == 200 and "time" in r[1]["heard"].lower(), r[1])
        put("engine")
        # Voices
        put("engine_voice", kind="provider", to="One", voice="nova"); r = call("POST", "/api/ai/places/test", {"job": "engine_voice"})
        ok("elsewhere: a provider speaks", r[0] == 200 and r[1]["sound_s"] == 1.0 and fake.sound[-1]["voice"] == "nova", (r[1], fake.sound[-1:]))
        n = len(fake.sound); sound = wyoming(10300, "synthesize", {"text": "Hello there."})
        ok("elsewhere: answers are spoken there", sound["type"] == "audio-start" and sound["data"]["rate"] == 24000 and len(fake.sound) == n + 1, (sound, fake.sound[-1:]))
        put("engine_voice", kind="wyoming", to=f"{my}:{wy.port}"); sound = wyoming(10300, "synthesize", {"text": "Hello there."})
        ok("elsewhere: a Wyoming server speaks", sound["type"] == "audio-start" and sound["data"]["rate"] == 16000 and wy.said, sound)
        put("engine_voice", kind="server", to="mirror"); r = call("POST", "/api/ai/places/test", {"job": "engine_voice"}, timeout=120)
        ok("elsewhere: another NuvoraOS speaks", r[0] == 200 and 0.5 < r[1]["sound_s"] < 6, r[1])
        put("engine_voice", kind="provider", to="One", fallback=True); fake.down = True; sound = wyoming(10300, "synthesize", {"text": "Hello there."}); fake.down = False
        ok("elsewhere: a voice here takes over", sound["type"] == "audio-start" and sound["data"]["rate"] == 22050, sound)
        put("engine_voice")
        # What this server offers others
        code, w, _ = v1("audio/speech", body={"model": "x", "input": "The washing machine is finished.", "voice": "alan"}, timeout=120)
        ok("elsewhere: speech for other programs", code == 200 and w[:4] == b"RIFF" and len(w) > 30000, (code, w[:200]))
        b = b"--x\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nany\r\n--x\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n" + w + b"\r\n--x--\r\n"
        q = urllib.request.Request(a.base + "/v1/audio/transcriptions", b, {"Content-Type": "multipart/form-data; boundary=x", "Authorization": "Bearer " + t})
        with urllib.request.urlopen(q, timeout=120, context=TLS) as f: r = json.loads(f.read())
        ok("elsewhere: recognition for other programs", "washing machine" in r["text"].lower(), r)
        # Wake words: this server's microphone, listened to through the way for other servers
        virtual_devices(); voice_settings(wake="none", wake_words="Hey Nuvora", language="en")
        st = lambda: call("GET", "/api/voice/wake")[1]
        end = time.time() + 400
        while time.time() < end and (st().get("practising") or not st().get("listening")): time.sleep(2)
        ok("elsewhere: wake words go to another NuvoraOS", put("engine_wake", kind="server", to="mirror")[0] == 200)
        end = time.time() + 60
        while time.time() < end and "engine_wake" in runs(): time.sleep(2)
        time.sleep(4); log = sh("journalctl -u nuvora-app-voice-speech -o cat --no-pager -n 6")
        ok("elsewhere: it listens there", "on another machine" in log and st().get("listening"), log)
        for n in range(4):
            spoken("Hey Nuvora.", "own", "kristin"); t0 = int(time.time()) - 1; play_and_listen(["own"], 7)
            if (st()["last"] or {}).get("at", 0) >= t0: break
        ok(f"elsewhere: a wake word is heard there (try {n + 1})", (st()["last"] or {}).get("word") == "Hey Nuvora" and st()["last"]["at"] >= t0, (st(), sh("journalctl -u nuvora-app-voice-speech -u nuvorad -o cat --no-pager -n 12")))
        put("engine_wake"); end = time.time() + 60
        while time.time() < end and "engine_wake" not in runs(): time.sleep(2)
        ok("elsewhere: and here again", "engine_wake" in runs(), runs()); voice_settings(wake="okay_nabu", wake_words="", language="en")
    for j in ("engine", "engine_indic", "engine_voice", "engine_wake", "vision"): put(j)
    call("DELETE", "/api/cluster/mirror"); call("PUT", "/api/ai/providers", []); call("PUT", "/api/agent", old)
    ok("elsewhere: every request was as the services want it", not [x for x in fake.bad if "max_completion_tokens" not in x], fake.bad)

def agent():
    """The agent with stand-in models: both protocols, every kind of tool, its locks, and switching it on and off."""
    import socket, fake_model
    fake = fake_model.Fake()
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as c:
        c.connect((HOST, 80)); me = f"http://{c.getsockname()[0]}:{fake.port}"
    old = call("GET", "/api/agent")[1]["settings"]
    base = {**old, "on": False, "servers": [], "commands": [], "prompt": "", "search": {"kind": "", "url": "", "key": ""}}
    put = lambda **k: call("PUT", "/api/agent", {**base, **k})
    def engine():
        t = sh("cat $(find /data/apps/homeassistant -name assist_pipeline.pipelines -path '*.storage*' | head -1)")
        d = json.loads(t or '{"data":{}}')["data"]
        return next((i["conversation_engine"] for i in d.get("items", []) if i["name"] == "NuvoraOS"), None)
    ok("agent: off on a new system", old["on"] is False, old)
    ok("agent: off, so it does not answer by voice", wyoming(10301, "transcript", {"text": "hello", "language": "en"})["type"] == "not-handled")
    r = call("PUT", "/api/ai/providers", [{"name": "One", "url": me + "/v1", "key": fake_model.KEY, "model": "fake-small", "api": "openai"}, {"name": "Two", "url": me + "/v1", "key": fake_model.KEY, "model": "fake-large", "api": "anthropic"}])
    ok("agent: two providers", r[0] == 200, r[1])
    ok("agent: keys are never shown", fake_model.KEY not in json.dumps([call("GET", "/api/ai")[1], call("GET", "/api/agent")[1]]))
    r = call("POST", "/api/ai/providers/models", {"name": "One", "url": me + "/v1", "key": "", "model": "", "api": "openai"})
    ok("agent: finds the models of a provider", r[1] == ["fake-large", "fake-small"], r[1])
    def chat(text, who, talk, tools=True):
        code, b, _ = call("POST", "/api/ai/chat", {"provider": who, "tools": tools, "talk": talk, "messages": [{"role": "user", "content": text}]}, timeout=120)
        v = [json.loads(l[6:]) for l in (b.decode() if isinstance(b, bytes) else str(b)).split("\n") if l.startswith("data: {")]
        return {"text": "".join(x["choices"][0]["delta"].get("content", "") for x in v if "choices" in x), "steps": [x["tool"] for x in v if "tool" in x], "error": next((x["error"] for x in v if "error" in x), None), "code": code}
    ok("agent: settings", put(server_act=True, home_all=True, servers=[{"name": "extra", "url": me + "/mcp", "key": "tool-key", "on": True}])[0] == 200)
    for who in ("One", "Two"):
        r = chat("hello", who, "a" + who, tools=False); ok(f"agent {who}: plain answer", r["text"] == "Fake answer to: hello", (r, fake.bad))
        r = chat('use server_ then use extra_echo {"text": "ping"}', who, "b" + who)
        ok(f"agent {who}: two tools, one after the other", len(r["steps"]) == 2 and all(x["ok"] for x in r["steps"]) and "echo ping" in r["text"], (r, fake.bad))
        r = chat("hello again", who, "b" + who); ok(f"agent {who}: the conversation goes on", r["text"].endswith("Fake answer to: hello again"), (r, fake.bad))
        r = chat("use no_such_tool", who, "c" + who); ok(f"agent {who}: an unknown tool is an error the model sees", r["steps"] and not r["steps"][0]["ok"] and "no tool" in r["text"], (r, fake.bad))
    names = {t["name"] for t in call("GET", "/api/agent/tools")[1]["tools"]}
    ok("agent: tool list", {"web_read", "remember", "extra_echo", "home_action"} <= names, names)
    print(f"INFO  agent: {len(names)} tools: {' '.join(sorted(names))}")
    r = chat('use web_read {"url": "https://example.com/"}', "One", "web")
    ok("agent: reads a web page", "Example Domain" in r["text"], r)
    r = chat('use home_action {"action": "homeassistant.restart", "data": {}}', "One", "web")
    ok("agent: after a web page, tools that act are locked", not r["steps"][0]["ok"] and "locked" in r["text"], r)
    for u in ("http://127.0.0.1/", f"http://{HOST}/", "http://localhost:8123/", "http://[::1]/", me + "/v1/models"):
        r = chat("use web_read " + json.dumps({"url": u}), "One", "inside")
        ok(f"agent: {u.replace(me, 'http://own-network')} is refused", r["steps"] and not r["steps"][0]["ok"], r)
    if app("searxng")["installed"]:
        r = chat('use web_search {"query": "Debian Linux"}', "One", "find")
        ok("agent: searches the web", r["steps"][0]["ok"] and "http" in r["text"], r)
    r = chat('use remember {"fact": "The cat is called Pixel."}', "One", "note")
    ok("agent: remembers a fact", "The cat is called Pixel." in call("GET", "/api/agent")[1]["notes"], r)
    call("PUT", "/api/agent/notes", [])
    if app("homeassistant")["installed"]:
        r = chat('use home_find {"query": "sun"}', "Two", "home"); ok("agent: finds entities", "sun.sun" in r["text"], r)
        r = chat('use home_action {"action": "persistent_notification.create", "data": {"message": "from the agent", "notification_id": "agent_test"}}', "Two", "home")
        ok("agent: runs a Home Assistant action", r["steps"][0]["ok"], r)
        r = chat('use home_automation {"id": "agent_test", "alias": "Agent test", "triggers": [{"trigger": "sun", "event": "sunset"}], "actions": [{"action": "persistent_notification.create", "data": {"message": "x"}}]} then use home_find {"query": "agent_test"}', "Two", "home")
        ok("agent: makes an automation", r["steps"][0]["ok"] and "automation.agent_test" in r["text"], r)
        ok("agent: gets the tools Home Assistant offers assistants", any("HassTurnOn" in n for n in names), names)
        # Only Home Assistant's own MCP server: a list is made, changed and read with nothing else allowed.
        put(web=False, server=False, notes=False); see = call("GET", "/api/agent/tools")[1]; only = {t["name"]: t for t in see["tools"]}
        ok("agent: Home Assistant's MCP server is connected", see["home"].get("ok") and see["home"]["tools"] == sum("resource" not in n for n in only) and see["home"]["prompts"] >= 1, see["home"])
        ok("agent: nothing else is left", all(t["from"] == "Home Assistant" for t in only.values()), only.keys())
        sh("true"); live = next((n for n in only if n.endswith("GetLiveContext")), None); off = next(n for n in only if n.endswith("HassTurnOff"))
        r = chat(f'use {next(n for n in only if n.endswith("HassTurnOn"))} {{"name": "No such lamp"}}', "One", "mcp")
        ok("agent: a tool over MCP answers, also when it cannot do it", r["steps"] and r["steps"][0]["tool"].endswith("HassTurnOn") and "no tool called" not in r["text"], r)
        ok("agent: the model learns what Home Assistant says about the house", "Home Assistant says about the house" in fake.system, fake.system[:400])
        if "home_resource" in only:
            r = chat('use home_resource {"uri": "homeassistant://assist/context-snapshot"}', "One", "mcp"); ok("agent: reads a document of Home Assistant", r["steps"][0]["ok"], r)
        print(f"INFO  agent: over MCP: {see['home']}, live context: {live}")
        ok("agent: one tool can be switched off", call("PUT", "/api/agent/tools", {"name": off, "on": False})[0] == 200)
        chat("hello", "One", "mcp2"); ok("agent: the model does not know it any more", off not in fake.tools and len(fake.tools) == len(only) - 1, fake.tools)
        ok("agent: the list still shows it", next(t for t in call("GET", "/api/agent/tools")[1]["tools"] if t["name"] == off)["on"] is False)
        put(server_act=True, home_all=True)
    # The switch: Home Assistant is told who answers, and told again when it goes back.
    before = engine()
    cmds = [{"phrases": ["good night {who}"], "kind": "say", "text": "Sleep well, {who}."}, {"phrases": ["{x}"], "kind": "say", "text": "x"}]
    ok("agent: a command of only a slot is refused", put(commands=cmds)[0] == 400)
    r = put(on=True, provider="Two", commands=cmds[:1])
    if "job" in r[1]: job("agent: turn on", r, 300)
    else: ok("agent: turn on", r[0] == 200, r[1])
    if app("voice")["installed"] and app("homeassistant")["installed"]:
        end = time.time() + 40  # Home Assistant writes its files a little later
        while time.time() < end and engine() in (before, None): time.sleep(2)
        ok("agent: Home Assistant uses it", engine() not in (before, None), (before, engine()))
    r = wyoming(10301, "transcript", {"text": "Good night, Anna.", "language": "en"})
    ok("agent: a command of the owner answers by itself", r["type"] == "handled" and r["data"]["text"] == "Sleep well, anna.", r)
    r = wyoming(10301, "transcript", {"text": "how are you", "language": "en", "context": {"conversation_id": "1"}})
    ok("agent: the model answers everything else", r["type"] == "handled" and "how are you" in r["data"]["text"], r)
    r = wyoming(10301, "transcript", {"text": "hello", "language": "en"}, user=2160)
    ok("agent: other apps cannot talk to it", r["type"] is None, r)
    r = call("GET", "/api/agent/runs")[1]; ok("agent: latest answers", r and r[0]["from"] == "voice", r[:1])
    r = put(on=False)
    if "job" in r[1]: job("agent: turn off", r, 300)
    end = time.time() + 40
    while time.time() < end and engine() != before: time.sleep(2)
    ok("agent: Home Assistant's own assistant is back", engine() == before, (before, engine()))
    ok("agent: off again, it does not answer", wyoming(10301, "transcript", {"text": "Good night, Anna.", "language": "en"})["type"] == "not-handled")
    ok("agent: every request was as the services want it", not [x for x in fake.bad if "max_completion_tokens" not in x], fake.bad)
    call("PUT", "/api/ai/providers", []); put(provider="")

def machine():
    """Drives, remote drives, memory and the small display. Needs --shell."""
    s = call("GET", "/api/storage")[1]
    ok("storage: says what is used and what is possible", isinstance(s.get("drives"), list) and s["memory"]["smallest_mb"] > 0 and "places" in s, s)
    for what, op in {"another system drive": {"do": "format", "device": "sda", "fs": "ext4", "label": "x", "confirm": "erase", "seen": 0}, "a path": {"do": "mount", "device": "../sda"}}.items():
        ok(f"storage: {what} is refused", call("POST", "/api/storage/drive", op)[0] == 400)
    ok("disk memory: an unknown place is refused", call("PUT", "/api/storage/memory", {"memory": {"on": True, "place": "drive:none", "size_mb": 512}})[0] == 400)
    ok("disk memory: more than the card allows is refused", call("PUT", "/api/storage/memory", {"memory": {"on": True, "place": "card", "size_mb": 900000}})[0] == 400)
    ok("moving an app that is not installed is refused", (lambda r: r[0] >= 400 or wait_job(r)["state"] == "failed")(call("POST", "/api/storage/move", {"what": "nothing", "device": "sda1"})))
    p = call("GET", "/api/panel")[1]
    ok("display: off at first, with settings", p["saved"]["on"] is False and p["saved"]["seconds"] >= 2, p)
    ok("display: brightness has limits", call("PUT", "/api/panel", {**p["saved"], "brightness": 101})[0] == 400)
    ok("display: only known pages", call("PUT", "/api/panel", {**p["saved"], "pages": ["../x"]})[0] == 400)
    r = call("PUT", "/api/panel", {**p["saved"], "on": True, "brightness": 30})
    if call("GET", "/api/overview")[1]["pc"]:
        ok("display: a machine without pins says so", r[0] == 400 and "pins" in str(r[1]), r)
    else:
        ok("display: without its bus it waits for a restart", r[1].get("restart") is True, r)
        ok("display: remembered", call("GET", "/api/panel")[1]["saved"]["brightness"] == 30)
    call("PUT", "/api/panel", {**p["saved"], "on": False})
    far = lambda **r: {"dir": "self", "kind": "sftp", "host": "127.0.0.1", "folder": "/data/home/admin", "user": "admin", **r}
    put = lambda r, pw="": call("PUT", "/api/storage/remote", {"remote": r, "password": pw}, timeout=120)
    for what, r in {"options in the address": far(host="-oProxyCommand=x"), "a path as the name": far(dir="../etc"), "a server that was not confirmed": far(), "options in the user": far(kind="smb", folder="x", user="a,sec=none")}.items():
        ok(f"remote drives: {what} is refused", put(r)[0] == 400)
    i = call("POST", "/api/storage/remote-identity", {"host": "127.0.0.1"})[1]
    if ok("remote drives: the identity of the server", i.get("fingerprint", "").startswith("SHA256:"), i):
        ok("remote drives: not without its key", put(far(host_key=i["host_key"]))[0] == 400)
        old = call("GET", "/api/settings")[1]["ssh_keys"]; call("POST", "/api/settings", {"ssh_keys": old + [i["own_key"]]})
        sh("mkdir -p /data/home/admin && echo from-afar > /data/home/admin/far.txt && chown -R admin: /data/home/admin")
        r = put(far(host_key=i["host_key"], library=True)); ok("remote drives: connect", r[0] == 200, r[1])
        ok("remote drives: files in the file manager", call("GET", "/api/files/content?path=drives/self/far.txt")[1] == b"from-afar\n")
        ok("remote drives: and in the media library", call("GET", "/api/files/content?path=library/self/far.txt")[1] == b"from-afar\n")
        ok("remote drives: writing", call("PUT", "/api/files/content?path=drives/self/back.txt", raw=b"hello")[0] == 200 and sh("cat /data/home/admin/back.txt") == "hello")
        ok("remote drives: the program has no rights", sh("ps -eo user:20,comm | grep sshfs").startswith("nuvora-remote"))
        l = call("GET", "/api/storage/remote")[1]; ok("remote drives: listed with room and without secrets", l and l[0]["state"]["space"]["total"] > 0 and "password" not in json.dumps(l), l)
        sh("systemctl restart nuvora-helper"); time.sleep(3)
        ok("remote drives: stay when the service restarts", "far.txt" in sh("ls /media/self"))
        ok("remote drives: disconnect", call("DELETE", "/api/storage/remote/self", timeout=60)[0] == 200 and "far.txt" in sh("ls /data/home/admin") and "self" not in sh("ls /media /data/media"))
        call("POST", "/api/settings", {"ssh_keys": old})
    ok("the text console and display programs are there", sh("ls /usr/lib/nuvora/nuvora-console /usr/lib/nuvora/nuvora-panel").count("nuvora-") == 2)

def terminal(session, line, wait=8):
    """Types one line into the dashboard terminal of a session and returns what came back. Speaks WebSocket itself."""
    import base64, os, re, struct
    code, b, _ = call("POST", "/api/terminal", {}, session=session)
    if code != 200: return b.get("error", str(b))
    host, port = urllib.parse.urlsplit(a.base).hostname, urllib.parse.urlsplit(a.base).port
    c = TLS.wrap_socket(socket.create_connection((host, port), 10), server_hostname=host)
    c.sendall((f"GET /api/terminal/socket?ticket={b['ticket']}&cols=200&rows=50 HTTP/1.1\r\nHost: {host}:{port}\r\nOrigin: {a.base}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n"
               f"Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\nCookie: {session}\r\n\r\n").encode())
    def send(kind, d):
        mask = os.urandom(4)
        c.sendall(bytes([0x80 | kind]) + (bytes([0x80 | len(d)]) if len(d) < 126 else bytes([0xfe]) + struct.pack(">H", len(d))) + mask + bytes(x ^ mask[i % 4] for i, x in enumerate(d)))
    got, end, sent = b"", time.time() + wait, False
    c.settimeout(1)
    while time.time() < end:
        try:
            d = c.recv(65536)
            if not d: break
            got += d
        except (TimeoutError, ssl.SSLError):
            if not sent:
                send(2, line.encode() + b"; echo do''ne\n"); sent = True
        if b"done" in got: break
    c.close()
    # Take the text out of the frames. The rest of a frame that was cut off counts as well.
    raw, got = got.split(b"\r\n\r\n", 1)[-1], b""
    while len(raw) > 1:
        n, at = raw[1] & 0x7f, 2
        if n == 126: n, at = int.from_bytes(raw[2:4], "big"), 4
        elif n == 127: n, at = int.from_bytes(raw[2:10], "big"), 10
        got += raw[at:at + n] if raw[0] & 15 in (0, 1, 2) else b""
        raw = raw[at + n:]
    return re.sub(rb"\x1b\[[0-9;?]*[a-zA-Z]|\x1b\][^\x07]*\x07", b"", got).decode(errors="replace")

FAKE_APP = r"""
import base64, hashlib, http.server, json
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def do_GET(self):
        if self.headers.get("Upgrade", "").lower() == "websocket":
            k = base64.b64encode(hashlib.sha1((self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
            self.wfile.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {k}\r\n\r\n".encode())
            while d := self.connection.recv(100): self.wfile.write(d)
            self.close_connection = True
            return
        b = json.dumps([[k.lower(), v] for k, v in self.headers.items()]).encode()
        self.send_response(200)
        for k, v in (("Set-Cookie", "__Host-nuvora=evil; Secure; Path=/"), ("Set-Cookie", "app=1; Path=/"), ("Content-Length", len(b))): self.send_header(k, v)
        self.end_headers(); self.wfile.write(b)
http.server.ThreadingHTTPServer(("0.0.0.0", 8384), H).serve_forever()
"""
def gate():
    """The dashboard's sign-in in front of the page of an app. Needs --shell and Syncthing, whose page has it from the start."""
    import base64, http.client, socket
    if not app("syncthing")["installed"]:
        job("gate: install Syncthing", call("POST", "/api/apps/syncthing/install", {"settings": {}}))
    def page(session=None, scheme="https", path="/", **head):
        c = http.client.HTTPSConnection(HOST, 8384, timeout=15, context=TLS) if scheme == "https" else http.client.HTTPConnection(HOST, 8384, timeout=15)
        try:
            c.request("GET", path, headers={"Accept": "text/html", **({"Cookie": session} if session else {}), **head})
            r = c.getresponse(); return r.status, r.read().decode(errors="replace"), r.headers
        except OSError as e: return 0, str(e), {}
        finally: c.close()
    for u in call("GET", "/api/accounts")[1]["users"]:
        if u["name"] in ("gate-in", "gate-out"): call("DELETE", f"/api/accounts/{u['id']}?files=delete")
    for g in call("GET", "/api/accounts")[1]["groups"]:
        if g["name"].startswith("gate-"): call("DELETE", f"/api/groups/{g['id']}")
    ids, who = {}, {}
    for n, v in {"gate-in": 2, "gate-out": 1}.items():
        g = call("POST", "/api/groups", {"name": n, "rights": {"apps": {"syncthing": v}}})[1]["id"]
        ids[n] = call("POST", "/api/accounts", {"name": n, "password": f"password of {n}", "groups": [g]})[1]["id"]
        who[n] = call("POST", "/api/login", {"name": n, "password": f"password of {n}"})[2]["Set-Cookie"].split(";")[0]
    ok("gate: on from the start for Syncthing", app("syncthing")["installed"]["gate"] == 2, app("syncthing")["installed"])
    r = page(scheme="http", path="/a?b=1"); ok("gate: without encryption it leads to HTTPS", r[0] == 308 and r[2]["Location"] == f"https://{HOST}:8384/a?b=1", (r[0], r[1][:300], dict(r[2])))
    r = page(cookie, "http"); ok("gate: and opens nothing there", r[0] == 308, r[:2])
    r = page(); ok("gate: nobody without signing in", r[0] == 307 and r[2]["Location"] == f"https://{HOST}/open/syncthing", (r[0], r[1][:300], dict(r[2])))
    ok("gate: a program gets an answer it can read", page(Accept="application/json")[0] == 401)
    ok("gate: a made-up session", page("__Host-nuvora=" + "a" * 64)[0] == 307)
    t = call("POST", "/api/tokens", {"name": "gate", "scope": "admin"})[1].get("token", "")
    ok("gate: a token is not a session", page(Authorization="Bearer " + t)[0] == 307)
    r = page(cookie); ok("gate: the owner reaches the app", r[0] in (200, 401) and "NuvoraOS" not in r[1], r[:2])
    r = page(who["gate-out"]); ok("gate: not with too few rights", r[0] == 403 and "Syncthing" in r[1], r[:2])
    ok("gate: with enough", page(who["gate-in"])[0] in (200, 401))
    for host in ("evil.example/x", "a b"): ok(f"gate: refuses the name {host}", page(Host=host)[0] in (400, 0))
    direct = 0
    try: direct = urllib.request.urlopen(f"https://{HOST}:8444/", timeout=4, context=TLS).status
    except urllib.error.HTTPError as e: direct = e.code
    except OSError: pass
    ok("gate: its own port is closed to the network", direct == 0, direct)

    # A page that repeats what it was sent, in place of the app
    sh("systemctl stop 'nuvora-app-syncthing*'; echo " + base64.b64encode(FAKE_APP.encode()).decode() + " | base64 -d > /run/fake-app.py; systemd-run --quiet --unit=t-fake --collect python3 /run/fake-app.py; sleep 2")
    r = page(who["gate-in"] + "; other=2", **{"Remote-User": "admin", "X-Forwarded-For": "127.0.0.1"})
    ok("gate: the app gets the request", r[0] == 200, r[:2])
    if r[0] == 200:
        h = json.loads(r[1]); d = dict(h)
        ok("gate: without the session or a name somebody made up", "nuvora=" not in r[1] and "remote-user" not in d and d.get("cookie") == "other=2", h)
        ok("gate: and is told about HTTPS and who asks", d.get("x-forwarded-proto") == "https" and d.get("x-forwarded-for") == here(), h)
        ok("gate: the app cannot replace the session", r[2].get_all("Set-Cookie") == ["app=1; Path=/"], r[2].get_all("Set-Cookie"))
    def socket_to(session):
        s = TLS.wrap_socket(socket.create_connection((HOST, 8384), timeout=15), server_hostname=HOST)
        s.sendall(f"GET /ws HTTP/1.1\r\nHost: {HOST}:8384\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(b'0' * 16).decode()}\r\nCookie: {session}\r\n\r\n".encode())
        b = b""
        while b"\r\n\r\n" not in b and (x := s.recv(1000)): b += x
        return s, b.split(b"\r\n")[0]
    s, first = socket_to(who["gate-in"]); echo = b""
    if b"101" in first: s.sendall(b"ping"); echo = s.recv(100)
    ok("gate: live connections", echo == b"ping", (first, echo))
    call("PUT", f"/api/accounts/{ids['gate-in']}", {"disabled": True}); start = time.time(); left = b"x"
    try: s.settimeout(20); left = s.recv(100)
    except OSError as e: left = b"" if "timed out" not in str(e) else b"x"
    ok("gate: end when the account is closed", left == b"" and page(who["gate-in"])[0] == 307, f"{left} after {time.time() - start:.0f} s")
    ok("gate: a page of another app cannot use the session", page(cookie, Upgrade="websocket", Connection="Upgrade", Origin=f"http://{HOST}:8096")[0] == 403)
    ok("gate: a live connection needs the session too", b"101" not in socket_to("a=1")[1])
    ok("gate: the choice is for those who may change the app", call("PUT", "/api/apps/syncthing/gate", {"gate": "off"}, session=who["gate-out"])[0] == 403)
    ok("gate: only choices that exist", call("PUT", "/api/apps/syncthing/gate", {"gate": "maybe"})[0] == 400)
    ok("gate: for whoever can see the app", call("PUT", "/api/apps/syncthing/gate", {"gate": "see"})[0] == 200 and (time.sleep(4), page(who["gate-out"])[0])[1] == 200)
    ok("gate: off", call("PUT", "/api/apps/syncthing/gate", {"gate": "off"})[0] == 200 and (time.sleep(1), page(scheme="http")[0])[1] == 200)
    ok("gate: on again", call("PUT", "/api/apps/syncthing/gate", {"gate": "change"})[0] == 200 and (time.sleep(4), page(scheme="http")[0])[1] == 308)
    sh("systemctl stop nuvorad.socket nuvorad"); r = page(cookie); sh("systemctl start nuvorad.socket nuvorad"); time.sleep(3)
    ok("gate: closed when the dashboard does not run", r[0] == 0, r[:2])
    sh("systemctl stop t-fake; rm /run/fake-app.py; systemctl start nuvora-app-syncthing.target 'nuvora-app-syncthing*'")
    call("POST", "/api/apps/syncthing/restart")
    for i in ids.values(): call("DELETE", f"/api/accounts/{i}?files=delete")
    for g in call("GET", "/api/accounts")[1]["groups"]:
        if g["name"].startswith("gate-"): call("DELETE", f"/api/groups/{g['id']}")
    for t in call("GET", "/api/accounts")[1]["tokens"]:
        if t["name"] == "gate": call("DELETE", f"/api/tokens/{t['id']}")

def hardening():
    """Sign-ins from new browsers, limits of sessions and the log that shows changes. Needs --shell."""
    for u in call("GET", "/api/accounts")[1]["users"]:
        if u["name"] == "watched": call("DELETE", f"/api/accounts/{u['id']}?files=delete")
    groups = {g["name"]: g["id"] for g in call("GET", "/api/accounts")[1]["groups"]}
    i = call("POST", "/api/accounts", {"name": "watched", "password": "password of watched", "groups": [groups["Member"]]})[1]["id"]
    def enter(session=None):
        h = call("POST", "/api/login", {"name": "watched", "password": "password of watched"}, session=session or "x=1")[2]
        return "; ".join(c.split(";")[0] for c in h.get_all("Set-Cookie"))
    news = lambda who=None: [m["title"] for m in call("GET", "/api/inbox", session=who)[1] if m["kind"] == "security" and "watched" in m["title"]]
    call("DELETE", "/api/inbox")
    first = enter(); time.sleep(0.5)
    ok("alerts: none for the first sign-in", news() == [] and "__Host-nuvora-browser=" in first, news())
    enter(first); time.sleep(0.5); ok("alerts: none for a known browser", news() == [], news())
    enter(); time.sleep(0.5); ok("alerts: a new browser", news() == ["New browser signed in as watched"], news())
    ok("alerts: not shown to those without accounts to look after", news(first) == [])
    old = [enter(first) for _ in range(21)]
    n = len(call("GET", "/api/mine", session=old[-1])[1]["sessions"])
    ok("sessions: at most 20 for each account", n == 20 and call("GET", "/api/mine", session=first)[0] == 401 and call("GET", "/api/mine", session=old[-1])[0] == 200, n)
    check = lambda: call("GET", "/api/audit/check")[1].get("altered_at", "?")
    ok("log: complete", check() is None, check())
    sql = lambda q: sh("python3 -c " + shlex.quote(f"import sqlite3; c = sqlite3.connect('/data/nuvora/state/nuvora.db', timeout=20); print(c.execute({q!r}).fetchone()); c.commit()")).strip()
    old_check = {"id": "none", "file": "none"}
    if sql("SELECT count(*) FROM checks").startswith("("):
        sql("UPDATE checks SET time=time-1000")
        r = call("POST", "/api/backups/restore", old_check, session=cookie)
        ok("asking again: after 15 minutes the password is needed", r[0] == 403 and r[1].get("confirm") is True, r[1])
        ok("asking again: not with a wrong one", call("POST", "/api/confirm", {"password": "not the password"})[0] == 403 and call("POST", "/api/backups/restore", old_check, session=cookie)[0] == 403)
        r = call("POST", "/api/backups/restore", old_check); ok("asking again: then it goes on", r[0] != 403, r[1])
    if sql("SELECT max(id) FROM audit").startswith("("):
        n = int(sql("SELECT max(id) FROM audit").strip("(,)")); who = sql(f"SELECT who FROM audit WHERE id={n}").strip("(',)")
        sql(f"UPDATE audit SET who='nobody' WHERE id={n}"); ok("log: a changed entry is found", check() == n, check())
        ok("log: and is an alert on the overview", any("log of changes" in x["title"] for x in call("GET", "/api/alerts")[1]))
        sql(f"UPDATE audit SET who='{who}' WHERE id={n}"); ok("log: complete again", check() is None, check())
    else: print("INFO  log: not changed in the test, there is no Python in this system")
    h = call("GET", "/")[2]; ok("pages: strict rules for the browser", "default-src 'none'" in h["Content-Security-Policy"] and h["Cross-Origin-Opener-Policy"] == "same-origin" and "script-src 'self';" in h["Content-Security-Policy"])
    call("DELETE", f"/api/accounts/{i}?files=delete")

def people():
    """Accounts of the dashboard in the system: private files, terminal, SSH and network drives. Needs --shell."""
    from urllib.parse import quote
    for u in call("GET", "/api/accounts")[1]["users"]:
        if u["name"] in ("Anna", "ben"): call("DELETE", f"/api/accounts/{u['id']}?files=delete")
    groups = {g["name"]: g["id"] for g in call("GET", "/api/accounts")[1]["groups"]}
    if "Shell" not in groups:
        groups["Shell"] = call("POST", "/api/groups", {"name": "Shell", "rights": {"areas": {"terminal": 2, "files": 2}}})[1]["id"]
    ids, who = {}, {}
    for n, g in {"Anna": "Member", "ben": "Viewer"}.items():
        ids[n] = call("POST", "/api/accounts", {"name": n, "password": f"password of {n}", "groups": [groups[g]]})[1]["id"]
        who[n] = call("POST", "/api/login", {"name": n, "password": f"password of {n}"})[2]["Set-Cookie"].split(";")[0]
    anna, ben = who["Anna"], who["ben"]
    get = lambda p, s=None: call("GET", "/api/files" + p, session=s)
    end = time.time() + 20
    while time.time() < end and not call("GET", "/api/mine", session=anna)[1]["access"]["login"]: time.sleep(0.5)
    m = call("GET", "/api/mine", session=anna)[1]["access"]
    ok("people: an account in the system", m["login"] == "anna" and m["shell"] is False, m)
    n = sh("id -u anna").strip(); own = f"/data/people/{n}/files"
    ok("people: without a password or more rights", 3000 <= int(n or 0) <= 3999 and sh("getent shadow anna").split(":")[1][0] == "!" and "admin" not in sh("id anna") and "nologin" in sh("getent passwd anna"), sh("id anna; getent passwd anna"))
    ok("private files: upload", call("PUT", "/api/files/content?path=mine/diary.txt", raw=b"dear diary", session=anna)[0] == 200)
    ok("private files: read", get("/content?path=mine/diary.txt", anna)[1] == b"dear diary")
    ok("private files: the owner of the server has others", get("/content?path=mine/diary.txt")[0] == 400 and "mine" in [r["name"] for r in get("")[1]["roots"]])
    for bad in (f"mine/../../{n}/files/diary.txt", f"library/../people/{n}/files/diary.txt", f"drives/../../data/people/{n}/files/diary.txt"):
        ok(f"private files: not by {bad.split('/')[0]}/..", get("/content?path=" + quote(bad))[0] == 400)
    ok("private files: not without the permission", get("?path=mine", ben)[0] == 403)
    ok("private files: nobody else in the system can look", sh(f"runuser -u ben -- cat {own}/diary.txt; runuser -u nuvora-audio -- ls {own}") == "")
    ok("private files: their person can", sh(f"runuser -u anna -- sh -c 'cat {own}/diary.txt; echo and more >> {own}/diary.txt'") == "dear diary" and b"and more" in get("/content?path=mine/diary.txt", anna)[1])
    # Links that point at files which only the service may read.
    sh(f"runuser -u anna -- ln -s /data/nuvora/state/nuvora.db {own}/db; runuser -u anna -- ln -s /data/nuvora/state {own}/state")
    ok("private files: a link does not open the database", all(get(p, anna)[0] >= 400 for p in ("/content?path=mine/db", "?path=mine/state", "/content?path=mine/state/nuvora.db")))
    l = {e["name"]: e for e in get("?path=mine", anna)[1]["entries"]}
    ok("private files: nor tell its size", l["db"]["size"] < 100 and l["state"]["dir"] is False, l)
    change = lambda s=anna, **b: call("POST", "/api/files", b, session=s)
    ok("private files: writing through a link is refused", call("PUT", "/api/files/content?path=mine/state/x", raw=b"x", session=anna)[0] == 400)
    z = get("/zip?path=mine", anna)
    ok("private files: ZIP holds the files and not what links point at", z[0] == 200 and sorted(i.filename for i in zipfile.ZipFile(io.BytesIO(z[1])).infolist() if i.filename.endswith(("diary.txt", ".db"))) == ["files/diary.txt"] and len(z[1]) < 5000, z[0])
    ok("private files: a link can be deleted", change(op="delete", path="mine/state")[0] == 200 and change(op="delete", path="mine/db")[0] == 200 and "nuvora.db" in sh("ls /data/nuvora/state"))
    ok("private files: copy to the library", change(op="copy", path="mine/diary.txt", to="library/from-anna.txt")[0] == 200)
    ok("private files: there it is like any other", sh("runuser -u ben -- cat /data/media/from-anna.txt").startswith("dear diary") and sh("stat -c %G /data/media/from-anna.txt").strip() == "media", sh("ls -l /data/media; stat /data/media/from-anna.txt"))
    ok("private files: and move back", change(op="move", path="library/from-anna.txt", to="mine/again.txt")[0] == 200 and sh("ls /data/media/from-anna.txt") == "" and sh(f"runuser -u ben -- cat {own}/again.txt") == "" and get("/content?path=mine/again.txt", anna)[1].startswith(b"dear"))
    ok("private files: a folder made in the browser belongs to its person", change(op="mkdir", path="mine/trip")[0] == 200 and sh(f"runuser -u anna -- sh -c 'echo x > {own}/trip/a && echo fine'").strip() == "fine")
    ok("private files: and what they make is seen in the browser", get("/content?path=mine/trip/a", anna)[1] == b"x\n" and change(op="delete", path="mine/trip", confirm="delete")[0] == 200)

    # SSH: only the own files, then a command line, then nothing
    sh("rm -f /run/anna /run/anna.pub; ssh-keygen -q -t ed25519 -N '' -f /run/anna; systemctl start ssh; mkdir -p /run/batch; echo 'ls' > /run/batch/ls; echo 'get ../../nuvora/ssh/ssh_host_ed25519_key.pub /run/stolen' > /run/batch/up")
    ssh = "-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o BatchMode=yes -i /run/anna"
    key = sh("cat /run/anna.pub").strip()
    put = lambda **b: call("PUT", "/api/mine/access", b, session=anna)
    ok("ssh: a line with a command in it is refused", put(keys=[f'command="id" {key}'])[0] == 400)
    ok("ssh: add a key", put(keys=[key])[0] == 200)
    ok("ssh: reaches the own files", "diary.txt" in sh(f"sftp {ssh} -b /run/batch/ls anna@127.0.0.1"), sh(f"sftp {ssh} -b /run/batch/ls anna@127.0.0.1 2>&1; journalctl -u ssh -n 20 --no-pager"))
    ok("ssh: and nothing above them", sh(f"sftp {ssh} -b /run/batch/up anna@127.0.0.1; ls /run/stolen").strip().count("stolen") <= 1 and sh("ls /run/stolen") == "")
    ok("ssh: no command line without the permission", "uid=" not in sh(f"ssh {ssh} anna@127.0.0.1 id"))
    ok("ssh: not as the administrator", "uid=" not in sh(f"ssh {ssh} admin@127.0.0.1 id"))
    ok("ssh: nobody without a key of their own", "uid=" not in sh(f"ssh {ssh} ben@127.0.0.1 id"))

    ok("terminal: not without the permission", "not allowed" in terminal(anna, "id"))
    call("POST", "/api/terminal", {"enable": True})
    ok("terminal: a new permission", call("PUT", f"/api/accounts/{ids['Anna']}", {"groups": [groups["Shell"]]})[0] == 200)
    end = time.time() + 20
    while time.time() < end and "/bin/bash" not in sh("getent passwd anna"): time.sleep(0.5)
    t = terminal(anna, "id; pwd; cat diary.txt")
    ok("terminal: in the own account and folder", "uid=" + n in t and own in t and "dear diary" in t, t)
    t = terminal(anna, "sudo -n id; su -c id </dev/null; cat /data/nuvora/state/nuvora.db /etc/shadow | wc -c; ls /data/apps /data/nuvora /run/nuvora; ls -l /proc/1/environ; grep NoNewPrivs /proc/self/status")
    ok("terminal: no way to more rights", "uid=0" not in t and "\n0\r" in t and "NoNewPrivs:\t1" in t.replace("       ", "\t") and "nuvora.db" not in t.split("done")[-1], t)
    t = terminal(anna, "touch /etc/x /usr/x /data/x /var/tmp/x && echo written; echo hi > /data/media/hi && echo library")
    ok("terminal: writes to the library and nowhere else", "written" not in t.split("library\r")[-1].replace("echo written", "") and sh("cat /data/media/hi") == "hi\n", t); sh("rm -f /data/media/hi")
    if "output" in sh("nft list table inet nuvora"):
        sh("systemd-run --quiet --unit=t-inside --collect python3 -m http.server 9911 --bind 127.0.0.1 --directory /etc/ssh; sleep 1.5")
        ok("terminal: services inside this machine are out of reach", "sshd_config" in sh("curl -s -m 3 http://127.0.0.1:9911/") and "sshd_config" not in terminal(anna, "curl -s -m 3 http://127.0.0.1:9911/ ; curl -s -m 3 http://$(hostname -I | cut -d' ' -f1):9911/"))
        ok("terminal: but the dashboard is not", '"ok":true' in terminal(anna, "curl -s -m 3 http://127.0.0.1/api/health | grep -o '.ok.:true'"))
        sh("systemctl stop t-inside")
    else:
        print("INFO  terminal: no firewall in this system, so its rule is not tested")
    ok("terminal: what was left running ends with the window", (terminal(anna, "nohup sleep 4321 >/dev/null 2>&1 & disown"), time.sleep(5), sh("pgrep -f '[s]leep 4321'").strip())[2] == "", sh("ps -eo user,args | grep sleep"))
    ok("ssh: with a command line now", "uid=" + n in sh(f"ssh {ssh} anna@127.0.0.1 id"), sh(f"ssh {ssh} anna@127.0.0.1 id 2>&1"))
    ok("ssh: and no administrator there either", "uid=0" not in sh(f"ssh {ssh} anna@127.0.0.1 'sudo -n id; cat /data/nuvora/state/nuvora.db | wc -c'"))
    ok("terminal: an owner is the administrator", "uid=1000" in terminal(cookie, "id"))
    held = subprocess.Popen(shlex.split(a.shell) + [f"ssh {ssh} anna@127.0.0.1 sleep 600"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(3)
    ok("people: disabling an account", "sleep 600" in sh("ps -U anna -o args") and call("PUT", f"/api/accounts/{ids['Anna']}", {"disabled": True})[0] == 200)
    end = time.time() + 20
    while time.time() < end and sh("id -u anna"): time.sleep(0.5)
    ok("people: ends what runs and closes every way in", sh("id -u anna") == "" and "sleep 600" not in sh("ps -eo args | grep -v grep") and "uid=" not in sh(f"ssh {ssh} anna@127.0.0.1 id") and call("GET", "/api/mine", session=anna)[0] == 401); held.kill()
    call("PUT", f"/api/accounts/{ids['Anna']}", {"disabled": False})
    end = time.time() + 20
    while time.time() < end and not sh("id -u anna"): time.sleep(0.5)
    ok("people: the same number afterwards", sh("id -u anna").strip() == n and "diary" in sh(f"ls {own}"))
    anna = call("POST", "/api/login", {"name": "Anna", "password": "password of Anna"})[2]["Set-Cookie"].split(";")[0]
    if (app("samba")["installed"] or {}).get("enabled"):
        ok("network drive: a short password is refused", call("PUT", "/api/mine/access", {"drive": "short"}, session=anna)[0] == 400)
        r = call("PUT", "/api/mine/access", {"drive": "drive password"}, session=anna)
        ok("network drive: a password", r[0] == 200 and call("GET", "/api/mine", session=anna)[1]["access"]["drive"] is True, r[1])
        ok("network drive: the private files", "diary.txt" in drive("anna", "anna", "drive password"), drive("anna", "anna", "drive password"))
        ok("network drive: not with a wrong password", "diary.txt" not in drive("anna", "anna", "other password"))
        r = drive("owner", "anna", "drive password"); ok("network drive: not the files of others", "DENIED" in r.upper(), r)
        ok("network drive: off", call("PUT", "/api/mine/access", {"drive": ""}, session=anna)[0] == 200 and "diary.txt" not in drive("anna", "anna", "drive password"))
    else:
        print("INFO  network drive: not tested, the app for network folders is not installed")
    call("POST", "/api/terminal", {"enable": False})
    r = call("DELETE", f"/api/accounts/{ids['Anna']}?files=mine"); ok("people: remove an account and keep its files", r[0] == 200, r[1])
    ok("people: the files are with the owner now", get("/content?path=" + quote("mine/From anna/diary.txt"))[1].startswith(b"dear diary") and sh(f"ls {own}; id -u anna") == "", sh("ls -lR /data/people"))
    ok("people: a new account does not get an old number", (call("DELETE", f"/api/accounts/{ids['ben']}?files=delete"), call("POST", "/api/accounts", {"name": "Anna", "password": "password of Anna", "groups": [groups["Member"]]}), time.sleep(4), sh("id -u anna").strip())[3] not in ("", n))
    for u in call("GET", "/api/accounts")[1]["users"]:
        if u["name"] == "Anna": call("DELETE", f"/api/accounts/{u['id']}?files=delete")
    call("POST", "/api/files", {"op": "delete", "path": "mine/From anna", "confirm": "delete"}); call("DELETE", f"/api/groups/{groups['Shell']}")
    ok("people: nothing is left", sh("getent passwd | awk -F: '$3>=3000 && $3<4000' | wc -l").strip() == "1" and len(sh("ls /data/people").split()) == 1, sh("ls /data/people; getent passwd | tail -4"))
    sh("systemctl stop ssh; rm -f /run/anna*")

def advanced():
    """What runs where, limits, kernel values and configuration files, on whichever apps are installed."""
    d = lambda: call("GET", "/api/devices")[1]
    for j in d()["jobs"]:
        if not j["running"]:
            continue
        n = f"devices: {j['app']} {j['key']}"
        if j["on"] is None and j["key"] in ("engine_indic", "engine_wake"):
            print(f"INFO  {n}: not used yet, so there is nothing to say"); continue
        ok(f"{n} says where it runs", j["on"] in ("npu", "gpu", "cpu", "video"), j)
        for bad in j["blocked"]:
            ok(f"{n} on {bad} is refused with the reason", call("PUT", "/api/devices", {"app": j["app"], "key": j["key"], "value": bad})[1].get("error") == j["blocked"][bad], j["blocked"])
    if app("llama")["installed"]:
        r = call("PUT", "/api/devices", {"app": "llama", "key": "engine", "value": "gpu"}); ok("devices: choose the GPU", r[0] == 200, r[1])
        wait_running("llama", "after the change", 300)
        for _ in range(150):  # it says so while it tests the GPU
            j = next(j for j in d()["jobs"] if j["app"] == "llama")
            if j["on"] and (j["on"] == "gpu" or j["why"]): break
            time.sleep(2)
        ok("devices: a part that does not work is replaced, with the reason", j["choice"] == "gpu" and (j["on"] == "gpu" or j["on"] == "cpu" and j["why"]), j)
        print(f"INFO  devices: asked for the GPU, runs on {j['on']}: {j['why']}")
        call("PUT", "/api/devices", {"app": "llama", "key": "engine", "value": "auto"}); wait_running("llama", "on automatic again", 300)
    i = next((x for x in ("caddy", "llama", "searxng") if app(x)["installed"]), None)
    if i:
        name = call("GET", f"/api/apps/{i}/advanced")[1]["services"][0]["name"]; u = f"nuvora-app-{i}-{name}.service"
        show = lambda *k: dict(l.split("=", 1) for l in sh(f"systemctl show {u} " + " ".join("-p " + x for x in k)).split("\n") if "=" in l)
        first = show("MemoryMax", "CPUQuotaPerSecUSec", "CPUWeight", "Nice")
        r = call("PUT", f"/api/apps/{i}/advanced", {"service": name, "tweak": {"memory_mb": 700, "cpu_percent": 150, "cpu_weight": 50, "io_weight": 0, "nice": 5, "cores": "0-1", "env": {"MY_WORD": "a b", "MY_API_KEY": "hidden-word"}}})
        ok("limits: saved", r[0] == 200, r[1]); wait_running(i, "with the limits")
        v = show("MemoryMax", "CPUQuotaPerSecUSec", "CPUWeight", "Nice", "AllowedCPUs", "CPUAffinity")
        ok("limits: systemd uses them", v["MemoryMax"] == str(700 << 20) and v["CPUQuotaPerSecUSec"] == "1.500000s" and v["CPUWeight"] == "50" and v["Nice"] == "5" and "0-1" in (v["AllowedCPUs"], v["CPUAffinity"]), v)
        env = sh(f"tr '\\0' '\\n' < /proc/$(systemctl show -P MainPID {u})/environ")
        ok("limits: extra environment", "MY_WORD=a b" in env and "MY_API_KEY=hidden-word" in env, [l.split("=")[0] for l in env.split("\n")])
        ok("limits: a secret value is not shown again", "hidden-word" not in json.dumps(call("GET", f"/api/apps/{i}/advanced")[1]) and "hidden-word" not in sh("cat /data/nuvora/apps/*.json 2>/dev/null"))
        ok("limits: nonsense is refused", call("PUT", f"/api/apps/{i}/advanced", {"service": name, "tweak": {"cores": "0; reboot"}})[0] == 400)
        most = call("GET", f"/api/apps/{i}/advanced")[1]["max"]
        ok("limits: never more memory than the machine has", call("PUT", f"/api/apps/{i}/advanced", {"service": name, "tweak": {"memory_mb": most["memory_mb"] + 1}})[0] == 400)
        ok("limits: never more processor than the machine has", call("PUT", f"/api/apps/{i}/advanced", {"service": name, "tweak": {"cpu_percent": most["cpu_percent"] + 1}})[0] == 400)
        ok("limits: taken away", call("PUT", f"/api/apps/{i}/advanced", {"service": name, "tweak": {}})[0] == 200); wait_running(i, "without them")
        ok("limits: as before", show(*first) == first, (first, show(*first)))
    if app("searxng")["installed"]:
        f = call("GET", "/api/apps/searxng/files")[1]; p = next((x for x in f if x.endswith("settings.yml")), "")
        ok("config: files are listed", p, f)
        t = call("GET", f"/api/apps/searxng/file?path={urllib.parse.quote(p)}")[1]
        b = {"path": p, "text": t["text"] + "# my line\n", "mark": t["mark"]}
        ok("config: saved", call("PUT", "/api/apps/searxng/file", b)[0] == 200 and "# my line" in call("GET", f"/api/apps/searxng/file?path={urllib.parse.quote(p)}")[1]["text"])
        ok("config: a change by someone else is not overwritten", call("PUT", "/api/apps/searxng/file", {**b, "text": "x"})[0] == 400)
        for bad in ("../../../../etc/shadow", "/etc/shadow", "config/../../x"):
            ok(f"config: {bad} is refused", call("GET", f"/api/apps/searxng/file?path={urllib.parse.quote(bad)}")[0] == 400)
        t = call("GET", f"/api/apps/searxng/file?path={urllib.parse.quote(p)}")[1]; call("PUT", "/api/apps/searxng/file", {"path": p, "text": t["text"].replace("# my line\n", ""), "mark": t["mark"]})
    t = call("GET", "/api/settings")[1]; tune = t["tuning"]
    ok("kernel: a value outside its limits is refused", call("POST", "/api/settings", {"tuning": {**tune, "kernel": {"vm.swappiness": 999}}})[0] == 400)
    ok("kernel: another name is refused", call("POST", "/api/settings", {"tuning": {**tune, "kernel": {"kernel.core_pattern": 1}}})[0] == 400)
    was = sh("sysctl -n vm.swappiness").strip(); other = "41" if was != "41" else "42"
    r = call("POST", "/api/settings", {"tuning": {**tune, "kernel": {"vm.swappiness": int(other)}}}); now = sh("sysctl -n vm.swappiness").strip()
    # A container may not change the kernel it shares.
    ok("kernel: a value is set", now == other or "container" in a.shell and r[0] in (200, 400), (r[1], now))
    r = call("POST", "/api/settings", {"tuning": {**tune, "kernel": {}}}); ok("kernel: and comes back", sh("sysctl -n vm.swappiness").strip() == was, r[1])

def smart_speaker():
    """Speech goes in through a virtual microphone and the answer is heard on a virtual speaker."""
    import re
    job("speaker: turn sound on", audio(do="power", on=True))
    sh(PA + "bash -c 'pactl load-module module-null-sink sink_name=spk; pactl load-module module-null-sink sink_name=micin; pactl load-module module-remap-source master=micin.monitor source_name=vmic source_properties=device.description=vmic; pactl set-default-sink spk; pactl set-default-source vmic'")
    v = "R=$(ls -d /data/apps/voice/releases/*/ | tail -1); V=\"/usr/lib/nuvora/nuvora-voice\"; L=$R/sherpa/lib/libsherpa-onnx-c-api.so; "
    # A microphone appeared, so the speaker service has to start listening by itself.
    unit, t0 = "nuvora-app-voice-satellite.service", time.time()
    seen = lambda: "vmic" in sh(f"journalctl -u nuvora-helper -o cat --no-pager --since @{int(t0) - 1} | grep 'microphones changed'")
    while time.time() - t0 < 60 and not seen():
        time.sleep(2)
    ok("speaker: notices the new microphone", seen())
    linked = lambda: "voice: [" in sh(f"journalctl -u nuvora-helper -o cat --no-pager --since @{int(t0) - 1}")
    while time.time() - t0 < 300 and not linked():
        time.sleep(2)
    ok("speaker: connects to Home Assistant without a click", linked(), sh("journalctl -u nuvora-helper -o cat --no-pager -n 15"))
    job("speaker: connect to Home Assistant", call("POST", "/api/voice/link"))
    time.sleep(8)
    say = lambda text, f: sh(v + f"$V say --lib $L --voices $R/voices --voice ryan --text '{text}' --out /run/{f}.wav")
    say("Okay Nabu.", "wake"); say("What time is it?", "ask")
    for n in range(3):
        sh(PA + "bash -c 'timeout 16 pw-record --target spk -P stream.capture.sink=true --channels 1 --rate 16000 --format s16 /run/answer.wav & sleep 1; pw-play --target micin /run/wake.wav; sleep 1.2; pw-play --target micin /run/ask.wav; wait'")
        heard = json.loads(sh(v + "$V hear --lib $L --cpu-model $R/cpu/model.int8.onnx --in /run/answer.wav").strip().split("\n")[-1] or "{}")
        if re.search(r"\d|o.clock|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve", heard.get("text", "").lower()):
            break
    print(f"INFO  speaker: asked 'What time is it?', heard back: {heard.get('text')!r} (try {n + 1})")
    ok("speaker: wake word, question and spoken answer", re.search(r"\d|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve", heard.get("text", "").lower()), sh(f"journalctl -u {unit} -o cat --no-pager -n 25")[-1500:])
    r = call("POST", "/api/voice/announce", {"text": "The washing machine is finished."})
    rec = subprocess.Popen(shlex.split(a.shell) + [PA + "timeout 14 pw-record --target spk -P stream.capture.sink=true --channels 1 --rate 16000 --format s16 /run/said.wav"])
    job("speaker: announcement", r); rec.wait()
    heard = sh(v + "$V hear --lib $L --cpu-model $R/cpu/model.int8.onnx --in /run/said.wav")
    ok("speaker: the announcement is heard", "washing machine" in heard.lower(), heard)
    # The same in Hindi and Bengali, after nothing but a change of the language in the settings.
    for lang, asks, want in [("hi", [("priyamvada", "समय क्या हुआ है"), ("pratham", "समय बताओ"), ("priyamvada", "कितने बजे हैं")], "बज"),
                             ("bn", [("bangla_1", "এখন কয়টা বাজে"), ("bangla_1", "সময় কত হয়েছে"), ("bangla_2", "এখন সময় কত")], "বা[জঝচ]")]:
        t0 = time.time()
        ok(f"speaker: change to {lang}", call("POST", "/api/apps/voice/settings", {"settings": {"language": lang}})[0] == 200)
        while time.time() - t0 < 240 and not linked():
            time.sleep(2)
        time.sleep(8)
        log = []
        for n in range(6):
            voice, text = asks[n % 3]
            sh(v + f"$V say --lib $L --voices $R/voices --voice {voice} --text '{text}' --out /run/ask.wav")
            sh(PA + "bash -c 'timeout 16 pw-record --target spk -P stream.capture.sink=true --channels 1 --rate 16000 --format s16 /run/answer.wav & sleep 1; pw-play --target micin /run/wake.wav; sleep 1.2; pw-play --target micin /run/ask.wav; wait'")
            hear = lambda f: json.loads(sh(v + f"$V hear --lib $L --indic $R/indic --language {lang} --cpu-model $R/cpu/model.int8.onnx --in /run/{f}.wav").strip().split("\n")[-1] or "{}")
            log.append((text, hear("ask").get("text"), hear("answer").get("text")))
            if re.search(want, log[-1][2] or "") and re.search(r"सुबह|दोपहर|शाम|रात|সকাল|দুপুর|সন্ধ্যা|রাত", log[-1][2]):
                break
        else:
            log.append("no answer with a time")
        print(f"INFO  speaker {lang}: question, as recognised, answer: {log}")
        ok(f"speaker: question and spoken answer in {lang}", log[-1] != "no answer with a time", log)
    call("POST", "/api/apps/voice/settings", {"settings": {"language": "en"}})

VOICE = "R=$(ls -d /data/apps/voice/releases/*/ | tail -1); V=\"/usr/lib/nuvora/nuvora-voice\"; L=$R/sherpa/lib/libsherpa-onnx-c-api.so; "
def spoken(text, file, voice="ryan"):
    sh(VOICE + f"$V say --lib $L --voices $R/voices --voice {voice} --text {shlex.quote(text)} --out /run/{file}.wav")
def play_and_listen(files, seconds=16, language="", pause=1.2):
    """Plays recordings into the virtual microphone and returns what the virtual speaker said, as text."""
    plays = f"; sleep {pause}; ".join(f"pw-play --target micin /run/{f}.wav" for f in files)
    sh(PA + f"bash -c 'timeout {seconds} pw-record --target spk -P stream.capture.sink=true --channels 1 --rate 16000 --format s16 /run/answer.wav & sleep 1; {plays}; wait'")
    own = f"--indic $R/indic --language {language}" if language in ("hi", "bn") else ""
    return json.loads(sh(VOICE + f"$V hear --lib $L {own} --cpu-model $R/cpu/model.int8.onnx --in /run/answer.wav").strip().split("\n")[-1] or "{}").get("text", "")
def voice_settings(limit=240, **k):
    """Changes settings of the voice assistant and waits until Home Assistant has it again."""
    t0 = time.time()
    good = call("POST", "/api/apps/voice/settings", {"settings": k})[0] == 200
    while time.time() - t0 < limit and "voice: [" not in sh(f"journalctl -u nuvora-helper -o cat --no-pager --since @{int(t0) - 1}"):
        time.sleep(2)
    time.sleep(8)
    return good
def virtual_devices():
    if "sink_name=spk" not in sh(PA + "pactl list short modules"):
        sh(PA + "bash -c 'pactl load-module module-null-sink sink_name=spk; pactl load-module module-null-sink sink_name=micin; pactl load-module module-remap-source master=micin.monitor source_name=vmic source_properties=device.description=vmic; pactl set-default-sink spk; pactl set-default-source vmic'")
        time.sleep(20)
TIME = r"\d|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve"

def wake_words():
    """The owner's wake words with the built-in one off: heard, taught, forgotten, and not confused with other speech."""
    import re
    virtual_devices()
    ok("wake: the owner's words, without a built-in one", voice_settings(wake="none", wake_words="Hey Nuvora, Okay computer, শোনো বন্ধু", language="en"))
    st = lambda: call("GET", "/api/voice/wake")[1]
    end = time.time() + 180
    while time.time() < end and not st().get("listening"):
        time.sleep(2)
    # It listens already, while the voices still practise the new words.
    t0 = time.time()
    while time.time() - t0 < 400 and st().get("practising"):
        time.sleep(2)
    print(f"INFO  wake: practised for {time.time() - t0:.0f} s")
    w = st(); ok("wake: listening", w.get("practising") is None and w.get("listening") and [x["word"] for x in w["words"]] == ["Hey Nuvora", "Okay computer", "শোনো বন্ধু"], w)
    spoken("What time is it?", "ask"); spoken("Okay Nabu.", "nabu"); spoken("The weather is nice, and we will have dinner at the table.", "other")
    said = play_and_listen(["nabu", "ask"], 12)
    ok("wake: the built-in word is off", not re.search(TIME, said.lower()), said)
    before = st()["last"]; said = play_and_listen(["other"], 9); ok("wake: ordinary speech does not wake it", st()["last"] == before, (said, st()["last"]))
    for word, voice, text in (("Hey Nuvora", "kristin", "Hey Nuvora."), ("শোনো বন্ধু", "bangla_1", "শোনো বন্ধু")):
        for n in range(4):
            # Said anew each time, as a person would, and the question after the sound that asks for it.
            spoken(text, "own", voice); said = play_and_listen(["own", "ask"], 18, pause=2.5)
            if re.search(TIME, said.lower()): break
        ok(f"wake: {word}, question and spoken answer (try {n + 1})", re.search(TIME, said.lower()) and (st()["last"] or {}).get("word") == word, (said, st(), sh("journalctl -u 'nuvora-app-voice-*' -o cat --no-pager -n 25")[-1200:]))
    # Teaching: the button is pressed, then the word is said.
    ok("wake: only saved words can be taught", "error" in call("POST", "/api/voice/wake/teach", {"word": "Something else"})[1])
    spoken("Hey Nuvora.", "own", "cori")
    p = subprocess.Popen(shlex.split(a.shell) + [PA + "bash -c 'sleep 1.5; pw-play --target micin /run/own.wav'"])
    r = call("POST", "/api/voice/wake/teach", {"word": "Hey Nuvora"}, timeout=60); p.wait()
    own = lambda: next(x["own"] for x in st()["words"] if x["word"] == "Hey Nuvora")
    ok("wake: teach your own voice", r[0] == 200 and own() == 1, r[1])
    ok("wake: only sounds are kept, no recording", "RIFF" not in sh("cat /data/apps/voice/data/wake.json") and "hey nuvora" in sh("cat /data/apps/voice/data/wake.json"))
    ok("wake: forget it", call("POST", "/api/voice/wake/forget", {"word": "Hey Nuvora"})[0] == 200 and own() == 0)
    ok("wake: back to the built-in word", voice_settings(wake="okay_nabu", wake_words="", language="en"))
    ok("wake: no own words left", st()["words"] == [] and not st().get("listening"), st())

def chinese():
    """Question and answer in Chinese."""
    import re
    virtual_devices()
    ok("speaker: change to Chinese", voice_settings(language="zh"))
    log, t0 = [], int(time.time())
    for text in ("现在几点了？", "现在几点", "现在是几点钟？", "现在几点了？"):
        # Said anew each time. One bad recording would spoil every try.
        spoken("Okay Nabu.", "nabu"); spoken(text, "ask", "xiao_ya"); log.append(play_and_listen(["nabu", "ask"]))
        if re.search(r"点|點|\d", log[-1]): break
    # "我." is what silence is taken for: then the wake word was not heard. What was recognised how is in the service's log.
    ok("speaker: question and spoken answer in Chinese", re.search(r"点|點|\d", log[-1]), (log, sh(f"journalctl -u 'nuvora-app-voice-*' -o cat --no-pager --since @{t0} | grep -v 'not on the NPU' | tail -n 20")[-900:]))
    voice_settings(language="en")

def npu_stand_in():
    """The path to the NPU with a stand-in runtime (fake-rknn.c) and the models before their conversion, from /run/fake-npu.
    It shows that NuvoraOS talks to the runtime correctly. It says nothing about the real NPU."""
    virtual_devices()
    drop = "/run/systemd/system/nuvora-app-voice-speech.service.d"
    try:
        sh(VOICE + f"""mkdir -p {drop} /run/fake-npu/driver; printf '[Service]\\nEnvironment=NUVORA_NPU=/run/fake-npu/driver\\nBindReadOnlyPaths=/run/fake-npu\\nBindReadOnlyPaths=/run/fake-npu/librknnrt.so:%s\\nBindReadOnlyPaths=/run/fake-npu/models:%s\\n' "$(realpath $R)/sherpa/lib/librknnrt.so" "$(realpath $R)/converted" > {drop}/90-test.conf; systemctl daemon-reload""")
        for lang, voice, ask, job in (("hi", "priyamvada", "कितने बजे हैं", "engine_indic"), ("en", "kristin", "", "engine")):
            voice_settings(language=lang, voice=voice, wake_words="Hey Nuvora")
            end = time.time() + 240
            while time.time() < end and not call("GET", "/api/voice/wake")[1].get("listening"): time.sleep(2)
            d = {j["key"]: j for j in call("GET", "/api/devices")[1]["jobs"] if j["app"] == "voice"}
            for k in ("engine_voice", "engine_wake") + (("engine_indic",) if lang == "hi" else ()):
                if k == "engine_wake" and "DSHERPA_ONNX_ENABLE_RKNN" in (d[k]["why"] or ""):
                    # The library for PCs has no NPU support for wake words. The one for the board has.
                    ok(f"npu {lang}: {k} falls back, this library cannot use the NPU for it", d[k]["on"] == "cpu"); continue
                ok(f"npu {lang}: {k} runs there", d[k]["on"] == "npu", (d[k]["on"], d[k]["why"], sh("journalctl -u nuvora-app-voice-speech -o cat --no-pager -n 15")))
        # The ready-made general model needs the real runtime, so here it has to fall back and say why.
        ok("npu: a model that fails its test goes to the processor, with the reason", d["engine"]["on"] == "cpu" and d["engine"]["why"], d["engine"])
        ok("npu: the processor can be chosen", call("PUT", "/api/devices", {"app": "voice", "key": "engine_voice", "value": "cpu"})[0] == 200)
        end = time.time() + 240
        while time.time() < end:
            j = next(j for j in call("GET", "/api/devices")[1]["jobs"] if j["key"] == "engine_voice")
            if j["on"]: break
            time.sleep(2)
        ok("npu: and is used", j["on"] == "cpu" and not j["why"], j)
    finally:
        sh(f"rm -rf {drop}; systemctl daemon-reload")
        call("PUT", "/api/devices", {"app": "voice", "key": "engine_voice", "value": "auto"}); voice_settings(language="en", voice="kristin", wake_words="")

def hass_apps():
    """Installs an app from Home Assistant's own app store through its Supervisor, and removes it again."""
    st = call("GET", "/api/homeassistant")[1].get("status") or {}
    ok("home assistant: healthy Supervisor", st.get("healthy") and not st["unhealthy"], st)
    print(f"INFO  home assistant: Supervisor {st.get('supervisor')}, marked unsupported for {st.get('unsupported')}")
    kept = lambda: sh("""cat $(find /data/apps/homeassistant -name repairs.issue_registry -path '*.storage*' | head -1)""")
    hidden = lambda: (lambda l: l and all(x.get("dismissed_version") for x in l))([x for x in json.loads(kept() or '{"data":{"issues":[]}}')["data"]["issues"] if x["issue_id"] in ("unsupported_system_os", "unsupported_system_network_manager")])
    end = time.time() + 180
    while time.time() < end and not hidden():
        time.sleep(5)
    ok("home assistant: no warning about the operating system", hidden(), kept()[-800:])
    ha = lambda line: sh("D=$(ls /data/apps/homeassistant/releases/*/docker/docker | tail -1); $D exec hassio_cli ha " + line)
    out = ha("apps install core_mosquitto --no-progress; $D exec hassio_cli ha apps start core_mosquitto; sleep 6; $D exec hassio_cli ha apps info core_mosquitto --raw-json")
    ok("home assistant: install and start an app from its store", '"state":"started"' in out.replace(" ", ""), out[-600:])
    st = call("GET", "/api/homeassistant")[1].get("status") or {}
    ok("home assistant: the app shows in the dashboard", any(x["slug"] == "core_mosquitto" for x in st.get("apps", [])), st)
    def heard(limit=90):
        """Seconds until Home Assistant's default speaker and microphone are those of NuvoraOS"""
        t0 = time.time()
        while time.time() - t0 < limit:
            if sh("D=$(ls /data/apps/homeassistant/releases/*/docker/docker | tail -1); $D exec hassio_audio pactl get-default-sink; $D exec hassio_audio pactl get-default-source").split() == ["nuvora", "nuvora_mic"]:
                return round(time.time() - t0, 1) or 0.1
            time.sleep(1)
    ok("home assistant: sound goes through NuvoraOS", heard(), ha("audio info --raw-json")[:600])
    for unit, how in (("nuvora-audio-pulse", "restart"), ("nuvora-audio", "restart"), ("nuvora-audio", "kill -s KILL")):
        sh(f"systemctl {how} {unit}; sleep 4")
        t = heard()
        ok(f"home assistant: sound comes back after a {'crash' if 'KILL' in how else how} of {unit}", t, ha("audio info --raw-json")[:600])
        print(f"INFO  home assistant: sound back {t} s after the check began")
    ha("apps uninstall core_mosquitto")

def wait_job(r, limit=120):
    for _ in range(limit):
        j = next((j for j in call("GET", "/api/jobs")[1] if j["id"] == r[1].get("job")), None)
        if j and j["state"] != "running": return j
        time.sleep(1)
    return {"state": "timeout", "message": str(r[1])}

def sh(line, limit=600):
    """A command in the test system. The limit works inside it, where the command can be stopped."""
    r = subprocess.run(shlex.split(a.shell) + [f"timeout -k 5 {limit} bash -c {shlex.quote(line)}"], capture_output=True, text=True)
    if r.returncode in (124, 137):
        print(f"INFO  stopped after {limit} s: {line[:300]}", flush=True)
    return r.stdout
def update(i):
    """Uses an edited catalogue entry, as a system update would bring."""
    f = f"/usr/share/nuvora/applications/{i}/app.toml"
    old = app(i)["installed"]["version"]
    sh(f"cp {f} /run/{i}.toml && sed -i 's/^version = .*/version = \"{old}-test\"/' {f}")
    try:
        ok(f"{i}: update offered", app(i)["installed"]["outdated"])
        job(f"{i}: update", call("POST", f"/api/apps/{i}/update"))
        wait_running(i, "after the update")
        ok(f"{i}: new version recorded", app(i)["installed"]["version"] == old + "-test")
        job(f"{i}: roll back", call("POST", f"/api/apps/{i}/rollback"))
        wait_running(i, "after going back")
        ok(f"{i}: old version recorded", app(i)["installed"]["version"] == old, app(i)["installed"])
        sh(f"sed -i 's/^version = .*/version = \"{old}-broken\"/; s#^command = .*#command = [\"{{{{release}}}}/nothing\"]#' {f}")
        b = call("POST", f"/api/apps/{i}/update")[1]
        while (j := next(j for j in call("GET", "/api/jobs")[1] if j["id"] == b["job"]))["state"] == "running":
            time.sleep(1)
        ok(f"{i}: a broken update is reported", j["state"] == "failed", j)
        wait_running(i, "on the old version after a broken update")
        ok(f"{i}: old version kept", app(i)["installed"]["version"] == old, app(i)["installed"])
    finally:
        sh(f"mv /run/{i}.toml {f}")

if a.what != "basic" and call("GET", "/api/overview")[0] == 401:  # the saved session is gone
    code, b, h = call("POST", "/api/login", {"name": "owner", "password": "test password"})
    if code == 200:
        cookie = h["Set-Cookie"].split(";")[0]
        state.write_text(cookie)
if a.what == "basic":
    basic()
elif a.what == "platform":
    platform()
elif a.what == "mail":
    mail()
elif a.what == "cameras":
    cameras()
elif a.what == "extras":
    extras()
elif a.what == "sound":
    sound()
elif a.what == "hass-apps":
    hass_apps()
elif a.what == "smart-speaker":
    smart_speaker()
elif a.what in ("slow", "load", "own", "elsewhere", "machine", "agent", "advanced", "wake-words", "chinese", "npu-stand-in", "people", "gate", "hardening"):
    {"slow": slow, "load": load, "elsewhere": elsewhere, "own": own, "machine": machine, "agent": agent, "advanced": advanced, "wake-words": wake_words, "chinese": chinese, "npu-stand-in": npu_stand_in, "people": people, "gate": gate, "hardening": hardening}[a.what]()
elif a.what == "schedules":
    schedules()
else:
    for i in a.ids:
        {"app": test_app, "after-reboot": lambda i: wait_running(i, "after a restart of the system"), "remove": remove, "cluster": cluster, "vault": vault, "deploy": deploy, "app-update": update}[a.what](i)
print(f"{len(failed)} failed" if failed else "all passed")
sys.exit(bool(failed))
