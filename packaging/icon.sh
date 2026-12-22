#!/bin/bash
# Redraw every icon size from assets/icon/icon.svg (needs macOS and Chrome).
set -euo pipefail
cd "$(dirname "$0")/.."
w=$(mktemp -d); mkdir "$w/OdinRS.iconset"
echo "<style>*{margin:0}svg{display:block;width:1024px}</style>$(cat assets/icon/icon.svg)" > "$w/i.html"
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --user-data-dir="$w/profile" \
  --hide-scrollbars --default-background-color=00000000 --window-size=1024,1024 \
  --screenshot="$w/1024.png" "file://$w/i.html" >/dev/null 2>&1
for s in 16 32 128 256 512; do
  sips -z $s $s "$w/1024.png" --out "$w/OdinRS.iconset/icon_${s}x$s.png" >/dev/null
  sips -z $((s*2)) $((s*2)) "$w/1024.png" --out "$w/OdinRS.iconset/icon_${s}x$s@2x.png" >/dev/null
done
iconutil -c icns "$w/OdinRS.iconset" -o assets/icon/OdinRS.icns
sips -z 256 256 "$w/1024.png" --out assets/icon/icon-256.png >/dev/null
