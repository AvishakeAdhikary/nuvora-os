#!/bin/bash
# Compare two builds of the image. When they differ, say which files.   same.sh DIR_ONE DIR_TWO
. "$(dirname "$0")/../../build/lib.sh"
n=nuvoraos-$VERSION-$BOARD; bad=0
for f in "$n.img" "$n.img.xz" "$n.update" packages.txt; do
  if cmp -s "$1/$f" "$2/$f"; then echo "PASS  $f is identical in both builds  $(sha256sum < "$1/$f" | cut -c1-16)"; else echo "FAIL  $f differs"; bad=1; fi
done
[ $bad = 0 ] && exit
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
for i in 1 2; do
  d=${!i}; mkdir -p "$T/$i"
  dd if="$d/$n.img" of="$T/boot$i" bs=1M skip=$((FIRST_PART_MIB + CONFIG_MIB)) count="$BOOT_MIB" status=none
  dd if="$d/$n.img" of="$T/root$i" bs=1M skip=$((FIRST_PART_MIB + CONFIG_MIB + BOOT_MIB)) count="$ROOT_MIB" status=none
  mkdir -p "$T/$i/boot" "$T/$i/root"
  debugfs -R "rdump / $T/$i/boot" "$T/boot$i" >/dev/null 2>&1; debugfs -R "rdump / $T/$i/root" "$T/root$i" >/dev/null 2>&1; rm "$T/root$i"
done
diff -rq --no-dereference "$T/1" "$T/2" | grep -v "special file" | head -60
exit 1
