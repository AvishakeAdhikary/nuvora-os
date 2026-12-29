#!/bin/bash
# The data partition fills the card: a new card, a card copied to a larger one, a start cut off half way, and a
# partition behind it. Uses loop disks with the real partition ids, never a real drive. Needs root.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
if [ -z "${INNER:-}" ]; then INNER=1 exec unshare -m --propagation private bash "$0"; fi
T=$(mktemp -d); L=; bad=0
cleanup() { umount "$T/m" 2>/dev/null || true; [ -z "$L" ] || losetup -d "$L"; rm -rf "$T"; }
trap cleanup EXIT
ok() { local n=$1; shift; if "$@" >/dev/null 2>&1; then echo "PASS  $n"; else echo "FAIL  $n"; bad=1; fi; }
P=4e55564f-5241-4f53-8000-00000000000; mkdir "$T/m"; mount -t tmpfs tmpfs /dev/disk
mkdir /dev/disk/by-partuuid
attach() { L=$(losetup -f --show -P "$T/disk"); udevadm settle 2>/dev/null || true; ln -sfn "${L}p2" /dev/disk/by-partuuid/${P}d; }
detach() { umount "$T/m"; losetup -d "$L"; L=; }
fs() { df -BM --output=size "$T/m" | tail -1 | tr -dc 0-9; }
part() { echo $(($(cat "/sys/class/block/${L##*/}p2/size") / 2048)); }
grow() { bash "$ROOT/rootfs/usr/lib/nuvora/grow-data"; }

truncate -s 100M "$T/disk"
printf 'label: gpt\nsize=16M, uuid=%s1\nsize=64M, uuid=%sd\n' $P $P | sfdisk -q "$T/disk"
attach; mkfs.ext4 -q "${L}p2"; detach 2>/dev/null || { losetup -d "$L"; L=; }
truncate -s 400M "$T/disk"; attach; mount "${L}p2" "$T/m"; echo kept > "$T/m/file"
ok "a new card: grows while in use" grow
ok "the partition fills the card" test "$(part)" -ge 380
ok "the file system fills the partition" test "$(fs)" -ge 340
ok "files stay" grep -q kept "$T/m/file"
before=$(part); ok "a second run is harmless" grow; ok "and changes nothing" test "$(part)" = "$before"
detach
truncate -s 700M "$T/disk"; attach; mount "${L}p2" "$T/m"
ok "copied to a larger card: grows again" grow
ok "the file system fills the larger card" test "$(fs)" -ge 620
detach
# Cut off after the partition grew and before the file system did.
truncate -s 900M "$T/disk"; attach; sfdisk -q --no-reread --relocate gpt-bak-std "$L" >/dev/null; echo ', +' | sfdisk -q --no-reread --force -N 2 "$L" >/dev/null; partx -u -n 2 "$L"; mount "${L}p2" "$T/m"
ok "cut off half way: the next start finishes" grow
ok "the file system caught up" test "$(fs)" -ge 800
detach
truncate -s 1200M "$T/disk"; L=$(losetup -f --show -P "$T/disk"); sfdisk -q --no-reread --relocate gpt-bak-std "$L" >/dev/null
echo '1000M,100M' | sfdisk -q --no-reread --append "$L" >/dev/null; partx -u "$L"; losetup -d "$L"; attach; mount "${L}p2" "$T/m"; before=$(part)
ok "a partition behind it: refused" bash -c "! bash '$ROOT/rootfs/usr/lib/nuvora/grow-data'"
ok "and nothing changed" test "$(part)" = "$before"
detach
truncate -s 0 "$T/disk"
[ $bad = 0 ] && echo "all passed"; exit $bad
