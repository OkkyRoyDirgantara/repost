#!/bin/sh
# Fails unless the bundle is signed as intended. Run on the app inside the
# finished .dmg, because a packaging tool may have signed everything again.
# Usage: check-bundle.sh APP
set -eu
app=$1
helper="$app/Contents/Helpers/script-host.app"
codesign --verify --strict --deep "$app"
codesign --verify --strict "$helper"
entitlement() { # FILE KEY -> true, false or missing
    codesign -d --entitlements - --xml "$1" 2>/dev/null | plutil -extract "$(printf %s "$2" | sed 's/\./\\./g')" raw - 2>/dev/null || echo missing
}
fail() { echo "FAIL: $1" >&2; exit 1; }
[ "$(entitlement "$helper" com.apple.security.app-sandbox)" = true ] || fail "script-host has no App Sandbox"
for key in com.apple.security.network.client com.apple.security.network.server com.apple.security.files.user-selected.read-only \
    com.apple.security.files.user-selected.read-write com.apple.security.cs.allow-jit com.apple.security.cs.disable-library-validation com.apple.security.get-task-allow; do
    [ "$(entitlement "$helper" $key)" = missing ] || fail "script-host has $key"
done
[ "$(entitlement "$app" com.apple.security.app-sandbox)" = missing ] || fail "the main app is sandboxed"
for part in "$app" "$helper"; do
    codesign -dv "$part" 2>&1 | grep -q 'flags=.*runtime' || fail "$part has no hardened runtime"
done
echo "ok: $app"
