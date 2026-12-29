#!/bin/bash
# Full image build: BOARD=radxa-zero-3e (the default) or another folder of board/ with a board.env.
# Needs root and a Debian or Ubuntu machine with the same processor type as the board.
# Expects compiled binaries in out/bin and the dashboard in dashboard/dist.
here=$(dirname "$0")
. "$here/lib.sh"
for s in fetch overlays nvidia rootfs image bundle; do
  [ "$s" != overlays ] || [ "$START" = extlinux ] || continue
  bash "$here/$s.sh"
done
xz -T0 -3 -kf "$OUT/nuvoraos-$VERSION-$BOARD.img"
(cd "$OUT" && sha256sum ./*.img ./*.img.xz ./*.update packages.txt > SHA256SUMS && cat SHA256SUMS)
