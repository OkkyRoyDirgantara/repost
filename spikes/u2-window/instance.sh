#!/bin/zsh
# First copy in the background and in the Dock, then a second copy with the same data folder.
here=${0:A:h}; cd $here; B=$here/target/release/u2-window; D=$here/run/inst2; rm -rf $D; mkdir -p $D
U2_DIR=$D U2_SCENARIO=instance $B > logs/instance.log 2>&1 & P=$!
( sleep 25; kill $P 2>/dev/null ) & G=$!
for i in $(seq 1 80); do grep -q READY logs/instance.log && break; sleep 0.1; done
U2_DIR=$D $B
wait $P; echo "first exit=$?"; kill $G 2>/dev/null; cat logs/instance.log
