#!/bin/sh
# Builds Paradise.app for this Mac and installs it into ~/Applications.
set -eu
cd "$(dirname "$0")/.."
scripts/build-app.sh
mkdir -p "$HOME/Applications"
rm -rf "$HOME/Applications/Paradise.app"
cp -R target/Paradise.app "$HOME/Applications/Paradise.app"
echo "Installed $HOME/Applications/Paradise.app"
