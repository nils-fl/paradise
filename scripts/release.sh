#!/bin/sh
# Builds a signed, notarized and stapled target/Paradise-<version>.dmg (universal binary).
#
# Needs:
#   SIGN_IDENTITY   "Developer ID Application: Your Name (TEAMID)", in the keychain
#   and notary credentials, either
#     NOTARY_PROFILE                                  a profile saved with `xcrun notarytool store-credentials`
#   or (CI)
#     NOTARY_KEY_PATH, NOTARY_KEY_ID, NOTARY_ISSUER_ID  an App Store Connect API key
set -eu
cd "$(dirname "$0")/.."

: "${SIGN_IDENTITY:?set SIGN_IDENTITY to your Developer ID Application identity}"
if [ -n "${NOTARY_PROFILE:-}" ]; then
  set -- --keychain-profile "$NOTARY_PROFILE"
elif [ -n "${NOTARY_KEY_PATH:-}" ]; then
  : "${NOTARY_KEY_ID:?}" "${NOTARY_ISSUER_ID:?}"
  set -- --key "$NOTARY_KEY_PATH" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID"
else
  echo "Set NOTARY_PROFILE, or NOTARY_KEY_PATH, NOTARY_KEY_ID and NOTARY_ISSUER_ID." >&2
  exit 1
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
APP=target/Paradise.app
DMG=target/Paradise-$VERSION.dmg

notarize() {
  file=$1
  shift
  xcrun notarytool submit "$file" --wait --timeout 30m "$@" > target/notary.log 2>&1 || true
  cat target/notary.log
  grep -q "status: Accepted" target/notary.log || { echo "Notarization of $file failed." >&2; exit 1; }
}

SIGN_IDENTITY="$SIGN_IDENTITY" scripts/build-app.sh --universal
lipo -info "$APP/Contents/MacOS/paradise"

# 1. Notarize and staple the app itself, so it also passes Gatekeeper offline once copied.
rm -f target/Paradise.zip
ditto -c -k --keepParent "$APP" target/Paradise.zip
notarize target/Paradise.zip "$@"
xcrun stapler staple "$APP"

# 2. Wrap it in a DMG with an Applications shortcut, then sign, notarize and staple that.
STAGE=target/dmg
rm -rf "$STAGE" "$DMG"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname Paradise -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG"
codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DMG"
notarize "$DMG" "$@"
xcrun stapler staple "$DMG"

spctl --assess --type open --context context:primary-signature -vv "$DMG"
spctl --assess --type execute -vv "$APP"
shasum -a 256 "$DMG" | sed 's| target/| |' > "$DMG.sha256"
echo "Ready: $DMG"
