#!/bin/sh
# Renders assets/AppIcon.icns from the sunset glyph (examples/app_icon.rs). Run after changing the glyph.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --example app_icon
SET=target/AppIcon.iconset
rm -rf "$SET"
mkdir -p "$SET"
for s in 16 32 128 256 512; do
  target/release/examples/app_icon "$s" "$SET/icon_${s}x${s}.png"
  target/release/examples/app_icon "$((s * 2))" "$SET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$SET" -o assets/AppIcon.icns
echo "Wrote assets/AppIcon.icns"
