#!/usr/bin/env bash
# Prints the Info.plist of `Aktis.app` for <version> (used by scripts/package-macos.sh).
# Besides the bundle keys it exports the `.aktis` project type as a document package, so
# Finder shows a project folder as one file with a document icon the system draws from the
# app icon (ADR 0047). Check the output with `plutil -lint`.
#
#   scripts/macos-info-plist.sh <version> > Info.plist
set -euo pipefail

version="${1:?usage: macos-info-plist.sh <version>}"
# CFBundleVersion must be numbers and dots: drop a pre-release suffix such as `-beta.1`.
short="${version%%-*}"
cat <<EOF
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
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>io.github.tribinary.aktis.project</string>
      <key>UTTypeDescription</key><string>Aktis Project</string>
      <key>UTTypeConformsTo</key>
      <array>
        <string>com.apple.package</string>
        <string>public.composite-content</string>
      </array>
      <key>UTTypeTagSpecification</key>
      <dict>
        <key>public.filename-extension</key>
        <array><string>aktis</string></array>
      </dict>
    </dict>
  </array>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Aktis Project</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Owner</string>
      <key>LSItemContentTypes</key>
      <array><string>io.github.tribinary.aktis.project</string></array>
      <key>LSTypeIsPackage</key><true/>
      <key>CFBundleTypeIconSystemGenerated</key><integer>1</integer>
    </dict>
  </array>
</dict>
</plist>
EOF
