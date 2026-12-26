#!/bin/sh
# Starts the echo server, records postman-runtime, stops the server.
cd "$(dirname "$0")" || exit 1
f=$(mktemp); node server.js 0 > "$f" & sp=$!; sleep 0.7
node --no-deprecation record.js "${1:-collection.json}" "$(cat "$f")" "${2:-../results/golden-node.json}"
kill $sp; rm -f "$f"
