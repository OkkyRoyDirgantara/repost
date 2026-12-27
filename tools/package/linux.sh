#!/bin/sh
# Builds the app for this Linux computer and packs it.
#
#   tools/package/linux.sh
#
# Result: out/repost-<version>-linux-<processor>.tar.gz. Nothing outside the project is changed.
# `script-host` and `web-host` are not in it: they have no lock for Linux yet and refuse to run.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../.."

# The name and the version live in one place each.
constant() { sed -n "s/^pub const $1: &str = \"\(.*\)\";/\1/p" crates/core/src/app.rs; }
name=$(constant APP_NAME)
id=$(constant APP_ID)
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
[ -n "$name" ] && [ -n "$id" ] && [ -n "$version" ] || { echo "no name, id or version" >&2; exit 1; }
program=$(printf '%s' "$name" | tr '[:upper:]' '[:lower:]')
case $(uname -m) in
    x86_64) processor=x64 ;;
    aarch64) processor=arm64 ;;
    *) processor=$(uname -m) ;;
esac

built=${CARGO_TARGET_DIR:-target}/release
folder="$program-$version-linux-$processor"
work="out/work"
# Only what this script made.
rm -rf "$work" "out/$folder.tar.gz"
mkdir -p "$work/$folder/share/applications" "$work/$folder/share/icons/hicolor/1024x1024/apps"

# The places in the source that a panic names would tell the folders and the account of whoever
# builds the app.
project=$(pwd)
RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$project=/$name"
export RUSTFLAGS
cargo build --release --locked -p desktop

cp "$built/desktop" "$work/$folder/$program"
node "$here/icon.mjs" "$work/$folder/share/icons/hicolor/1024x1024/apps/$id.png"
sed -e "s/@NAME@/$name/g" -e "s/@ID@/$id/g" -e "s/@PROGRAM@/$program/g" \
    "$here/app.desktop.in" > "$work/$folder/share/applications/$id.desktop"

# The folders of this computer stay out of the file.
if strings -a "$work/$folder/$program" | grep -F -e "$HOME/" -e "$project" > "$work/paths.txt"; then
    echo "FAIL: $program names folders of this computer:" >&2
    head -5 "$work/paths.txt" >&2
    exit 1
fi
# A library that is missing stops the program before it can say why.
if ldd "$work/$folder/$program" | grep 'not found' >&2; then
    echo "FAIL: $program needs a library that is not here" >&2
    exit 1
fi

tar -C "$work" --owner=0 --group=0 --numeric-owner -czf "out/$folder.tar.gz" "$folder"
rm -rf "$work"
du -h "out/$folder.tar.gz"
