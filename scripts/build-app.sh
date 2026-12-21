#!/bin/sh
# Builds target/Paradise.app (menu bar only, no Dock icon).
#
#   scripts/build-app.sh               this Mac's architecture
#   scripts/build-app.sh --universal   arm64 + x86_64 (needs rustup and both targets)
#
# Signs with $SIGN_IDENTITY (e.g. "Developer ID Application: Name (TEAMID)") and the hardened
# runtime when set, ad-hoc otherwise.
set -eu
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
export MACOSX_DEPLOYMENT_TARGET=12.0
APP=target/Paradise.app

if [ "${1:-}" = "--universal" ]; then
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    if ! rustc --print target-libdir --target "$t" >/dev/null 2>&1 \
       || [ ! -d "$(rustc --print target-libdir --target "$t")" ]; then
      echo "Missing Rust target $t: run 'rustup target add $t'." >&2
      exit 1
    fi
  done
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release --locked --target "$t"
  done
  BIN=target/paradise-universal
  lipo -create -output "$BIN" \
    target/aarch64-apple-darwin/release/paradise target/x86_64-apple-darwin/release/paradise
else
  cargo build --release --locked
  BIN=target/release/paradise
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
sed "s/__VERSION__/$VERSION/g" Info.plist > "$APP/Contents/Info.plist"
cp "$BIN" "$APP/Contents/MacOS/paradise"
cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

if [ -n "${SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - "$APP"
fi
codesign --verify --strict "$APP"
echo "Built $APP ($VERSION)"
