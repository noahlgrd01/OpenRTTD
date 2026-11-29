#!/bin/sh
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Run the gs_objects game script (random creation, change and removal of signs, goals, story pages and
# league tables) with both builds; the script output and the savegames must be identical.
#
# Usage: gs_objects.sh <reference-openttd> <openrttd-openttd> [workdir]
set -u
REF=$(realpath "$1"); NEW=$(realpath "$2"); WORK=$(realpath -m "${3:-$(mktemp -d)}")
HERE=$(dirname "$(realpath "$0")")
SAVTOOL=${SAVTOOL:-$HERE/../target/release/savtool}
for b in ref new; do
	bin=$REF; [ $b = new ] && bin=$NEW
	d="$WORK/$b"; rm -rf "$d"; mkdir -p "$d/game"
	cp -r "$HERE/gs_objects" "$d/game/objtest"
	printf '[misc]\nsavegame_format = none\n[gui]\nautosave_on_exit = true\nautosave = off\n[game_scripts]\nobjtest =\n' > "$d/openttd.cfg"
	(cd "$d" && "$bin" -x -c openttd.cfg -g -G 31 -v null:ticks=3000 -s null -m null -d script=2 > run.log 2>&1)
	grep -F "] [P] " "$d/run.log" | sed 's/.*\] \[P\] //' > "$d/script.log"
done
lines=$(wc -l < "$WORK/ref/script.log")
grep -q "^.*done$" "$WORK/ref/script.log" || { echo "the script did not finish:"; tail -5 "$WORK/ref/run.log"; exit 1; }
cmp -s "$WORK/ref/script.log" "$WORK/new/script.log" || { echo "script output differs"; diff "$WORK/ref/script.log" "$WORK/new/script.log" | head; exit 1; }
"$SAVTOOL" diff "$WORK/ref/save/autosave/exit.sav" "$WORK/new/save/autosave/exit.sav" --ignore DATE.id,GLOG.action.revision || exit 1
echo "identical ($lines script lines, final $(tail -2 "$WORK/ref/script.log" | head -1))"
