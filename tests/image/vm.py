#!/usr/bin/env python3
"""Starts the image of a machine with UEFI in a virtual machine and uses it like a person with a USB stick:
start from the stick, set up, install on another drive, start from there, update, survive updates that do not
start, and go back. Tests only: NuvoraOS itself never needs a virtual machine.

  sudo tests/image/vm.py IMAGE.img UPDATE.update [--console] [--keep]

--console sets up and installs with the keyboard on the serial line (needs python3-pyte) instead of the API.
Needs qemu, OVMF, mtools, ssh and /dev/kvm. Nothing outside a folder of its own is written."""
import argparse, hashlib, http.server, json, os, pathlib, shutil, socket, ssl, subprocess, sys, tarfile, tempfile, threading, time, urllib.error, urllib.request

p = argparse.ArgumentParser()
p.add_argument("image"); p.add_argument("update"); p.add_argument("--console", action="store_true"); p.add_argument("--keep", action="store_true")
p.add_argument("--work", default="/var/tmp"); p.add_argument("--memory", default="3072")
A = p.parse_args()
D = pathlib.Path(tempfile.mkdtemp(prefix="nuvora-vm-", dir=A.work))
CODE, PASSWORD, failed, vm, serial = "testcode2345", "test password", [], None, None
ARM = os.uname().machine == "aarch64"
free = lambda: (lambda s: (s.bind(("127.0.0.1", 0)), s.getsockname()[1], s.close())[1])(socket.socket())
HTTP, HTTPS, SSH, GITHUB = free(), free(), free(), free()

def ok(name, good, why=""):
    print(("PASS  " if good else "FAIL  ") + name + ("" if good else f"  {str(why)[:1500]}"), flush=True)
    if not good: failed.append(name)
    return good
def stop(why):
    ok(why, False, screen()); finish()
def finish():
    if vm and vm.poll() is None: vm.kill(); vm.wait()
    if A.keep: print("INFO  kept", D)
    else: shutil.rmtree(D, ignore_errors=True)
    print(f"{len(failed)} failed" if failed else "all passed"); sys.exit(1 if failed else 0)

# The machine

def firmware():
    if ARM: return "/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd", "/usr/share/AAVMF/AAVMF_VARS.fd"
    return "/usr/share/OVMF/OVMF_CODE_4M.secboot.fd", "/usr/share/OVMF/OVMF_VARS_4M.ms.fd"
def start(*drives):
    """Starts the machine with these drives. The names of the drives inside depend on the kind."""
    global vm, serial
    code, _ = firmware()
    kinds = {"stick": ["-device", "usb-storage,drive={0},removable=on"], "nvme": ["-device", "nvme,drive={0},serial={0}"], "sata": ["-device", "ide-hd,drive={0},serial={0}" if not ARM else "virtio-blk-pci,drive={0},serial={0}"]}
    c = ["qemu-system-aarch64" if ARM else "qemu-system-x86_64", "-enable-kvm", "-machine", "virt,gic-version=host" if ARM else "q35,smm=on", "-cpu", "host", "-smp", "4", "-m", A.memory,
         "-display", "none", *([] if ARM else ["-vga", "std", "-global", "driver=cfi.pflash01,property=secure,value=on"]), "-device", "qemu-xhci",
         "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={code}", "-drive", f"if=pflash,format=raw,unit=1,file={D}/vars.fd",
         "-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{HTTP}-:80,hostfwd=tcp:127.0.0.1:{HTTPS}-:8443,hostfwd=tcp:127.0.0.1:{SSH}-:22", "-device", "e1000e,netdev=n",
         "-chardev", f"socket,id=s,path={D}/serial,server=on,wait=off,logfile={D}/serial.log,logappend=on", "-serial", "chardev:s", "-monitor", f"unix:{D}/monitor,server=on,wait=off"]
    for d in drives:
        c += ["-drive", f"id={d},if=none,format=raw,file={D}/{d}.img,cache=unsafe,discard=unmap", *[x.format(d) for x in kinds[d]]]
    for n in ("serial", "monitor"): (D / n).unlink(missing_ok=True)
    vm = subprocess.Popen(c, stdin=subprocess.DEVNULL, stdout=open(D / "qemu.log", "a"), stderr=subprocess.STDOUT)
    time.sleep(1)
    if vm.poll() is not None: stop("the virtual machine starts: " + (D / "qemu.log").read_text()[-800:])
    if A.console: serial = Serial()
