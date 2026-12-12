#!/usr/bin/env bash
# Builds the small LGPL ffmpeg that Aktis ships for video export (ADR 0024): the pinned
# FFmpeg source release, checked by SHA-256, configured with only what Aktis's encode needs
# and the operating system's own video encoders (VideoToolbox on macOS, Media Foundation on
# Windows). No GPL or non-free parts (no x264/x265). Used by the release workflow and by
# developers (docs/dev/getting-started.md → "Video export").
#
#   scripts/build-ffmpeg.sh [platform] [dest]
#   scripts/build-ffmpeg.sh source [dest]    # only download and check the source archive
#
# platform: arm64.macos | x86_64.macos | x64.windows (default: this machine). x86_64.macos
#           cross-compiles on an Apple Silicon Mac. x64.windows runs in an MSYS2 MINGW64
#           shell (gcc, make, nasm, zlib, pkgconf).
# dest:     folder for the source archive and the result (default: .ffmpeg, git-ignored)
#
# Prints the result folder, which holds `ffmpeg` (`ffmpeg.exe`) and `licenses/ffmpeg/`
# (the LGPL text, FFmpeg's LICENSE.md and SOURCE.txt: the source URL, digest and configure
# line). An existing result is reused.
set -euo pipefail

VERSION=9.1
# SHA-256 of https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz (recorded 2026-12-03).
SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433

platform="${1:-}"
dest="${2:-.ffmpeg}"
mkdir -p "$dest"
dest="$(cd "$dest" && pwd)"
archive="$dest/ffmpeg-$VERSION.tar.xz"
url="https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz"

fetch_source() {
  if [ ! -f "$archive" ]; then
    echo "build-ffmpeg: downloading $url" >&2
    curl -fsSL --retry 3 -o "$archive.part" "$url"
    mv "$archive.part" "$archive"
  fi
  if command -v sha256sum > /dev/null; then
    actual=$(sha256sum "$archive" | cut -d' ' -f1)
  else
    actual=$(shasum -a 256 "$archive" | cut -d' ' -f1)
  fi
  if [ "$actual" != "$SHA256" ]; then
    echo "build-ffmpeg: SHA-256 mismatch for $archive: $actual, want $SHA256" >&2
    rm -f "$archive"
    exit 1
  fi
}

if [ "$platform" = source ]; then
  fetch_source
  echo "$archive"
  exit 0
fi
if [ -z "$platform" ]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) platform=arm64.macos ;;
    Darwin-x86_64) platform=x86_64.macos ;;
    MINGW64*-x86_64 | MSYS*-x86_64) platform=x64.windows ;;
    *) echo "build-ffmpeg: no recipe for $(uname -s) $(uname -m); pass a platform" >&2; exit 2 ;;
  esac
fi

out="$dest/ffmpeg-$VERSION.$platform"
exe=ffmpeg
[ "$platform" = x64.windows ] && exe=ffmpeg.exe
if [ -x "$out/$exe" ]; then
  echo "$out"
  exit 0
fi

# Common: LGPL (no --enable-gpl / --enable-nonfree), nothing detected implicitly, and only
# the parts `crates/aktis-app/src/ffmpeg.rs` uses: PNG frames in, MP4/MOV out, BT.709 scale.
common=(
  --disable-autodetect --disable-everything
  --disable-doc --disable-debug --disable-network --disable-ffplay --disable-ffprobe
  --disable-avdevice --enable-ffmpeg --enable-zlib
  --enable-protocol=file,pipe
  --enable-demuxer=image2 --enable-parser=png --enable-decoder=png
  --enable-muxer=mp4,mov
  --enable-filter=scale,format,null
  --enable-encoder=prores_ks
  # Reading the result back (Aktis's encode test decodes every video it makes).
  --enable-demuxer=mov --enable-decoder=h264,hevc,prores --enable-muxer=framemd5 --enable-encoder=rawvideo
)
case "$platform" in
  arm64.macos | x86_64.macos)
    arch=arm64
    [ "$platform" = x86_64.macos ] && arch=x86_64
    flags="-arch $arch -mmacosx-version-min=11.0"
    extra=(
      --enable-videotoolbox
      --enable-encoder=h264_videotoolbox,hevc_videotoolbox
      --cc="clang $flags" --extra-ldflags="$flags"
    )
    if [ "$arch" != "$(uname -m)" ]; then
      extra+=(--enable-cross-compile --arch="$arch" --target-os=darwin)
    fi
    # x86 SIMD needs nasm; without it the C fallbacks are used (the encode is in hardware).
    if [ "$arch" = x86_64 ] && ! command -v nasm > /dev/null; then
      extra+=(--disable-x86asm)
    fi
    ;;
  x64.windows)
    # Static: the .exe needs nothing but Windows' own DLLs.
    extra=(
      --enable-mediafoundation --enable-encoder=h264_mf,hevc_mf
      --pkg-config-flags=--static --extra-ldflags=-static
    )
    ;;
  *) echo "build-ffmpeg: unknown platform '$platform' (arm64.macos, x86_64.macos, x64.windows)" >&2; exit 2 ;;
esac

fetch_source

work="$dest/build-$platform"
rm -rf "$work"
mkdir -p "$work"
tar -xJf "$archive" -C "$work"
src="$work/ffmpeg-$VERSION"
jobs=$(getconf _NPROCESSORS_ONLN 2> /dev/null || echo 4)
(
  cd "$src"
  echo "build-ffmpeg: configuring for $platform" >&2
  ./configure "${common[@]}" "${extra[@]}" >&2
  # The program's make target carries the .exe suffix on Windows (FFmpeg's EXESUF).
  make -j"$jobs" "$exe" >&2
)

tmp="$out.part"
rm -rf "$tmp"
mkdir -p "$tmp/licenses/ffmpeg"
# `make ffmpeg(.exe)` leaves the stripped binary as ffmpeg(.exe), the unstripped one as
# ffmpeg_g(.exe).
cp "$src/$exe" "$tmp/"
cp "$src/COPYING.LGPLv2.1" "$src/LICENSE.md" "$tmp/licenses/ffmpeg/"
# LGPL: say where the exact source is and how this binary was built.
cat > "$tmp/licenses/ffmpeg/SOURCE.txt" <<EOF
This ffmpeg is FFmpeg $VERSION, licensed under the GNU LGPL version 2.1 or later
(COPYING.LGPLv2.1). It was built unmodified from the official source release:

  $url
  SHA-256 $SHA256

The same archive is attached to every Aktis release on GitHub
(https://github.com/TriBinary/aktis/releases). Build recipe: scripts/build-ffmpeg.sh in the
Aktis repository. Configure line:

  ./configure ${common[*]} ${extra[*]}
EOF
rm -rf "$work"
mv "$tmp" "$out"
echo "$out"
