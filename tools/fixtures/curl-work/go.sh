#!/bin/bash
# Generates commands.json and runs the tests in the shim crate.
cd "$(dirname "$0")"; F=/Users/rdirg/Documents/my-project/repost/crates/formats
if [ "$1" = gen ]; then rm -rf box; mkdir box; node gen.mjs box /private/tmp/claude-501/s/745233130673/scratchpad/ref/curl/c2p-run out && cp out/commands.json $F/tests/fixtures/curl/ || exit 1; fi
rustfmt --edition 2024 $F/src/curl.rs
cd shim; export CARGO_TARGET_DIR=/private/tmp/claude-501/s/745233130673/scratchpad/target-curl
cargo test -j 3 2>&1 | sed -n '/^error/,$p;/^running/,$p' | cut -c1-900 | awk '!s[$0]++' | head -${2:-120}
