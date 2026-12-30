#!/bin/bash
# Build the root filesystem from a fixed Debian snapshot plus the pinned vendor packages.
. "$(dirname "$0")/lib.sh"
[ "$(dpkg --print-architecture)" = "$ARCH" ] || die "build this image on a native $ARCH machine (no emulation)"
[ "$(id -u)" = 0 ] || die "run as root"
BIN=${BIN:-$ROOT/out/bin}
WEB=${WEB:-$ROOT/dashboard/dist}
R=$WORK/rootfs
rm -rf "$R"; mkdir -p "$WORK" "$OUT"
snap=http://snapshot.debian.org/archive
comps="main contrib non-free non-free-firmware"
# What several boards share lies in layers. The board's own files come last, so they win.
parts=(); for l in $LAYERS; do parts+=("$ROOT/board/layers/$l"); done; parts+=("$BOARD_DIR")
lists=("$ROOT/board/packages.txt"); for p in "${parts[@]}"; do [ ! -f "$p/packages.txt" ] || lists+=("$p/packages.txt"); done
mapfile -t pkgs < <(grep -hvE '^(#|$)' "${lists[@]}")
pref=$BOARD_DIR/backports.pref; [ -f "$pref" ] || pref=$ROOT/board/backports.pref
include=$(IFS=,; echo "${pkgs[*]}")

# Boards have the drivers of their card in the kernel. Machines with UEFI need those of every kind of drive.
[ "$START" = grub ] && export MODULES=most || export MODULES=list
log "bootstrapping Debian $SUITE at $SNAPSHOT"
mmdebstrap --mode=root --variant=minbase --architectures="$ARCH" --include="$include" \
  --aptopt='Acquire::Check-Valid-Until "false"' --aptopt='Acquire::Retries "10"' \
  --aptopt='APT::Install-Recommends "false"' \
  --dpkgopt='path-exclude=/usr/share/man/*' --dpkgopt='path-exclude=/usr/share/locale/*' \
  --dpkgopt='path-exclude=/usr/share/doc/*' --dpkgopt='path-include=/usr/share/doc/*/copyright' \
  --setup-hook='mkdir -p "$1/etc/initramfs-tools/conf.d"; printf "MODULES=%s\nCOMPRESS=gzip\n" "$MODULES" > "$1/etc/initramfs-tools/conf.d/nuvora"' \
  --setup-hook="install -Dm644 '$pref' \"\$1/etc/apt/preferences.d/nuvora\"" \
  "$SUITE" "$R" \
  "deb $snap/debian/$SNAPSHOT $SUITE $comps" \
  "deb $snap/debian/$SNAPSHOT $SUITE-updates $comps" \
  "deb $snap/debian-security/$SNAPSHOT $SUITE-security $comps" \
  "deb $snap/debian/$SNAPSHOT $SUITE-backports main"

