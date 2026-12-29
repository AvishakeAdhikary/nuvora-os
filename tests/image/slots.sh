#!/bin/bash
# A/B updates from start to finish on a small loop disk with the real partition ids: the shipped initramfs
# script, boot-config, boot-ok and helper binary, but without starting a kernel. Needs root.
#   slots.sh HELPER_BINARY [pi]      pi: with the start files and trial starts of a Raspberry Pi
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd); HELPER=$(realpath "${1:?helper binary}"); MODE=${2:-extlinux}
if [ -z "${INNER:-}" ]; then INNER=1 exec unshare -m -n --propagation private bash "$0" "$HELPER" "$MODE"; fi
T=$(mktemp -d); export T; L=; H=
cleanup() { [ -z "${G:-}" ] || kill "$G" 2>/dev/null || true; [ -z "$H" ] || kill "$H" 2>/dev/null || true; cd /; umount /boot "$T/cfg" 2>/dev/null || true; [ -z "$L" ] || losetup -d "$L"; rm -rf "$T"; }
trap cleanup EXIT
bad=0
ok() { local n=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS  $n"; else echo "FAIL  $n"; bad=1; fi; }
has() { grep -q "$1" "$2"; }

# The disk
P=4e55564f-5241-4f53-8000-00000000000
truncate -s 200M "$T/disk"
sfdisk -q "$T/disk" <<X
label: gpt
size=16M, uuid=${P}1
size=64M, uuid=${P}2
size=32M, uuid=${P}a
size=32M, uuid=${P}b
size=16M, uuid=${P}5
size=16M, uuid=${P}6
X
L=$(losetup -f --show -P "$T/disk"); udevadm settle 2>/dev/null || true
mkfs.vfat "${L}p1" >/dev/null; mkfs.ext4 -q "${L}p2"; mkfs.vfat "${L}p5" >/dev/null; mkfs.vfat "${L}p6" >/dev/null
mkdir -p /boot /dev/disk "$T/bin" "$T/state/state/updates" "$T/share" "$T/run" "$T/pay" /usr/lib/nuvora
mount -t tmpfs tmpfs /dev/disk; mkdir /dev/disk/by-partuuid
for n in 1:1 2:2 3:a 4:b; do ln -s "${L}p${n%:*}" "/dev/disk/by-partuuid/$P${n#*:}"; done
mount -t tmpfs tmpfs /usr/lib/nuvora; cp "$ROOT"/rootfs/usr/lib/nuvora/* /usr/lib/nuvora/; chmod +x /usr/lib/nuvora/*
mount "${L}p2" /boot; mkdir -p /boot/a/dtbo "/boot/$MODE"
export NUVORA_CONFIG=$T/cfg; mkdir "$NUVORA_CONFIG"; mount "${L}p1" "$NUVORA_CONFIG"
for f in vmlinuz initrd.img board.dtb; do echo one > /boot/a/$f; done; echo quiet > /boot/a/cmdline; : > /boot/a/overlays
printf 'default=a\ntrial=\ntries=0\ngood=a\n' > /boot/slots; /usr/lib/nuvora/boot-config /boot

# Updates, made the same way as build/bundle.sh
bundle() { # version
  local d=$T/pay/$1; rm -rf "$d"; mkdir -p "$d/b/dtbo"
  head -c 20M /dev/urandom > "$d/root"; echo "$1" | dd of="$d/root" conv=notrunc status=none
  for f in vmlinuz initrd.img board.dtb; do echo "$1" > "$d/b/$f"; done; echo quiet > "$d/b/cmdline"; : > "$d/b/overlays"
  tar -C "$d/b" -cf "$d/boot" .
  part() { printf '{"sha256":"%s","size":%s}' "$(sha256sum "$1" | cut -d' ' -f1)" "$(stat -c%s "$1")"; }
  printf '{"format":1,"version":"%s","board":"testboard","kernel":"k","root":%s,"boot":%s}' "$1" "$(part "$d/root")" "$(part "$d/boot")" > "$d/manifest.json"
  zstd -q "$d/root" -o "$d/root.ext4.zst"; zstd -q "$d/boot" -o "$d/boot.tar.zst"
  tar -C "$d" -cf "$T/state/state/updates/$1.update" ./boot.tar.zst ./manifest.json ./root.ext4.zst
}
bundle 2.0.0; bundle 3.0.0; bundle 4.0.0; bundle 1.0.0
# Same manifest, other contents
cp "$T/pay/2.0.0/root.ext4.zst" "$T/pay/3.0.0/keep"; ( cd "$T/pay/3.0.0"; mv root.ext4.zst real; mv keep root.ext4.zst; tar -cf "$T/state/state/updates/swapped.update" ./boot.tar.zst ./manifest.json ./root.ext4.zst; mv real root.ext4.zst )

# A private repository like GitHub's: it wants a token, sends downloads on to another address that must not see
# the token, and breaks off every third download. 4.0.0 is not released.
ip link set lo up; echo test/repo > "$T/share/update-repo"
python3 - "$T/state/state/updates" "$T/port" 2> "$T/github.log" <<'Y' &
import hashlib, http.server, json, os, re, sys
d = sys.argv[1]; n = 0
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        global n
        me = f"http://127.0.0.1:{s.server.server_port}"
        def rel(v, f):
            b = open(f"{d}/{f}", "rb").read()
            return {"tag_name": "v" + v, "draft": False, "body": "notes", "published_at": "2026-01-01T00:00:00Z", "assets": [{"name": f"nuvoraos-{v}-testboard.update", "size": len(b), "url": f"{me}/asset/{f}", "digest": "sha256:" + hashlib.sha256(b).hexdigest()}]}
        def send(code, b=b"{}", h={}):
            s.send_response(code)
            for k, v in {"Content-Length": str(len(b)), **h}.items(): s.send_header(k, v)
            s.end_headers(); s.wfile.write(b)
        auth = s.headers.get("Authorization")
        if s.path.startswith("/store/"):
            if auth: return send(400)
            n += 1
            a, e = map(int, re.findall(r"\d+", s.headers["Range"]))
            b = open(f"{d}/{s.path[7:]}", "rb").read()[a:e + 1]
            s.send_response(206); s.send_header("Content-Length", str(len(b))); s.end_headers()
            return s.wfile.write(b[:len(b) // 2] if n % 3 == 1 else b)
        if auth and auth != "Bearer good_token": return send(401)
        if not auth: return send(404)
        if s.path.startswith("/asset/"): return send(302, h={"Location": f"http://localhost:{s.server.server_port}/store/{s.path[7:]}"})
        if s.path.startswith("/repos/test/repo/releases/latest"): return send(200, json.dumps(rel("3.0.0", "3.0.0.update")).encode())
        if s.path.startswith("/repos/test/repo/releases"): return send(200, json.dumps([rel(v, f + ".update") for v, f in [("3.0.0", "3.0.0"), ("2.5.0", "swapped"), ("2.0.0", "2.0.0"), ("1.0.0", "1.0.0")]]).encode())
        send(404)
w = http.server.ThreadingHTTPServer(("0.0.0.0", 0), H); open(sys.argv[2], "w").write(str(w.server_port)); w.serve_forever()
Y
G=$!; for _ in $(seq 50); do [ -s "$T/port" ] && break; sleep 0.1; done

# Pretend to have started from a slot running a version
cp /proc/cmdline "$T/cmdline"; mount --bind "$T/cmdline" /proc/cmdline
export NUVORA_RELEASE=$T/release NUVORA_SHARE=$T/share
running() { echo "quiet nuvora.slot=$1" > "$T/cmdline"; printf 'NUVORA_VERSION=%s\nNUVORA_BOARD=testboard\nNUVORA_COMMIT=x\nNUVORA_START=%s\n' "$2" "$MODE" > "$T/release"; }
NUVORA_STATE=$T/state NUVORA_SHARE=$T/share NUVORA_RUN=$T/run NUVORA_APPS=$T/apps NUVORA_GITHUB=http://127.0.0.1:$(cat "$T/port") "$HELPER" > "$T/helper.log" 2>&1 & H=$!
for _ in $(seq 50); do [ -S "$T/run/helper.sock" ] && break; sleep 0.1; done
ask() { python3 - "$T/run/helper.sock" "$1" <<'Y'
import socket, sys, json
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(sys.argv[2].encode() + b"\n")
for l in s.makefile():
    m = json.loads(l)
    if "progress" not in m: print(l.strip()); sys.exit("err" in m)
sys.exit(2)
Y
}
install() { ask "{\"op\":\"update_install\",\"file\":\"$T/state/state/updates/$1.update\"}"; }
refused() { ! install "$1"; }
# One start of the machine: U-Boot follows extlinux, then the initramfs script runs. SLOT is what then goes on.
# The firmware of a Raspberry Pi follows autoboot.txt, and reads the command line from the start partition of the slot.
printf '#!/bin/sh\necho "$@" > "$T/rebooted"\nkill $PPID\n' > "$T/bin/reboot"
printf '#!/bin/sh\n[ "$1" != reboot ] || touch "$T/asked"\nexit ${HEALTHY:-0}\n' | tee "$T/bin/curl" "$T/bin/systemctl" "$T/bin/mountpoint" >/dev/null
printf '#!/bin/sh\ntouch "$T/tryboot"\nkill $PPID\n' > "$T/bin/nuvora-tryboot"
printf '#!/bin/sh\n:\n' > "$T/bin/sleep"; chmod +x "$T"/bin/*
fw() { # all or tryboot: the slot that autoboot.txt names
  mkdir -p "$T/f"; mount "${L}p1" "$T/f"; sed -n "/^\[$1\]/,/^boot_partition/s/^boot_partition=//p" "$T/f/autoboot.txt" | tr 23 ab; umount "$T/f"
}
script() {
  NUVORA_DISKS="${L#/dev/}*" PATH=$T/bin:$PATH sh "$ROOT/rootfs/etc/initramfs-tools/scripts/local-premount/nuvora-slot" > "$T/initramfs.log" 2>&1 || true
  if mountpoint -q /nvb; then umount /nvb; fi; if mountpoint -q /nvc; then umount /nvc; fi
}
start_() { # slot: the firmware loads it
  local n=5; [ "$1" = a ] || n=6
  mount -o ro "${L}p$n" "$T/f"; cp "$T/f/cmdline.txt" "$T/cmdline"; umount "$T/f"; SLOT=$(sed -n 's/.*nuvora.slot=\(.\).*/\1/p' "$T/cmdline")
}
boot_pi() {
  rm -f "$T/rebooted" "$T/tryboot"; umount /boot "$NUVORA_CONFIG"; start_ "$(fw all)"; script
  if [ -e "$T/tryboot" ]; then start_ "$(fw tryboot)"; script; fi
  mount "${L}p2" /boot; mount "${L}p1" "$NUVORA_CONFIG"
}
boot() {
  [ "$MODE" != pi ] || { boot_pi; return; }
  local s; s=$(sed -n 's/^default //p' /boot/extlinux/extlinux.conf); echo "quiet nuvora.slot=$s" > "$T/cmdline"; rm -f "$T/rebooted"
  umount /boot; NUVORA_DISKS="${L#/dev/}*" PATH=$T/bin:$PATH sh "$ROOT/rootfs/etc/initramfs-tools/scripts/local-premount/nuvora-slot" > "$T/initramfs.log" 2>&1 || true
  mountpoint -q /nvb && umount /nvb; mount "${L}p2" /boot; SLOT=$s
}
next() {
  if [ "$MODE" = pi ]; then
    # shellcheck disable=SC1091
    ( trial=''; tries=0; . /boot/slots; [ -z "$trial" ] || [ "$tries" = 0 ] || { [ "$(fw all)" != "$1" ] && [ "$(fw tryboot)" = "$1" ]; exit; }; [ "$(fw all)" = "$1" ] ); return
  fi
  [ "$(sed -n 's/^default //p' /boot/extlinux/extlinux.conf)" = "$1" ]
}

