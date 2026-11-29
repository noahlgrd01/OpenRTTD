#!/bin/sh
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Determinism check between the C++ reference build and the OpenRTTD build.
# Both binaries start the same new games (same seed, same settings), run headless for a number
# of ticks and save on exit; the savegames are then compared field by field with savtool.
# Fields that are random per session (DATE.id) or name the build (GLOG revision) are ignored.
#
# Usage: determinism.sh <reference-openttd> <openrttd-openttd> [ticks] [seed...]
# Environment: SAVTOOL (default: rust/target/release/savtool), WORKDIR (default: a temp dir),
#              FORMAT (savegame format, default: none), CFG_EXTRA (extra openttd.cfg lines, e.g.
#              "[game_creation]\nlandscape = arctic").
set -eu

REF=$(realpath "$1")
NEW=$(realpath "$2")
TICKS=${3:-2000}
shift $(( $# >= 3 ? 3 : $# ))
SEEDS=${*:-"1 12345 987654321"}
HERE=$(dirname "$(realpath "$0")")
SAVTOOL=${SAVTOOL:-$HERE/../target/release/savtool}
WORKDIR=$(realpath -m "${WORKDIR:-$(mktemp -d)}")
FORMAT=${FORMAT:-none}

run() { # binary dir seed
	rm -rf "$2"
	mkdir -p "$2"
	cat > "$2/openttd.cfg" <<CFG
[misc]
savegame_format = $FORMAT

[gui]
autosave_on_exit = true
autosave = off

[network]
no_http_content_downloads = true
CFG
	if [ -n "${CFG_EXTRA:-}" ]; then printf "%b\n" "$CFG_EXTRA" >> "$2/openttd.cfg"; fi
	(cd "$2" && "$1" -x -c "$2/openttd.cfg" -g -G "$3" -v null:ticks="$TICKS" -s null -m null > run.log 2>&1)
	test -f "$2/save/autosave/exit.sav" || { echo "no savegame produced in $2"; cat "$2/run.log"; exit 2; }
}

status=0
for seed in $SEEDS; do
	run "$REF" "$WORKDIR/ref-$seed" "$seed"
	run "$NEW" "$WORKDIR/new-$seed" "$seed"
	if "$SAVTOOL" diff "$WORKDIR/ref-$seed/save/autosave/exit.sav" "$WORKDIR/new-$seed/save/autosave/exit.sav" --ignore DATE.id,GLOG.action.revision; then
		echo "seed $seed, $TICKS ticks: identical"
	else
		echo "seed $seed, $TICKS ticks: DIFFERENT"
		status=1
	fi
done
echo "work directory: $WORKDIR"
exit $status
