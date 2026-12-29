#!/bin/bash
# Assemble the flashable disk image. Uses no loop devices or mounts.
. "$(dirname "$0")/lib.sh"
R=$WORK/rootfs; I=$WORK/image; IMG=$OUT/nuvoraos-$VERSION-$BOARD.img
KERNEL=$(sed -n 's/^NUVORA_KERNEL=//p' "$R/etc/nuvora-release")
rm -rf "$I"; mkdir -p "$I/boot/$START" "$I/data" "$OUT"

log "boot files"
B=$I/boot/a; mkdir -p "$B"
# The U-Boot of the board starts an uncompressed ARM64 Image, as in the official image.
if gzip -t "$R/boot/vmlinuz-$KERNEL" 2>/dev/null; then gzip -dc "$R/boot/vmlinuz-$KERNEL" > "$B/vmlinuz"
else cp "$R/boot/vmlinuz-$KERNEL" "$B/vmlinuz"; fi
cp "$R/boot/initrd.img-$KERNEL" "$B/initrd.img"
if [ "$START" = pi ]; then
  # The firmware takes the device tree of the model it runs on, so all of them are there.
  dpkg-deb -x "$CACHE/vendor/raspi-firmware.deb" "$I/fw"
  cp "$I/fw/usr/lib/raspi-firmware/"{start4.elf,fixup4.dat,LICENCE.broadcom} "$B/"
  cp "$R/usr/lib/linux-image-$KERNEL/broadcom/"bcm271[12]*.dtb "$B/"
  mkdir "$B/overlays"; cp "$R/usr/lib/linux-image-$KERNEL/overlays/"{*.dtb*,README} "$B/overlays/"
  echo "$OVERLAYS_ENABLED" > "$B/overlays.list"
fi
if [ "$START" = extlinux ]; then
  dpkg-deb -x "$CACHE/vendor/u-boot.deb" "$I/uboot"
  mkdir "$B/dtbo"
  cp "$R/usr/lib/linux-image-$KERNEL/rockchip/$DTB" "$B/board.dtb"
  cp "$WORK/overlays/out/"*.dtbo "$B/dtbo/"
  echo "$OVERLAYS_ENABLED" > "$B/overlays"
fi
cp "$BOARD_DIR/cmdline" "$B/cmdline"
printf 'default=a\ntrial=\ntries=0\ngood=a\n' > "$I/boot/slots"
mkdir -p "$I/config"; [ "$START" != pi ] || : > "$I/config/autoboot.txt"
NUVORA_CONFIG=$I/config NUVORA_START_DIR=$I/start sh "$ROOT/rootfs/usr/lib/nuvora/boot-config" "$I/boot"
# The kernel and initramfs live on the boot partition, not in the slot.
rm -f "$R"/boot/vmlinuz-* "$R"/boot/initrd.img-* "$R"/boot/System.map-*
find "$I/boot" "$R/boot" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
tar -C "$I/boot/a" --sort=name --numeric-owner --owner=0 --group=0 -cf "$WORK/boot-slot.tar" .

