#!/bin/bash
# Build NVIDIA's open kernel modules (MIT and GPL-2.0) for the kernel of the image, in a Debian of the same snapshot.
# The result is kept in the cache, because it only changes with the driver, the snapshot or this script.
. "$(dirname "$0")/lib.sh"
[ -n "${NVIDIA:-}" ] || exit 0
mkdir -p "$CACHE/nvidia"
key=$NVIDIA-$SNAPSHOT-$(sha256sum "$0" | cut -c1-8); done_=$CACHE/nvidia/$key.tar
[ ! -f "$done_" ] || { log "NVIDIA modules $NVIDIA from the cache"; ln -sf "$key.tar" "$CACHE/nvidia/current.tar"; exit 0; }
src=$CACHE/nvidia/$NVIDIA.tar.gz
if ! echo "$NVIDIA_SOURCE  $src" | sha256sum -c --status 2>/dev/null; then
  curl -fsSL --retry 5 --retry-all-errors -o "$src.part" "https://github.com/NVIDIA/open-gpu-kernel-modules/archive/refs/tags/$NVIDIA.tar.gz"
  echo "$NVIDIA_SOURCE  $src.part" | sha256sum -c --status || die "checksum mismatch: NVIDIA $NVIDIA"
  mv "$src.part" "$src"
fi
log "building NVIDIA modules $NVIDIA"
B=$WORK/nvidia; rm -rf "$B"; mkdir -p "$WORK"; snap=http://snapshot.debian.org/archive
mmdebstrap --mode=root --variant=minbase --architectures="$ARCH" --include=linux-headers-amd64,gcc,g++,make,xz-utils,kmod \
  --aptopt='Acquire::Check-Valid-Until "false"' --aptopt='Acquire::Retries "10"' --aptopt='APT::Install-Recommends "false"' \
  "$SUITE" "$B" "deb $snap/debian/$SNAPSHOT $SUITE main" "deb $snap/debian/$SNAPSHOT $SUITE-updates main" "deb $snap/debian-security/$SNAPSHOT $SUITE-security main"
mkdir "$B/src"; tar -C "$B/src" --strip-components=1 -xzf "$src"
mount -t proc proc "$B/proc"; trap 'umount "$B/proc" 2>/dev/null || true' EXIT
# A fixed name and time, so that two builds give the same files.
chroot "$B" /bin/bash -euo pipefail > "$WORK/nvidia.log" 2>&1 <<X || { tail -40 "$WORK/nvidia.log" >&2; die "the NVIDIA modules did not build"; }
cd /src; k=\$(ls /lib/modules)
make -j"$(nproc)" modules KERNEL_UNAME="\$k" IGNORE_CC_MISMATCH=1 NV_EXCLUDE_KERNEL_MODULES="nvidia-peermem" NV_BUILD_USER=nuvora NV_BUILD_HOST=nuvora DATE="date -u -d @$SOURCE_DATE_EPOCH" SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH
mkdir -p "/out/lib/modules/\$k/updates/nvidia" /out/usr/share/doc/nvidia-open
for m in nvidia nvidia-modeset nvidia-uvm; do strip --strip-debug "kernel-open/\$m.ko"; cp "kernel-open/\$m.ko" "/out/lib/modules/\$k/updates/nvidia/"; modinfo -F vermagic "kernel-open/\$m.ko"; done
cp COPYING /out/usr/share/doc/nvidia-open/copyright
X
umount "$B/proc"; trap - EXIT
tar -C "$B/out" --sort=name --owner=0 --group=0 --mtime="@$SOURCE_DATE_EPOCH" -cf "$done_.part" .
mv "$done_.part" "$done_"; ln -sf "$key.tar" "$CACHE/nvidia/current.tar"; rm -rf "$B"
