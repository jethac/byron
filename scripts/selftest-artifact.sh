#!/usr/bin/env bash
# selftest-artifact.sh <folder> <out-dir> [--selftest | --workflow]
#
# Runs every user journey of the self-test (`byron-studio --selftest`, the
# default), or the #92 author workflow (`--workflow`), from a release
# artifact: an unpacked archive or an installed folder holding byron-studio
# and byron. The self-test compares the palette with `byron do`, so it uses
# the `byron` next to the app. On Linux without a display it runs on a
# virtual one with the software renderer.
#
# Both keep their projects, journal, settings and keys in <out-dir>; nothing
# of the author's is read or written.
set -euo pipefail
folder=$1
out=$2
mode=${3:---selftest}
case "$mode" in --selftest|--workflow) ;; *) echo "::error::unknown mode $mode"; exit 2 ;; esac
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
    xvfb-run -a -s "-screen 0 1400x900x24" "$studio" "$mode" "$out" || status=$?
else
  "$studio" "$mode" "$(win "$out")" || status=$?
fi
echo "----- report -----"
cat "$out/report.txt" || true
if [ -f "$out/evidence.txt" ]; then
  echo "----- evidence -----"
  cat "$out/evidence.txt"
fi
exit $status
