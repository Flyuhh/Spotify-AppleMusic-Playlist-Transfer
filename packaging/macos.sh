#!/usr/bin/env bash
# Builds dist/PlaylistTransfer.dmg for Apple Silicon and Intel. Run on a Mac.
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release --locked --target "$target"
done

stage=dist/dmg
app="$stage/Playlist Transfer.app"
rm -rf "$stage" dist/icon.iconset dist/PlaylistTransfer.dmg
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" dist/icon.iconset

lipo -create -output "$app/Contents/MacOS/playlist-transfer" \
  target/aarch64-apple-darwin/release/playlist-transfer \
  target/x86_64-apple-darwin/release/playlist-transfer

for size in 16 32 128 256 512; do
  sips -z $size $size assets/icon.png --out "dist/icon.iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z $double $double assets/icon.png --out "dist/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns dist/icon.iconset -o "$app/Contents/Resources/icon.icns"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sed "s/VERSION/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"

# Apple Silicon refuses unsigned programs, so sign it without an identity.
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$stage/Applications"
hdiutil create -volname "Playlist Transfer" -srcfolder "$stage" -ov -format UDZO dist/PlaylistTransfer.dmg
