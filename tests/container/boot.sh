#!/bin/bash
# Boot the built system in systemd-nspawn on a machine with the same processor type and run the API and app tests.
# This checks the real userspace. It does not check the kernel, boot loader or board hardware.
. "$(dirname "$0")/../../build/lib.sh"
# BASE=<directory> boots an unpacked root (tests/container/twin.sh) instead of the image.
IMG=${IMG:-$OUT/nuvoraos-$VERSION-$BOARD.img}
# M=<name> T=<directory> start a second system next to the first one.
M=${M:-nuvora-test}; [ "$M" = nuvora-test ] && U=nuvora-nspawn || U=nuvora-nspawn-$M
T=${T:-/var/tmp/nuvora-container}
mkdir -p "$T"/{root,upper,work,merged,data,boot,config}
start() {
  # Give the container an address and a DNS server, whatever the host itself uses.
  N=/etc/systemd/network/80-container-ve.network
  if [ ! -e "$N" ]; then
    mkdir -p "${N%/*}"
    { cat /usr/lib/systemd/network/80-container-ve.network; printf '\n[DHCPServer]\nDNS=1.1.1.1\nEmitDNS=yes\n'; } > "$N"
    networkctl reload 2>/dev/null || true
  fi
  systemctl start systemd-networkd
  # Remote drives over SFTP need it.
  modprobe fuse 2>/dev/null || true; fuse=(); [ ! -e /dev/fuse ] || fuse=("--property=DeviceAllow=/dev/fuse rwm" --bind=/dev/fuse)
  # A container inside this one may only have a /proc of its own while it can see a complete one, and nspawn covers parts
  # of it. On a real machine nothing is covered. Newer versions of nspawn take care of this themselves.
  whole=(--bind=/proc:/run/whole-proc --bind=/sys:/run/whole-sys)
  systemctl reset-failed "$U" 2>/dev/null || true
  rmdir "/run/systemd/nspawn/unix-export/$M" 2>/dev/null || true
  systemd-run --quiet --unit="$U" --property=Delegate=yes --property=KillMode=mixed --property=DevicePolicy=auto --setenv=SYSTEMD_NSPAWN_UNIFIED_HIERARCHY=1 \
    systemd-nspawn --quiet --keep-unit --boot --machine="$M" --directory="$T/merged" --network-veth --capability=all \
    --system-call-filter='@keyring bpf @module' --property=DeviceAllow='/dev/net/tun rwm' --bind=/dev/net/tun "${fuse[@]}" "${whole[@]}" \
    --bind="$T/data:/data" --bind="$T/boot:/boot" --bind="$T/config:/config" --bind-ro="$T/fstab:/etc/fstab"
}
case ${1:-up} in
  up)
    if [ -n "${BASE:-}" ]; then
      mount --bind "$BASE" "$T/root"
      mount -t overlay overlay -o "lowerdir=$T/root,upperdir=$T/upper,workdir=$T/work" "$T/merged"
      echo "/data/log/journal /var/log/journal none bind,x-systemd.requires-mounts-for=/data 0 0" > "$T/fstab"
      start; exit
    fi
    [ "$(dpkg --print-architecture)" = "$ARCH" ] || die "needs a native $ARCH machine"
    # With UEFI there is one more partition in front, on a Raspberry Pi there are two.
    n=2; case $START in grub) n=3 ;; pi) n=4 ;; esac
    L=$(losetup -r -f --show -P "$IMG")
    mount -o ro,noload "${L}p$((n + 1))" "$T/root"
    mount -t overlay overlay -o "lowerdir=$T/root,upperdir=$T/upper,workdir=$T/work" "$T/merged"
    if [ "$START" = pi ]; then
      # There is no card in the container, so the start files go to a folder.
      mkdir -p "$T/merged/etc/systemd/system/nuvora-helper.service.d"
      printf '[Service]\nEnvironment=NUVORA_START_DIR=/boot/start\n' > "$T/merged/etc/systemd/system/nuvora-helper.service.d/container.conf"
    fi
    mount -o ro,noload "${L}p$n" /mnt; cp -a /mnt/. "$T/boot/"; umount /mnt
    mcopy -s -n -i "$IMG@@$(((FIRST_PART_MIB + ${EFI_MIB:-0}) * 1048576))" ::/ "$T/config/" || true
    echo "/data/log/journal /var/log/journal none bind,x-systemd.requires-mounts-for=/data 0 0" > "$T/fstab"
    start ;;
  restart)
    systemctl stop "$U"; while machinectl show "$M" >/dev/null 2>&1; do sleep 0.5; done; start ;;
  down) systemctl stop "$U"; umount "$T/merged" "$T/root" ;;
  sh) shift; systemd-run --quiet --wait --pipe -M "$M" -- "$@" ;;
  ip) for _ in $(seq 60); do a=$(machinectl show "$M" >/dev/null 2>&1 && machinectl status "$M" 2>/dev/null | grep -oE '(10|172|192)\.[0-9]+\.[0-9]+\.[0-9]+' | grep -v '^10\.213\.' | head -1 || true); [ -z "$a" ] || { echo "$a"; exit 0; }; sleep 1; done; exit 1 ;;
esac
