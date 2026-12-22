#!/usr/bin/env bash
# Writes the update manifest, aktis-update.json, for a release (ADR 0057) to stdout.
#
#   scripts/update-manifest.sh <version> <notes.md> <release dir> [<page URL>]
#
# <release dir> holds the packages (aktis-<version>-…); each one found is listed with its
# size and SHA-256 under the kind the app asks for. The release workflow signs the output
# with minisign. Format: docs/subsystems/updates.md → "Manifest". Needs jq.
set -euo pipefail

if [ $# -lt 3 ]; then
  echo "usage: $0 <version> <notes.md> <release dir> [<page URL>]" >&2
  exit 2
fi
version=$1 notes=$2 dir=$3 page=${4:-}

sha256() {
  if command -v sha256sum > /dev/null; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

assets='{}'
for pair in \
  "macos-arm64:aktis-$version-macos-arm64.dmg" \
  "macos-x64:aktis-$version-macos-x64.dmg" \
  "windows-x64-setup:aktis-$version-windows-x64-setup.exe" \
  "windows-x64-portable:aktis-$version-windows-x64.zip"; do
  kind=${pair%%:*} file=${pair#*:}
  if [ ! -f "$dir/$file" ]; then
    echo "warning: $dir/$file is missing; the manifest has no $kind package" >&2
    continue
  fi
  size=$(wc -c < "$dir/$file" | tr -d ' ')
  assets=$(jq --arg k "$kind" --arg f "$file" --argjson s "$size" --arg h "$(sha256 "$dir/$file")" \
    '. + {($k): {file: $f, size: $s, sha256: $h}}' <<< "$assets")
done

jq -n --arg v "$version" --arg d "$(date -u +%F)" --rawfile n "$notes" --arg p "$page" \
  --argjson a "$assets" \
  '{schema: 1, version: $v, date: $d, notes: $n, page: $p, assets: $a}'
