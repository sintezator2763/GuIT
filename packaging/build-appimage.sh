#!/usr/bin/env bash
set -euo pipefail

project=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$project"

tool=${APPIMAGETOOL:-appimagetool}
arch=$(uname -m)
output="$project/dist/GuIT-$arch.AppImage"
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT

if [[ -n ${GUIT_LINKER:-} ]]; then
    cargo rustc --locked --release "$@" -- -C "linker=$GUIT_LINKER"
else
    cargo build --locked --release "$@"
fi
appdir="$stage/GuIT.AppDir"
install -Dm755 target/release/guit "$appdir/usr/bin/guit"
install -m755 packaging/AppRun "$appdir/AppRun"
install -m644 packaging/guit.desktop "$appdir/guit.desktop"
install -m644 packaging/guit.png "$appdir/guit.png"
install -Dm644 packaging/guit.png "$appdir/usr/share/icons/hicolor/256x256/apps/guit.png"
ln -s guit.png "$appdir/.DirIcon"
mkdir -p dist

runtime_args=()
if [[ -n ${APPIMAGE_RUNTIME:-} ]]; then
    runtime_args=(--runtime-file "$APPIMAGE_RUNTIME")
fi

ARCH="$arch" APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "${runtime_args[@]}" "$appdir" "$stage/GuIT.AppImage"
install -m755 "$stage/GuIT.AppImage" "$output"
printf '%s\n' "$output"
