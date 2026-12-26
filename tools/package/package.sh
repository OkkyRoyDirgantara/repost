#!/bin/sh
# Builds the app for this Mac, signs it from the inside out, packs it into a .dmg and checks
# the result as the user will get it.
#
#   tools/package/package.sh [SIGNING_IDENTITY]      (default: "-", ad hoc: this Mac only)
#
# Result: out/Repost.app and out/Repost-<version>.dmg. Nothing outside the project is changed.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."
identity=${1:--}

# The name and the version live in one place each.
constant() { sed -n "s/^pub const $1: &str = \"\(.*\)\";/\1/p" crates/core/src/app.rs; }
name=$(constant APP_NAME)
id=$(constant APP_ID)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$name" ] && [ -n "$id" ] && [ -n "$version" ] || { echo "no name, id or version" >&2; exit 1; }

built=${CARGO_TARGET_DIR:-target}/release
out=out
app="$out/$name.app"
work="$out/work"
# Only what this script made.
rm -rf "$app" "$work" "$out/$name-$version.dmg"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources" "$work/icon.iconset" "$work/stage" "$work/mnt"

# Without the test features: a release build with `probes` does not compile.
MACOSX_DEPLOYMENT_TARGET=13.0
export MACOSX_DEPLOYMENT_TARGET
# The places in the source that a panic names would tell the folders and the account of whoever
# builds the app.
project=$(pwd)
RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$project=/$name"
export RUSTFLAGS
cargo build --release --locked -p desktop -p script-host -p web-host
cargo build --release --locked -p api-scripts --example prove_lock

cp "$built/desktop" "$app/Contents/MacOS/$name"
cp "$built/script-host" "$built/web-host" "$app/Contents/Helpers/"
sed -e "s/@NAME@/$name/g" -e "s/@ID@/$id/g" -e "s/@VERSION@/$version/g" \
    -e "s/@MINIMUM@/$MACOSX_DEPLOYMENT_TARGET/g" "$here/Info.plist.in" > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"

node "$here/icon.mjs" "$work/icon.png"
for size in 16 32 128 256 512; do
    sips -z $size $size "$work/icon.png" --out "$work/icon.iconset/icon_${size}x$size.png" > /dev/null
    sips -z $((size * 2)) $((size * 2)) "$work/icon.png" --out "$work/icon.iconset/icon_${size}x$size@2x.png" > /dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Contents/Resources/icon.icns"

# Never --deep for signing: it would sign the helpers again, with what belongs to the app.
for helper in script-host web-host; do
    codesign -f -s "$identity" --options runtime -i "$id.$helper" "$app/Contents/Helpers/$helper"
done
codesign -f -s "$identity" --options runtime "$app"

# The folders of this computer stay out of the files.
for part in "$app/Contents/MacOS/$name" "$app/Contents/Helpers/script-host" "$app/Contents/Helpers/web-host"; do
    if strings - "$part" | grep -F -e "$HOME" -e "$project" > "$work/paths.txt"; then
        echo "FAIL: $part names folders of this computer:" >&2
        head -5 "$work/paths.txt" >&2
        exit 1
    fi
done

check() { "$here/check-bundle.sh" "$1" "$built/examples/prove_lock"; }
check "$app"

ditto "$app" "$work/stage/$name.app"
ln -s /Applications "$work/stage/Applications"
dmg="$out/$name-$version.dmg"
hdiutil create -quiet -volname "$name" -srcfolder "$work/stage" -fs APFS -format ULMO "$dmg"
hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$work/mnt" "$dmg"
trap 'hdiutil detach -quiet "$work/mnt"' EXIT
check "$work/mnt/$name.app"
hdiutil detach -quiet "$work/mnt"
trap - EXIT
rm -rf "$work"

du -sh "$app" "$dmg"
