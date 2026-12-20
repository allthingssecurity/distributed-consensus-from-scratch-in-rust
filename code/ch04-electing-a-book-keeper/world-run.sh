#!/bin/sh
# Chapter 4 on real machines (WRITERS.md, The world lab): `quorate raft`
# over UDP on three small machines, london (Ruth's shop), us-east (Alan's)
# and mumbai (Tom's). One session: up 3, install, the runs, clocks, down.
# Writes results/raw/ch04-world-*.txt. About 8 minutes, under 1 cent.
# Never needed: run.sh runs the same node on this Mac's loopback address.
# From the top of the book:
#   sh code/ch04-electing-a-book-keeper/world-run.sh
# The runs:
#   far-short  london and mumbai alone (us-east runs nothing), election
#              timeouts 150..300 ms, heartbeat 50 ms, 20 s: the round trip
#              between them is about 395 ms
#   far-long   the same two with etcd's timings, 1000..2000 ms and 100 ms
#   kill       all three with etcd's timings, 5 rounds: the leader's
#              process killed with kill -9 once the Mac, reading the logs
#              over ssh about once a second, has seen it lead for two
#              seconds, and the time to the next leader measured
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch04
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
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
# the hosts' names become the shops' names in QUORATE_PEERS
RENAME='QUORATE_PEERS=$(echo $QUORATE_PEERS | sed -e s/london=/ruth=/ -e s/us-east=/alan=/ -e s/mumbai=/tom=/)'
SHOP_OF='london ruth
us-east alan
mumbai tom'
host_of() { echo "$SHOP_OF" | awk -v s="$1" '$2 == s { print $1 }'; }
# logs: every host's quorate.log, "HOST | line" a line
logs() { $W run 'cat quorate.log' 2>/dev/null; }
# leader_after FILE MS: the first "leader in term" line after MS (ms from
# the start) in the logs FILE holds, as "SHOP T_MS TERM", or nothing
leader_after() {
  sed -n 's/^[a-z-]* *| //p' "$1" | awk -v after="$2" '
    /^t=/ && / leader in term / {
      t = substr($1, 3) * 1000
      if (t > after) print $2, int(t + 0.5), $6
    }' | sort -k2,2n | head -1
}
# trace FILE: the hosts' traces as one, in time order
trace() {
  sed -n 's/^[a-z-]* *| //p' "$1" | grep '^t=' | sort -s -t= -k2,2n
}

S=$RAW/$CH-world-session.txt
{ header "sh code/ch04-electing-a-book-keeper/world-run.sh: up 3, install, rtt, the runs, clocks, down"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
} >"$S"
T0=$(date +%s)
$W up 3 >>"$S" 2>&1 || exit 1
$W install >>"$S" 2>&1 || exit 1
$W status >>"$S" 2>&1
$W rtt 10 >"$OUT/$CH/world-rtt.out" 2>&1

# far NAME SECONDS ARGS...: london and mumbai only, for SECONDS
far() {
  _name=$1 _secs=$2
  shift 2
  _start=$(( $(ms) + 8000 ))
  QUORATE_SEED=swaledale $W start "if [ \$QUORATE_NAME != us-east ]; then $RENAME ./quorate raft --start-at $_start --until $_secs $*; fi" >>"$S" 2>&1 || exit 1
  while [ $(( $(ms) - _start )) -lt $(( (_secs + 2) * 1000 )) ]; do sleep 1; done
  logs >"$OUT/$CH/world-$_name.out"
  $W stop >>"$S" 2>&1
}
far far-short 20 --timeout 150..300 --heartbeat 50
far far-long 20 --timeout 1000..2000 --heartbeat 100

