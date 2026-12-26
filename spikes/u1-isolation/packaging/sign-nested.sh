#!/bin/zsh
# Exact signing steps for a helper inside the main application, then four ways to break it.
set -uo pipefail
cd "${0:A:h}/.."
APP=dist/outer/U1Outer.app; H=Contents/Helpers/ScriptHost.app; X=$H/Contents/MacOS/script-host
build() {
  rm -rf dist/outer; mkdir -p $APP/Contents/MacOS $APP/Contents/Helpers
  sed 's/temp.script-host/temp.outer/; s/>script-host</>runner</' packaging/script-host-Info.plist > $APP/Contents/Info.plist
  cp target/release/runner $APP/Contents/MacOS/
  cp -R dist/hardened-noprobe/ScriptHost.app $APP/$H
  # Step 1: helper, with its own entitlements.
  codesign --force --sign - --options runtime --entitlements packaging/hardened.entitlements $APP/$H
  # Step 2: main application, without --deep, so step 1 stays as it is.
  codesign --force --sign - --options runtime $APP
}
try() { $APP/Contents/MacOS/runner check $PWD/$APP/$X "$@" 2>&1 | grep -E "READY|REFUSED|DIED|exit:" | cut -c1-170; }
ent() { codesign -d --entitlements - --xml $APP/$H 2>/dev/null | grep -c "app-sandbox"; }
{
echo "== correct"; build; codesign --verify --deep --strict --verbose=1 $APP; echo "app-sandbox in helper: $(ent)"; try
echo "== everything signed again with --deep and the settings of the main application"
build; codesign --force --deep --sign - --options runtime $APP; codesign --verify --deep --strict $APP && echo "codesign --verify still passes"; echo "app-sandbox in helper: $(ent)"; try
echo "== helper executable signed again on its own (what a packager does with every Mach-O file)"
build; codesign --force --sign - --options runtime $APP/$X; codesign --force --sign - $APP; codesign --verify --deep --strict $APP && echo "codesign --verify still passes"; echo "app-sandbox in helper: $(ent)"; try
echo "== signature removed"
build; codesign --remove-signature $APP/$X; try
echo "== one byte changed after signing"
build; python3 - $APP/$X <<'P'
import sys
p=sys.argv[1]; b=bytearray(open(p,'rb').read()); i=b.find(b'file access'); b[i]^=1; open(p,'wb').write(b)
P
try
echo "== App Sandbox kept, hardening rules lost"
build; codesign --force --sign - --options runtime --entitlements packaging/plain.entitlements $APP/$H; codesign --force --sign - $APP; try
build
} 2>&1 | grep -v "replacing existing"
