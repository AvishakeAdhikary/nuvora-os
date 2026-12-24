#!/bin/bash
# Every app on the running test container: install, answer, login, back up, restore, off and on,
# back after a restart of the system, remove. Also deployments, platform features and app updates.
#   all-apps.sh BASE_URL STATE_FILE     (NuvoraOS must be set up already, see api.py basic)
# Groups keep disk and memory use low enough for a small runner. npu-vision needs the board.
set -uo pipefail
cd "$(dirname "$0")" || exit
BASE=$1 STATE=$2 OUT=$(mktemp -d) bad=0
t() { python3 api.py --base "$BASE" --state "$STATE" --shell "sudo bash $PWD/boot.sh sh bash -c" "$@"; }
both() { # what "ids" "ids": two at a time
  local w=$1; shift; local n=0
  for ids; do n=$((n + 1)); t "$w" $ids > "$OUT/$n" 2>&1 & done
  for _ in $(seq $n); do wait -n || bad=1; done
  cat "$OUT"/*; rm -f "$OUT"/*
}
while IFS='|' read -r one two; do
  [ -n "$one" ] || continue
  both app "$one" "$two"
  case $one in caddy*) t platform || bad=1; t app-update go2rtc || bad=1; t schedules || bad=1; both deploy "static node python" "go bun deno php";; esac
  sudo bash boot.sh restart; sleep 5
  # The address can change with a restart.
  BASE=http://$(sudo bash boot.sh ip) || { echo "FAIL  no address after the restart"; exit 1; }
  t after-reboot $one $two || bad=1
  both remove "$one" "$two"
  df -h / | tail -1
done <<'G'
caddy samba nfs aria2|go2rtc filex tailscale mosquitto
adguard cloudflared syncthing qbittorrent|prowlarr radarr sonarr stalwart
jellyfin seerr ytptube|audiobookshelf node-red opencode vaultwarden
homeassistant llama|n8n opentubex-sync fireshare minecraft
brightbean|romm
immich|
G
exit $bad
