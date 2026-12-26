#!/bin/zsh
# CPU time and memory of one idle window. Usage: idle.sh SECONDS LABEL COMMAND...
secs=$1; label=$2; shift 2
"$@" > /dev/null 2>&1 & P=$!
sleep 4
a=$(ps -o cputime= -p $P | awk -F: '{print ($1*60+$2)*1000}'); 
sleep $secs
b=$(ps -o cputime= -p $P | awk -F: '{print ($1*60+$2)*1000}')
fp=$(footprint -p $P 2>/dev/null | grep -i "phys_footprint:\|Footprint:" | head -2 | tr '\n' ' ')
rss=$(ps -o rss= -p $P)
echo "$label: cpu $((b-a)) ms in $secs s = $(( (b-a) / (secs*10.0) ))% ; rss $((rss/1024)) MB ; $fp"
kill $P; wait $P 2>/dev/null
