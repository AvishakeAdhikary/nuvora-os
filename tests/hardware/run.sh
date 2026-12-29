#!/bin/bash
# Checks on a real board or PC over SSH. Writes tests/hardware/results/<time>.txt, which docs cite as evidence.
#   run.sh admin@nuvora.local            about two minutes, changes nothing
#   run.sh admin@nuvora.local --reboots  also restarts the board three times
# A FAIL here is a finding, not something to work around. Never edit a results file.
set -uo pipefail
H=${1:?user@host}; cd "$(dirname "$0")" || exit; mkdir -p results; OUT=results/$(date -u +%Y%m%dT%H%M%SZ).txt; bad=0
run() { ssh -o BatchMode=yes -o ConnectTimeout=8 "$H" "$@"; }
say() { echo "$*" | tee -a "$OUT"; }
ok() { local n=$1 v; shift; if v=$(run "$@" 2>&1); then say "PASS  $n${v:+  [$(tr '\n' ' ' <<< "$v" | cut -c1-200)]}"; else say "FAIL  $n  [$(tr '\n' ' ' <<< "$v" | cut -c1-400)]"; bad=1; fi; }
run true || { echo "cannot reach $H with an SSH key" >&2; exit 2; }
say "NuvoraOS hardware test, $(run '. /etc/nuvora-release; echo $NUVORA_VERSION $NUVORA_COMMIT; uname -r')"

B=$(run '. /etc/nuvora-release; echo $NUVORA_BOARD')
model='{ tr -d "\0" < /proc/device-tree/model || cat /sys/class/dmi/id/product_name; } 2>/dev/null'; arch='aarch64 arm64'; parts='cpu gpu'
case $B in
  radxa-zero-3e) model="$model | grep 'ZERO 3'"; parts='cpu gpu npu video zerocopy' ;;
  radxa-rock-5b) model="$model | grep 'ROCK 5B'"; parts='cpu video' ;;  # nothing here can use its graphics chip
  raspberry-pi) model="$model | grep 'Raspberry Pi'" ;;
  pc-x86-64) arch='x86_64 amd64' ;;
esac
ok "the image fits the machine ($B)" "$model"
ok "kernel and userspace for the processor" "[ \"\$(uname -m) \$(dpkg --print-architecture)\" = '$arch' ] && uname -r"
ok "started from a slot" 'grep -o "nuvora.slot=." /proc/cmdline'
ok "all memory is visible" 'm=$(awk "/MemTotal/{print int(\$2/1024)}" /proc/meminfo); echo "$m MB"; [ "$m" -gt 900 ]'
ok "no failed services" 'f=$(systemctl --failed --no-legend --plain); echo "$f"; [ -z "$f" ]'
ok "Ethernet is up" 'd=$(ls /sys/class/net | grep -E "^(end|eth|en)" | head -1); [ "$(cat /sys/class/net/$d/operstate)" = up ] && echo "$d $(cat /sys/class/net/$d/speed) Mbit/s"'
ok "internet and name lookup" 'curl -fsS -m 10 -o /dev/null https://deb.debian.org && echo reachable'
ok "clock is set" 'timedatectl show -p NTPSynchronized --value | grep yes'
ok "data partition fills the card" 'd=$(findmnt -no SOURCE /data); k=$(lsblk -no PKNAME $d); s=$(cat /sys/class/block/$k/size); e=$(( $(cat /sys/class/block/${d##*/}/start) + $(cat /sys/class/block/${d##*/}/size) )); echo "$((s-e)) sectors free at the end"; [ $((s-e)) -lt 65536 ]'
ok "USB controllers" 'n=$(ls -d /sys/bus/usb/devices/usb* | wc -l); echo "$n buses, $(ls -d /sys/bus/usb/devices/[0-9]-* 2>/dev/null | grep -vc :) devices"; [ $n -gt 0 ]'
ok "temperatures are plausible" 'for z in /sys/class/thermal/thermal_zone*; do t=$(cat $z/temp); echo "$(cat $z/type) $((t/1000))"; [ $t -gt 10000 ] && [ $t -lt 95000 ] || exit 1; done'
ok "clock speeds can change" 'cd /sys/devices/system/cpu/cpufreq/policy0; echo "$(cat scaling_governor) up to $(cat scaling_max_freq)"; [ "$(wc -w < scaling_available_frequencies)" -gt 1 ]'
ok "watchdog is running" 'ls /dev/watchdog* && systemctl show -p RuntimeWatchdogUSec --value | grep -v "^0"'
ok "kernel reports no faults" 'e=$(sudo dmesg --level=emerg,alert,crit | tail -5); echo "$e"; [ -z "$e" ]'
ok "SSH refuses passwords" 'sudo sshd -T | grep -i "^passwordauthentication no"'
ok "dashboard answers" 'curl -fsS -m 5 http://127.0.0.1/api/health'
for t in $parts; do ok "nuvora-diag $t" "sudo nuvora-diag $t"; done
{ echo; echo "--- details"; run 'sudo nuvora-diag all' 2>/dev/null; } >> "$OUT"
if run 'test -e /data/nuvora/system/apps/jellyfin.json'; then
  ff='R=$(ls -d /data/apps/jellyfin/releases/*/server/rootfs | tail -1); F="sudo chroot $R /usr/lib/jellyfin-ffmpeg/ffmpeg -hide_banner -loglevel error"; for d in dev proc; do mountpoint -q $R/$d || sudo mount --rbind /$d $R/$d; done; trap "sudo umount -R -l $R/dev $R/proc" EXIT;'
  ok "Jellyfin's ffmpeg encodes and decodes on the video hardware" "$ff"' a=$(grep -E "rkvdec|rkvenc" /proc/interrupts | awk "{for(i=2;i<6;i++)s+=\$i}END{print s}"); $F -f lavfi -i testsrc2=s=1920x1080:r=30:d=8 -pix_fmt nv12 -c:v h264_rkmpp -b:v 6M -y /tmp/t.mp4 && $F -hwaccel rkmpp -hwaccel_output_format drm_prime -i /tmp/t.mp4 -vf scale_rkrga=1280:720 -c:v h264_rkmpp -b:v 3M -benchmark -f null - ; r=$?; b=$(grep -E "rkvdec|rkvenc" /proc/interrupts | awk "{for(i=2;i<6;i++)s+=\$i}END{print s}"); echo "$((b-a)) interrupts"; [ $r = 0 ] && [ "$b" -gt "$a" ]'
else say "SKIP  Jellyfin transcoding: install Jellyfin first"; fi
if [ "${2:-}" = --reboots ]; then
  for i in 1 2 3; do
    old=$(run cat /proc/sys/kernel/random/boot_id); run 'sudo systemctl reboot' || true; new=
    for _ in $(seq 60); do sleep 3; new=$(run cat /proc/sys/kernel/random/boot_id 2>/dev/null) && [ -n "$new" ] && [ "$new" != "$old" ] && break; new=; done
    [ -n "$new" ] && sleep 20; ok "restart $i of 3 is clean" 'systemctl is-system-running --wait; systemd-analyze | head -1; [ -z "$(systemctl --failed --no-legend)" ]'
  done
fi
say "$([ $bad = 0 ] && echo 'all passed' || echo 'some checks failed')"; echo "saved to tests/hardware/$OUT"; exit $bad
