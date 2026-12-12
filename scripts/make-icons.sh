#!/usr/bin/env bash
# Regenerate the FinalClues app icons from the shared brand logo.
#
# The logo (contracts/brand/logo.svg, a single path drawn with currentColor) is
# composed in the brand primary #644a40, centred on a transparent square canvas
# with ~12% padding, then rasterised to the sizes referenced by
# crates/foxai-app/tauri.conf.json.
#
# Rasterisers are detected in order: rsvg-convert, sips (macOS), qlmanage
# (macOS), Inkscape, ImageMagick, then python3 + cairosvg. If none is available
# the script writes the SVG source and exits non-zero telling you to install
# one and re-run it. The tray/menu-bar icon reuses 32x32.png (Tauri renders it
# as a template image on macOS, so its colour is ignored).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ICON_DIR="$ROOT_DIR/crates/foxai-app/icons"
SVG_SRC="$ICON_DIR/icon.svg"
CANVAS=512

log() { printf '%s\n' "$*" >&2; }

mkdir -p "$ICON_DIR"

# 1. Compose the SVG source: the logo path in the brand primary, scaled to fit
#    a square canvas with 12% padding on every side (floored for stable bytes).
if [ ! -f "$SVG_SRC" ]; then
  log "Writing $SVG_SRC"
  cat > "$SVG_SRC" <<'SVG'
<svg width="512" height="512" viewBox="0 0 512 512" fill="none" xmlns="http://www.w3.org/2000/svg">
  <g transform="translate(61.44 89.2343) scale(6.948571)">
    <path d="M56 11.8L46.4 0H21.8L31.4 11.8L21.8 23.6L12.2 11.8L21.8 0H9.59999L0 11.8L9.59999 23.6L0 35.4L9.59999 47.2H34.3L24.6 35.4L34.3 23.6L43.9 35.4L34.3 47.2H46.4L56 35.4L46.4 23.6L56 11.8Z" fill="#644a40"/>
  </g>
</svg>
SVG
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT
BASE="$TMP_DIR/base.png"

# 2. Rasterise the SVG to a PNG at the full canvas size.
rasterise() {
  local svg="$1" out="$2"

  if command -v rsvg-convert >/dev/null 2>&1; then
    if rsvg-convert -w "$CANVAS" -h "$CANVAS" "$svg" -o "$out"; then return 0; fi
  fi

  if command -v sips >/dev/null 2>&1; then
    if sips -s format png "$svg" --out "$out" >/dev/null 2>&1; then return 0; fi
  fi

  if command -v qlmanage >/dev/null 2>&1; then
    if qlmanage -t -s "$CANVAS" -o "$TMP_DIR" "$svg" >/dev/null 2>&1; then
      local produced
      produced="$TMP_DIR/$(basename "$svg").png"
      if [ -f "$produced" ] && mv "$produced" "$out"; then return 0; fi
    fi
  fi

  if command -v inkscape >/dev/null 2>&1; then
    if inkscape "$svg" --export-type=png --export-filename="$out" \
        -w "$CANVAS" -h "$CANVAS" >/dev/null 2>&1; then return 0; fi
  fi

  if command -v magick >/dev/null 2>&1; then
    if magick -background none "$svg" -resize "${CANVAS}x${CANVAS}" "$out"; then return 0; fi
  fi

  if command -v convert >/dev/null 2>&1; then
    if convert -background none "$svg" -resize "${CANVAS}x${CANVAS}" "$out"; then return 0; fi
  fi

  if command -v python3 >/dev/null 2>&1 && python3 -c 'import cairosvg' >/dev/null 2>&1; then
    if python3 - "$svg" "$out" "$CANVAS" <<'PY'; then return 0; fi
import sys
import cairosvg
cairosvg.svg2png(url=sys.argv[1], write_to=sys.argv[2],
                 output_width=int(sys.argv[3]), output_height=int(sys.argv[3]))
PY
  fi

  return 1
}

# 3. Resize the base PNG to one of the bundle sizes.
resize() {
  local src="$1" size="$2" out="$3"
  if command -v sips >/dev/null 2>&1; then
    sips -z "$size" "$size" "$src" --out "$out" >/dev/null 2>&1
  elif command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert -w "$size" -h "$size" "$SVG_SRC" -o "$out"
  elif command -v magick >/dev/null 2>&1; then
    magick "$src" -resize "${size}x${size}" "$out"
  else
    cp "$src" "$out"
  fi
}

if ! rasterise "$SVG_SRC" "$BASE"; then
  log "No SVG rasteriser found (checked rsvg-convert, sips, qlmanage, inkscape, magick, convert, cairosvg)."
  log "The SVG source is at $SVG_SRC; install a rasteriser and re-run $0."
  exit 1
fi

resize "$BASE" 32  "$ICON_DIR/32x32.png"
resize "$BASE" 128 "$ICON_DIR/128x128.png"
resize "$BASE" 256 "$ICON_DIR/128x128@2x.png"
resize "$BASE" 512 "$ICON_DIR/icon.png"

log "Wrote icons to $ICON_DIR"
