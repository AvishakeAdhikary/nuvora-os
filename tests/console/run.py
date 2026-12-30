#!/usr/bin/env python3
"""Drives the text console on a pseudo terminal, the way a person with a keyboard does.

  run.py PROGRAM                          against a stand-in server that records what it is asked to do
  run.py PROGRAM --api HOST:PORT --code C against a real, new system: makes the owner's account there
  run.py PROGRAM --record FILE            no tests: records the setup for scripts/trailer.mjs. The screen shows the name
                                          of this computer, so run it under another one with unshare --uts

Needs python3-pyte, which reads the screen like a terminal."""
import argparse, fcntl, json, os, pty, re, select, signal, struct, subprocess, sys, tempfile, termios, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import pyte

p = argparse.ArgumentParser()
p.add_argument("program"); p.add_argument("--api"); p.add_argument("--code"); p.add_argument("--show", action="store_true")
p.add_argument("--part", choices=("use", "faults"), help="one half of the stand-in tests, so that both can run at the same time")
p.add_argument("--record"); p.add_argument("--name", default="owner"); p.add_argument("--password", default="test password")
A = p.parse_args()
UP, DOWN, ENTER, ESC, TAB = "\x1b[A", "\x1b[B", "\r", "\x1b", "\t"
FAILED, DONE, ASKED = [], 0, []
D = tempfile.mkdtemp()
STATUS, CODE = f"{D}/status.json", f"{D}/code"
STATE = {"setup": True, "terminal": False, "saved": {"address": "", "gateway": "", "dns": []}, "panel": False, "broken": None}


def ok(what, good, more=""):
    global DONE
    DONE += 1
    print("PASS" if good else "FAIL", what, "" if good else more, flush=True)
    if not good: FAILED.append(what)


def share(setup, alerts=()):
    with open(STATUS + ".new", "w") as f: json.dump({"setup": setup, "running": 2, "installed": 3, "alerts": list(alerts)}, f)
    os.replace(STATUS + ".new", STATUS)


class Stub(BaseHTTPRequestHandler):
    def log_message(self, *a): pass

    def handle_any(self):
        n = int(self.headers.get("content-length") or 0)
        body = json.loads(self.rfile.read(n) or b"null") if n else None
        path = self.path.removeprefix("/api/")
        cookie = "nuvora=secret-session" in (self.headers.get("cookie") or "")
        ASKED.append((self.command, path, body))
        status, out, extra = 200, {"ok": True}, {}
        if STATE["broken"] == path: status, out = 400, {"error": "that is broken on purpose"}
        elif path in ("setup", "login"):
            if path == "setup" and body["code"] != "CODE-1234": status, out = 403, {"error": "the setup code is wrong"}
            elif path == "login" and body["password"] != A.password: status, out = 403, {"error": "name or password is wrong"}
            else:
                extra["Set-Cookie"] = "nuvora=secret-session; Path=/; HttpOnly"
                if path == "setup": share(False)
        elif not cookie: status, out = 401, {"error": "sign in first"}
        elif self.command == "GET":
            out = {
                "settings": {"ssh_keys": []}, "network": {"saved": STATE["saved"]}, "alerts": [{"title": "The backup is old", "level": "warn"}],
                "apps": [{"id": "jellyfin", "name": "Jellyfin", "state": "running", "installed": {"version": "1"}}, {"id": "x", "name": "Not here", "state": "", "installed": None}],
                "services": [{"unit": "ssh.service", "state": "active"}, {"unit": "bad.service", "state": "failed"}],
                "updates": {"version": "0.4.0", "other_available": False}, "terminal": {"enabled": False},
                "panel": {"saved": {"on": False, "bright": 50}, "error": None}, "jobs": [{"id": "7", "state": "done", "message": "ok", "percent": 100}],
            }.get(path.split("?")[0], {"ok": True})
        elif path == "updates/check": out = {"newer": True, "version": "0.4.1"}
        elif path == "updates/install": out = {"job": "7"}
        elif path == "panel": out = {"restart": True}
        b = json.dumps(out).encode()
        self.send_response(status)
        for k, v in extra.items(): self.send_header(k, v)
        self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)

    do_GET = do_POST = do_PUT = handle_any


