#!/usr/bin/env bash
# Downloads the pinned official Intel Open Image Denoise (OIDN) release for one platform,
# checks its SHA-256 and extracts it. Prints the extracted folder: use it as OIDN_DIR.
# Used by CI, the release workflow and developers (docs/dev/getting-started.md, ADR 0011).
#
#   scripts/fetch-oidn.sh [platform] [dest]
#
# platform: arm64.macos | x86_64.macos | x64.windows (default: this machine)
# dest:     folder for the archive and the extracted package (default: .oidn, git-ignored)
set -euo pipefail

VERSION=2.5.1

platform="${1:-}"
if [ -z "$platform" ]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) platform=arm64.macos ;;
    Darwin-x86_64) platform=x86_64.macos ;;
    MINGW*-x86_64 | MSYS*-x86_64 | CYGWIN*-x86_64) platform=x64.windows ;;
    *) echo "fetch-oidn: no prebuilt OIDN for $(uname -s) $(uname -m); pass a platform" >&2; exit 2 ;;
  esac
fi
# SHA-256 of each archive, as published with the GitHub release v$VERSION.
case "$platform" in
  arm64.macos) sha=98e0aca8e7ab69e9f4f0191582a500fd8b0d9085d68662f18ab6469e934a6efd ext=tar.gz ;;
  x86_64.macos) sha=a4341639005a33ce0d944bd7c771ce34de1465be7eb3189b7c3b5b0064429832 ext=tar.gz ;;
  x64.windows) sha=f11f91bc072a5e3a564515724cb72ab8fcfbc445c84a84c197ff9b16cc01396f ext=zip ;;
  *) echo "fetch-oidn: unknown platform '$platform' (arm64.macos, x86_64.macos, x64.windows)" >&2; exit 2 ;;
esac

dest="${2:-.oidn}"
name="oidn-$VERSION.$platform"
dir="$dest/$name"
if [ -d "$dir/lib" ]; then
  echo "$dir"
  exit 0
fi

mkdir -p "$dest"
archive="$dest/$name.$ext"
url="https://github.com/OpenImageDenoise/oidn/releases/download/v$VERSION/$name.$ext"
if [ ! -f "$archive" ]; then
  echo "fetch-oidn: downloading $url" >&2
  curl -fsSL --retry 3 -o "$archive.part" "$url"
  mv "$archive.part" "$archive"
fi
if command -v sha256sum > /dev/null; then
  actual=$(sha256sum "$archive" | cut -d' ' -f1)
else
  actual=$(shasum -a 256 "$archive" | cut -d' ' -f1)
fi
if [ "$actual" != "$sha" ]; then
  echo "fetch-oidn: SHA-256 mismatch for $archive: $actual, want $sha" >&2
  rm -f "$archive"
  exit 1
fi

if [ "$ext" = zip ]; then
  if command -v unzip > /dev/null; then
    unzip -q -o "$archive" -d "$dest"
  else
    7z x -y -o"$dest" "$archive" > /dev/null
  fi
else
  tar -xzf "$archive" -C "$dest"
fi
[ -d "$dir/lib" ] || { echo "fetch-oidn: $dir/lib missing after extraction" >&2; exit 1; }
echo "$dir"
