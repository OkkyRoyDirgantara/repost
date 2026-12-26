#!/bin/sh
# Build, sign from the inside out, pack into a .dmg, and check the result as
# the user will get it. Usage: package.sh [SIGNING_IDENTITY]   (default: ad hoc)
set -eu
cd "$(dirname "$0")/.."
identity=${1:--}
out=out/package
app="$out/stage/Spike U5.app"
rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers/script-host.app/Contents/MacOS" "$out/mnt"
cargo build -q -j 4 --profile dist -p window -p helper
cp target/dist/window "$app/Contents/MacOS/window"
cp packaging/app-Info.plist "$app/Contents/Info.plist"
cp target/dist/helper "$app/Contents/Helpers/script-host.app/Contents/MacOS/script-host"
cp packaging/script-host-Info.plist "$app/Contents/Helpers/script-host.app/Contents/Info.plist"
# Never --deep for signing: it would give every part the same entitlements.
codesign -f -s "$identity" --options runtime --entitlements packaging/script-host.entitlements "$app/Contents/Helpers/script-host.app"
codesign -f -s "$identity" --options runtime "$app"
scripts/check-bundle.sh "$app"
ln -s /Applications "$out/stage/Applications"
hdiutil create -quiet -volname "Spike U5" -srcfolder "$out/stage" -fs APFS -format ULMO "$out/spike-u5.dmg"
hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$out/mnt" "$out/spike-u5.dmg"
trap 'hdiutil detach -quiet "$out/mnt"' EXIT
scripts/check-bundle.sh "$out/mnt/Spike U5.app"
mkdir "$out/installed"
ditto "$out/mnt/Spike U5.app" "$out/installed/Spike U5.app"
scripts/check-bundle.sh "$out/installed/Spike U5.app"
du -h "$out/spike-u5.dmg" | cut -f1