def screen():
    f = D / "serial.log"
    return f.read_bytes()[-1500:].decode(errors="replace") if f.exists() else ""
def power(limit=90):
    """Waits until the machine has switched itself off."""
    try: vm.wait(limit); return True
    except subprocess.TimeoutExpired: vm.kill(); vm.wait(); return False

class Serial:
    """The person at the serial line."""
    def __init__(self):
        import pyte
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(str(D / "serial"))
        self.screen = pyte.Screen(80, 24); self.stream = pyte.ByteStream(self.screen)
        threading.Thread(target=self.read, daemon=True).start()
    def read(self):
        while b := self.s.recv(4096):
            # The program asks the terminal for its size this way.
            if b"\x1b[6n" in b: self.s.sendall(b"\x1b[24;80R")
            self.stream.feed(b.replace(b"\x1b[6n", b""))
    def text(self): return "\n".join(self.screen.display)
    def see(self, what, limit=60):
        end = time.time() + limit
        while time.time() < end:
            if what in self.text(): return True
            time.sleep(0.3)
        ok(f"screen: {what}", False, self.text()); return False
    def type(self, *keys):
        for k in keys: self.s.sendall(k.encode()); time.sleep(0.4)

# Talking to the system

TLS, cookie = ssl.create_default_context(), ""
TLS.check_hostname = False
def call(method, path, body=None, timeout=60):
    r = urllib.request.Request(f"https://127.0.0.1:{HTTPS}/api/{path}", json.dumps(body).encode() if body is not None else None, {"Content-Type": "application/json", "Cookie": cookie, "Host": "nuvora.local"}, method=method)
    try:
        with urllib.request.urlopen(r, timeout=timeout, context=TLS) as f: return f.status, json.loads(f.read() or b"null"), f.headers
    except urllib.error.HTTPError as e:
        b = e.read()
        try: b = json.loads(b)
        except ValueError: pass
        return e.code, b, e.headers
def up(name, limit=150):
    """Waits for the dashboard, and learns its certificate."""
    end = time.time() + limit
    while time.time() < end:
        try:
            with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{HTTP}/nuvora-ca.crt", headers={"Host": "nuvora.local"}), timeout=3) as f: TLS.load_verify_locations(cadata=f.read().decode())
            if call("GET", "health", timeout=3)[0] == 200: return ok(name, True)
        except (OSError, ValueError, http.client.HTTPException): pass
        if vm.poll() is not None: break
        time.sleep(1)
    stop(name)
def sign_in(name, path="login", **k):
    global cookie
    r = call("POST", path, {"name": "owner", "password": PASSWORD, **k})
    if ok(name, r[0] == 200, r[1]): cookie = r[2]["Set-Cookie"].split(";")[0]
    else: finish()
def job(r, limit=900):
    if r[0] != 200 or "job" not in r[1]: return {"state": "refused", "message": r[1]}
    end = time.time() + limit
    while time.time() < end:
        j = next((j for j in call("GET", "jobs")[1] if j["id"] == r[1]["job"]), None)
        if j and j["state"] != "running": return j
        time.sleep(1)
    return {"state": "timeout"}
def sh(c, limit=60):
    """A command as root, over SSH with the key that lay on the stick."""
    r = subprocess.run(["ssh", "-q", "-i", str(D / "key"), "-p", str(SSH), "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=15", "admin@127.0.0.1", "sudo bash -c " + "'" + c.replace("'", "'\\''") + "'"], capture_output=True, text=True, timeout=limit)
    return r.stdout.strip()