class Screen:
    def __init__(self, cols=80, rows=24, args=(), env=None):
        self.screen = pyte.Screen(cols, rows); self.stream = pyte.ByteStream(self.screen); self.raw = b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            os.environ.update({"TERM": "linux", "NUVORA_API": API, "NUVORA_SHARED": STATUS, "NUVORA_CODE": CODE, **(env or {})})
            os.execv(A.program, [A.program, *args])

    def read(self, wait=0.1):
        end = time.time() + wait
        while time.time() < end:
            if select.select([self.fd], [], [], min(0.05, wait))[0]:
                try: b = os.read(self.fd, 65536)
                except OSError: return
                self.raw += b; self.stream.feed(b)

    @property
    def text(self): return "\n".join(self.screen.display)

    def until(self, want, wait=12):
        end = time.time() + wait
        while time.time() < end:
            self.read()
            if re.search(want, self.text): return True
        print(f"--- waited for {want!r}\n{self.text}\n---")
        return False

    def send(self, *keys):
        """The program draws after each key, so go on once that has arrived and the line is quiet."""
        for k in keys:
            os.write(self.fd, k.encode())
            if select.select([self.fd], [], [], 0.15)[0]: self.read(0.02)

    def pick(self, label):
        """Move to an entry, as a person would, and press Enter."""
        for _ in range(30):
            line = next((l for l in self.screen.display if re.search(r"│\s+> ", l)), "")
            if label in line: self.send(ENTER); return True
            self.send(DOWN)
        print(f"--- no entry {label!r}\n{self.text}\n---"); return False

    def colors(self): return {c.bg for r in self.screen.buffer.values() for c in r.values()} | {c.fg for r in self.screen.buffer.values() for c in r.values()}

    def end(self):
        os.kill(self.pid, signal.SIGTERM)
        t = time.time()
        while time.time() - t < 5:
            self.read(0.05)
            pid, st = os.waitpid(self.pid, os.WNOHANG)
            if pid: os.close(self.fd); return os.waitstatus_to_exitcode(st)
        os.kill(self.pid, signal.SIGKILL); os.waitpid(self.pid, 0); os.close(self.fd); return None


def show(s, title):
    if A.show: print(f"=== {title}\n{s.text}")


