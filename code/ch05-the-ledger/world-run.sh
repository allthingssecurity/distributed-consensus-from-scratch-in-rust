#!/bin/sh
# Chapter 5 on real machines (WRITERS.md, The world lab): the ledger over
# UDP on three small machines, london (Ruth's shop), us-east (Alan's) and
# mumbai (Tom's). One session: up 3, install, the runs, clocks, down.
# Writes results/raw/ch05-world-*.txt. About 8 minutes, under 1 cent.
# Never needed: run.sh runs the same node on this Mac's loopback address,
# and `quorate sim --scenario far-writes` gives the same shape.
# From the top of the book:
#   sh code/ch05-the-ledger/world-run.sh
# The runs:
#   london   the leader placed in London (--prefer ruth); a customer at
#            each shop writes once a second (--writes 1000) for 60 s; at
#            20 s London is cut off from both others (two `cut`s), at
#            40 s the cut heals
#   us-east  the leader placed in us-east (--prefer alan), the same
#            writes for 30 s, no cut
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch05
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
logs() { $W run 'cat quorate.log' 2>/dev/null; }
# trace FILE: the hosts' traces as one, in time order
trace() {
  sed -n 's/^[a-z-]* *| //p' "$1" | grep '^t=' | sort -s -t= -k2,2n
}
# waits FILE FROM TO: each shop's answers given from FROM to before TO
# seconds: the median, the fastest and the slowest
waits() {
  for shop in ruth alan tom; do
    trace "$1" | awk -v s="$shop" -v from="$2" -v to="$3" '
      $2 == s && / answers customer.s request / {
        t = substr($1, 3) + 0
        if (t >= from && t < to) { sub(/ ms$/, ""); print $NF }
      }' | sort -n | awk -v s="$shop" '{ t[NR] = $1 }
        END { if (NR) printf "%s: %d answers, median %d ms, fastest %d ms, slowest %d ms\n", s, NR, t[int((NR + 1) / 2)], t[1], t[NR]
              else printf "%s: no answers\n", s }'
  done
}
# unanswered FILE: the writes that got no answer at all
unanswered() {
  trace "$1" | awk '
    $3 == "customer:" && $4 == "write" { asked[$2 " request " $NF] = 1; order[++n] = $2 " request " $NF }
    / answers customer.s request / { done[$2 " request " $6] = 1 }
    END { out = ""; for (i = 1; i <= n; i++) if (!(order[i] in done)) out = out (out == "" ? "" : ", ") order[i]
          print "never answered: " (out == "" ? "none" : out) }'
}
# at S: sleep until S seconds after START
at() {
  while [ $(( $(ms) - START )) -lt $(( $1 * 1000 )) ]; do sleep 0.2; done
}
# step WORDS: a world.sh command, its seconds after START on the Mac's clock
step() {
  echo "t=$(echo "$(ms) $START" | awk '{ printf "%.3f", ($1 - $2) / 1000 }') mac      world.sh $*" >>"$OUT/$CH/world-steps.txt"
  $W "$@" >>"$S" 2>&1
}

S=$RAW/$CH-world-session.txt
{ header "sh code/ch05-the-ledger/world-run.sh: up 3, install, rtt, the runs, clocks, down"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
} >"$S"
T0=$(date +%s)
$W up 3 >>"$S" 2>&1 || exit 1
$W install >>"$S" 2>&1 || exit 1
$W status >>"$S" 2>&1
$W rtt 10 >"$OUT/$CH/world-rtt.out" 2>&1

# run 1: the leader in London; London cut off from 20 s to 40 s
: >"$OUT/$CH/world-steps.txt"
START=$(( $(ms) + 8000 ))
QUORATE_SEED=swaledale $W start "$RENAME ./quorate raft --start-at $START --until 60 --prefer ruth --writes 1000" >>"$S" 2>&1 || exit 1
at 20
step cut london us-east
step cut london mumbai
at 40
step heal
at 62
logs >"$OUT/$CH/world-london.out"
$W stop >>"$S" 2>&1

# run 2: the leader in us-east, no cut
START=$(( $(ms) + 8000 ))
QUORATE_SEED=swaledale $W start "$RENAME ./quorate raft --start-at $START --until 30 --prefer alan --writes 1000" >>"$S" 2>&1 || exit 1
at 32
logs >"$OUT/$CH/world-us-east.out"
$W stop >>"$S" 2>&1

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
L=$RAW/$CH-world-london.txt
{ header "sh lab/world.sh start 'QUORATE_PEERS=(renamed) ./quorate raft --start-at START --until 60 --prefer ruth --writes 1000'; at 20 s cut london us-east, cut london mumbai; at 40 s heal; then run 'cat quorate.log'  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, tom mumbai; etcd's timings (ruth's election timeouts 500..999 ms), PreVote and CheckQuorum on; seed swaledale"
  echo "# heartbeats are not shown; each shop's t= is from the common start on its own machine's clock"
  echo "# the Mac's steps (seconds after the start on the Mac's clock; each cut takes effect when world.sh finishes it):"
  cat "$OUT/$CH/world-steps.txt"
  echo "# the traces as one, in time order"
  trace "$OUT/$CH/world-london.out"
  sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-london.out" | grep '^at the end'
  echo "# before the cut (answers given before t=20.000):"
  waits "$OUT/$CH/world-london.out" 0 20
  echo "# after the heal (answers given from t=45.000):"
  waits "$OUT/$CH/world-london.out" 45 60
  unanswered "$OUT/$CH/world-london.out"
} >"$L"
U=$RAW/$CH-world-us-east.txt
{ header "sh lab/world.sh start 'QUORATE_PEERS=(renamed) ./quorate raft --start-at START --until 30 --prefer alan --writes 1000'; then run 'cat quorate.log'  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, tom mumbai; etcd's timings (alan's election timeouts 500..999 ms), PreVote and CheckQuorum on; seed swaledale"
  echo "# the leader's lines and each shop's answers (heartbeats and the lines' messages are not shown)"
  trace "$OUT/$CH/world-us-east.out" | grep -E ' leader in term | answers customer'
  sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-us-east.out" | grep '^at the end'
  echo "# answers:"
  waits "$OUT/$CH/world-us-east.out" 0 30
} >"$U"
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
