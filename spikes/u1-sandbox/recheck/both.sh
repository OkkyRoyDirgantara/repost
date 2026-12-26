#!/bin/sh
# both.sh <collection.json> <name> : records postman-runtime and our host into recheck/out, then compares.
cd "$(dirname "$0")/../golden" || exit 1
B=${BIN:-../target/release}; O=../recheck/out
f=$(mktemp); node server.js 0 > "$f" & sp=$!; sleep 0.7
[ -n "$SKIP_NODE" ] || node --no-deprecation record.js "$1" "$(cat "$f")" "$O/$2-node.json"
kill $sp; f=$(mktemp); node server.js 0 > "$f" & sp=$!; sleep 0.7
"$B/golden" "$B/script-host" "$1" environment.json "$(cat "$f")" "$O/$2-host.json"
kill $sp; rm -f "$f"
node compare.js "../recheck/out/$2-node.json" "../recheck/out/$2-host.json"
