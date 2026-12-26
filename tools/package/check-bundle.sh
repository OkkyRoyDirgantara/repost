#!/bin/sh
# Fails unless the bundle is signed as intended and its helpers lock themselves. Run on the app
# inside the finished .dmg as well, because a packaging tool may have signed everything again.
#
#   check-bundle.sh APP PROVE_LOCK
set -eu
app=$1
prove=$2
fail() { echo "FAIL: $1" >&2; exit 1; }

codesign --verify --strict --deep "$app"
for part in "$app" "$app/Contents/Helpers/script-host" "$app/Contents/Helpers/web-host"; do
    codesign --verify --strict "$part"
    codesign -dv "$part" 2>&1 | grep -q 'flags=.*runtime' || fail "$part has no hardened runtime"
    # The helpers lock themselves; no part needs a permission from its signature.
    rights=$(codesign -d --entitlements - --xml "$part" 2>/dev/null)
    [ -z "$rights" ] || fail "$part has entitlements: $rights"
done

plist="$app/Contents/Info.plist"
for key in CFBundleIdentifier CFBundleShortVersionString CFBundleIconFile LSMinimumSystemVersion NSLocalNetworkUsageDescription; do
    plutil -extract "$key" raw -o /dev/null "$plist" || fail "Info.plist has no $key"
done
[ -s "$app/Contents/Resources/icon.icns" ] || fail "the icon is missing"
[ -x "$app/Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$plist")" ] || fail "the program is missing"

"$prove" "$app/Contents/Helpers/script-host" "$app/Contents/Helpers/web-host"
echo "ok: $app"
