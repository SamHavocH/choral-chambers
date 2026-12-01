#!/usr/bin/env bash
# Regenerates the app's raster icons from packaging/icon.svg:
#   packaging/choral-chambers.ico                    Windows exe icon (16–256 px, bitmaps)
#   crates/choral-chambers/assets/icon-256.png       window icon at runtime (Linux)
# Needs rsvg-convert (librsvg) and Python with Pillow. Run after editing icon.svg; the
# outputs are committed so ordinary builds need neither tool.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

sizes=(16 24 32 48 64 128 256)
for s in "${sizes[@]}"; do
  rsvg-convert -w "$s" -h "$s" packaging/icon.svg -o "$tmp/$s.png"
done
cp "$tmp/256.png" crates/choral-chambers/assets/icon-256.png

# Each size from its own render (sharper than downscaling one image). Bitmap entries:
# Rune loads the exe's icon resource with LoadImageW, which wants bitmaps up to 128 px.
python3 -I - "$tmp" "${sizes[@]}" <<'EOF'
import sys
from PIL import Image
tmp, sizes = sys.argv[1], [int(s) for s in sys.argv[2:]]
images = [Image.open(f"{tmp}/{s}.png").convert("RGBA") for s in sizes]
images[-1].save(
    "packaging/choral-chambers.ico",
    format="ICO",
    sizes=[(s, s) for s in sizes],
    append_images=images[:-1],
    bitmap_format="bmp",
)
EOF
ls -la packaging/choral-chambers.ico crates/choral-chambers/assets/icon-256.png
