#!/usr/bin/env bash
# Copies the OIDN runtime that Aktis ships into a release folder: the core library, the CPU
# device (plus the Metal device on macOS), TBB, and OIDN's licence files. The CUDA, HIP and
# SYCL device libraries are left out (ADR 0011).
#
#   scripts/bundle-oidn.sh <oidn-dir> <dest>
#
# <oidn-dir>: a folder printed by scripts/fetch-oidn.sh. <dest>: the folder holding `aktis`.
set -euo pipefail

src="${1:?usage: bundle-oidn.sh <oidn-dir> <dest>}"
dest="${2:?usage: bundle-oidn.sh <oidn-dir> <dest>}"
mkdir -p "$dest/licenses/oidn"

shopt -s nullglob
if [ -d "$src/bin" ] && compgen -G "$src/bin/*.dll" > /dev/null; then
  # Windows: DLLs next to aktis.exe are found by the loader.
  files=("$src"/bin/OpenImageDenoise.dll "$src"/bin/OpenImageDenoise_core.dll \
    "$src"/bin/OpenImageDenoise_device_cpu.dll "$src"/bin/tbb*.dll)
  # Debug builds of TBB aren't needed.
  for f in "${files[@]}"; do
    case "$(basename "$f")" in *_debug.dll) continue ;; esac
    cp "$f" "$dest/"
  done
else
  # macOS: aktis has an @executable_path rpath; keep the version symlinks.
  for f in "$src"/lib/libOpenImageDenoise.*dylib "$src"/lib/libOpenImageDenoise_core.*dylib \
    "$src"/lib/libOpenImageDenoise_device_cpu.*dylib "$src"/lib/libOpenImageDenoise_device_metal.*dylib \
    "$src"/lib/libtbb.*dylib; do
    cp -a "$f" "$dest/"
  done
fi
# Apache-2.0 asks for the licence and notices to travel with the binaries.
for f in "$src"/doc/LICENSE.txt "$src"/doc/third-party-programs*.txt; do
  cp "$f" "$dest/licenses/oidn/"
done
ls -l "$dest"
