#!/bin/bash
# Start a new board from one that is close to it: new-board.sh NEW LIKE "Name for people"
#   scripts/new-board.sh radxa-rock-5a radxa-rock-5b "Radxa ROCK 5A"
# Copies only the description. docs/PORTING.md says what to change after that.
set -euo pipefail
cd "$(dirname "$0")/../board"
[ $# = 3 ] || { sed -n '2,4s/^# //p' "../scripts/$(basename "$0")"; echo "Boards: $(printf '%s\n' */board.env | sed 's,/.*,,' | xargs)"; exit 1; }
[[ $1 =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "a name has small letters, digits and hyphens: $1" >&2; exit 1; }
[[ $3 =~ ^[A-Za-z0-9\ ().,+-]+$ ]] || { echo "this name has characters that would need quotes" >&2; exit 1; }
[ ! -e "$1" ] || { echo "$1 is there already" >&2; exit 1; }
[ -f "$2/board.env" ] || { echo "there is no board $2" >&2; exit 1; }
cp -r "$2" "$1"
sed -i "s/^BOARD=.*/BOARD=$1/; s/^BOARD_NAME=.*/BOARD_NAME=\"$3\"/; 1s/.*/# $3. Started as a copy of $2; nothing in here has been checked yet./" "$1/board.env"
echo "board/$1 is made from $2. What is still to do:"
python3 ../scripts/check-boards.py "$1" || true
