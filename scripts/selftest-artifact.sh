#!/usr/bin/env bash
# selftest-artifact.sh <folder> <out-dir>
#
# Runs every user journey of the self-test (`byron-studio --selftest`) from
# a release artifact: an unpacked archive or an installed folder holding
# byron-studio and byron. The self-test compares the palette with `byron do`,
# so it uses the `byron` next to the app. On Linux without a display it runs
# on a virtual one with the software renderer.
#
# The self-test keeps its project, journal, settings and keys in <out-dir>;
# nothing of the author's is read or written.
set -euo pipefail
folder=$1
out=$2
ext=""
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) ext=".exe" ;; esac
studio="$folder/byron-studio$ext"
cli="$folder/byron$ext"
for binary in "$studio" "$cli"; do
  [ -x "$binary" ] || { echo "::error::$binary is missing or not executable"; exit 1; }
done
win() { if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi; }
rm -rf "$out"
mkdir -p "$out"
export BYRON_CLI
BYRON_CLI=$(win "$cli")
status=0
if [ -z "$ext" ] && [ -z "${DISPLAY:-}" ] && [ -z "${WAYLAND_DISPLAY:-}" ]; then
  SLINT_BACKEND=${SLINT_BACKEND:-winit-skia-software} \
    xvfb-run -a -s "-screen 0 1400x900x24" "$studio" --selftest "$out" || status=$?
else
  "$studio" --selftest "$(win "$out")" || status=$?
fi
echo "----- report -----"
cat "$out/report.txt" || true
exit $status
