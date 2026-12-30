#!/bin/bash
# Offline checks on a finished image. Uses no mounts, so it runs anywhere with e2fsprogs and mtools.
. "$(dirname "$0")/../../build/lib.sh"
IMG=${1:-$OUT/nuvoraos-$VERSION-$BOARD.img}; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail=0
ok() { echo "PASS  $1"; }
bad() { echo "FAIL  $1"; fail=1; }
check() { local n=$1; shift; if "$@" >/dev/null 2>&1; then ok "$n"; else bad "$n"; fi; }
part() { dd if="$IMG" of="$T/$1" bs=1M skip="$2" count="$3" conv=sparse status=none; }
c=$((FIRST_PART_MIB + ${EFI_MIB:-0})); b=$((c + CONFIG_MIB)); ra=$((b + BOOT_MIB)); d=$((ra + 2 * ROOT_MIB))
part config "$c" "$CONFIG_MIB"; part boot "$b" "$BOOT_MIB"; part root "$ra" "$ROOT_MIB"; part data "$d" "$DATA_MIB"
cat_() { debugfs -R "cat $2" "$T/$1" 2>/dev/null; }
has() { debugfs -R "stat $2" "$T/$1" 2>/dev/null | grep -q Inode; }

check "partition table is valid" sfdisk --verify "$IMG"
for p in boot root data; do check "$p file system is clean" e2fsck -fn "$T/$p"; done
( mkdir "$T/ird"; debugfs -R "dump /a/initrd.img $T/initrd" "$T/boot" 2>/dev/null; cd "$T/ird" || exit
  # On a PC the processor microcode lies in front, uncompressed.
  python3 - "$T/initrd" <<'PY' | gzip -dc 2>/dev/null | cpio -idm --quiet 2>/dev/null
import sys
b = open(sys.argv[1], "rb").read(); at = 0
while b[at:at + 6] == b"070701":
    while True:
        name, size = int(b[at + 94:at + 102], 16), int(b[at + 54:at + 62], 16)
        last = b[at + 110:at + 110 + name - 1] == b"TRAILER!!!"
        at = (at + 110 + name + 3 & ~3) + (size + 3 & ~3)
        if last: break
    while at < len(b) and b[at] == 0: at += 1
sys.stdout.buffer.write(b[at:])
PY
)

if [ "$START" = extlinux ]; then
# Bootloader and partitions
dpkg-deb -x "$CACHE/vendor/u-boot.deb" "$T/uboot"
same() { cmp -n "$(stat -c%s "$1")" "$1" <(dd if="$IMG" bs=512 skip="$2" count=$(( $(stat -c%s "$1") / 512 + 1 )) status=none); }
check "idbloader at sector $IDBLOADER_SECTOR matches the pinned package" same "$T/uboot/$UBOOT_DIR/idbloader.img" "$IDBLOADER_SECTOR"
check "U-Boot at sector $UBOOT_SECTOR matches the pinned package" same "$T/uboot/$UBOOT_DIR/u-boot.itb" "$UBOOT_SECTOR"
check "boot partition has the bootable attribute" bash -c "sfdisk --part-attrs '$IMG' 2 | grep -q LegacyBIOSBootable"

# Boot files
cat_ boot /extlinux/extlinux.conf > "$T/extlinux"
check "extlinux points at slot a by PARTUUID" grep -q "root=/dev/disk/by-partuuid/$ROOT_A_PARTUUID nuvora.slot=a" "$T/extlinux"
check "NPU overlay is applied at boot" grep -q "fdtoverlays .*rk3568-npu-enable.dtbo" "$T/extlinux"
debugfs -R "dump /a/vmlinuz $T/vmlinuz" "$T/boot" 2>/dev/null; debugfs -R "dump /a/board.dtb $T/dtb" "$T/boot" 2>/dev/null
debugfs -R "dump /a/dtbo/rk3568-npu-enable.dtbo $T/npu.dtbo" "$T/boot" 2>/dev/null
check "kernel is an uncompressed ARM64 Image" test "$(dd if="$T/vmlinuz" bs=1 skip=56 count=4 status=none)" = "ARMd"
check "device tree is for the ZERO 3E" bash -c "fdtget '$T/dtb' / compatible | grep -q 'radxa,zero-3e\|radxa,zero3'"
if fdtoverlay -i "$T/dtb" -o "$T/merged" "$T/npu.dtbo" 2>/dev/null; then
  check "NPU node is enabled after the overlay" test "$(fdtget "$T/merged" /npu@fde40000 status)" = okay
