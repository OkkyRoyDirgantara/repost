#!/bin/sh
# Same as run-node.sh, for our own order logic and script-host.
cd "$(dirname "$0")" || exit 1
f=$(mktemp); node server.js 0 > "$f" & sp=$!; sleep 0.7
../target/release/golden ../target/release/script-host "${1:-collection.json}" environment.json "$(cat "$f")" "${2:-../results/golden-host.json}"
kill $sp; rm -f "$f"