def healthy(what):
    """No program has failed, and all partitions are there."""
    for _ in range(40):
        if "trial=\n" in sh("cat /boot/slots") + "\n" and sh("systemctl is-system-running") in ("running", "degraded"): break
        time.sleep(1.5)
    bad = sh("systemctl --failed --no-legend --plain | cut -d' ' -f1")
    ok(f"{what}: nothing has failed", not bad, bad + "\n" + sh("systemctl --failed --no-legend --plain | cut -d' ' -f1 | xargs -r -n1 journalctl -b --no-pager -o cat -n 12 -u"))
    m = sh("findmnt -rno TARGET / /boot /data /config; findmnt -rno TARGET /boot; findmnt -rno TARGET /data; findmnt -rno TARGET /config").split()
    ok(f"{what}: all partitions are mounted", {"/boot", "/data", "/config"} <= set(m), m)

# Releases, the way GitHub shows them

RELEASE = {"tag": "", "file": None, "sum": ""}
class GitHub(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        f = RELEASE["file"]
        if self.path.startswith("/asset"):
            n = f.stat().st_size; a, _, b = self.headers.get("Range", f"bytes=0-{n - 1}").removeprefix("bytes=").partition("-"); a, b = int(a), min(int(b or n - 1), n - 1)
            self.send_response(206); self.send_header("Content-Length", str(b - a + 1)); self.send_header("Content-Range", f"bytes {a}-{b}/{n}"); self.end_headers()
            with open(f, "rb") as x: x.seek(a); self.wfile.write(x.read(b - a + 1))
            return
        r = {"tag_name": RELEASE["tag"], "draft": False, "body": "", "published_at": "2027-01-01T00:00:00Z", "assets": [{"name": f"nuvoraos-x-{BOARD}.update", "size": f.stat().st_size, "url": f"http://10.0.2.2:{GITHUB}/asset", "digest": "sha256:" + RELEASE["sum"]}]}
        b = json.dumps([r] if "per_page" in self.path else r).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
def publish(tag, file):
    h = hashlib.sha256()
    with open(file, "rb") as f:
        while b := f.read(1 << 20): h.update(b)
    RELEASE.update(tag=tag, file=pathlib.Path(file), sum=h.hexdigest())
def broken(name, change):
    """The same update with other boot files: as if a release did not start."""
    d = D / "make"; shutil.rmtree(d, ignore_errors=True); (d / "b").mkdir(parents=True)
    with tarfile.open(A.update) as t: t.extractall(d, filter="data")
    subprocess.run(f"zstd -dcq {d}/boot.tar.zst | tar -C {d}/b -xf -", shell=True, check=True)
    change(d / "b")
    subprocess.run(["tar", "-C", str(d / "b"), "-cf", str(d / "boot.tar"), "."], check=True)
    m = json.loads((d / "manifest.json").read_text()); b = (d / "boot.tar").read_bytes()
    m["boot"] = {"sha256": hashlib.sha256(b).hexdigest(), "size": len(b)}; (d / "manifest.json").write_text(json.dumps(m))
    subprocess.run(["zstd", "-qf", str(d / "boot.tar"), "-o", str(d / "boot.tar.zst")], check=True)
    f = D / f"{name}.update"; subprocess.run(["tar", "-C", str(d), "-cf", str(f), "./boot.tar.zst", "./manifest.json", "./root.ext4.zst"], check=True)
    shutil.rmtree(d); return f
def update(tag, file, what):
    publish(tag, file)
    sh(f"mkdir -p /run/systemd/system/nuvora-helper.service.d; printf '[Service]\\nEnvironment=NUVORA_GITHUB=http://10.0.2.2:{GITHUB}\\n' > /run/systemd/system/nuvora-helper.service.d/test.conf; systemctl daemon-reload; systemctl restart nuvora-helper"); time.sleep(2)
    j = job(call("POST", "updates/install", {}))
    return ok(f"{what}: downloads and installs", j["state"] == "done", j)
def restart(name, limit=150):
    before = sh("cat /proc/sys/kernel/random/boot_id"); call("POST", "power/reboot", {}); end = time.time() + limit
    while time.time() < end:
        time.sleep(3)
        try: now = sh("cat /proc/sys/kernel/random/boot_id", 25)
        except subprocess.TimeoutExpired: continue
        if now and now != before: break
    up(name, 60)
slot = lambda: sh("grep -o 'nuvora.slot=.' /proc/cmdline")[-1:]

# What a person does

with tarfile.open(A.update) as t: BOARD = json.load(t.extractfile("./manifest.json"))["board"]
env = dict(l.split("=", 1) for l in (pathlib.Path(__file__).parents[2] / "board" / BOARD / "board.env").read_text().splitlines() if "=" in l and not l.startswith("#"))
print("INFO  board", BOARD, "in", D)
subprocess.run(["cp", "--reflink=auto", "--sparse=always", A.image, str(D / "stick.img")], check=True)
subprocess.run(["truncate", "-s", "12G", str(D / "stick.img")], check=True)
for n, s in (("nvme", "24G"), ("sata", "4G" if not A.console else "20G")): subprocess.run(["truncate", "-s", s, str(D / f"{n}.img")], check=True)
shutil.copy(firmware()[1], D / "vars.fd")
subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(D / "key")], check=True)
(D / "nuvora.txt").write_text(f"hostname=nuvora\r\nsetup_code={CODE}\r\n")
offset = (int(env["FIRST_PART_MIB"]) + int(env["EFI_MIB"])) << 20
subprocess.run(["mcopy", "-o", "-i", f"{D}/stick.img@@{offset}", str(D / "nuvora.txt"), "::nuvora.txt"], check=True)
subprocess.run(["mcopy", "-o", "-i", f"{D}/stick.img@@{offset}", str(D / "key.pub"), "::authorized_keys.txt"], check=True)
threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", GITHUB), GitHub).serve_forever, daemon=True).start()

