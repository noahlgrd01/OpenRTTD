#!/bin/sh
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Terrain generator check: generate maps with many combinations of the world generation settings
# (climate, map size, terrain type, smoothness, variety, sea level, average height, borders, height limits)
# with both builds and compare the savegames after one tick.
#
# Usage: tgp_matrix.sh <reference-openttd> <openrttd-openttd> [workdir]
set -u
REF=$(realpath "$1"); NEW=$(realpath "$2"); WORK=$(realpath -m "${3:-$(mktemp -d)}")
HERE=$(dirname "$(realpath "$0")")
SAVTOOL=${SAVTOOL:-$HERE/../target/release/savtool}
mkdir -p "$WORK"

# name seed landscape map_x map_y terrain smoothness variety sea custom_sea average freeform borders custom_terrain height_limit
CASES="t1 11 temperate 8 8 2 1 0 1 1 0 true 16 30 0
t2 22 arctic 9 7 3 2 3 2 1 0 true 16 30 0
t3 33 tropic 7 9 4 3 5 3 1 0 true 5 30 0
t4 44 toyland 6 6 0 0 1 0 1 0 false 16 30 0
t5 55 temperate 10 8 5 1 2 4 37 1 true 16 120 0
t6 66 arctic 8 10 1 3 4 4 90 2 true 10 30 50
t7 77 tropic 6 12 2 0 0 1 1 3 true 0 30 0
t8 88 temperate 11 11 3 2 1 2 1 0 true 16 30 0
t9 99 arctic 7 7 5 1 0 0 1 0 true 15 255 0
t10 1234567 temperate 12 6 4 2 5 3 1 3 false 16 30 0
t11 4242 toyland 9 9 2 3 3 4 60 1 true 16 30 20
t12 31337 tropic 10 10 4 0 2 2 1 2 true 3 30 0"

status=0
echo "$CASES" | while read -r n seed land mx my terrain smooth variety sea csea avg ff borders cterrain hlimit; do
	for b in ref new; do
		bin=$REF; [ $b = new ] && bin=$NEW
		d="$WORK/$n-$b"; rm -rf "$d"; mkdir -p "$d"
		cat > "$d/openttd.cfg" <<CFG
[misc]
savegame_format = none
[gui]
autosave_on_exit = true
autosave = off
[game_creation]
landscape = $land
map_x = $mx
map_y = $my
tgen_smoothness = $smooth
variety = $variety
custom_sea_level = $csea
average_height = $avg
water_borders = $borders
custom_terrain_type = $cterrain
[difficulty]
terrain_type = $terrain
quantity_sea_lakes = $sea
[construction]
freeform_edges = $ff
map_height_limit = $hlimit
CFG
		(cd "$d" && "$bin" -x -c openttd.cfg -g -G "$seed" -v null:ticks=1 -s null -m null > run.log 2>&1)
	done
	if "$SAVTOOL" diff "$WORK/$n-ref/save/autosave/exit.sav" "$WORK/$n-new/save/autosave/exit.sav" --ignore DATE.id,GLOG.action.revision > "$WORK/$n.diff" 2>&1; then
		echo "$n identical"
	else
		echo "$n DIFFERENT"; head -3 "$WORK/$n.diff"; status=1
	fi
done | tee "$WORK/summary.txt"
! grep -q DIFFERENT "$WORK/summary.txt"
