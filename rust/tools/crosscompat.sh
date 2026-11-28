#!/bin/sh
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Savegame compatibility check between two builds, for every compression format (none, zlib, lzma, lzo).
# The writer saves a new game in each format; both binaries load it, run 1 tick and re-save it uncompressed;
# the two re-saves must be identical.
#
# Usage: crosscompat.sh <writer-openttd> <reader-openttd> <workdir>
# Environment: SAVTOOL (default: rust/target/release/savtool).
set -u
W=$(realpath "$1"); R=$(realpath "$2"); OUT=$(realpath -m "$3"); SAVTOOL=${SAVTOOL:-$(dirname "$(realpath "$0")")/../target/release/savtool}
cfg() { mkdir -p "$1"; printf '[misc]\nsavegame_format = %s\n\n[gui]\nautosave_on_exit = true\nautosave = off\n' "$2" > "$1/openttd.cfg"; }
for fmt in none zlib lzma lzo; do
  rm -rf "$OUT/$fmt"; cfg "$OUT/$fmt/w" "$fmt"; cfg "$OUT/$fmt/r" none; cfg "$OUT/$fmt/s" none
  (cd "$OUT/$fmt/w" && "$W" -x -c openttd.cfg -g -G 4242 -v null:ticks=500 -s null -m null >run.log 2>&1)
  src="$OUT/$fmt/w/save/autosave/exit.sav"
  head -c 4 "$src"; printf ' %8d bytes ' "$(stat -c %s "$src")"
  (cd "$OUT/$fmt/r" && "$R" -x -c openttd.cfg -g "$src" -v null:ticks=1 -s null -m null >run.log 2>&1)
  (cd "$OUT/$fmt/s" && "$W" -x -c openttd.cfg -g "$src" -v null:ticks=1 -s null -m null >run.log 2>&1)
  if [ -f "$OUT/$fmt/r/save/autosave/exit.sav" ]; then
    "$SAVTOOL" diff "$OUT/$fmt/s/save/autosave/exit.sav" "$OUT/$fmt/r/save/autosave/exit.sav" --ignore DATE.id,GLOG > "$OUT/$fmt/diff.txt" 2>&1 && echo "$fmt: loaded, identical after re-save" || { echo "$fmt: loaded, differences:"; head -5 "$OUT/$fmt/diff.txt"; }
  else
    echo "$fmt: LOAD FAILED"; tail -5 "$OUT/$fmt/r/run.log"
  fi
done
