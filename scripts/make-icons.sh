#!/usr/bin/env bash
# Regenerates the app icons in crates/aktis-app/assets/icon/ from the 1024×1024 master
# `aktis.png` (macOS icon grid: 824 px rounded tile, transparent margin). Run it after the
# master changes and commit the outputs; builds and CI only read the committed files.
#
#   scripts/make-icons.sh
#
# Needs macOS (sips, iconutil) and Python 3 with Pillow (`pip install pillow`).
#
# Outputs:
#   aktis.icns          macOS bundle icon (Apple grid, 16–1024 px)
#   aktis.ico           Windows icon (tile cropped to a 4% margin, 16–256 px)
#   aktis-256.png       runtime window/Dock icon on macOS (Apple grid)
#   aktis-tile-256.png  runtime window/taskbar icon on Windows and Linux (cropped tile)
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$root/crates/aktis-app/assets/icon"
master="$dir/aktis.png"
[[ -f "$master" ]] || { echo "missing $master" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# macOS: an .iconset with the sizes iconutil expects, then one .icns.
set_dir="$work/aktis.iconset"
mkdir -p "$set_dir"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$master" --out "$set_dir/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$master" --out "$set_dir/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$dir/aktis.icns"

# Windows/Linux and the runtime PNGs: Pillow (sips can't write .ico).
python3 -I - "$master" "$dir" <<'PY'
import sys
from PIL import Image

master, out = sys.argv[1], sys.argv[2]
im = Image.open(master).convert("RGBA")
im.resize((256, 256), Image.LANCZOS).save(f"{out}/aktis-256.png", optimize=True)

# Windows icons don't use Apple's margin: crop to the opaque tile plus a 4% margin.
left, top, right, bottom = im.getchannel("A").getbbox()
side = max(right - left, bottom - top)
pad = round(side * 0.04 / 0.92)
cx, cy = (left + right) // 2, (top + bottom) // 2
half = side // 2 + pad
tile = im.crop((cx - half, cy - half, cx + half, cy + half))
tile.resize((256, 256), Image.LANCZOS).save(f"{out}/aktis-tile-256.png", optimize=True)
sizes = [(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)]
tile.save(f"{out}/aktis.ico", sizes=sizes)
PY

ls -l "$dir"
