#!/usr/bin/env bash
# build-msi.sh <byron-studio.exe> <byron.exe> <output.msi>
#
# Builds Byron's per-user Windows installer from two release binaries with
# WiX v5 (`dotnet tool install --global wix --version 5.0.2`). The MSI's
# version is the desktop app's Cargo version without any pre-release suffix,
# because Windows Installer versions are numbers only.
set -euo pipefail
studio_exe=$1
cli_exe=$2
output=$3
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/app/Cargo.toml" | head -1)
version=${version%%-*}
version=${MSI_VERSION:-$version}
win() { if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi; }
mkdir -p "$(dirname "$output")"
wix build "$(win "$root/installer/byron.wxs")" \
  -arch x64 \
  -d "Version=$version" \
  -d "StudioExe=$(win "$studio_exe")" \
  -d "CliExe=$(win "$cli_exe")" \
  -d "ReadmeFile=$(win "$root/README.md")" \
  -d "IconFile=$(win "$root/installer/byron.ico")" \
  -o "$(win "$output")"
echo "built $output (version $version)"
