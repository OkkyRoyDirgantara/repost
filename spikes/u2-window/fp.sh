#!/bin/zsh
# Memory of one window after some seconds. Usage: fp.sh SECONDS LABEL COMMAND...
secs=$1; label=$2; shift 2
"$@" >/dev/null 2>&1 & P=$!
sleep $secs
f=$(footprint -p $P 2>/dev/null)
echo "$label: $(echo $f | grep -i 'phys_footprint:' | head -1 | xargs) | $(echo $f | grep 'unmapped) (graphics)' | xargs) | $(echo $f | grep 'IOSurface' | head -1 | xargs)"
kill $P; wait $P 2>/dev/null; exit 0
