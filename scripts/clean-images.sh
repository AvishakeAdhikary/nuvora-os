#!/bin/bash
# Keep only the newest checked image. Older versions go, and only files that NuvoraOS made.
#   clean-images.sh [DIR]            DIR has one folder per version; the default is ../images
#   clean-images.sh --get VERSION [DIR]   download a release first, check it, then clean up
# Nothing is removed unless the newest version is complete and matches its checksums.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
get=
if [ "${1:-}" = --get ]; then get=${2:?version}; shift 2; fi
dir=${1:-$here/../images}
[ -d "$dir" ] || { echo "no folder $dir" >&2; exit 1; }
cd "$dir"
if [ -n "$get" ]; then
  [[ $get =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a version: $get" >&2; exit 1; }
  mkdir -p "$get"
  gh release download "v$get" -R "$(cat "$here/rootfs/usr/share/nuvora/update-repo")" -D "$get" --clobber
fi
mapfile -t all < <(find . -mindepth 1 -maxdepth 1 -type d -printf '%f\n' | grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -V)
[ "${#all[@]}" -gt 0 ] || { echo "no versions in $PWD"; exit 0; }
new=${all[-1]}
# The unpacked .img is in the list too, but is not part of a release.
if ! (cd "$new" && ls nuvoraos-"$new"-*.img.xz nuvoraos-"$new"-*.update >/dev/null && sha256sum -c --quiet --ignore-missing SHA256SUMS); then
  echo "$new is not complete or does not match its checksums, so nothing was removed" >&2; exit 1
fi
for v in "${all[@]}"; do
  [ "$v" != "$new" ] || continue
  rm -f -- "$v"/nuvoraos-"$v"-*.img "$v"/nuvoraos-"$v"-*.img.xz "$v"/nuvoraos-"$v"-*.update "$v"/SHA256SUMS "$v"/packages.txt "$v"/packages-*.txt "$v"/bin/nuvora-diag
  [ ! -d "$v/bin" ] || rmdir --ignore-fail-on-non-empty "$v/bin"
  rmdir --ignore-fail-on-non-empty "$v"
  if [ -d "$v" ]; then echo "$v: kept, because it holds other files: $(find "$v" -type f | head -5 | tr '\n' ' ')"; else echo "$v: removed"; fi
done
echo "$new: kept, checksums match"
