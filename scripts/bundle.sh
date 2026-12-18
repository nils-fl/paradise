#!/bin/sh
# Builds rp.app (menu bar only, no Dock icon) and installs it into ~/Applications.
set -eu
cd "$(dirname "$0")/.."
cargo build --release
APP=target/rp.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp Info.plist "$APP/Contents/Info.plist"
cp target/release/rp "$APP/Contents/MacOS/rp"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
mkdir -p "$HOME/Applications"
rm -rf "$HOME/Applications/rp.app"
cp -R "$APP" "$HOME/Applications/rp.app"
echo "Installed $HOME/Applications/rp.app"
