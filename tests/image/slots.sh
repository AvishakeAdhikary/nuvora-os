#!/bin/bash
# A/B updates from start to finish on a small loop disk with the real partition ids: the shipped initramfs
# script, boot-config, boot-ok and helper binary, but without starting a kernel. Needs root.
#   slots.sh HELPER_BINARY
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd); HELPER=$(realpath "${1:?helper binary}")
if [ -z "${INNER:-}" ]; then INNER=1 exec unshare -m -n --propagation private bash "$0" "$HELPER"; fi
T=$(mktemp -d); export T; L=; H=
cleanup() { [ -z "$H" ] || kill "$H" 2>/dev/null || true; cd /; umount /boot 2>/dev/null || true; [ -z "$L" ] || losetup -d "$L"; rm -rf "$T"; }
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
X
L=$(losetup -f --show -P "$T/disk"); udevadm settle 2>/dev/null || true
mkfs.vfat "${L}p1" >/dev/null; mkfs.ext4 -q "${L}p2"
mkdir -p /boot /dev/disk "$T/bin" "$T/state/state/updates" "$T/share" "$T/run" "$T/pay" /usr/lib/nuvora
mount -t tmpfs tmpfs /dev/disk; mkdir /dev/disk/by-partuuid
for n in 1:1 2:2 3:a 4:b; do ln -s "${L}p${n%:*}" "/dev/disk/by-partuuid/$P${n#*:}"; done
mount -t tmpfs tmpfs /usr/lib/nuvora; cp "$ROOT"/rootfs/usr/lib/nuvora/* /usr/lib/nuvora/; chmod +x /usr/lib/nuvora/*
mount "${L}p2" /boot; mkdir -p /boot/a/dtbo /boot/extlinux
for f in vmlinuz initrd.img board.dtb; do echo one > /boot/a/$f; done; echo quiet > /boot/a/cmdline; : > /boot/a/overlays
printf 'default=a\ntrial=\ntries=0\ngood=a\n' > /boot/slots; /usr/lib/nuvora/boot-config /boot

# Signed updates, made the same way as build/bundle.sh
openssl genpkey -algorithm ed25519 -out "$T/key" 2>/dev/null; openssl genpkey -algorithm ed25519 -out "$T/other" 2>/dev/null
openssl pkey -in "$T/key" -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n' > "$T/share/update-key.pub"
bundle() { # version key
  local d=$T/pay/$1; rm -rf "$d"; mkdir -p "$d/b/dtbo"
  head -c 20M /dev/urandom > "$d/root"; echo "$1" | dd of="$d/root" conv=notrunc status=none
  for f in vmlinuz initrd.img board.dtb; do echo "$1" > "$d/b/$f"; done; echo quiet > "$d/b/cmdline"; : > "$d/b/overlays"
  tar -C "$d/b" -cf "$d/boot" .
  part() { printf '{"sha256":"%s","size":%s}' "$(sha256sum "$1" | cut -d' ' -f1)" "$(stat -c%s "$1")"; }
  printf '{"format":1,"version":"%s","board":"testboard","kernel":"k","root":%s,"boot":%s}' "$1" "$(part "$d/root")" "$(part "$d/boot")" > "$d/manifest.json"
  zstd -q "$d/root" -o "$d/root.ext4.zst"; zstd -q "$d/boot" -o "$d/boot.tar.zst"
  openssl pkeyutl -sign -rawin -inkey "$2" -in "$d/manifest.json" -out "$d/manifest.sig"
  tar -C "$d" -cf "$T/state/state/updates/$1.update" ./boot.tar.zst ./manifest.json ./manifest.sig ./root.ext4.zst
}
bundle 2.0.0 "$T/key"; bundle 3.0.0 "$T/key"; bundle 4.0.0 "$T/other"; bundle 1.0.0 "$T/key"
# Same signed manifest, other contents
cp "$T/pay/2.0.0/root.ext4.zst" "$T/pay/3.0.0/keep"; ( cd "$T/pay/3.0.0"; mv root.ext4.zst real; mv keep root.ext4.zst; tar -cf "$T/state/state/updates/swapped.update" ./boot.tar.zst ./manifest.json ./manifest.sig ./root.ext4.zst; mv real root.ext4.zst )

# Pretend to have started from a slot running a version
cp /proc/cmdline "$T/cmdline"; mount --bind "$T/cmdline" /proc/cmdline
export NUVORA_RELEASE=$T/release NUVORA_SHARE=$T/share
running() { echo "quiet nuvora.slot=$1" > "$T/cmdline"; printf 'NUVORA_VERSION=%s\nNUVORA_BOARD=testboard\nNUVORA_COMMIT=x\n' "$2" > "$T/release"; }
NUVORA_STATE=$T/state NUVORA_SHARE=$T/share NUVORA_RUN=$T/run NUVORA_APPS=$T/apps "$HELPER" > "$T/helper.log" 2>&1 & H=$!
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
# One start of the machine: U-Boot follows extlinux, then the initramfs script runs. Prints the slot and what happened.
printf '#!/bin/sh\necho "$@" > "$T/rebooted"\nkill $PPID\n' > "$T/bin/reboot"
printf '#!/bin/sh\n[ "$1" != reboot ] || touch "$T/asked"\nexit ${HEALTHY:-0}\n' | tee "$T/bin/curl" "$T/bin/systemctl" "$T/bin/mountpoint" >/dev/null
printf '#!/bin/sh\n:\n' > "$T/bin/sleep"; chmod +x "$T"/bin/*
boot() {
  local s; s=$(sed -n 's/^default //p' /boot/extlinux/extlinux.conf); echo "quiet nuvora.slot=$s" > "$T/cmdline"; rm -f "$T/rebooted"
  umount /boot; NUVORA_DISKS="${L#/dev/}*" PATH=$T/bin:$PATH sh "$ROOT/rootfs/etc/initramfs-tools/scripts/local-premount/nuvora-slot" > "$T/initramfs.log" 2>&1 || true
  mountpoint -q /nvb && umount /nvb; mount "${L}p2" /boot; SLOT=$s
}
next() { [ "$(sed -n 's/^default //p' /boot/extlinux/extlinux.conf)" = "$1" ]; }

running a 1.5.0
ok "unknown key refused" refused 4.0.0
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
running b 2.0.0; ok "install 3.0.0 while slot b runs" install 3.0.0
ok "slot a starts next, on trial" next a
for i in 1 2 3; do boot; ok "failing start $i is slot a" [ "$SLOT" = a ]; done
if PATH=$T/bin:$PATH HEALTHY=1 /usr/lib/nuvora/boot-ok >/dev/null 2>&1; then r=1; else r=0; fi; ok "unhealthy slot is not accepted" [ $r = 0 ]
ok "unhealthy slot restarts the machine" test -f "$T/asked"
boot; ok "after three failures the script restarts the machine" test -f "$T/rebooted"
ok "slot b starts next" next b
ok "the failed slot is recorded" has '^a$' /boot/failed-slot
ok "the FAT drive says so" sh -c "mkdir -p $T/c && mount -o ro ${L}p1 $T/c && grep -q 'Slot a failed' $T/c/boot-log.txt; r=\$?; umount $T/c; exit \$r"
boot; ok "slot b is running again" [ "$SLOT" = b ]; ok "no restart loop" test ! -f "$T/rebooted"
running b 2.0.0; ok "go back by hand" ask '{"op":"update_rollback"}'; ok "slot a is next, on trial" next a

# The owner asks for the other version with a file on the FAT drive
/usr/lib/nuvora/boot-config /boot default=b good=b trial= tries=0
mount "${L}p1" "$T/c"; : > "$T/c/use-other-version.txt"; umount "$T/c"
boot; ok "file on the FAT drive switches versions" next a; ok "and restarts" test -f "$T/rebooted"
mount "${L}p1" "$T/c"; ok "the file is used once" test ! -e "$T/c/use-other-version.txt"; umount "$T/c"
ok "the version before stays the fallback" has '^good=b$' /boot/slots

# Rescue from another running system
umount /boot; D=${L#/dev/}
rescue() { bash "$ROOT/rootfs/usr/sbin/nuvora-rescue" "$@"; }
yes_() { echo "$D" | rescue "$@" 2>&1 | tee "$T/last"; return "${PIPESTATUS[1]}"; }
no_() { ! echo no | rescue "$@"; }
on() { mount "${L}p2" /boot; ok "$@"; umount /boot; }
rescue > "$T/list"; ok "rescue: lists the card" has "$D" "$T/list"
ok "rescue: switch" rescue switch "$D"; on "rescue: slot b is next" next b
ok "rescue: nothing happens without the typed name" no_ reinstall "$D" "$T/state/state/updates/3.0.0.update"
ok "rescue: wrongly signed file refused" sh -c "! echo $D | bash $ROOT/rootfs/usr/sbin/nuvora-rescue reinstall $D $T/state/state/updates/4.0.0.update"
dd if=/dev/zero of="${L}p3" bs=1M count=8 status=none
ok "rescue: reinstall a damaged slot" yes_ reinstall "$D" "$T/state/state/updates/3.0.0.update"
ok "rescue: system is back" cmp -n "$(stat -c%s "$T/pay/3.0.0/root")" "$T/pay/3.0.0/root" "${L}p3"
on "rescue: slot a is next" next a; on "rescue: slot b is kept" has 2.0.0 /boot/b/vmlinuz
ok "rescue: check" yes_ check "$D"
ok "rescue: new login code" rescue reset-login "$D"
mount "${L}p1" "$T/c"; ok "rescue: asks for a new code" test -e "$T/c/reset-dashboard.txt"; umount "$T/c"
mount "${L}p2" /boot; ok "rescue: a card in use is refused" sh -c "! bash $ROOT/rootfs/usr/sbin/nuvora-rescue switch $D"
ok "rescue: other disks are refused" sh -c "! bash $ROOT/rootfs/usr/sbin/nuvora-rescue switch sda"
[ $bad = 0 ] || cat "$T/last" 2>/dev/null
[ $bad = 0 ] && echo "all passed" || { echo "--- helper log"; tail "$T/helper.log"; }
exit $bad
