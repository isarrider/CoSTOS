#!/bin/sh
# Exports the schematics of every HAT bundle below the current directory
# as SVG (one file per sheet) and one PDF, into OUT (default
# schematics-out/<board>/). Gemini's bundles are KiCad 9 files
# (version 20250114), so this needs KiCad 9's kicad-cli; the CI job "HAT
# schematics" installs it from the KiCad PPA. The images in
# docs/img/revb/ come from its artifact (HAT-1wire, "Schematics").
set -eu
OUT=${1:-schematics-out}
mkdir -p "$OUT"
found=0
for pro in $(find . -path ./target -prune -o -name '*.kicad_pro' -print | sort); do
    dir=$(dirname "$pro")
    name=$(basename "$pro" .kicad_pro)
    root="$dir/$name.kicad_sch"
    [ -f "$root" ] || continue
    found=1
    mkdir -p "$OUT/$name"
    echo "== $name ($root)"
    kicad-cli sch export svg --exclude-drawing-sheet -o "$OUT/$name/" "$root"
    kicad-cli sch export pdf -o "$OUT/$name/$name.pdf" "$root"
    # KiCad names the sheet files after the sheet titles, which may hold
    # characters an artifact or a link can't (":", "—", spaces): rename
    # them to <board>-<NN>.svg by the sheet number, the root to -00.
    for f in "$OUT/$name"/*.svg; do
        base=$(basename "$f")
        num=$(printf '%s' "$base" | sed -n "s/^$name-\([0-9][0-9]\)\..*/\1/p")
        [ "$base" = "$name.svg" ] && num=00
        [ -n "$num" ] && mv "$f" "$OUT/$name/$name-$num.svg"
    done
done
[ "$found" = 1 ] || { echo "no KiCad project found" >&2; exit 2; }
ls -R "$OUT"
