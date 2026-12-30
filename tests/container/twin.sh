#!/bin/bash
# Build an x86-64 copy of the root filesystem for quick tests on a PC: same Debian packages, units,
# sandboxing and apps, all native x86-64. It never replaces the ARM64 tests and is never shipped.
#   twin.sh BASE_DIR BIN_DIR CATALOGUE_DIR      (BASE_DIR: mmdebstrap of packages.txt)
. "$(dirname "$0")/../../build/lib.sh"
[ "$(uname -m)" = x86_64 ] || die "this is for x86-64 machines"
R=$1 BIN=$2 APPS=$3
cp -a "$ROOT/rootfs/." "$R/"; chown -R 0:0 "$R/usr/lib/nuvora" "$R/etc"
find "$R/usr/lib/nuvora" -type f -exec chmod 755 {} +
find "$ROOT/rootfs/etc" "$ROOT/rootfs/usr/lib/systemd" -type f -printf '%P\n' | grep -v initramfs | while read -r f; do
  for b in etc usr/lib/systemd; do [ ! -f "$R/$b/$f" ] || chmod 644 "$R/$b/$f"; done
done
chmod 440 "$R"/etc/sudoers.d/*
install -Dm755 -t "$R/usr/lib/nuvora" "$BIN/nuvorad" "$BIN/nuvora-helper" "$BIN/nuvora-voice" "$BIN/nuvora-panel" "$BIN/nuvora-console"
install -Dm755 -t "$R/usr/bin" "$BIN/nuvora-diag"
rm -rf "$R/usr/share/nuvora/"{dashboard,applications}; mkdir -p "$R/usr/share/nuvora/dashboard"
if [ -d "${WEB:-$ROOT/dashboard/dist}" ]; then cp -r "${WEB:-$ROOT/dashboard/dist}/." "$R/usr/share/nuvora/dashboard/"
else echo '<!doctype html><html lang="en"><title>NuvoraOS</title></html>' > "$R/usr/share/nuvora/dashboard/index.html"; fi
cp -r "$APPS" "$R/usr/share/nuvora/applications"
python3 "$ROOT/scripts/app-users.py" "$ROOT/applications" > "$R/usr/lib/sysusers.d/nuvora-apps.conf"
printf 'NUVORA_VERSION=%s\nNUVORA_BOARD=%s\nNUVORA_KERNEL=container\nNUVORA_SNAPSHOT=dev\nNUVORA_COMMIT=dev\n' "$VERSION" "$BOARD" > "$R/etc/nuvora-release"
systemd-sysusers --root="$R"
chroot "$R" /bin/bash -euo pipefail <<'X'
usermod -aG video,render,systemd-journal admin
systemctl preset-all >/dev/null 2>&1
# The sound service belongs to the whole machine. Without this, everybody who signs in over SSH starts a second one.
systemctl --global mask pipewire.service pipewire.socket pipewire-pulse.service pipewire-pulse.socket wireplumber.service filter-chain.service >/dev/null 2>&1
# Ping works without rights (sysctl ping_group_range). With a file capability it could not start in a sandbox.
setcap -r /bin/ping
ln -sf /run/systemd/resolve/resolv.conf /etc/resolv.conf
echo nuvora > /etc/hostname
printf '127.0.0.1 localhost\n127.0.1.1 nuvora\n::1 localhost ip6-localhost ip6-loopback\n' > /etc/hosts
: > /etc/machine-id
X
