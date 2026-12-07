#!/usr/bin/env bash
# Builds the macOS release disk image: an `Aktis.app` bundle with the OIDN runtime and the
# LGPL ffmpeg inside, ad-hoc signed, next to a link to /Applications (ADR 0021,
# ADR 0024); its Info.plist comes from scripts/macos-info-plist.sh (ADR 0047).
#
#   scripts/package-macos.sh <aktis-binary> <oidn-dir> <ffmpeg-dir> <version> <out.dmg>
#
# <oidn-dir>: a folder printed by scripts/fetch-oidn.sh. <ffmpeg-dir>: a folder printed by
# scripts/build-ffmpeg.sh. Needs macOS (hdiutil, codesign).
set -euo pipefail

usage="usage: package-macos.sh <aktis-binary> <oidn-dir> <ffmpeg-dir> <version> <out.dmg>"
bin="${1:?$usage}"
oidn="${2:?$usage}"
ffmpeg="${3:?$usage}"
version="${4:?$usage}"
out="${5:?$usage}"
root="$(cd "$(dirname "$0")/.." && pwd)"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
app="$stage/Aktis.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# Bundle keys and the `.aktis` document package type (ADR 0047).
"$root/scripts/macos-info-plist.sh" "$version" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# The binary's @executable_path rpath (crates/aktis-app/build.rs) finds the dylibs here.
cp "$bin" "$app/Contents/MacOS/aktis"
"$root/scripts/bundle-oidn.sh" "$oidn" "$app/Contents/MacOS"
# Contents/MacOS holds code only (codesign treats every file there as code).
mv "$app/Contents/MacOS/licenses" "$app/Contents/Resources/licenses"
# Video export: aktis finds ffmpeg next to itself (crates/aktis-app/src/ffmpeg.rs).
cp "$ffmpeg/ffmpeg" "$app/Contents/MacOS/ffmpeg"
cp -R "$ffmpeg/licenses/ffmpeg" "$app/Contents/Resources/licenses/ffmpeg"
# The bundled fonts' SIL OFL texts (ADR 0023).
mkdir -p "$app/Contents/Resources/licenses/fonts"
cp "$root"/crates/aktis-app/assets/fonts/OFL-*.txt "$app/Contents/Resources/licenses/fonts/"
cp "$root/crates/aktis-app/assets/icon/aktis.icns" "$app/Contents/Resources/Aktis.icns"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE-MIT" "$root/LICENSE-APACHE" \
  "$app/Contents/Resources/"

# Ad-hoc signature: no certificate, but Apple Silicon refuses to run unsigned code and a
# bundle with a broken signature shows as "damaged". Inner code first, then the bundle.
find "$app/Contents/MacOS" -type f -name '*.dylib' -exec codesign --force --sign - {} \;
codesign --force --sign - "$app/Contents/MacOS/ffmpeg"
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$stage/Applications"
mkdir -p "$(dirname "$out")"
rm -f "$out"
hdiutil create -volname "Aktis $version" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$out"
ls -l "$out"
