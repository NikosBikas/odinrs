#!/bin/bash
# Build OdinRS.app for this Mac. With --install, also copy it to /Applications.
# With --universal, build for Apple silicon and Intel, as the downloads are.
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
bin=target/release
if [ "${1:-}" = --universal ]; then
  bin=target/universal
  mkdir -p $bin
  for arch in aarch64 x86_64; do
    cargo build --release --locked --features gui --target $arch-apple-darwin
  done
  for name in odinrs odinrs-gui; do
    lipo -create -output $bin/$name target/{aarch64,x86_64}-apple-darwin/release/$name
  done
  codesign --force --sign - $bin/odinrs
else
  cargo build --release --locked --features gui
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=target/OdinRS.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp $bin/odinrs-gui "$app/Contents/MacOS/OdinRS"
cp assets/icon/OdinRS.icns "$app/Contents/Resources/"
cp LICENSE NOTICE assets/fonts/OFL.txt "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>OdinRS</string>
  <key>CFBundleDisplayName</key><string>OdinRS</string>
  <key>CFBundleIdentifier</key><string>io.github.nikosbikas.odinrs</string>
  <key>CFBundleExecutable</key><string>OdinRS</string>
  <key>CFBundleIconFile</key><string>OdinRS</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
# Signed for this Mac only; sharing it needs a Developer ID and notarization.
codesign --force --sign - "$app"
echo "Built $app"
if [ "${1:-}" = --install ]; then
  rm -rf /Applications/OdinRS.app
  cp -R "$app" /Applications/
  echo "Installed /Applications/OdinRS.app"
fi
