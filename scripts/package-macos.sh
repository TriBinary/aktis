#!/usr/bin/env bash
# Builds the macOS release disk image: an `Aktis.app` bundle with the OIDN runtime inside,
# ad-hoc signed, next to a link to /Applications (ADR 0021).
#
#   scripts/package-macos.sh <aktis-binary> <oidn-dir> <version> <out.dmg>
#
# <oidn-dir>: a folder printed by scripts/fetch-oidn.sh. Needs macOS (hdiutil, codesign).
set -euo pipefail

usage="usage: package-macos.sh <aktis-binary> <oidn-dir> <version> <out.dmg>"
bin="${1:?$usage}"
oidn="${2:?$usage}"
version="${3:?$usage}"
out="${4:?$usage}"
root="$(cd "$(dirname "$0")/.." && pwd)"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
app="$stage/Aktis.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# CFBundleVersion must be numbers and dots: drop a pre-release suffix such as `-beta.1`.
short="${version%%-*}"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>Aktis</string>
  <key>CFBundleExecutable</key><string>aktis</string>
  <key>CFBundleIconFile</key><string>Aktis</string>
  <key>CFBundleIdentifier</key><string>io.github.tribinary.aktis</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Aktis</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$short</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
EOF

# The binary's @executable_path rpath (crates/aktis-app/build.rs) finds the dylibs here.
cp "$bin" "$app/Contents/MacOS/aktis"
"$root/scripts/bundle-oidn.sh" "$oidn" "$app/Contents/MacOS"
# Contents/MacOS holds code only (codesign treats every file there as code).
mv "$app/Contents/MacOS/licenses" "$app/Contents/Resources/licenses"
# The bundled fonts' SIL OFL texts (ADR 0023).
mkdir -p "$app/Contents/Resources/licenses/fonts"
cp "$root"/crates/aktis-app/assets/fonts/OFL-*.txt "$app/Contents/Resources/licenses/fonts/"
cp "$root/crates/aktis-app/assets/icon/aktis.icns" "$app/Contents/Resources/Aktis.icns"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE-MIT" "$root/LICENSE-APACHE" \
  "$app/Contents/Resources/"

# Ad-hoc signature: no certificate, but Apple Silicon refuses to run unsigned code and a
# bundle with a broken signature shows as "damaged". Inner code first, then the bundle.
find "$app/Contents/MacOS" -type f -name '*.dylib' -exec codesign --force --sign - {} \;
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$stage/Applications"
mkdir -p "$(dirname "$out")"
rm -f "$out"
hdiutil create -volname "Aktis $version" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$out"
ls -l "$out"
