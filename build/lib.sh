# shellcheck shell=bash disable=SC2034
# Shared by the build scripts. Source it; do not run it.
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
# Which machine to build for: a folder in board/.
BOARD_DIR=$ROOT/board/${BOARD:-radxa-zero-3e}
# shellcheck source=../board/radxa-zero-3e/board.env
. "$BOARD_DIR/board.env"
export SOURCE_DATE_EPOCH LC_ALL=C TZ=UTC
CACHE=${CACHE:-$ROOT/cache}
WORK=${WORK:-$ROOT/work}
OUT=${OUT:-$ROOT/out}
VERSION=$(cat "$ROOT/VERSION")
log() { printf '\033[1m==> %s\033[0m\n' "$*" >&2; }
die() { echo "error: $*" >&2; exit 1; }
