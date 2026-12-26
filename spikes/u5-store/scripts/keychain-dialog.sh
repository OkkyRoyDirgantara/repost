#!/bin/sh
# For a person at the computer: this opens macOS dialogs. One build of the test
# program stores a random test entry in the login keychain, a second build reads
# it, as after an update of an ad hoc signed app. The entry is removed at the end.
set -eu
cd "$(dirname "$0")/.."
dir=out/dialog
rm -rf "$dir" && mkdir -p "$dir"
for mark in a b; do
    BUILD_MARK=$mark cargo build -q --release -j 4 -p harness --bin keychain_probe
    cp target/release/keychain_probe "$dir/$mark"
    codesign -f -s - -i dev.spike.u5.probe "$dir/$mark" 2>/dev/null
done
trap '"$dir/a" ask-delete; rm -rf "$dir"' EXIT
export SPIKE_DIALOGS=yes
"$dir/a" ask-add
echo "1. A dialog opens now. Press Deny."
"$dir/b" ask-get || true
echo "2. The dialog opens again. Give the login password and press Always Allow."
"$dir/b" ask-get || true
echo "3. This time there should be no dialog."
"$dir/b" ask-get || true