else bad "NPU overlay applies to the device tree"; fi
# The small display: its unit names the bus by address, and the overlay has to switch on that very bus.
debugfs -R "dump /a/dtbo/rk3568-i2c3-m0.dtbo $T/i2c.dtbo" "$T/boot" 2>/dev/null
bus=$(debugfs -R "cat /usr/lib/systemd/system/nuvora-panel.service" "$T/root" 2>/dev/null | sed -n 's/^Environment=NUVORA_PANEL_BUS=//p')
check "display: the bus on pins 3 and 5 is i2c@$bus" test "$(fdtget "$T/dtb" /__symbols__ i2c3)" = "/i2c@$bus"
if fdtoverlay -i "$T/dtb" -o "$T/merged-i2c" "$T/i2c.dtbo" 2>/dev/null; then
  check "display: the overlay switches the bus on" test "$(fdtget "$T/merged-i2c" "/i2c@$bus" status)" = okay
else bad "display: the overlay applies to the device tree"; fi
else
# UEFI: Debian's signed loader, unchanged, and a menu that goes on without a person when a kernel cannot be loaded.
part efi "$FIRST_PART_MIB" "$EFI_MIB"; cat_ boot /grub/grub.cfg > "$T/grub.cfg"
check "GRUB points at slot a by PARTUUID" grep -q "root=/dev/disk/by-partuuid/$ROOT_A_PARTUUID nuvora.slot=a" "$T/grub.cfg"
check "the first partition is for the firmware" bash -c "sfdisk --part-type '$IMG' 1 | grep -qi C12A7328-F81F-11D2-BA4B-00A0C93EC93B"
mkdir "$T/loader"; mcopy -s -n -i "$T/efi" ::/ "$T/loader/" 2>/dev/null || true
for f in "BOOT${EFI_ARCH^^}.EFI" "grub${EFI_ARCH}.efi"; do check "loader $f is there" bash -c "find '$T/loader' -iname '$f' | grep -q ."; done
debugfs -R "dump /a/vmlinuz $T/vmlinuz" "$T/boot" 2>/dev/null
check "kernel can be started by UEFI" test "$(dd if="$T/vmlinuz" bs=1 count=2 status=none)" = MZ
check "kernel is signed by Debian" grep -aq "Debian Secure Boot" "$T/vmlinuz"
fi
check "initramfs has the slot script" test -f "$T/ird/scripts/local-premount/nuvora-slot"
check "initramfs tells a card in a USB reader apart" test -f "$T/ird/etc/udev/rules.d/90-nuvora-other-card.rules"
check "initramfs has boot-config" test -x "$T/ird/usr/lib/nuvora/boot-config"

# Root file system
debugfs -R "ls -p /" "$T/root" >/dev/null 2>&1
mkdir "$T/r"; debugfs -R "rdump /etc /usr $T/r" "$T/root" >/dev/null 2>&1 || true
[ -d "$T/r/etc" ] || { debugfs -R "rdump /etc $T/r" "$T/root" >/dev/null 2>&1; debugfs -R "rdump /usr $T/r" "$T/root" >/dev/null 2>&1; }
R=$T/r
check "no account has a password" bash -c "! awk -F: '\$2 !~ /^(\\*|!|!\\*|!!)\$/' '$R/etc/shadow' | grep -q ."
check "no vendor default accounts" bash -c "! grep -Eq '^(radxa|rock):' '$R/etc/passwd'"
check "no SSH host keys in the image" bash -c "! ls '$R'/etc/ssh/ssh_host_* 2>/dev/null | grep -q ."
check "machine-id is empty" test ! -s "$R/etc/machine-id"
for p in docker.io docker-ce containerd qemu-user qemu-user-static proot box64 xserver-xorg xserver-xorg-core kde-plasma-desktop sddm plasma-desktop; do
  if grep -q "^$p " "$R/usr/share/nuvora/packages.txt"; then bad "package $p must not be installed"; fi
