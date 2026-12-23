#!/bin/bash
# Download the pinned vendor packages and check every SHA-256.
. "$(dirname "$0")/lib.sh"
mkdir -p "$CACHE/vendor"
while read -r name _ sum _ url; do
  case $name in ''|\#*) continue ;; esac
  f=$CACHE/vendor/$name.deb
  if ! echo "$sum  $f" | sha256sum -c --status 2>/dev/null; then
    curl -fsSL --retry 5 --retry-all-errors -o "$f.part" "$url"
    echo "$sum  $f.part" | sha256sum -c --status || die "checksum mismatch: $url"
    mv "$f.part" "$f"
  fi
done < "$ROOT/board/radxa-zero-3e/vendor.lock"
log "vendor packages verified"
