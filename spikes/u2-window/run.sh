#!/bin/zsh
# Usage: run.sh SCENARIO [VAR=VALUE...]. Runs one scenario with its own data folder.
here=${0:A:h}
name=$1; shift
tag=$name
for a in "$@"; do tag="$tag-${a//[^A-Za-z0-9]/_}"; done
dir=$here/run/$tag
rm -rf $dir; mkdir -p $dir
env U2_DIR=$dir U2_SCENARIO=$name "$@" $here/target/release/u2-window > $here/logs/$tag.log 2>&1 &
pid=$!
# Never leave a test window behind, whatever goes wrong.
( sleep ${LIMIT:-45}; kill $pid 2>/dev/null && echo "KILLED after the time limit" >> $here/logs/$tag.log ) >/dev/null 2>&1 &
guard=$!
wait $pid; code=$?
kill $guard 2>/dev/null
echo "== $tag exit=$code"; cat $here/logs/$tag.log
[ -f $dir/draft.txt ] && { echo -n "draft.txt: "; head -1 $dir/draft.txt; }
exit 0