done; ok "scanned for Docker, emulators and desktop packages"
check "all packages are $ARCH or arch-independent" bash -c "! grep -vE ' ($ARCH|all)\$' '$R/usr/share/nuvora/packages.txt' | grep -q ."
[ "$ARCH" = arm64 ] && machine=183 || machine=62
foreign=$(python3 - "$R/usr" "$machine" <<'PY'
import os, sys
n = 0
for d, _, names in os.walk(sys.argv[1]):
    # Firmware is for the chips of network and graphics cards, not for the processor.
    if "/lib/firmware" in d:
        continue
    for f in names:
        p = os.path.join(d, f)
        if os.path.islink(p) or not os.path.isfile(p):
            continue
        with open(p, "rb") as h:
            b = h.read(20)
        # e_machine 183 is AArch64 and 62 is x86-64. 247 is eBPF (loaded by the kernel, not run by the processor).
        if b[:4] == b"\x7fELF" and int.from_bytes(b[18:20], "little") not in (int(sys.argv[2]), 247):
            n += 1
            if n <= 10:
                print(p)
PY
)
if [ -z "$foreign" ]; then ok "every ELF file is for $ARCH"; else bad "ELF files for another processor: $foreign"; fi
for f in usr/sbin/nuvora-rescue usr/lib/nuvora/nuvorad usr/lib/nuvora/nuvora-helper usr/lib/nuvora/nuvora-voice usr/lib/nuvora/nuvora-panel usr/lib/nuvora/nuvora-console usr/bin/nuvora-diag usr/share/nuvora/dashboard/index.html; do check "has /$f" test -e "$R/$f"; done
for f in usr/sbin/cryptsetup usr/sbin/mount.cifs usr/sbin/mount.nfs usr/bin/sshfs etc/fuse.conf usr/bin/crun usr/share/nuvora/seccomp.json; do check "has /$f" test -e "$R/$f"; done
if [ "$START" = extlinux ]; then check "has Rockchip's video library" test -e "$R/usr/lib/aarch64-linux-gnu/librockchip_mpp.so.1"; fi
if [ -n "${NVIDIA:-}" ]; then
  for m in nvidia nvidia-uvm nvidia-modeset; do check "NVIDIA's open module $m" bash -c "find '$R/usr/lib/modules' -name '$m.ko' | grep -q ."; done
  check "NVIDIA's closed parts are not in the image" bash -c "! find '$R' -xdev \( -name 'libnvidia-*' -o -name 'libcuda*' -o -name 'gsp_*.bin' -path '*nvidia*' \) | grep -q ."
fi
# Some kernels have a driver built in, others as a module.
driver() { find "$1" -name "$2.ko*" | grep -q . || cat "$R"/usr/lib/modules/*/modules.builtin | grep -q "/$2\.ko$"; }
check "initramfs has the FAT driver" driver "$T/ird" vfat
for m in dm-crypt cifs fuse exfat btrfs; do check "kernel driver $m" driver "$R/usr/lib/modules" "$m"; done
check "Rockchip's closed NPU runtime is not in the image" bash -c "! find '$R' -xdev -iname '*rknn*.so*' -o -xdev -name 'rknn_server*' | grep -q ."
w=$R/etc/systemd/system
for u in basic.target.wants/nuvora-boot-setup.service multi-user.target.wants/nuvora-helper.service sockets.target.wants/nuvorad.socket multi-user.target.wants/nuvora-boot-ok.service multi-user.target.wants/ssh.service sysinit.target.wants/nuvora-console.service; do check "enabled: ${u#*/}" test -L "$w/$u"; done
check "people who sign in start no sound service of their own" bash -c "[ \"\$(readlink '$R/etc/systemd/user/pipewire.socket')\" = /dev/null ]"
for m in catia fruit streams_xattr; do check "Samba module $m" bash -c "ls '$R'/usr/lib/*/samba/vfs/$m.so"; done
for u in smbd nmbd nfs-server mosquitto; do check "$u is off by default" bash -c "! find '$w' -path '*wants/$u.service' | grep -q ."; done
mdir -i "$T/config" -b :: > "$T/fat"; check "FAT partition has the settings files" bash -c "grep -qi nuvora.txt '$T/fat' && grep -qi authorized_keys.txt '$T/fat'"
used=$(dumpe2fs -h "$T/root" 2>/dev/null | awk -F: '/^Block count/{b=$2}/^Free blocks/{f=$2}/^Block size/{s=$2}END{printf "%d", (b-f)*s/1048576}')
echo "INFO  root slot uses $used of $ROOT_MIB MiB"
check "root slot has 25% spare" test "$used" -lt $((ROOT_MIB * 3 / 4))
exit $fail
