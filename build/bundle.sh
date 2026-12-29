#!/bin/bash
# Create the update bundle: the root slot, its boot files and a manifest.
. "$(dirname "$0")/lib.sh"
KERNEL=$(sed -n 's/^NUVORA_KERNEL=//p' "$WORK/rootfs/etc/nuvora-release")
D=$WORK/bundle; rm -rf "$D"; mkdir -p "$D"
zstd -q -T0 -9 "$WORK/image/root.ext4" -o "$D/root.ext4.zst"
zstd -q -T0 -9 "$WORK/boot-slot.tar" -o "$D/boot.tar.zst"
jq -n --arg v "$VERSION" --arg b "$BOARD" --arg k "$KERNEL" \
  --arg rs "$(sha256sum "$WORK/image/root.ext4" | cut -d' ' -f1)" --argjson rz "$(stat -c%s "$WORK/image/root.ext4")" \
  --arg bs "$(sha256sum "$WORK/boot-slot.tar" | cut -d' ' -f1)" --argjson bz "$(stat -c%s "$WORK/boot-slot.tar")" \
  '{format:1, version:$v, board:$b, kernel:$k, root:{sha256:$rs,size:$rz}, boot:{sha256:$bs,size:$bz}}' > "$D/manifest.json"
tar -C "$D" --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner -cf "$OUT/nuvoraos-$VERSION-$BOARD.update" .