mkfs_ext4() { # file label uuid MiB dir
  rm -f "$1"
  # Feature set matches the official image, which this U-Boot is known to read.
  mke2fs -q -t ext4 -O ^orphan_file,metadata_csum,64bit -L "$2" -U "$3" -E "hash_seed=$3,lazy_itable_init=0,root_owner=0:0" -m 1 -d "$5" "$1" "${4}M"
}
log "file systems"
mkfs_ext4 "$I/boot.ext4" nuvora-boot "$BOOT_PARTUUID" "$BOOT_MIB" "$I/boot"
mkfs_ext4 "$I/root.ext4" nuvora-root-a "$ROOT_A_PARTUUID" "$ROOT_MIB" "$R"
mkfs_ext4 "$I/data.ext4" nuvora-data "$DATA_PARTUUID" "$DATA_MIB" "$I/data"
rm -f "$I/config.fat"; truncate -s "${CONFIG_MIB}M" "$I/config.fat"
mkfs.vfat --invariant -n NUVORA -i 4E55564F "$I/config.fat" >/dev/null
for f in "$ROOT"/board/config/*; do sed 's/$/\r/' "$f" > "$I/config/$(basename "$f")"; done
for f in "$I"/config/*; do touch -d "@$SOURCE_DATE_EPOCH" "$f"; mcopy -m -i "$I/config.fat" "$f" ::; done
if [ "$START" = pi ]; then
  for s in a b; do
    rm -f "$I/start-$s.fat"; truncate -s "${START_MIB}M" "$I/start-$s.fat"
    mkfs.vfat --invariant -n "NUVORA-$s" -i "4E55564$s" "$I/start-$s.fat" >/dev/null
  done
  find "$I/start" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
  mcopy -s -m -i "$I/start-a.fat" "$I"/start/a/* ::
fi

if [ "$START" = grub ]; then
  # Shim and GRUB as Debian signed them. They look for EFI/debian/grub.cfg on the partition they came from.
  E=$I/efi; mkdir -p "$E"
  bash "$ROOT/rootfs/usr/lib/nuvora/efi-files" "$E" "$BOOT_PARTUUID" "$R"
  rm -f "$I/efi.fat"; truncate -s "${EFI_MIB}M" "$I/efi.fat"
  mkfs.vfat --invariant -F 32 -n NUVORA-EFI -i 4E55564E "$I/efi.fat" >/dev/null
  find "$E" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
  mcopy -s -m -i "$I/efi.fat" "$E/EFI" ::
fi

log "disk image"
rm -f "$IMG"
e=$FIRST_PART_MIB; c=$((e + ${EFI_MIB:-0})); s=$((c + CONFIG_MIB))
total=$((c + CONFIG_MIB + 2 * ${START_MIB:-0} + BOOT_MIB + 2 * ROOT_MIB + DATA_MIB + 1))
truncate -s "${total}M" "$IMG"
b=$((s + 2 * ${START_MIB:-0})); ra=$((b + BOOT_MIB)); rb=$((ra + ROOT_MIB)); d=$((rb + ROOT_MIB))
LINUX=0fc63daf-8483-4772-8e79-3d69d8477de4; BASIC=ebd0a0a2-b9e5-4433-87c0-68b6b72699c7 EFI=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
esp=''; [ "$START" != grub ] || esp="start=$((e * 2048)), size=$((EFI_MIB * 2048)), type=$EFI, uuid=$EFI_PARTUUID, name=efi"
# Windows does not show a drive for partitions of this type.
start=''; [ "$START" != pi ] || start="start=$((s * 2048)), size=$((START_MIB * 2048)), type=$EFI, uuid=$START_A_PARTUUID, name=start-a
start=$(((s + START_MIB) * 2048)), size=$((START_MIB * 2048)), type=$EFI, uuid=$START_B_PARTUUID, name=start-b"
sfdisk -q "$IMG" <<X
label: gpt
label-id: $DISK_GUID
unit: sectors
first-lba: 34
$esp
start=$((c * 2048)), size=$((CONFIG_MIB * 2048)), type=$BASIC, uuid=$CONFIG_PARTUUID, name=config
$start
start=$((b * 2048)), size=$((BOOT_MIB * 2048)), type=$LINUX, uuid=$BOOT_PARTUUID, name=boot, attrs=LegacyBIOSBootable
start=$((ra * 2048)), size=$((ROOT_MIB * 2048)), type=$LINUX, uuid=$ROOT_A_PARTUUID, name=root-a
start=$((rb * 2048)), size=$((ROOT_MIB * 2048)), type=$LINUX, uuid=$ROOT_B_PARTUUID, name=root-b
start=$((d * 2048)), size=$((DATA_MIB * 2048)), type=$LINUX, uuid=$DATA_PARTUUID, name=data
X
put() { dd if="$1" of="$IMG" bs="$3" seek="$2" conv=notrunc,sparse status=none; }
if [ "$START" = extlinux ]; then
  put "$I/uboot/$UBOOT_DIR/idbloader.img" "$IDBLOADER_SECTOR" 512
  put "$I/uboot/$UBOOT_DIR/u-boot.itb" "$UBOOT_SECTOR" 512
elif [ "$START" = grub ]; then put "$I/efi.fat" "$e" 1M
else put "$I/start-a.fat" "$s" 1M; put "$I/start-b.fat" $((s + START_MIB)) 1M; fi
put "$I/config.fat" "$c" 1M
put "$I/boot.ext4" "$b" 1M
put "$I/root.ext4" "$ra" 1M
put "$I/data.ext4" "$d" 1M
log "built $IMG"
