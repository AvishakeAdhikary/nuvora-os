#!/bin/bash
# Erase, mount and unmount a virtual removable SCSI drive (kernel module scsi_debug) with the helper binary.
# Only the drive that this script created is ever written to. Needs root.
#   drives.sh HELPER_BINARY
set -euo pipefail
HELPER=$(realpath "${1:?helper binary}")
if [ -z "${INNER:-}" ]; then
  # scsi_debug is not in every kernel package; say so instead of passing.
  grep -q '^scsi_debug ' /proc/modules && { echo "scsi_debug is already loaded, not touching it" >&2; exit 2; }
  modprobe scsi_debug dev_size_mb=300 removable=1 || { echo "SKIP  this kernel has no scsi_debug module"; exit 3; }
  r=0; INNER=1 unshare -m -n --propagation private bash "$0" "$HELPER" || r=$?
  udevadm settle; for _ in 1 2 3 4 5; do modprobe -r scsi_debug 2>/dev/null && break; sleep 1; done; exit $r
fi
T=$(mktemp -d); H=; bad=0
cleanup() { [ -z "$H" ] || kill "$H" 2>/dev/null || true; rm -rf "$T"; }
trap cleanup EXIT
ok() { local n=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS  $n"; else echo "FAIL  $n  $(cat "$T/last" 2>/dev/null)"; bad=1; fi; }
D=; for _ in $(seq 20); do D=$(lsblk -dno NAME,MODEL | awk '$2=="scsi_debug"{print $1}'); [ -z "$D" ] || break; sleep 0.5; done
[ "$(wc -w <<< "$D")" = 1 ] && [ "$(cat "/sys/block/$D/size")" = 614400 ] || { echo "cannot tell which drive is the virtual one" >&2; exit 2; }
mkdir -p /media /boot; mount -t tmpfs tmpfs /media
NUVORA_STATE=$T/state NUVORA_SHARE=$T/share NUVORA_RUN=$T/run NUVORA_APPS=$T/apps "$HELPER" > "$T/log" 2>&1 & H=$!
for _ in $(seq 50); do [ -S "$T/run/helper.sock" ] && break; sleep 0.1; done
ask() { python3 - "$T/run/helper.sock" "$1" > "$T/last" <<'Y'
import socket, sys, json
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(sys.argv[2].encode() + b"\n")
for l in s.makefile():
    m = json.loads(l)
    if "progress" not in m: print(l.strip()); sys.exit("err" in m)
sys.exit(2)
Y
}
format() { ask "{\"op\":\"format\",\"device\":\"$1\",\"fs\":\"$2\",\"label\":\"$3\",\"confirm\":\"$4\"}"; }
on() { ask "{\"op\":\"mount\",\"device\":\"$1\"}"; }
off() { ask "{\"op\":\"unmount\",\"device\":\"$1\"}"; }
refused() { local why=$1; shift; ! "$@" && grep -q "$why" "$T/last"; }

ok "an empty drive has nothing to mount" refused "no file system" on "$D"
ok "erasing needs the typed words" refused "to confirm" format "$D" ext4 test "erase"
ok "a bad label is refused" refused "label" format "$D" ext4 "a b;c" "erase $D"
for fs in ext4 exfat btrfs; do
  ok "$fs: erase and format" format "$D" $fs "n-$fs" "erase $D"
  # A minimal kernel may lack a file system; the board's kernel is checked by tests/image/verify.sh.
  modprobe $fs 2>/dev/null || true; if ! grep -qw $fs /proc/filesystems; then echo "SKIP  $fs: not in this kernel"; continue; fi
  ok "$fs: mount" on "${D}1"
  ok "$fs: under its label" mountpoint "/media/n-$fs"
  ok "$fs: write and read" sh -c "echo hello > /media/n-$fs/x && grep -q hello /media/n-$fs/x"
  ok "$fs: a drive in use is not erased" refused "unmount" format "$D" ext4 test "erase $D"
  ok "$fs: unmount" off "${D}1"
  ok "$fs: gone" sh -c "! mountpoint /media/n-$fs"
done
ok "format again for the last check" format "$D" ext4 sys "erase $D"
mount "/dev/${D}1" /boot
ok "the system disk is never erased" refused "system disk" format "$D" ext4 test "erase $D"
ok "the system disk is never unmounted" refused "system disk" off "${D}1"
umount /boot
[ $bad = 0 ] && echo "all passed"; exit $bad
