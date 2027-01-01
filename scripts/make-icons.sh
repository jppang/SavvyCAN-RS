#!/usr/bin/env bash
# Regenerate every raster/package icon from assets/icons/icon.svg.
#
# Requirements:
#   rsvg-convert  (librsvg)      -> PNGs at all sizes
#   magick        (ImageMagick 7) -> multi-resolution Windows icon.ico
#   iconutil      (macOS)        -> icon.icns (skipped on non-macOS hosts)
set -euo pipefail
cd "$(dirname "$0")/.."

SVG="assets/icons/icon.svg"
OUT="assets/icons"
PNG="$OUT/png"
mkdir -p "$PNG"

sizes=(16 24 32 48 64 128 256 512 1024)
for s in "${sizes[@]}"; do
  rsvg-convert -w "$s" -h "$s" "$SVG" -o "$PNG/icon_${s}x${s}.png"
  echo "  png/icon_${s}x${s}.png"
done

# --- Windows multi-resolution .ico (16..256, PNG-compressed entries) --------
if command -v magick >/dev/null 2>&1; then
  magick \
    "$PNG/icon_16x16.png" "$PNG/icon_24x24.png" "$PNG/icon_32x32.png" \
    "$PNG/icon_48x48.png" "$PNG/icon_64x64.png" "$PNG/icon_128x128.png" \
    "$PNG/icon_256x256.png" \
    "$OUT/icon.ico"
  echo "  icon.ico"
else
  echo "warning: ImageMagick (magick) not found; skipped icon.ico" >&2
fi

# --- macOS .icns -------------------------------------------------------------
if command -v iconutil >/dev/null 2>&1; then
  TMP="$(mktemp -d)"
  ICONSET="$TMP/icon.iconset"
  mkdir -p "$ICONSET"
  cp "$PNG/icon_16x16.png"   "$ICONSET/icon_16x16.png"
  cp "$PNG/icon_32x32.png"   "$ICONSET/icon_16x16@2x.png"
  cp "$PNG/icon_32x32.png"   "$ICONSET/icon_32x32.png"
  cp "$PNG/icon_64x64.png"   "$ICONSET/icon_32x32@2x.png"
  cp "$PNG/icon_128x128.png" "$ICONSET/icon_128x128.png"
  cp "$PNG/icon_256x256.png" "$ICONSET/icon_128x128@2x.png"
  cp "$PNG/icon_256x256.png" "$ICONSET/icon_256x256.png"
  cp "$PNG/icon_512x512.png" "$ICONSET/icon_256x256@2x.png"
  cp "$PNG/icon_512x512.png" "$ICONSET/icon_512x512.png"
  cp "$PNG/icon_1024x1024.png" "$ICONSET/icon_512x512@2x.png"
  iconutil --convert icns "$ICONSET" --output "$OUT/icon.icns"
  rm -rf "$TMP"
  echo "  icon.icns"
else
  echo "warning: iconutil not found (not macOS); skipped icon.icns" >&2
fi

echo "Icons regenerated in $OUT"
