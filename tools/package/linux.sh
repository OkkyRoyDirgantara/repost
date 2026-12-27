#!/bin/sh
# Builds the app for this Linux computer and packs it.
#
#   tools/package/linux.sh
#
# Result: out/repost-<version>-linux-<processor>.tar.gz and, where dpkg-deb is there,
# out/repost_<version>_<processor>.deb. Nothing outside the project is changed.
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
    x86_64) processor=x64 debian=amd64 ;;
    aarch64) processor=arm64 debian=arm64 ;;
    *) processor=$(uname -m) debian= ;;
esac

built=${CARGO_TARGET_DIR:-target}/release
folder="$program-$version-linux-$processor"
work="out/work"
# Only what this script made.
rm -rf "$work" "out/$folder.tar.gz" "out/${program}_${version}_"*.deb
# 1024 pixels. Desktops only look into the sizes that the theme names.
icons="$work/$folder/share/icons/hicolor/512x512@2/apps"
mkdir -p "$work/$folder/share/applications" "$icons"

# The places in the source that a panic names would tell the folders and the account of whoever
# builds the app.
project=$(pwd)
RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$project=/$name"
export RUSTFLAGS
cargo build --release --locked -p desktop

cp "$built/desktop" "$work/$folder/$program"
node "$here/icon.mjs" "$icons/$id.png"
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

if [ -n "$debian" ] && command -v dpkg-deb > /dev/null; then
    deb="$work/deb"
    mkdir -p "$deb/DEBIAN" "$deb/usr/bin"
    cp "$work/$folder/$program" "$deb/usr/bin/"
    cp -R "$work/$folder/share" "$deb/usr/"
    # The newest C library that the program can't do without. What it only tries is marked WEAK.
    libc=$(readelf -VW "$deb/usr/bin/$program" | grep -v WEAK | sed -n 's/.*Name: GLIBC_\([0-9.]*\).*/\1/p' |
        sort -Vu | tail -1)
    [ -n "$libc" ] || { echo "no version of the C library" >&2; exit 1; }
    # The libraries of the window are opened by name while the program runs, so no tool finds them.
    cat > "$deb/DEBIAN/control" <<CONTROL
Package: $program
Version: $version
Architecture: $debian
Maintainer: $name <https://github.com/OkkyRoyDirgantara/repost>
Homepage: https://github.com/OkkyRoyDirgantara/repost
Section: devel
Priority: optional
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: libc6 (>= $libc), libgcc-s1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0
Recommends: libegl1, libvulkan1, libwayland-egl1
Description: Send and test API requests
 A desktop application for collections, environments and requests, which can be
 imported from Postman and exported. All data stays on this computer.
CONTROL
    chmod -R u=rwX,go=rX "$deb"
    dpkg-deb --root-owner-group --build "$deb" "out/${program}_${version}_$debian.deb" > /dev/null
fi

rm -rf "$work"
for file in "out/$folder.tar.gz" "out/${program}_${version}_"*.deb; do
    if [ -e "$file" ]; then du -h "$file"; fi
done