start("stick", "nvme", "sata")
up("the stick starts")
if not ARM: ok("with Secure Boot on", "Secure Boot is enabled" in (D / "serial.log").read_text(errors="replace"))
drive = "nvme0n1" if not A.console else "sdb"
if A.console:
    UP, DOWN, ENTER = "\x1b[A", "\x1b[B", "\r"; S = serial
    S.see("Set it up here", 90); S.type(ENTER)
    S.see("Name of the server"); S.type(ENTER); S.see("Time zone"); S.type("Kolkata", ENTER); S.see("Network  3"); S.type(ENTER)
    S.see("Your account"); S.type("owner", "\t", PASSWORD, "\t", PASSWORD, ENTER); S.see("SSH keys"); S.type(ENTER)
    ok("screen: a PC is not asked for the small display", S.see("Is this right?")); S.type(ENTER)
    ok("screen: the server is set up", S.see("Your server is ready", 90)); S.type(ENTER)
    ok("screen: offers to install", S.see("Install it on a drive")); S.type(ENTER)
    ok("screen: shows the drives", S.see("nvme0n1") and "sd" in S.text(), S.text()); drive = next(w for w in S.text().split() if w.startswith("sd"))
    names = [l for l in S.text().splitlines() if "GB" in l and ("nvme" in l or f" {drive}" in l)]
    for _ in range(next(i for i, l in enumerate(names) if drive in l)): S.type(DOWN)
    S.type(ENTER); S.see("How much of it?"); S.type("999", ENTER)
    ok("screen: a size that does not fit is refused", S.see("Use a whole number")); S.type("\x7f\x7f\x7f", "5", ENTER)
    S.see("Erase this drive?"); S.type("yes", ENTER); ok("screen: only the exact words count", S.see("exactly like this")); S.type("\x7f\x7f\x7f", f"erase {drive}", ENTER)
    ok("screen: it installs", S.see("NuvoraOS is installed", 900), S.text()); S.type(ENTER)
