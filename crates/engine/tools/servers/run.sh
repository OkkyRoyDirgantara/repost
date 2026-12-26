#!/bin/sh
# Starts servers with default settings on 127.0.0.1 and writes their process ids to pids.
# run.sh <work folder>
work=$1
here=$(cd "$(dirname "$0")" && pwd)
start() { "$@" >"$work/log-$name" 2>&1 & echo "$!" >>"$work/pids"; }
: >"$work/pids"
name=node; start node "$here/node.mjs" 18101 200
name=node30; start node "$here/node.mjs" 18102 200 30000
name=python; start /usr/bin/python3 "$here/python.py" 18103 "$work/www"
name=webrick; start /usr/bin/ruby "$here/webrick.rb" 18104 "$work/www"
name=go; start "$work/bin/goserver" 18105 "$work/www"
# Apache: see httpd.conf