mkdir "$R/tmp/v"
for p in ${VENDOR_PACKAGES:-}; do cp "$CACHE/vendor/$p.deb" "$R/tmp/v/"; done
# Only the files are wanted, not the demo programs these packages depend on.
for p in ${VENDOR_FILES:-}; do dpkg-deb -x "$CACHE/vendor/$p.deb" "$R"; done
srcs=("$ROOT/rootfs"); for p in "${parts[@]}"; do [ ! -d "$p/rootfs" ] || srcs+=("$p/rootfs"); done
for src in "${srcs[@]}"; do
  cp -a "$src/." "$R/"
  # Files from a Windows checkout have no useful modes, so set them here.
  find "$src" -type f -printf '%P\0' | while IFS= read -r -d '' f; do
    case $f in
      usr/lib/nuvora/*|usr/sbin/*|usr/bin/*|etc/initramfs-tools/hooks/*|etc/initramfs-tools/scripts/*/*) m=755 ;;
      etc/sudoers.d/*) m=440 ;;
      *) m=644 ;;
    esac
    chmod "$m" "$R/$f"; chown 0:0 "$R/$f"
  done
  find "$src" -mindepth 1 -type d -printf '%P\0' | while IFS= read -r -d '' d; do chown 0:0 "$R/$d"; chmod 755 "$R/$d"; done
done
if [ -n "${NVIDIA:-}" ]; then
  tar -C "$R" --keep-directory-symlink -xf "$CACHE/nvidia/current.tar"
  chroot "$R" depmod "$(ls "$R/lib/modules")"
  mkdir -p "$R/usr/share/nuvora"; echo "$NVIDIA $NVIDIA_PARTS" > "$R/usr/share/nuvora/nvidia"
fi
install -Dm755 -t "$R/usr/lib/nuvora" "$BIN/nuvorad" "$BIN/nuvora-helper" "$BIN/nuvora-voice" "$BIN/nuvora-panel" "$BIN/nuvora-console"
[ "$START" != pi ] || install -Dm755 -t "$R/usr/lib/nuvora" "$BIN/nuvora-tryboot"
install -Dm755 -t "$R/usr/bin" "$BIN/nuvora-diag"
mkdir -p "$R/usr/share/nuvora"
cp -r "$WEB" "$R/usr/share/nuvora/dashboard"
cp -r "$ROOT/applications" "$R/usr/share/nuvora/applications"
[ "$ARCH" = arm64 ] || python3 "$ROOT/scripts/pin-apps.py" --use "$ARCH" "$R/usr/share/nuvora/applications"
python3 "$ROOT/scripts/app-users.py" "$ROOT/applications" > "$R/usr/lib/sysusers.d/nuvora-apps.conf"
cat > "$R/etc/nuvora-release" <<X
NUVORA_VERSION=$VERSION
NUVORA_BOARD=$BOARD
NUVORA_START=$START
NUVORA_KERNEL=${KERNEL:-$(ls "$R/lib/modules")}
NUVORA_SNAPSHOT=$SNAPSHOT
NUVORA_COMMIT=${COMMIT:-unknown}
X
[ -z "${PANEL_BUS:-}" ] || printf 'NUVORA_PANEL_OVERLAY=%s\nNUVORA_PANEL_BUS="%s"\n' "$PANEL_OVERLAY" "$PANEL_BUS" >> "$R/etc/nuvora-release"

mount -t proc proc "$R/proc"
trap 'umount "$R/proc" 2>/dev/null || true' EXIT
chroot "$R" /bin/bash -euo pipefail <<'X'
export DEBIAN_FRONTEND=noninteractive
[ -z "$(ls /tmp/v)" ] || dpkg -i /tmp/v/*.deb
rm -rf /tmp/v
systemd-sysusers
# Accounts have no password at all. SSH accepts keys only.
usermod -aG video,render,systemd-journal admin
passwd -l root >/dev/null
systemctl preset-all >/dev/null 2>&1
# The sound service belongs to the whole machine. Without this, everybody who signs in over SSH starts a second one.
systemctl --global mask pipewire.service pipewire.socket pipewire-pulse.service pipewire-pulse.socket wireplumber.service filter-chain.service >/dev/null 2>&1
# Ping works without rights (sysctl ping_group_range). With a file capability it could not start in a sandbox.
setcap -r /bin/ping
ln -sf /run/systemd/resolve/resolv.conf /etc/resolv.conf
echo nuvora > /etc/hostname
printf '127.0.0.1 localhost\n127.0.1.1 nuvora\n::1 localhost ip6-localhost ip6-loopback\n' > /etc/hosts
rm -f /etc/ssh/ssh_host_* /var/lib/systemd/random-seed /etc/machine-id /var/lib/dbus/machine-id
: > /etc/machine-id
update-initramfs -c -k "$(ls /lib/modules)"
dpkg-query -W -f '${Package} ${Version} ${Architecture}\n' | sort > /usr/share/nuvora/packages.txt
rm -rf /var/lib/apt/lists/* /var/cache/apt/*.bin /var/log/* /var/cache/ldconfig/aux-cache /tmp/* /var/cache/debconf/*-old
X
umount "$R/proc"; trap - EXIT
# Clamp timestamps so two builds from the same inputs give the same files.
find "$R" -xdev -newermt "@$SOURCE_DATE_EPOCH" -print0 | xargs -0 -r touch -h -d "@$SOURCE_DATE_EPOCH"
cp "$R/usr/share/nuvora/packages.txt" "$OUT/packages.txt"
du -sh "$R" | cut -f1 | xargs -I{} echo "root filesystem: {}" >&2
