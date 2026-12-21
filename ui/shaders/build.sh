#!/bin/sh
cd "$(dirname "$0")" || exit 1
qsb="${QSB:-/usr/lib/qt6/bin/qsb}"
"$qsb" -b --glsl "300 es,330" -o quad.vert.qsb quad.vert || exit 1
for f in *.frag; do
  "$qsb" -O --glsl "300 es,330" -o "$f.qsb" "$f" || exit 1
done
