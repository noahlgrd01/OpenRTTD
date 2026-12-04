#!/bin/sh
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Play games with the test AI (bus lines with a feeder transferring cargo, special unload and full load orders,
# an air route, freight train lines and a ship line) in both builds; the AI log and the savegames
# must be identical. This exercises companies, stations, vehicles, orders, pathfinding and cargo.
#
# Usage: ai_game.sh <reference-openttd> <openrttd-openttd> [ticks] [workdir] [seed...]
# Environment: CFG_EXTRA (extra openttd.cfg lines, e.g. "[linkgraph]\ndistribution_pax = 2" for cargodist),
# TEST_GRF=1 (play with the test NewGRF of test_grf/make_grf.py).
set -u
REF=$(realpath "$1"); NEW=$(realpath "$2"); TICKS=${3:-30000}; WORK=$(realpath -m "${4:-$(mktemp -d)}")
shift $(( $# >= 4 ? 4 : $# ))
SEEDS=${*:-"1 42"}
HERE=$(dirname "$(realpath "$0")")
SAVTOOL=${SAVTOOL:-$HERE/../target/release/savtool}
# round_trip_time is not initialised by OpenTTD for some vehicles (it reads leftover memory): see RUST_PORT.md.
IGNORE=DATE.id,GLOG.action.revision
for v in train roadveh ship aircraft effect disaster; do IGNORE="$IGNORE,VEHS.$v.common.round_trip_time"; done
status=0
for seed in $SEEDS; do
	for b in ref new; do
		bin=$REF; [ $b = new ] && bin=$NEW
		d="$WORK/$seed-$b"; rm -rf "$d"; mkdir -p "$d/ai"
		cp -r "$HERE/test_ai" "$d/ai/testai"
		printf '[misc]\nsavegame_format = none\n[gui]\nautosave_on_exit = true\nautosave = off\n[difficulty]\nmax_no_competitors = 2\ncompetitors_interval = 1\n[ai_players]\ntestai =\ntestai =\n' > "$d/openttd.cfg"
		if [ -n "${TEST_GRF:-}" ]; then
			mkdir -p "$d/newgrf"; python3 "$HERE/test_grf/make_grf.py" "$d/newgrf/rttd_test.grf"
			printf '[newgrf]\nrttd_test.grf = \n' >> "$d/openttd.cfg"
		fi
		if [ -n "${CFG_EXTRA:-}" ]; then
			printf "$CFG_EXTRA\n" >> "$d/openttd.cfg"
			# OpenTTD only reads the first group of a name: merge repeated sections into the first one.
			awk '/^\[/ { sec = $0; if (!(sec in seen)) { seen[sec] = 1; order[++n] = sec } next }
				{ body[sec] = body[sec] $0 "\n" }
				END { for (i = 1; i <= n; i++) printf "%s\n%s", order[i], body[order[i]] }' "$d/openttd.cfg" > "$d/openttd.cfg.merged"
			mv "$d/openttd.cfg.merged" "$d/openttd.cfg"
		fi
		(cd "$d" && "$bin" -x -c openttd.cfg -g -G "$seed" -v null:ticks="$TICKS" -s null -m null -d script=4 > run.log 2>&1)
		grep -F "] [I] " "$d/run.log" | sed 's/.*\] \[I\] //' > "$d/ai.log"
	done
	r="$WORK/$seed-ref"; n="$WORK/$seed-new"
	if ! cmp -s "$r/ai.log" "$n/ai.log"; then
		echo "seed $seed: AI log differs"; diff "$r/ai.log" "$n/ai.log" | head -5; status=1; continue
	fi
	if "$SAVTOOL" diff "$r/save/autosave/exit.sav" "$n/save/autosave/exit.sav" --ignore "$IGNORE" > "$WORK/$seed.diff" 2>&1; then
		echo "seed $seed, $TICKS ticks: identical ($(grep -c vehicle "$r/ai.log") vehicles bought, $(tail -1 "$r/ai.log"))"
	else
		echo "seed $seed: savegames differ"; head -5 "$WORK/$seed.diff"; status=1
	fi
done
exit $status