# the kill rounds, all three shops
: >"$OUT/$CH/world-kill.rounds"
r=0
while [ "$r" -lt 5 ]; do
  r=$((r + 1))
  start=$(( $(ms) + 8000 ))
  QUORATE_SEED=swaledale-$r $W start "$RENAME ./quorate raft --start-at $start --until 60" >>"$S" 2>&1 || exit 1
  first=
  i=0
  while [ -z "$first" ] && [ "$i" -lt 30 ]; do
    sleep 1
    i=$((i + 1))
    logs >"$OUT/$CH/world-kill-$r.out"
    first=$(leader_after "$OUT/$CH/world-kill-$r.out" -1)
  done
  [ -n "$first" ] || { echo "world-run: no leader in round $r" >&2; exit 1; }
  sleep 2
  host=$(host_of "${first%% *}")
  killed=$($W run "if [ \$QUORATE_NAME = $host ]; then kill -9 -- -\$(cat quorate.pid); date +%s%3N; fi" 2>/dev/null |
    sed -n "s/^$host *| \([0-9]*\)$/\1/p")
  [ -n "$killed" ] || { echo "world-run: could not kill the leader in round $r" >&2; exit 1; }
  killed=$((killed - start))
  next=
  i=0
  while [ -z "$next" ] && [ "$i" -lt 15 ]; do
    sleep 1
    i=$((i + 1))
    logs >"$OUT/$CH/world-kill-$r.out"
    next=$(leader_after "$OUT/$CH/world-kill-$r.out" "$killed")
  done
  $W stop >>"$S" 2>&1
  [ -n "$next" ] || { echo "world-run: no new leader in round $r" >&2; exit 1; }
  echo "$r $first $killed $next" >>"$OUT/$CH/world-kill.rounds"
done
$W clocks >"$OUT/$CH/world-clocks.out" 2>&1
T1=$(date +%s)
$W down >>"$S" 2>&1
DOWNED=1
echo "# session: $(( ($(date +%s) - T0) / 60 )) min from up to the end of down (machines up about $(( (T1 - T0) / 60 )) min)" >>"$S"

R=$RAW/$CH-world-rtt.txt
{ header "sh lab/world.sh rtt 10  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips will differ"
  cat "$OUT/$CH/world-rtt.out"
} >"$R"
for name in far-short far-long; do
  case $name in
    far-short) flags="--timeout 150..300 --heartbeat 50" ;;
    *) flags="--timeout 1000..2000 --heartbeat 100" ;;
  esac
  { header "sh lab/world.sh start 'if [ \$QUORATE_NAME != us-east ]; then QUORATE_PEERS=(renamed) ./quorate raft --start-at START --until 20 $flags; fi'; then run 'cat quorate.log'  (in code/)"
    echo "# hosts: $HOSTS"
    echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
    echo "# shop to machine: ruth london, tom mumbai; alan (us-east) runs nothing; seed swaledale"
    echo "# heartbeats are not shown"
    trace "$OUT/$CH/world-$name.out"
    sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-$name.out" | grep '^at the end'
    echo "# summary: $(trace "$OUT/$CH/world-$name.out" | grep -c ': candidate in term ') times a shop stood; $(trace "$OUT/$CH/world-$name.out" | grep -c ' leader in term ') leader(s) elected"
  } >"$RAW/$CH-world-$name.txt"
done
K=$RAW/$CH-world-kill.txt
{ header "sh lab/world.sh start 'QUORATE_PEERS=(renamed) ./quorate raft --start-at START --until 60', QUORATE_SEED=swaledale-N for round N; the leader's process group killed with kill -9 two seconds after the Mac, reading the logs over ssh about once a second, sees it win  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  timed_header 5
  echo "# shop to machine: ruth london, alan us-east, tom mumbai; etcd's timings (1000..2000 ms, heartbeat 100 ms), PreVote and CheckQuorum on"
  echo "# times: each shop's t= is from the common start on its own machine's clock; the kill time is the leader's machine's clock (see results/raw/ch04-world-clocks.txt)"
  awk '{
    printf "round %d: %s leader in term %s at t=%.3f; killed at t=%.3f; %s leader in term %s at t=%.3f, %d ms after the kill\n",
      $1, $2, $4, $3 / 1000, $5 / 1000, $6, $8, $7 / 1000, $7 - $5
  }' "$OUT/$CH/world-kill.rounds"
  awk '{ print $7 - $5 }' "$OUT/$CH/world-kill.rounds" | sort -n | awk '{ t[NR] = $1 }
    END { printf "re-election after kill -9: median %d ms, fastest %d ms, slowest %d ms, %d rounds\n",
      t[int((NR + 1) / 2)], t[1], t[NR], NR }'
  echo "# round 1, the traces as one, in time order (heartbeats are not shown)"
  trace "$OUT/$CH/world-kill-1.out"
} >"$K"
C=$RAW/$CH-world-clocks.txt
{ header "sh lab/world.sh clocks  (in code/), right after the runs"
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
