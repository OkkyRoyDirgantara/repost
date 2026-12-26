#!/bin/zsh
# Every scenario that does not take the keyboard. "fullscreen" is separate: it switches the Space.
here=${0:A:h}; cd $here
line() { l=$here/logs/$1.log; echo "$1: pass $(grep -c ^PASS $l) fail $(grep -c ^FAIL $l)$(grep -c KILLED $l | sed 's/^0$//;s/^1$/ KILLED/')"; grep ^FAIL $l; }
for s in shortcuts "shortcuts U2_NO_MENU=1" edit "edit U2_NO_MENU=1" race theme header "dialog U2_TICK=1"; do
  out=$(./run.sh ${=s}); line $(echo $out | head -1 | awk '{print $2}')
done
for q in menu close terminate queued dock logout refuse twice panel; do
  ./run.sh quit U2_QUIT=$q | grep -E "^==|draft|FAIL" | tr '\n' ' '; echo
done