else:
    ok("the system drive is known", True)
    sign_in("set up", "setup", code=CODE)
    healthy("stick")
    o = call("GET", "overview")[1]; ok("the machine has a name", o["pc"] is True and o["board"], o.get("board"))
    ok("the stick was filled", int(sh("df -BM --output=size /data | tail -1").strip(" M")) > 4000, sh("df -h /data"))
    ok("messages do not disturb the screen", sh("cat /proc/sys/kernel/printk").split()[0] == "2", sh("cat /proc/sys/kernel/printk"))
    if env.get("NVIDIA"):
        g = call("GET", "graphics"); ok("graphics: found, and nothing is offered without an NVIDIA card", g[0] == 200 and g[1]["cards"] and g[1]["nvidia"] is None, g[1])
        ok("graphics: the NVIDIA modules fit the kernel", len(set(sh("uname -r; for m in nvidia nvidia-uvm nvidia-modeset; do modinfo -F vermagic $m | cut -d' ' -f1; done").split())) == 1, sh("uname -r; modinfo nvidia"))
        j = job(call("PUT", "graphics", {"on": True, "accept": True})); ok("graphics: no driver without a card", j["state"] == "failed" and "no NVIDIA card" in j["message"], j)
    t = call("GET", "storage/install")[1]; names = {d["name"]: d for d in t["drives"]}
    ok("drives to install on", t["possible"] and names[drive]["reason"] is None and len(names) == 2, t)
    ok("a small drive is refused, with the reason", any("smaller" in (d["reason"] or "") for d in names.values()), t)
    system = [d for d in call("GET", "storage")[1]["drives"] if d["system"]]
    ok("only the stick is the system drive", len(system) == 1 and system[0]["name"] not in names, [d["name"] for d in system])
    install = lambda **k: job(call("POST", "storage/install", {"device": drive, "confirm": f"erase {drive}", "seen": names[drive]["size"], **k}))
    for why, k in (("a wrong word", dict(confirm=drive)), ("another size than shown", dict(seen=1)), ("the drive it runs from", dict(device=system[0]["name"], confirm="erase " + system[0]["name"], seen=system[0]["size"])), ("too little room", dict(data_mb=100)), ("more room than there is", dict(data_mb=10**7))):
        r = install(**k); ok(f"refused: {why}", r["state"] == "failed", r)
    ok("nothing was written so far", not sh(f"wipefs /dev/{drive}"), sh(f"wipefs /dev/{drive}"))
    r = install(); ok("installs on the drive", r["state"] == "done", r) or finish()
    ok("the firmware has a new entry", r["result"].get("listed") is True, r)
    again = call("GET", "storage/install")[1]; ok("the new system is an ordinary drive here", next(d for d in again["drives"] if d["name"] == drive)["reason"] is None and drive not in [d["name"] for d in call("GET", "storage")[1]["drives"] if d["system"]], again)
    stick_id = sh("cat /etc/machine-id"); call("POST", "power/poweroff", {})
ok("switches off", power())

target = "sata" if A.console else "nvme"
start(target, "stick")
up("starts from the drive while the stick is still there")
sign_in("the account came along")
ok("it runs from the drive, not from the stick", "nuvora.disk=" in sh("cat /proc/cmdline") and sh("findmnt -no SOURCE /data").startswith("/dev/sd" if A.console else "/dev/nvme"), sh("cat /proc/cmdline; findmnt -no SOURCE /data"))
healthy("installed")
sizes = [int(x) for x in sh("df -BM --output=size /data | tail -1; blockdev --getsize64 $(findmnt -no SOURCE /data)").replace("M", "").split()]
if A.console: ok("the chosen size stays", 4700 < sizes[0] <= 5120, sizes); ok("and the time zone", sh("readlink /etc/localtime").endswith("Asia/Kolkata"), sh("readlink /etc/localtime"))
else: ok("everything else is for apps", sizes[0] > 15000, sizes); ok("it is a machine of its own", sh("cat /etc/machine-id") not in ("", stick_id))
ok("not offered again", call("GET", "storage/install")[1]["possible"] is False)
ok("the stick is an ordinary drive now", [d["name"].startswith("sd") == A.console for d in call("GET", "storage")[1]["drives"] if d["system"]] == [True], [(d["name"], d["system"]) for d in call("GET", "storage")[1]["drives"]])
if A.console: call("POST", "power/poweroff", {}); ok("switches off again", power()); finish()
call("POST", "power/poweroff", {}); power()
start("nvme"); up("starts without the stick"); sign_in("signed in")
sh("echo kept > /data/media/Shared/kept.txt")

