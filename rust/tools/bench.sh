#!/bin/bash
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Speed comparison between the C++ reference build and the OpenRTTD build: both run the same savegame headless for a
# number of ticks, several times, and the wall clock times are printed. The savegame directory is a game directory
# made by ai_game.sh (it holds openttd.cfg, the test AI and save/autosave/exit.sav).
#
# Usage: bench.sh <reference-openttd> <openrttd-openttd> <game-dir> [ticks] [runs]
set -eu
REF=$(realpath "$1"); NEW=$(realpath "$2"); GAME=$(realpath "$3"); TICKS=${4:-100000}; RUNS=${5:-3}
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
for i in $(seq 1 "$RUNS"); do
	for b in ref new; do
		bin=$REF; [ $b = new ] && bin=$NEW
		d="$WORK/$b"; rm -rf "$d"; cp -r "$GAME" "$d"; cp "$d/save/autosave/exit.sav" "$d/start.sav"
		sed -i 's/autosave_on_exit = true/autosave_on_exit = false/' "$d/openttd.cfg"
		s=$(date +%s.%N)
		(cd "$d" && "$bin" -x -c openttd.cfg -g start.sav -v null:ticks="$TICKS" -s null -m null > run.log 2>&1)
		e=$(date +%s.%N)
		python3 -c "print('$b %.2f s' % ($e - $s))"
	done
done
