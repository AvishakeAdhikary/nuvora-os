#!/bin/bash
# The same measurements on the official Debian image (A), first NuvoraOS (B) and tuned NuvoraOS (C).
#   bench.sh LABEL user@host [IPERF_SERVER]      LABEL: A-official, B-first or C-tuned
# Use the same board, card, power supply and room. Leave the board idle for ten minutes first.
# Copies nuvora-diag to /tmp, installs fio and iperf3 where missing, writes one 1 GB test file and
# deletes it. Needs sudo without a password. Results: benchmarks/results/LABEL.json
set -euo pipefail
L=${1:?label} H=${2:?user@host} S=${3:-}; cd "$(dirname "$0")"; [[ $L =~ ^[A-Za-z0-9-]+$ ]]
DIAG=${DIAG:-../out/bin/nuvora-diag}; [ -f "$DIAG" ] && scp -q "$DIAG" "$H:/tmp/nuvora-diag"
ssh -o BatchMode=yes "$H" "sudo bash -s -- '$S'" > "results/$L.json.new" <<'R'
set -uo pipefail; export LC_ALL=C
S=$1; D=$(command -v nuvora-diag || echo /tmp/nuvora-diag)
need() { command -v "$1" >/dev/null || DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$1" >&2; }
command -v fio >/dev/null && command -v iperf3 >/dev/null || apt-get update -qq >&2
need fio; need iperf3; need jq
T=$(mktemp -d -p "$([ -d /data ] && echo /data || echo /var/tmp)"); trap 'rm -rf "$T"' EXIT
temp() { cat /sys/class/thermal/thermal_zone*/temp 2>/dev/null | sort -n | tail -1 | awk '{printf "%.1f", $1/1000}'; }
busy() { awk '/^cpu /{print $2+$3+$4+$6+$7+$8, $2+$3+$4+$5+$6+$7+$8}' /proc/stat; }
idle_temp=$(temp); read -r b0 t0 < <(busy); sleep 60; read -r b1 t1 < <(busy)
idle=$(awk "BEGIN{printf \"%.2f\", ($b1-$b0)*100/($t1-$t0)}")
mem=$(awk '/MemTotal/{t=$2}/MemAvailable/{a=$2}END{printf "%d",(t-a)/1024}' /proc/meminfo)
boot=$(systemd-analyze time 2>/dev/null | grep -oE '= [0-9a-z. ]+' | head -1 | tr -d '= ')
own=null; if systemctl -q is-active nuvorad; then
  # The programs' own memory (PSS): the unit's figure would include cached files.
  own=$(for u in nuvorad nuvora-helper; do p=$(systemctl show $u -p MainPID --value); [ "${p:-0}" -gt 0 ] && awk '/^Pss:/{print $2}' "/proc/$p/smaps_rollup"; done | awk '{s+=$1}END{printf "%.1f", s/1024}'); fi
f() { fio --name=x --filename="$T/f" --size=1G --direct=1 --ioengine=libaio --runtime=12 --time_based --output-format=json "$@" 2>/dev/null; }
sw=$(f --rw=write --bs=1M --iodepth=4 | jq '.jobs[0].write.bw/1024|floor'); sync
sr=$(f --rw=read --bs=1M --iodepth=4 | jq '.jobs[0].read.bw/1024|floor')
rr=$(f --rw=randread --bs=4k --iodepth=16 | jq '.jobs[0].read.iops|floor')
rw=$(f --rw=randwrite --bs=4k --iodepth=16 | jq '.jobs[0].write.iops|floor')
rm -f "$T/f"
tx=null rx=null; if [ -n "$S" ]; then
  tx=$(iperf3 -c "$S" -t 10 -J | jq '.end.sum_received.bits_per_second/1e6|floor'); rx=$(iperf3 -c "$S" -t 10 -R -J | jq '.end.sum_received.bits_per_second/1e6|floor'); fi
d() { "$D" "$1" 2>/dev/null | jq -c . 2>/dev/null || true; }
cpu=$(d cpu) gpu=$(d gpu) npu=$(d npu) video=$(d video); cpu=${cpu:-null} gpu=${gpu:-null} npu=${npu:-null} video=${video:-null}
n=$(nproc); for _ in $(seq "$n"); do timeout 60 sh -c 'while :; do :; done' & done; sleep 58; load_temp=$(temp); mhz=$(awk "{print int(\$1/1000)}" /sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq); wait
jq -n --arg date "$(date -u +%F)" --arg os "$(. /etc/os-release; echo "$PRETTY_NAME")" --arg rel "$(sed -n 's/^NUVORA_VERSION=//p' /etc/nuvora-release 2>/dev/null)" --arg kernel "$(uname -r)" --arg boot "$boot" \
  --argjson mem "${mem:-null}" --argjson idle "${idle:-null}" --argjson own "${own:-null}" --argjson procs "$(ps -e --no-headers | wc -l)" --argjson pk "$(dpkg -l | grep -c ^ii)" --argjson disk "$(df -m --output=used / | tail -1)" \
  --argjson sw "${sw:-null}" --argjson sr "${sr:-null}" --argjson rr "${rr:-null}" --argjson rw "${rw:-null}" --argjson tx "${tx:-null}" --argjson rx "${rx:-null}" \
  --argjson it "${idle_temp:-null}" --argjson lt "${load_temp:-null}" --argjson mhz "${mhz:-null}" --argjson cpu "$cpu" --argjson gpu "$gpu" --argjson npu "$npu" --argjson video "$video" \
  '{date:$date, os:$os, nuvora:$rel, kernel:$kernel, boot_time:$boot, idle:{memory_mb:$mem, cpu_percent:$idle, processes:$procs, packages:$pk, root_used_mb:$disk, core_memory_mb:$own, temperature:$it},
    load:{temperature:$lt, mhz:$mhz}, storage:{seq_write_mb_s:$sw, seq_read_mb_s:$sr, rand_read_iops:$rr, rand_write_iops:$rw}, network:{send_mbit_s:$tx, receive_mbit_s:$rx}, cpu:$cpu, gpu:$gpu, npu:$npu, video:$video}'
R
python3 -c "import json,sys; json.load(open(sys.argv[1]))" "results/$L.json.new"; mv "results/$L.json.new" "results/$L.json"
python3 compare.py; echo "saved results/$L.json"
