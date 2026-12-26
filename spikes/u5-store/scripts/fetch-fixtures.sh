#!/bin/sh
# Test files, pinned to exact versions. Nothing from them is run, except
# liquid-json's bomb.js by scripts/json_node.mjs. Usage: fetch-fixtures.sh [DIR]
set -eu
dir=${1:-"$(cd "$(dirname "$0")/.." && pwd)/corpus"}
fetch() { # NAME URL
    [ -e "$dir/$1" ] && { echo "$1: already there"; return; }
    mkdir -p "$dir/$1.part"
    curl -sSfL -A generic-client -o "$dir/$1.tgz" "$2"
    tar -xzf "$dir/$1.tgz" -C "$dir/$1.part" --strip-components 1
    rm "$dir/$1.tgz"
    mv "$dir/$1.part" "$dir/$1"
    echo "$1: ok"
}
mkdir -p "$dir/node"
github=https://codeload.github.com
fetch newman "$github/postmanlabs/newman/tar.gz/7bdec056f4b775f5b095634b5dce0c717339afd6"          # Apache-2.0
fetch schemas "$github/postmanlabs/schemas/tar.gz/13f12902cb7230fa2352d1d52e37832d5119a880"        # Apache-2.0
fetch jsontestsuite "$github/nst/JSONTestSuite/tar.gz/1ef36fa01286573e846ac449e8683f8833c5b26a"    # MIT
fetch node/liquid-json https://registry.npmjs.org/liquid-json/-/liquid-json-0.3.1.tgz              # Apache-2.0