def wizard(s, real):
    ok("setup: greets", s.until("Welcome to NuvoraOS")); show(s, "welcome")
    s.send(ENTER)
    ok("setup: asks for a name", s.until("Name of the server"))
    s.send("\x15", "Bad Name", ENTER)
    ok("setup: refuses a bad name", s.until("lower-case letters")); show(s, "name")
    s.send("\x15", "attic", ENTER)
    ok("setup: time zones", s.until("Time zone  2/6"))
    s.send("k", "o", "l", "k")
    ok("setup: search finds one", s.until("Asia/Kolkata") and "Berlin" not in s.text); show(s, "zone")
    s.send(ENTER)
    ok("setup: network", s.until("Network  3/6"))
    if real: s.send(ENTER)
    else:
        s.pick("Fixed address"); s.until("Fixed address  3/6")
        s.send("192.168.1.50/24", TAB, "10.0.0.1", ENTER, ENTER)
        ok("setup: refuses a router in another network", s.until("same network"))
        s.send(UP, "\x15", "192.168.1.1", ENTER, ENTER)
    ok("setup: account", s.until("Your account  4/6"))
    s.send(A.name, ENTER, "short", ENTER, "short", ENTER)
    ok("setup: refuses a short password", s.until("at least 10 characters for"))
    s.send(UP, "\x15", A.password, TAB, "\x15", A.password)
    ok("setup: never shows the password", A.password not in s.text and "*" * len(A.password) in s.text); show(s, "account")
    s.send(ENTER)
    ok("setup: SSH", s.until("SSH keys  5/6"))
    s.pick("Type or paste"); s.until("Public key"); s.send("not a key", ENTER)
    ok("setup: refuses what is not a key", s.until("not a public key"))
    s.send("\x15", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ7pAk5mZCfZVhBQp5xXnR9l0dQvNf8bL4oVq6m0d1Zt test", ENTER)
    ok("setup: counts the key", s.until("Chosen so far: 1"))
    s.pick("Continue")
    ok("setup: display", s.until("Small display  6/6")); show(s, "display")
    s.send(ESC)
    ok("setup: Esc goes one step back", s.until("SSH keys  5/6"))
    s.pick("Continue"); s.until("Small display  6/6")
    if real: s.send(ENTER)
    else: s.pick("Yes, one")
    ok("setup: summary", s.until("Is this right") and all(x in s.text for x in ("attic", "Asia/Kolkata", A.name)) and A.password not in s.text); show(s, "summary")


def stub():
    s = Screen(args=["--animate"])
    time.sleep(0.2); s.read(1.0)
    ok("animation: moves in characters and color", any(c in s.text for c in "▀▄█") and len(s.colors()) > 3 and s.raw.count(b"\x1b[") > 50)
    s.read(1.6); show(s, "animation")
    share(True)
    wizard(s, False)
    ok("nothing was changed before the summary", not [a for a in ASKED if a[0] != "GET"], str(ASKED))
    s.send(ENTER)
    ok("setup: finishes", s.until("Your server is ready", 20)); show(s, "ready")
    calls = [a for a in ASKED if a[0] != "GET"]
    ok("the account comes first and the network last", [c[1] for c in calls] == ["setup", "settings", "settings", "panel", "network", "network/keep"], str(calls))
    ok("what was typed arrives", calls[0][2] == {"code": "CODE-1234", "name": A.name, "password": A.password} and calls[1][2] == {"hostname": "attic", "timezone": "Asia/Kolkata"} and len(calls[2][2]["ssh_keys"]) == 1 and calls[4][2] == {"address": "192.168.1.50/24", "gateway": "192.168.1.1", "dns": ["192.168.1.1"]}, str(calls))
    ok("the restart for the display is mentioned", "next restart" in s.text)
    s.send(ENTER)
    ok("menu", s.until(r"─ ?Menu|Menu ")); show(s, "menu")
    s.pick("Network"); ok("menu: network", s.until("Now automatic")); s.send(ESC); s.until("Menu ")
    s.pick("Apps"); ok("menu: only installed apps", s.until("Jellyfin") and "Not here" not in s.text)
    s.send(ENTER); s.until("Last messages"); s.pick("Restart"); time.sleep(0.5); s.read(0.5)
    ok("menu: restarts an app", ("POST", "apps/jellyfin/restart", {}) in ASKED); s.until("Apps "); s.send(ESC); s.until("Menu ")
    s.pick("Services"); ok("menu: names failed services", s.until(r"Failed: bad\.service")); s.send(ESC); s.until("Menu ")
    s.pick("Updates"); s.until("Look for"); s.send(ENTER); s.until("is ready"); s.pick("Download")
    ok("menu: follows an update to its end", s.until("Done")); s.send(ENTER); s.until("Menu ")
    s.pick("Small display"); s.until("Wires"); s.pick("On"); ok("menu: display keeps its other settings", s.until("after the next restart") and ("PUT", "panel", {"on": True, "bright": 50}) in ASKED, str(ASKED[-2:])); s.send(ENTER); s.until("Menu ")
    s.pick("Command line"); ok("menu: the command line stays off unless allowed", s.until("switched off")); s.send(ENTER); s.until("Menu ")
    s.pick("Problems"); ok("menu: problems", s.until("The backup is old")); show(s, "problems"); s.send(ENTER); s.until("Menu ")
    n = len(ASKED); s.pick("Switch off"); s.until("Switch off now"); s.send(ENTER); s.until("Menu ")
    ok("menu: Enter alone never switches off", not [a for a in ASKED[n:] if a[0] != "GET"])
    s.pick("Sign out"); ok("signed out", s.until("Dashboard") and ("POST", "logout", {}) in ASKED)
    share(False, [["bad", "The disk is almost full"]])
    ok("status: alerts and readings without signing in", s.until("almost full") and "Memory" in s.text and "2 of 3 running" in s.text and "CODE-1234" not in s.text); show(s, "status")
    s.send(ENTER); s.until("Sign in "); s.send(A.name, ENTER, "wrong password", ENTER)
    ok("a wrong password is refused", s.until("name or password is wrong")); s.send(ENTER, ESC)
    ok("back at the status", s.until("almost full"))
    ok("ends cleanly when asked to", s.end() == 0)
    ok("the terminal is left as it was", s.raw.rstrip().endswith(b"\x1b[?25h"), repr(s.raw[-30:]))


def faults():
    # What failed is said, and one can go back.
    share(True); STATE["broken"] = "setup"
    for size in ((80, 24), (132, 50)):
        s = Screen(*size); wizard(s, True); s.send(ENTER)
        ok(f"{size[0]}x{size[1]}: a failure is explained", s.until("broken on purpose")); s.send(ENTER)
        ok("and one can try again", s.until("Name of the server"))
        t = time.time(); ok("ends at once, whatever is open", s.end() == 0 and time.time() - t < 1.5)
    # Small and odd windows must not end the program.
    for size in ((40, 10), (20, 5), (240, 67)):
        s = Screen(*size); s.read(0.8); s.send(ENTER, DOWN, ENTER)
        ok(f"{size[0]}x{size[1]}: keeps running", os.waitpid(s.pid, os.WNOHANG)[0] == 0); s.end()
    # As over the serial cable.
    s = Screen(100, 30, env={"TERM": "xterm"})
    ok("serial: starts without the animation", s.until("Welcome", 5)); s.end()


def real():
    with open(CODE, "w") as f: f.write(A.code)
    share(True)
    s = Screen(); wizard(s, True); s.send(ENTER)
    ok("a real system is set up", s.until("Your server is ready", 60)); show(s, "ready")
    share(False); s.send(ENTER); ok("menu", s.until("Menu "))
    for item, want in (("Network", "Automatic"), ("Services", "Dashboard"), ("Updates", "This is NuvoraOS"), ("Small display", "Wires"), ("Problems", "Memory")):
        s.pick(item); ok(f"real {item}", s.until(want)); show(s, item); s.send(ESC); s.until("Menu ")
    s.pick("Apps"); ok("real Apps", s.until("No app is installed|State|running")); s.send(ESC); s.until("Menu ")
    s.pick("Sign out"); s.until("Dashboard")
    s.send(ENTER); s.until("Sign in "); s.send(A.name, ENTER, A.password, ENTER)
    ok("signs in with the new account", s.until("Menu ")); s.end()


def record():
    """Goes through the setup at the speed of a person and keeps every change of the screen with its time."""
    frames, marks, start = [], {}, time.time()
    share(True); s = Screen(args=["--animate"])

    def rows():
        for y in range(s.screen.lines):
            row = []
            for c in (s.screen.buffer[y][x] for x in range(s.screen.columns)):
                look = [c.bg, c.fg, int(c.bold)] if c.reverse else [c.fg, c.bg, int(c.bold)]
                if row and row[-1][1] == look: row[-1][0] += c.data
                else: row.append([c.data, look])
            yield row

    def watch(secs):
        end = time.time() + secs
        while time.time() < end:
            s.read(0.012); now = list(rows())
            if not frames or frames[-1][1] != now: frames.append([round(time.time() - start, 3), now])

    def key(k, wait): os.write(s.fd, k.encode()); watch(wait)

    def word(w):
        for c in w: key(c, 0.07)

    watch(4.6); marks["welcome"] = time.time() - start
    key(ENTER, 0.6); key("\x15", 0.1); word("attic"); key(ENTER, 0.5); word("kolk"); watch(0.5); key(ENTER, 0.6); key(ENTER, 0.6)
    word(A.name); key(ENTER, 0.2); word(A.password); key(TAB, 0.2); word(A.password); key(ENTER, 0.6)
    key(ENTER, 0.6); key(DOWN, 0.5); key(ENTER, 1.8); marks["summary"] = time.time() - start
    key(ENTER, 5); marks["end"] = time.time() - start; done = "Your server is ready" in s.text; s.end()
    with open(A.record, "w") as f: json.dump({"marks": marks, "frames": frames}, f)
    ok("the setup was recorded to its end", done, s.text)


with open(CODE, "w") as f: f.write("CODE-1234")
if A.api: API = A.api; real()
else:
    srv = ThreadingHTTPServer(("127.0.0.1", 0), Stub); threading.Thread(target=srv.serve_forever, daemon=True).start()
    API = f"127.0.0.1:{srv.server_port}"
    if A.record: record()
    else:
        if A.part != "faults": stub()
        if A.part != "use": faults()
print(f"{DONE - len(FAILED)} of {DONE} passed"); sys.exit(bool(FAILED))