running a 1.5.0
ok "private repository without a token is explained" sh -c "$(declare -f ask); ask '{\"op\":\"update_check\"}' | grep -q 'access token'"
ok "wrong token refused" sh -c "$(declare -f ask); ask '{\"op\":\"update_token\",\"token\":\"bad\"}' | grep -q 'does not accept'"
ok "right token accepted" ask '{"op":"update_token","token":"good_token"}'
ok "token is stored encrypted" sh -c "grep -q '^sealed:' $T/state/secrets/github/token"
ok "newest release found" sh -c "$(declare -f ask); ask '{\"op\":\"update_check\"}' | grep -q '3.0.0.*'"
ok "file that is not a release refused" refused 4.0.0
ok "older version refused" refused 1.0.0
ok "changed contents refused" refused swapped
ok "slot a still starts after refused updates" next a
ok "no trial after refused updates" has '^trial=$' /boot/slots
ok "install 2.0.0 while slot a runs" install 2.0.0
ok "system written to slot b" cmp -n "$(stat -c%s "$T/pay/2.0.0/root")" "$T/pay/2.0.0/root" "${L}p4"
ok "slot b starts next, on trial" next b
ok "slot a kept" has '^one$' /boot/a/vmlinuz
boot; ok "trial start is counted" has '^tries=2$' /boot/slots
PATH=$T/bin:$PATH /usr/lib/nuvora/boot-ok >/dev/null
ok "healthy slot b becomes the default" has '^good=b$' /boot/slots
ok "trial over" has '^trial=$' /boot/slots
running b 2.0.0; boot; ok "slot b starts again" [ "$SLOT" = b ]
running b 2.0.0; ok "download and install the newest release while slot b runs" ask '{"op":"update_fetch"}'
ok "broken downloads were continued" test "$(grep -c /store/ "$T/github.log")" -gt 2
ok "downloaded file is removed" test ! -e "$T/state/state/updates/download.update"
ok "slot a starts next, on trial" next a
for i in 1 2 3; do boot; ok "failing start $i is slot a" [ "$SLOT" = a ]; done
if PATH=$T/bin:$PATH HEALTHY=1 /usr/lib/nuvora/boot-ok >/dev/null 2>&1; then r=1; else r=0; fi; ok "unhealthy slot is not accepted" [ $r = 0 ]
ok "unhealthy slot restarts the machine" test -f "$T/asked"
boot
if [ "$MODE" = pi ]; then ok "after three failures the good slot stays, without another restart" test ! -e "$T/tryboot"
else ok "after three failures the script restarts the machine" test -f "$T/rebooted"; fi
ok "slot b starts next" next b
ok "the failed slot is recorded" has '^a$' /boot/failed-slot
ok "the FAT drive says so" sh -c "mkdir -p $T/c && mount ${L}p1 $T/c && grep -q 'Slot a failed' $T/c/boot-log.txt; r=\$?; umount $T/c; exit \$r"
boot; ok "slot b is running again" [ "$SLOT" = b ]; ok "no restart loop" test ! -f "$T/rebooted"
running b 2.0.0; ok "go back by hand" ask '{"op":"update_rollback"}'; ok "slot a is next, on trial" next a