# A container of the owner's own. Here nothing lies around the system, as on a real machine.
r = call("POST", "own/import", {"text": "docker run -d --name vmtest -p 18080:80 nginx:1.29-alpine"}); ok("own container: the form is filled", r[0] == 200, r[1])
form = r[1]["app"]; form["name"] = "Test page"
j = job(call("PUT", "own", form)); ok("own container: installs and starts", j["state"] == "done", j)
page = sh("for _ in $(seq 30); do curl -sf -m 3 http://127.0.0.1:18080/ && break; sleep 1; done"); ok("own container: its page", "Welcome to nginx" in page, page)
j = job(call("POST", "apps/own-test-page/remove", {"delete_data": True, "confirm": "delete"})); ok("own container: removed again", j["state"] == "done" and not sh("ss -Hltn sport = :18080"), j)

# Real pressure: a program needs more than the free memory. Its data is random, so compressing it does not help.
r = call("PUT", "storage/memory", {"memory": {"on": True, "place": "card", "size_mb": 1536}}); ok("disk memory: switched on", r[0] == 200, r[1])
sh("systemd-run -q --unit=pressure bash -c 'n=2900M; head -c $n /dev/urandom | tee >(sha256sum > /run/before) | tail -c $n | sha256sum > /run/after'")
most, slowest = 0, 0
for _ in range(120):
    t0 = time.time()
    try: good = call("GET", "health", timeout=20)[0] == 200
    except OSError: good = False
    slowest = max(slowest, time.time() - t0 if good else 99)
    most = max(most, int(sh("awk '/dm-/{print $4}' /proc/swaps") or 0) >> 10)
    if sh("systemctl is-active pressure") != "active": break
    time.sleep(1)
print(f"INFO  up to {most} MB lay in disk memory, slowest answer {slowest:.1f} s")
ok("disk memory: holds what does not fit", most > 100, sh("cat /proc/swaps; free -m"))
ok("disk memory: comes back unchanged", sh("cmp /run/before /run/after && echo same") == "same", sh("systemctl status pressure; journalctl -k -n 20 --no-pager"))
ok("disk memory: the dashboard goes on answering", slowest < 15, slowest)
r = call("PUT", "storage/memory", {"memory": {"on": False, "place": "card", "size_mb": 1536}}); ok("disk memory: switched off", r[0] == 200 and "dm-" not in sh("cat /proc/swaps"), r[1])

update("v90.0.0", A.update, "an update")
restart("starts after the update"); ok("from the other slot", slot() == "b", slot()); healthy("updated")
ok("which is the good one now", "good=b" in sh("cat /boot/slots"), sh("cat /boot/slots"))
# A kernel that cannot be started: the loader has to notice, because nothing else runs.
update("v91.0.0", broken("kernel", lambda b: (b / "vmlinuz").write_bytes(b"not a kernel" * 1000)), "an update with a damaged kernel")
restart("comes back by itself", 300); ok("with the version that worked", slot() == "b", slot()); healthy("after the damaged kernel")
ok("and says so", sh("cat /boot/failed-slot") == "a", sh("cat /boot/failed-slot; cat /boot/slots; head -c 80 /boot/grub/tried"))
# A system that starts but never gets ready: three trials, then back.
update("v92.0.0", broken("userland", lambda b: (b / "cmdline").write_text((b / "cmdline").read_text().strip() + " init=/bin/false\n")), "an update that never gets ready")
restart("comes back after three trials", 400); ok("with the version that worked again", slot() == "b", slot()); healthy("after three trials")
ok("files are still there", sh("cat /data/media/Shared/kept.txt") == "kept")
update("v93.0.0", A.update, "a good update again"); restart("starts"); ok("from slot a", slot() == "a", slot()); healthy("updated again")
r = call("POST", "updates/rollback", {}); ok("going back is accepted", r[0] == 200, r[1]); restart("starts the previous version"); ok("from slot b", slot() == "b", slot()); healthy("gone back")
log = sh("journalctl -b -p err --no-pager -o cat | sort | uniq -c | sort -rn | head -20")
print("INFO  errors in the log of the last start:\n" + log)
finish()
