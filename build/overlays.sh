#!/bin/bash
# Compile Radxa's device-tree overlays for this board from their pinned source.
. "$(dirname "$0")/lib.sh"
T=$WORK/overlays; rm -rf "$T"; mkdir -p "$T/out"
dpkg-deb -x "$CACHE/vendor/radxa-overlays.deb" "$T/src"
dpkg-deb -x "$CACHE/vendor/linux-headers.deb" "$T/hdr"
src=$(dirname "$(find "$T/src" -name rk3568-npu-enable.dts)")
inc=$T/hdr/usr/src/linux-headers-$KERNEL/include
cd "$src" || exit
# shellcheck disable=SC2086 # patterns for file names
for f in $OVERLAYS_BUILT; do
  cpp -nostdinc -undef -x assembler-with-cpp -I "$inc" "$f" | dtc -q -@ -I dts -O dtb -o "$T/out/$(basename "$f" .dts).dtbo" -
done
log "$(find "$T/out" -name '*.dtbo' | wc -l) overlays compiled"
