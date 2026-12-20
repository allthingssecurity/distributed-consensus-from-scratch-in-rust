#!/bin/sh
# Chapter 3 on real machines (WRITERS.md, The world lab): the gossip node
# over UDP on three small machines, london (Ruth's shop), us-east (Alan's)
# and mumbai (Tom's). One session: up 3, install, the run, clocks, down.
# Writes results/raw/ch03-world-*.txt. About 10 minutes, about 1 cent.
# Never needed: run.sh runs the same node on this Mac's loopback address.
# From the top of the book:
#   sh code/ch03-copies-without-consensus/world-run.sh
# The run, in seconds after a common start:
#   2   a customer hands london slip 1 (the network whole)
#   5   cut london mumbai: those two drop each other's packets
#   10  a customer hands london slip 2 (us-east can still pass it on)
#   14  cut us-east mumbai: mumbai is now cut off from both
#   20  london gets slip 3; 21 mumbai gets slip 4
#   26  heal
#   36  every node stops and prints what it holds
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch03
W="sh $LAB/world.sh"
RAW=$RESULTS/raw
mkdir -p "$RAW" "$OUT/$CH"
DOWNED=
finish() {
  [ -n "$DOWNED" ] && return
  echo "world-run: stopped early; running down" >&2
  $W down
}
trap finish EXIT
trap 'exit 1' INT TERM
cd "$CODE"

HOSTS="3 Google Cloud e2-micro machines, Debian 12, one per region: london europe-west2, us-east us-east1, mumbai asia-south1"
ms() { python3 -c 'import time; print(int(time.time() * 1000))'; }
# at S: sleep until S seconds after the start
at() {
  while [ $(( $(ms) - START )) -lt $(( $1 * 1000 )) ]; do sleep 0.2; done
}
# step WHAT: run a world.sh step and note when it finished, after the start
step() {
  $W "$@" >>"$OUT/$CH/world-steps.out" 2>&1
  echo "# t=$(awk -v t=$(( $(ms) - START )) 'BEGIN { printf "%.1f", t / 1000 }') on the Mac: $* done" >>"$OUT/$CH/world-steps.txt"
}

S=$RAW/$CH-world-session.txt
{ header "sh code/ch03-copies-without-consensus/world-run.sh: up 3, install, the run, clocks, down"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
} >"$S"
T0=$(date +%s)
$W up 3 >>"$S" 2>&1 || exit 1
$W install >>"$S" 2>&1 || exit 1
$W status >>"$S" 2>&1

: >"$OUT/$CH/world-steps.txt"
: >"$OUT/$CH/world-steps.out"
START=$(( $(ms) + 25000 ))
$W start "./quorate gossip --start-at $START --until 36 --slip london:1:2000 --slip london:2:10000 --slip london:3:20000 --slip mumbai:4:21000" >>"$S" 2>&1 || exit 1
at 5;  step cut london mumbai
at 14; step cut us-east mumbai
at 26; step heal
at 38
$W run 'cat quorate.log' >"$OUT/$CH/world-logs.out" 2>&1
$W stop >>"$S" 2>&1
$W clocks >"$OUT/$CH/world-clocks.out" 2>&1
T1=$(date +%s)
$W down >>"$S" 2>&1
DOWNED=1
echo "# session: $(( ($(date +%s) - T0) / 60 )) min from up to the end of down (machines up about $(( (T1 - T0) / 60 )) min)" >>"$S"

# The three traces as one, in time order (each machine's own clock, kept
# by chrony; the clocks file says how far apart they were).
G=$RAW/$CH-world-gossip.txt
{ header "sh lab/world.sh start './quorate gossip --start-at START --until 36 --slip london:1:2000 --slip london:2:10000 --slip london:3:20000 --slip mumbai:4:21000'; cut london mumbai; cut us-east mumbai; heal; run 'cat quorate.log'  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, tom mumbai"
  echo "# the steps, timed on the Mac's clock from the same start:"
  cat "$OUT/$CH/world-steps.txt"
  sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-logs.out" | grep '^t=' | sort -s -t= -k2,2n
  sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-logs.out" | grep '^at the end'
} >"$G"
C=$RAW/$CH-world-clocks.txt
{ header "sh lab/world.sh clocks  (in code/), right after the run"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; offsets differ from moment to moment"
  cat "$OUT/$CH/world-clocks.out"
} >"$C"
check_private "$RAW/$CH"-world-*.txt || exit 1
if grep -n -E '([0-9]{1,3}[.]){3}[0-9]{1,3}' "$RAW/$CH"-world-*.txt | grep -v '127[.]0[.]0[.]1'; then
  echo "world-run: a results file shows an address" >&2
  exit 1
fi
grep -q '^world-gcp: nothing' "$S" || { echo "world-run: down did not end with an empty list" >&2; exit 1; }
echo "world-run: done; results in results/raw/$CH-world-*.txt"
