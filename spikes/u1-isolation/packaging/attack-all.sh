#!/bin/zsh
# Runs the full list of attacks against every variant and keeps the output in results.
cd "${0:A:h}/.."
mkdir -p results
export U1_PARENT_SECRET=dummy
run() {
  local log=$1 app=$PWD/dist/$2/ScriptHost.app/Contents/MacOS; shift 2
  ./target/release/runner attack $app/script-host $app/probe-child $PWD/dist/U1OpenTarget.app "$@" 2>&1 | grep -v "password has" > results/$log.txt
  echo "== $log: denied $(grep -c '^denied' results/$log.txt), allowed $(grep -c '^ALLOWED' results/$log.txt), other $(grep -c '^other' results/$log.txt)"
}
run plain plain --basic-check
run plain-no-children plain --no-children --basic-check
# The probe build links CoreFoundation, which reaches launchservicesd before the lock, so the
# strict check rejects it. The normal build does not link it and passes (dist/hardened-noprobe).
run hardened hardened --basic-check
run seatbelt no-entitlements --seatbelt
