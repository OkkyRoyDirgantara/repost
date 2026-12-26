#!/bin/zsh
# Builds the helper and lays out one signed copy per variant in dist/.
set -euo pipefail
cd "${0:A:h}/.."
export MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --release -j 4 --workspace --features script-host/probes
bin=target/release
app() { # name, entitlements file or "-", extra codesign flags...
  local out="dist/$1/ScriptHost.app" ent="$2"; shift 2
  rm -rf "${out:h}"; mkdir -p "$out/Contents/MacOS"
  cp packaging/script-host-Info.plist "$out/Contents/Info.plist"
  cp $bin/script-host $bin/probe-child "$out/Contents/MacOS/"
  # Inner program first, then the bundle, never --deep.
  codesign --force --sign - "$@" "$out/Contents/MacOS/probe-child"
  if [[ "$ent" == "-" ]]; then
    codesign --force --sign - "$@" "$out"
  else
    codesign --force --sign - "$@" --entitlements "$ent" "$out"
  fi
  codesign --verify --strict "$out"
}
app plain packaging/plain.entitlements --options runtime
app hardened packaging/hardened.entitlements --options runtime
app with-network packaging/with-network.entitlements --options runtime
app no-entitlements - --options runtime
# The same helper without the test code: this is what a release would contain. It does not link
# CoreFoundation or Security, so it also passes the strict self-check.
CARGO_TARGET_DIR=target/noprobe cargo build --release -j 4 -p script-host
bin=target/noprobe/release
release_app() {
  local out="dist/$1-noprobe/ScriptHost.app"
  rm -rf "${out:h}"; mkdir -p "$out/Contents/MacOS"
  cp packaging/script-host-Info.plist "$out/Contents/Info.plist"
  cp $bin/script-host "$out/Contents/MacOS/"
  codesign --force --sign - --options runtime "${@:2}" "$out"
}
release_app hardened --entitlements packaging/hardened.entitlements
release_app plain --entitlements packaging/plain.entitlements
release_app no-entitlements
t=dist/U1OpenTarget.app
if [[ ! -d $t ]]; then
  mkdir -p $t/Contents/MacOS
  cp packaging/open-target/Info.plist $t/Contents/Info.plist
  swiftc -O -o $t/Contents/MacOS/open-target packaging/open-target/main.swift
  codesign --force --sign - $t
fi
