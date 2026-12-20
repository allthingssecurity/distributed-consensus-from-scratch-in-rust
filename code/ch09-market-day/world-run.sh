#!/bin/sh
# Chapter 9 on real machines (WRITERS.md, The world lab): the five shops in
# five regions, a customer at each writing once a second, under Raft with
# its leader in London, under EPaxos* and under the Accord-style protocol,
# with no key shared and with every write to one key. One session: up 5,
# install, status, rtt 10, five runs of 26 s, down. Writes
# results/raw/ch09-world-*.txt. About 10 minutes, under 2 cents.
# Never needed: `quorate sim --scenario market-far` gives the same shape at
# the measured round trips, and run.sh checks it.
# From the top of the book:
#   sh code/ch09-market-day/world-run.sh
# The machines: london (Ruth's shop), us-east (Alan's), us-west (Jess's),
# mumbai (Tom's), sydney (the depot).
# The runs, each 26 s, writes from 2 s to 24 s:
#   raft          ./quorate raft --prefer ruth --writes 1000
#   epaxos-0      ./quorate epaxos --writes 1000 --shared 0
#   epaxos-100    ./quorate epaxos --writes 1000 --shared 100
#   accord-0      ./quorate accord --writes 1000 --shared 0
#   accord-100    ./quorate accord --writes 1000 --shared 100
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch09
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

HOSTS="5 Google Cloud e2-micro machines, Debian 12, one per region: london europe-west2, us-east us-east1, us-west us-west1, mumbai asia-south1, sydney australia-southeast1"
SHOPS="ruth alan jess tom depot"
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
RENAME='QUORATE_PEERS=$(echo $QUORATE_PEERS | sed -e s/london=/ruth=/ -e s/us-east=/alan=/ -e s/us-west=/jess=/ -e s/mumbai=/tom=/ -e s/sydney=/depot=/)'
logs() { $W run 'cat quorate.log' 2>/dev/null; }
trace() {
  sed -n 's/^[a-z-]* *| //p' "$1" | grep '^t=' | sort -s -t= -k2,2n
}
# waits FILE SHOP: SHOP's answers to its customers' writes
waits() {
  trace "$1" | awk -v s="$2" '
    $2 == s && / answers customer.s request / { sub(/ ms$/, ""); print $NF }' |
    sort -n | awk -v s="$2" '{ t[NR] = $1 }
      END { if (NR) printf "  %s: %d answers, median %d ms, fastest %d ms, slowest %d ms\n", s, NR, t[int((NR + 1) / 2)], t[1], t[NR]
            else printf "  %s: no answers\n", s }'
}
at() {
  while [ $(( $(ms) - START )) -lt $(( $1 * 1000 )) ]; do sleep 0.2; done
}
# run NAME ARGS...: one run of 26 s on all five hosts; logs to out/ch09/world-NAME.out
run() {
  _name=$1
  shift
  START=$(( $(ms) + 8000 ))
  $W start "$RENAME; exec ./quorate $* --start-at $START --until 26 --writes 1000" >>"$S" 2>&1 || exit 1
  echo "$_name: ./quorate $* --start-at START --until 26 --writes 1000" >>"$OUT/$CH/world-args"
  at 28
  logs >"$OUT/$CH/world-$_name.out"
  $W stop >>"$S" 2>&1
}

S=$RAW/$CH-world-session.txt
{ header "sh code/ch09-market-day/world-run.sh: up 5, install, status, rtt 10, five runs, down"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
} >"$S"
: >"$OUT/$CH/world-args"
T0=$(date +%s)
$W up 5 >>"$S" 2>&1 || exit 1
$W install >>"$S" 2>&1 || exit 1
$W status >>"$S" 2>&1
$W rtt 10 >"$OUT/$CH/world-rtt.out" 2>&1

run raft raft --prefer ruth
run epaxos-0 epaxos --shared 0
run epaxos-100 epaxos --shared 100
run accord-0 accord --shared 0
run accord-100 accord --shared 100

T1=$(date +%s)
$W down >>"$S" 2>&1
DOWNED=1
echo "# session: $(( ($(date +%s) - T0) / 60 )) min from up to the end of down (machines up about $(( (T1 - T0) / 60 )) min; 5 machines: $(echo "$T0 $T1" | awk '{ printf "%.2f", ($2 - $1) * 5 / 3600 }') machine-hours)" >>"$S"

R=$RAW/$CH-world-rtt.txt
{ header "sh lab/world.sh rtt 10  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips will differ"
  cat "$OUT/$CH/world-rtt.out"
} >"$R"
M=$RAW/$CH-world-market.txt
{ header "sh lab/world.sh start '(renamed peers) ./quorate raft|epaxos|accord ...', five runs of 26 s; then run 'cat quorate.log'  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, jess us-west, tom mumbai, depot sydney; seed swaledale"
  echo "# raft: etcd's timings (election timeouts 1000..2000 ms, ruth's 500..999 ms), PreVote and CheckQuorum on"
  echo "# each run, as started on every host:"
  cat "$OUT/$CH/world-args"
  echo "# each shop's waits for its customers' writes (all the run's answers); each shop's t= is from the common start on its own clock"
  for m in raft epaxos-0 epaxos-100 accord-0 accord-100; do
    echo "$m:"
    for s in $SHOPS; do waits "$OUT/$CH/world-$m.out" "$s"; done
    f=$(trace "$OUT/$CH/world-$m.out" | grep -c ': fast path,')
    sl=$(trace "$OUT/$CH/world-$m.out" | grep -c ': slow path')
    tg=$(trace "$OUT/$CH/world-$m.out" | grep -c 'depend on each other')
    rc=$(trace "$OUT/$CH/world-$m.out" | grep -c 'recovers it at ballot')
    case $m in
      raft) trace "$OUT/$CH/world-$m.out" | grep -E ' leader in term ' | sed 's/^/ /' ;;
      *) echo "  fast paths $f, slow paths $sl, tangles noted $tg (each shop notes each), recoveries started $rc" ;;
    esac
    sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-$m.out" | grep '^at the end' | sed 's/^/ /'
  done
} >"$M"
check_private "$RAW/$CH"-world-*.txt || exit 1
if grep -n -E '([0-9]{1,3}[.]){3}[0-9]{1,3}' "$RAW/$CH"-world-*.txt | grep -v '127[.]0[.]0[.]1'; then
  echo "world-run: a results file shows an address" >&2
  exit 1
fi
grep -q '^world-gcp: nothing' "$S" || { echo "world-run: down did not end with an empty list" >&2; exit 1; }
echo "world-run: done; results in results/raw/$CH-world-*.txt"