# The owner asks for the other version with a file on the FAT drive
/usr/lib/nuvora/boot-config /boot default=b good=b trial= tries=0
mount "${L}p1" "$T/c"; : > "$T/c/use-other-version.txt"; umount "$T/c"
boot; ok "file on the FAT drive switches versions" next a; ok "and restarts" test -f "$T/rebooted"
mount "${L}p1" "$T/c"; ok "the file is used once" test ! -e "$T/c/use-other-version.txt"; umount "$T/c"
ok "the version before stays the fallback" has '^good=b$' /boot/slots

# Rescue from another running system
umount /boot "$NUVORA_CONFIG"; D=${L#/dev/}
rescue() { bash "$ROOT/rootfs/usr/sbin/nuvora-rescue" "$@"; }
yes_() { echo "$D" | rescue "$@" 2>&1 | tee "$T/last"; return "${PIPESTATUS[1]}"; }
no_() { ! echo no | rescue "$@"; }
on() { mount "${L}p2" /boot; ok "$@"; umount /boot; }
rescue > "$T/list"; ok "rescue: lists the card" has "$D" "$T/list"
ok "rescue: switch" rescue switch "$D"; on "rescue: slot b is next" next b
ok "rescue: nothing happens without the typed name" no_ reinstall "$D" "$T/state/state/updates/3.0.0.update"
ok "rescue: damaged file refused" sh -c "! echo $D | bash $ROOT/rootfs/usr/sbin/nuvora-rescue reinstall $D $T/state/state/updates/swapped.update"
dd if=/dev/zero of="${L}p3" bs=1M count=8 status=none
ok "rescue: reinstall a damaged slot" yes_ reinstall "$D" "$T/state/state/updates/3.0.0.update"
ok "rescue: system is back" cmp -n "$(stat -c%s "$T/pay/3.0.0/root")" "$T/pay/3.0.0/root" "${L}p3"
on "rescue: slot a is next" next a; on "rescue: slot b is kept" has 2.0.0 /boot/b/vmlinuz
ok "rescue: check" yes_ check "$D"
ok "rescue: new login code" rescue reset-login "$D"
mount "${L}p1" "$T/c"; ok "rescue: asks for a new code" test -e "$T/c/reset-dashboard.txt"; umount "$T/c"
if [ "$MODE" = pi ]; then
  mount -o ro "${L}p5" "$T/f"; ok "the start partition has the files of its slot" sh -c "[ \"\$(cat $T/f/vmlinuz)\" = 3.0.0 ] && ! ls $T/f | grep -q '\.new\$'"; umount "$T/f"
fi
mount "${L}p2" /boot; ok "rescue: a card in use is refused" sh -c "! bash $ROOT/rootfs/usr/sbin/nuvora-rescue switch $D"
ok "rescue: other disks are refused" sh -c "! bash $ROOT/rootfs/usr/sbin/nuvora-rescue switch sda"
[ $bad = 0 ] || cat "$T/last" 2>/dev/null
[ $bad = 0 ] && echo "all passed" || { echo "--- helper log"; tail "$T/helper.log"; }
exit $bad
