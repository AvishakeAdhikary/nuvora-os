#!/bin/bash
# Full image build. Needs a native ARM64 Debian or Ubuntu machine and root.
# Expects compiled binaries in out/bin and the dashboard in dashboard/dist.
here=$(dirname "$0")
for s in fetch overlays rootfs image bundle; do bash "$here/$s.sh"; done
. "$here/lib.sh"
xz -T0 -3 -kf "$OUT/nuvoraos-$VERSION-$BOARD.img"
(cd "$OUT" && sha256sum ./*.img ./*.img.xz ./*.update packages.txt > SHA256SUMS && cat SHA256SUMS)
