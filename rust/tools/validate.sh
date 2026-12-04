#!/bin/sh
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Full local validation of an OpenRTTD build against the unmodified OpenTTD reference build:
# C++ unit tests, regression tests, determinism, savegame compatibility in both directions, and identical
# behaviour (log output) when loading truncated or corrupted savegames.
#
# Usage: validate.sh <reference-build-dir> <openrttd-build-dir> [workdir]
set -u

REF=$(realpath "$1")
NEW=$(realpath "$2")
WORK=$(realpath -m "${3:-$(mktemp -d)}")
HERE=$(dirname "$(realpath "$0")")
SAVTOOL=${SAVTOOL:-$HERE/../target/release/savtool}
export SAVTOOL
mkdir -p "$WORK"
fail=0
step() { printf '%-28s ' "$1"; }
ok() { echo "ok"; }
ko() { echo "FAILED"; fail=1; }

step "unit tests"; "$NEW/openttd_test" > "$WORK/unit.log" 2>&1 && ok || ko
step "regression tests"; (cd "$NEW" && ctest -R regression -j4 > "$WORK/regression.log" 2>&1) && ok || ko
step "determinism"; WORKDIR="$WORK/det" "$HERE/determinism.sh" "$REF/openttd" "$NEW/openttd" 3000 1 12345 987654321 > "$WORK/det.log" 2>&1 && ok || ko
# Long games (200000 ticks, about 7 years) in every climate.
for climate in temperate arctic tropic toyland; do
	step "7 years ($climate)"; CFG_EXTRA="[game_creation]\nlandscape = $climate" WORKDIR="$WORK/det-$climate" "$HERE/determinism.sh" "$REF/openttd" "$NEW/openttd" 200000 99 > "$WORK/det-$climate.log" 2>&1 && ok || ko
done
# The original (non TerraGenesis) land generator, in the climates with special generation steps.
for climate in arctic tropic; do
	step "original generator ($climate)"; CFG_EXTRA="[game_creation]\nlandscape = $climate\nland_generator = 0" WORKDIR="$WORK/orig-$climate" "$HERE/determinism.sh" "$REF/openttd" "$NEW/openttd" 2000 3 77 > "$WORK/orig-$climate.log" 2>&1 && ok || ko
done
step "AI games (vehicles)"; "$HERE/ai_game.sh" "$REF/openttd" "$NEW/openttd" 30000 "$WORK/ai" 1 42 > "$WORK/ai.log" 2>&1 && ok || ko
step "AI games (cargodist)"; CFG_EXTRA="[linkgraph]\ndistribution_pax = 2\ndistribution_mail = 1\ndistribution_default = 2\nrecalc_interval = 4\nrecalc_time = 8" "$HERE/ai_game.sh" "$REF/openttd" "$NEW/openttd" 60000 "$WORK/ai-cd" 3 > "$WORK/ai-cd.log" 2>&1 && ok || ko
step "AI games (1995, big airports)"; CFG_EXTRA="[game_creation]\nstarting_year = 1995" "$HERE/ai_game.sh" "$REF/openttd" "$NEW/openttd" 60000 "$WORK/ai1995" 11 > "$WORK/ai1995.log" 2>&1 && ok || ko
step "AI games (airport noise, bankruptcies)"; CFG_EXTRA="[economy]\nstation_noise_level = true\n[game_creation]\nstarting_year = 1995" "$HERE/ai_game.sh" "$REF/openttd" "$NEW/openttd" 30000 "$WORK/ai-noise" 11 > "$WORK/ai-noise.log" 2>&1 && ok || ko
step "AI games (infinite money, 1995, test NewGRF)"; TEST_GRF=1 CFG_EXTRA="[difficulty]\ninfinite_money = true\n[game_creation]\nstarting_year = 1995\n[construction]\ntree_frame_burst = 60\ntree_per_64k_frames = 65536" "$HERE/ai_game.sh" "$REF/openttd" "$NEW/openttd" 30000 "$WORK/ai-money" "3 6" > "$WORK/ai-money.log" 2>&1 && ok || ko
step "script objects (GS)"; "$HERE/gs_objects.sh" "$REF/openttd" "$NEW/openttd" "$WORK/gsobj" > "$WORK/gsobj.log" 2>&1 && ok || ko
step "savegames new -> reference"; "$HERE/crosscompat.sh" "$NEW/openttd" "$REF/openttd" "$WORK/x1" > "$WORK/x1.log" 2>&1; grep -qE "FAILED|differences" "$WORK/x1.log" && ko || ok
step "savegames reference -> new"; "$HERE/crosscompat.sh" "$REF/openttd" "$NEW/openttd" "$WORK/x2" > "$WORK/x2.log" 2>&1; grep -qE "FAILED|differences" "$WORK/x2.log" && ko || ok

# Damaged savegames: both builds must fail the same way (same log, no hang).
step "damaged savegames"
src_lzma="$WORK/x2/lzma/w/save/autosave/exit.sav"
src_none="$WORK/x2/none/w/save/autosave/exit.sav"
mkdir -p "$WORK/bad"
head -c 40000 "$src_lzma" > "$WORK/bad/trunc_lzma.sav"
head -c 300000 "$src_none" > "$WORK/bad/trunc_none.sav"
cp "$src_lzma" "$WORK/bad/corrupt_lzma.sav"
printf '\377\377\377\377\377\377\377\377' | dd of="$WORK/bad/corrupt_lzma.sav" bs=1 seek=30000 conv=notrunc status=none
bad=0
for f in trunc_lzma trunc_none corrupt_lzma; do
	for b in ref new; do
		bin="$REF/openttd"; [ $b = new ] && bin="$NEW/openttd"
		d="$WORK/bad/$f-$b"; rm -rf "$d"; mkdir -p "$d"
		printf '[gui]\nautosave_on_exit = false\n' > "$d/openttd.cfg"
		(cd "$d" && timeout 60 "$bin" -x -c openttd.cfg -g "../$f.sav" -v null:ticks=5 -s null -m null -d sl=1 > run.log 2>&1) || bad=1
		cut -c23- "$d/run.log" | sed "s#$(dirname "$bin")#BIN#g; s#$f-$b#X#g" > "$d/norm.log"
	done
	cmp -s "$WORK/bad/$f-ref/norm.log" "$WORK/bad/$f-new/norm.log" || bad=1
done
[ $bad = 0 ] && ok || ko

echo "logs: $WORK"
exit $fail
