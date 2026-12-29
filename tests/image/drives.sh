#!/bin/bash
# Erase, mount, partition and fill a virtual removable SCSI drive (kernel module scsi_debug) with the helper binary,
# move the media library there and back, and use a part of it as disk memory.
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
cleanup() { [ -z "$H" ] || kill "$H" 2>/dev/null || true; umount "$T/files/media" 2>/dev/null || true; chattr -i "$T/files/media" 2>/dev/null || true; [ $bad = 0 ] || tail -20 "$T/log"; rm -rf "$T"; }
trap cleanup EXIT
ok() { local n=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS  $n"; else echo "FAIL  $n  $(cat "$T/last" 2>/dev/null)"; bad=1; fi; }
D=; for _ in $(seq 20); do D=$(lsblk -dno NAME,MODEL | awk '$2=="scsi_debug"{print $1}'); [ -z "$D" ] || break; sleep 0.5; done
[ "$(wc -w <<< "$D")" = 1 ] && [ "$(cat "/sys/block/$D/size")" = 614400 ] || { echo "cannot tell which drive is the virtual one" >&2; exit 2; }
mkdir -p /media /boot; mount -t tmpfs tmpfs /media
# This is not a NuvoraOS machine, so nothing here may start or stop its services.
mkdir -p "$T/bin" "$T/files/media" "$T/share"; printf '#!/bin/sh\nexit 0\n' > "$T/bin/systemctl"; chmod +x "$T/bin/systemctl"
up() {
  rm -f "$T/run/helper.sock"
  PATH=$T/bin:$PATH NUVORA_STATE=$T/state NUVORA_SHARE=$T/share NUVORA_RUN=$T/run NUVORA_APPS=$T/apps NUVORA_MEDIA=$T/files/media "$HELPER" >> "$T/log" 2>&1 & H=$!
  for _ in $(seq 100); do [ -S "$T/run/helper.sock" ] && break; sleep 0.1; done
  # The socket is there first; an answer comes when the drives are mounted.
  ask '{"op":"probe"}' || true
}
ask() { python3 - "$T/run/helper.sock" "$1" > "$T/last" <<'Y'
import socket, sys, json
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(sys.argv[2].encode() + b"\n")
for l in s.makefile():
    m = json.loads(l)
    if "progress" not in m: print(l.strip()); sys.exit("err" in m)
sys.exit(2)
Y
}
up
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
# Partitions
size() { cat "/sys/class/block/$1/size"; }
bytes() { echo $(($(size "$1") * 512)); }
part() { ask "{\"op\":\"partition_create\",\"device\":\"$D\",\"size_mb\":$1,\"fs\":\"$2\",\"label\":\"$3\",\"seen\":${4:-$(bytes "$D")}}"; }
drop() { ask "{\"op\":\"partition_delete\",\"device\":\"$1\",\"confirm\":\"$2\",\"seen\":$(bytes "$1")}"; }
grow() { ask "{\"op\":\"partition_enlarge\",\"device\":\"$1\",\"seen\":$(bytes "$1")}"; }
keep() { ask "{\"op\":\"drive_keep\",\"device\":\"$1\",\"on\":$2}"; }
move() { ask "{\"op\":\"relocate\",\"what\":\"media\",\"device\":\"$1\"}"; }
memory() { ask "{\"op\":\"disk_memory_set\",\"memory\":{\"on\":$1,\"place\":\"$2\",\"size_mb\":$3},\"confirm\":\"${4:-}\"}"; }
ok "a full drive has no room for a partition" refused "no free space" part 0 ext4 x
ok "delete the partition" drop "${D}1" "erase ${D}1"
ok "a drive that was swapped meanwhile is noticed" refused "not the drive" part 0 ext4 x 12345
ok "first partition" part 60 ext4 one
ok "second partition" part 60 ext4 two
ok "too large is refused" refused "can have" part 9999 ext4 x
ok "deleting needs the typed words" refused "to confirm" drop "${D}2" yes
ok "no room behind the first one" refused "no free space right behind" grow "${D}1"
ok "enlarge the second one" grow "${D}2"
ok "it took the rest" test "$(size "${D}2")" -gt 450000
ok "delete the first one" drop "${D}1" "erase ${D}1"
ok "a new one fits in its place" part 0 ext4 one
ok "mount the second one" on "${D}2"
ok "its files fill it" test "$(df -BM --output=size /media/two | tail -1 | tr -dc 0-9)" -gt 190
# Remembered drives and the media library
echo hello > "$T/files/media/song"; mkdir "$T/files/media/Album"; ln "$T/files/media/song" "$T/files/media/Album/same"; chmod 640 "$T/files/media/song"
ok "remember the drive" keep "${D}2" true
ok "move the media library" move "${D}2"
ok "the files are on the drive" grep -q hello /media/two/nuvora/media/song
ok "and where they were before" grep -q hello "$T/files/media/song"
ok "rights stay" test "$(stat -c%a "$T/files/media/song")" = 640
ok "the original is gone" sh -c "! ls -A '$T/files' | grep -q before-move"
ok "a drive in use is not ejected" refused "media library" off "${D}2"
ok "nor deleted" refused "media library" drop "${D}2" "erase ${D}2"
ok "nor forgotten" refused "media library" keep "${D}2" false
ok "moving to the same place is refused" refused "already there" move "${D}2"
restart() { kill "$H"; wait "$H" 2>/dev/null || true; umount "$T/files/media" 2>/dev/null || true; umount /media/two /media/one 2>/dev/null || true; up; }
restart
ok "after a restart it is there again" grep -q hello "$T/files/media/song"
echo late > "$T/files/media/late" || true
ok "move back to the card" move ""
ok "files are back" sh -c "grep -q hello '$T/files/media/song' && grep -q late '$T/files/media/late' && ! mountpoint -q '$T/files/media'"
ok "and removed from the drive" sh -c "! ls -A /media/two/nuvora/media"
# The power goes away in the middle of a move
mv "$T/files/media" "$T/files/.media.before-move"; mkdir "$T/files/media"; restart
ok "a move that was cut off is undone" grep -q hello "$T/files/media/song"
# Disk memory
if modprobe dm-crypt 2>/dev/null || grep -qw crypt <(dmsetup targets 2>/dev/null); then
  id=$(blkid -s PARTUUID -o value "/dev/${D}1"); fsid=$(blkid -s UUID -o value "/dev/${D}2")
  dev() { basename "$(readlink -f /dev/mapper/nuvora-memory)"; }
  ok "disk memory on a partition needs the typed words" refused "to confirm" memory true "partition:$id" 0
  ok "disk memory on a partition" memory true "partition:$id" 0 "erase ${D}1"
  ok "it is in use" grep -q "$(dev)" /proc/swaps
  ok "it is encrypted" sh -c "dmsetup table nuvora-memory | grep -q 'crypt aes-xts-plain64' && ! blkid '/dev/${D}1' | grep -q swap"
  ok "it comes after compressed memory" sh -c "awk '/$(dev)/{exit !(\$5==5)}' /proc/swaps"
  ok "the partition cannot be deleted now" refused "disk memory" drop "${D}1" "erase ${D}1"
  ok "switch it off" memory false "partition:$id" 0
  ok "nothing is left" sh -c "! ls /dev/mapper/nuvora-memory"
  ok "a file larger than the drive is refused" refused "can have" memory true "drive:$fsid" 99999
  ok "a file for disk memory on the card" memory true card 128
  ok "it is in use" grep -q "$(dev)" /proc/swaps
  ok "only root can read it" test "$(stat -c%a "$T/state/disk-memory")" = 600
  key=$(dmsetup table --showkeys nuvora-memory | cut -d' ' -f5); swapoff "/dev/$(dev)"; cryptsetup close nuvora-memory; restart
  ok "after a restart it is on again" grep -q "$(dev)" /proc/swaps
  ok "with another key" sh -c "! dmsetup table --showkeys nuvora-memory | grep -q '$key'"
  ok "off again" memory false card 128
  ok "the file is gone" test ! -e "$T/state/disk-memory"
else echo "SKIP  disk memory: this kernel has no dm-crypt"; fi
off "${D}2" || true; off "${D}1" || true
ok "format again for the last check" format "$D" ext4 sys "erase $D"
mount "/dev/${D}1" /boot
ok "the system disk is never erased" refused "system disk" format "$D" ext4 test "erase $D"
ok "the system disk is never unmounted" refused "system disk" off "${D}1"
umount /boot; grep -v "^drive\|a move was cut off" "$T/log" | head -20 || true
[ $bad = 0 ] && echo "all passed"; exit $bad
