#!/bin/sh
# Builds Paradise.app (menu bar only, no Dock icon) and installs it into ~/Applications.
set -eu
cd "$(dirname "$0")/.."
cargo build --release
APP=target/Paradise.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp Info.plist "$APP/Contents/Info.plist"
cp target/release/paradise "$APP/Contents/MacOS/paradise"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
mkdir -p "$HOME/Applications"
rm -rf "$HOME/Applications/Paradise.app"
rm -rf "$HOME/Applications/rp.app" # the app's name before the rename
cp -R "$APP" "$HOME/Applications/Paradise.app"
echo "Installed $HOME/Applications/Paradise.app"
