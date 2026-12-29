#!/bin/bash
# Every app on the running test container: install, answer, login, back up, restore, off and on,
# back after a restart of the system, remove. Also deployments, platform features and app updates.
#   all-apps.sh BASE_URL STATE_FILE     (NuvoraOS must be set up already, see api.py basic)
# Groups keep disk and memory use low enough for a small runner.
# shellcheck disable=SC2086 # lists of app names are split on purpose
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
second() { # a second new NuvoraOS machine next to the first
  export M=nuvora-two T=/var/tmp/nuvora-container2
  sudo -E bash boot.sh up; local ip; ip=$(sudo -E bash boot.sh ip)
  for _ in $(seq 60); do sudo test -s $T/data/nuvora/state/setup-code && curl -sf -m 2 "http://$ip/api/health" >/dev/null && break; sleep 1; done
  SECOND="http://$ip,$(sudo cat $T/data/nuvora/state/setup-code)"; unset M T
}
unsecond() { M=nuvora-two T=/var/tmp/nuvora-container2 sudo -E bash boot.sh down; sudo rm -rf /var/tmp/nuvora-container2; }
# The list comes in on its own channel, so that no command in the loop can swallow a part of it.
while IFS='|' read -r -u 3 one two; do
  [ -n "$one" ] || continue
  both app "$one" "$two"
  case $one in caddy*) t platform || bad=1; t app-update go2rtc || bad=1; t schedules || bad=1; both deploy "static node python" "go bun deno php"
      t people || bad=1; t extras || bad=1; t load || bad=1; t own || bad=1; t vault aria2 || bad=1; second; t --second "$SECOND" cluster aria2 || bad=1; unsecond;;
    adguard*) t slow || bad=1;;
    voice*) t sound || bad=1; t smart-speaker || bad=1; t wake-words || bad=1; t elsewhere || bad=1; t chinese || bad=1; t agent || bad=1; t advanced || bad=1; t hass-apps || bad=1;;
    llama*) t advanced || bad=1;;
    stalwart*) t mail || bad=1; t app go2rtc || bad=1; t cameras || bad=1; t remove go2rtc || bad=1;; esac
  sudo bash boot.sh restart; sleep 5
  # The address can change with a restart.
  BASE=http://$(sudo bash boot.sh ip) || { echo "FAIL  no address after the restart"; exit 1; }
  t after-reboot $one $two || bad=1
  both remove "$one" "$two"
  df -h / | tail -1
done 3<<'G'
caddy samba nfs aria2|go2rtc filex tailscale mosquitto
adguard cloudflared syncthing qbittorrent|prowlarr radarr sonarr flaresolverr holyarrs
stalwart|npu-vision
jellyfin seerr ytptube navidrome|audiobookshelf node-red opencode vaultwarden
voice searxng|homeassistant
llama|n8n opentubex-sync fireshare minecraft
brightbean|romm
immich|
G
exit $bad
