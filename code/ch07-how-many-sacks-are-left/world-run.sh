#!/bin/sh
# Chapter 7 on real machines (WRITERS.md, The world lab): reads at each
# shop as ledger lines, by ReadIndex and under a lease whose drift comes
# from the machines' own chrony numbers, and a real cut of the leader. One
# session: up 3, install, status, rtt, two runs, clocks once chrony has
# settled, three more runs, clocks again, down. Writes
# results/raw/ch07-world-*.txt. About 10 minutes, under 2 cents.
# Never needed: run.sh does the same on this Mac's loopback address, and
# `quorate sim --scenario read-cost` and `--scenario stale-read` give the
# same shape at the measured round trips.
# From the top of the book:
#   sh code/ch07-how-many-sacks-are-left/world-run.sh
# The machines: london (Ruth's shop), us-east (Alan's), mumbai (Tom's).
# Every run: the leader placed in London (--prefer ruth), every shop's disk
# in ~/d, a customer at each shop writing once a second and reading every
# 200 ms. Runs 1 to 3 (24 s each): --reads ledger, index, lease. Runs 4 and
# 5 (45 s, lease reads): at 20 s London is cut off from both others, at 35
# s the cut heals; run 4 with a 1000 ms lease, run 5 with 3000 ms.
# The lease's drift (--drift) is worked out from `clocks`, read once chrony
# has run 4 minutes: for each machine, (|Frequency| + Skew) ppm over the
# lease, plus the larger of |System time| and RMS offset (all of an offset
# may be slewed away within one lease); the largest of the three, times 10,
# rounded up to a whole ms, plus 1 ms because quorate counts whole ms.
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch07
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
RENAME='QUORATE_PEERS=$(echo $QUORATE_PEERS | sed -e s/london=/ruth=/ -e s/us-east=/alan=/ -e s/mumbai=/tom=/)'
logs() { $W run 'cat quorate.log' 2>/dev/null; }
# trace FILE: the hosts' traces as one, in time order
trace() {
  sed -n 's/^[a-z-]* *| //p' "$1" | grep '^t=' | sort -s -t= -k2,2n
}
# waits FILE SHOP KIND FROM TO: SHOP's answers to reads (KIND r, request
# numbers from 100001) or writes (w), given from FROM to before TO s
waits() {
  trace "$1" | awk -v s="$2" -v k="$3" -v from="$4" -v to="$5" '
    $2 == s && / answers customer.s request / {
      t = substr($1, 3) + 0; id = $6 + 0
      if (t >= from && t < to && ((k == "r") == (id >= 100001))) { sub(/ ms$/, ""); print $NF }
    }' | sort -n | awk -v s="$2" '{ t[NR] = $1 }
      END { if (NR) printf "  %s: %d answers, median %d ms, fastest %d ms, slowest %d ms\n", s, NR, t[int((NR + 1) / 2)], t[1], t[NR]
            else printf "  %s: no answers\n", s }'
}
at() {
  while [ $(( $(ms) - START )) -lt $(( $1 * 1000 )) ]; do sleep 0.2; done
}
since() { echo "$(ms) $START" | awk '{ printf "%.3f", ($1 - $2) / 1000 }'; }
# run NAME UNTIL ARGS...: one run on all three hosts; logs to out/NAME.out
run() {
  _name=$1 _until=$2
  shift 2
  START=$(( $(ms) + 8000 ))
  $W start "$RENAME; rm -rf d; exec ./quorate raft --start-at $START --until $_until --prefer ruth --writes 1000 --read-every 200 --data d $*" >>"$S" 2>&1 || exit 1
  echo "$_name: ./quorate raft --start-at START --until $_until --prefer ruth --writes 1000 --read-every 200 --data d $*" >>"$OUT/$CH/world-args"
}
finish_run() {
  at $(( $1 + 2 ))
  logs >"$OUT/$CH/world-$2.out"
  $W stop >>"$S" 2>&1
}

S=$RAW/$CH-world-session.txt
{ header "sh code/ch07-how-many-sacks-are-left/world-run.sh: up 3, install, status, rtt 10, runs 1 and 2, clocks, runs 3 to 5, clocks, down"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
} >"$S"
: >"$OUT/$CH/world-args"
T0=$(date +%s)
$W up 3 >>"$S" 2>&1 || exit 1
T_UP=$(date +%s)
$W install >>"$S" 2>&1 || exit 1
$W status >>"$S" 2>&1
$W rtt 10 >"$OUT/$CH/world-rtt.out" 2>&1

# runs 1 and 2: ledger reads, then ReadIndex
run ledger 24 --reads ledger
finish_run 24 ledger
run index 24 --reads index
finish_run 24 index

# chrony has run 4 minutes: its numbers give the lease's drift
while [ $(( $(date +%s) - T_UP )) -lt 240 ]; do sleep 5; done
$W clocks >"$OUT/$CH/world-clocks-1.out" 2>&1
LEASE=1000
DRIFT=$(awk -v lease="$LEASE" -F'|' '
  { h = $1; gsub(/ /, "", h); v = $2 }
  v ~ /System time/ { split(v, a, ":"); split(a[2], b, " "); off[h] = b[1] + 0 }
  v ~ /RMS offset/ { split(v, a, ":"); split(a[2], b, " "); rms[h] = b[1] + 0 }
  v ~ /Frequency/ { split(v, a, ":"); split(a[2], b, " "); fr[h] = b[1] + 0 }
  v ~ /Skew/ { split(v, a, ":"); split(a[2], b, " "); sk[h] = b[1] + 0 }
  END {
    worst = 0
    for (h in fr) {
      o = (off[h] > rms[h] ? off[h] : rms[h]) * 1000
      m = (fr[h] + sk[h]) * lease / 1000000 + o
      printf "%s: (%.3f + %.3f) ppm x %d ms = %.4f ms, + offset %.4f ms = %.4f ms\n", h, fr[h], sk[h], lease, (fr[h] + sk[h]) * lease / 1000000, o, m > "/dev/stderr"
      if (m > worst) worst = m
    }
    d = int(worst * 10); if (d < worst * 10) d++
    printf "the largest: %.4f ms; x 10 = %.3f ms, rounded up %d ms, + 1 ms = %d ms\n", worst, worst * 10, d, d + 1 > "/dev/stderr"
    print d + 1
  }' "$OUT/$CH/world-clocks-1.out" 2>"$OUT/$CH/world-drift.out")
case $DRIFT in
  '' | *[!0-9]*) echo "world-run: could not work out the drift from the clocks" >&2; exit 1 ;;
esac

# run 3: lease reads
run lease 24 --reads lease --lease "$LEASE" --drift "$DRIFT"
finish_run 24 lease

# runs 4 and 5: lease reads, london cut off from 20 s to 35 s
for L in 1000 3000; do
  run "cut-$L" 45 --reads lease --lease "$L" --drift "$DRIFT"
  at 20
  echo "t=$(since) mac      cut london from us-east and mumbai" >"$OUT/$CH/world-cut-$L.steps"
  $W cut london us-east >>"$S" 2>&1 &
  $W cut london mumbai >>"$S" 2>&1 &
  wait
  echo "t=$(since) mac      both cuts in place" >>"$OUT/$CH/world-cut-$L.steps"
  at 35
  echo "t=$(since) mac      heal" >>"$OUT/$CH/world-cut-$L.steps"
  $W heal >>"$S" 2>&1
  echo "t=$(since) mac      healed" >>"$OUT/$CH/world-cut-$L.steps"
  finish_run 45 "cut-$L"
done

$W clocks >"$OUT/$CH/world-clocks-2.out" 2>&1
T1=$(date +%s)
$W down >>"$S" 2>&1
DOWNED=1
echo "# session: $(( ($(date +%s) - T0) / 60 )) min from up to the end of down (machines up about $(( (T1 - T0) / 60 )) min; 3 machines: $(echo "$T0 $T1" | awk '{ printf "%.2f", ($2 - $1) * 3 / 3600 }') machine-hours)" >>"$S"

R=$RAW/$CH-world-rtt.txt
{ header "sh lab/world.sh rtt 10  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips will differ"
  cat "$OUT/$CH/world-rtt.out"
} >"$R"
C=$RAW/$CH-world-clocks.txt
{ header "sh lab/world.sh clocks  (in code/), 4 minutes after up, and again at the end"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; offsets differ from moment to moment"
  echo "# 4 minutes after up:"
  cat "$OUT/$CH/world-clocks-1.out"
  echo "# the drift a $LEASE ms lease allows for, from these numbers: for each machine (|Frequency| + Skew) over the lease, plus the larger of |System time| and RMS offset; the largest, times 10, rounded up, plus 1 ms"
  cat "$OUT/$CH/world-drift.out"
  echo "--drift $DRIFT"
  echo "# at the end of the session:"
  cat "$OUT/$CH/world-clocks-2.out"
} >"$C"
RD=$RAW/$CH-world-reads.txt
{ header "sh lab/world.sh start '(renamed peers) ./quorate raft ...', three runs of 24 s; then run 'cat quorate.log'  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, tom mumbai; election timeouts 1000..2000 ms (ruth's 500..999 ms), heartbeat 100 ms, PreVote and CheckQuorum on; seed swaledale"
  echo "# each run, as started on every host:"
  grep -E '^(ledger|index|lease):' "$OUT/$CH/world-args"
  echo "# each shop's answers from 3 s to 24 s: reads, then writes; each shop's t= is from the common start on its own clock"
  for m in ledger index lease; do
    echo "--reads $m:"
    echo " reads:"
    for s in ruth alan tom; do waits "$OUT/$CH/world-$m.out" "$s" r 3 24; done
    echo " writes:"
    for s in ruth alan tom; do waits "$OUT/$CH/world-$m.out" "$s" w 3 24; done
    trace "$OUT/$CH/world-$m.out" | grep -E ' leader in term ' | sed 's/^/ /'
    sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-$m.out" | grep '^at the end' | sed 's/^/ /'
  done
} >"$RD"
K=$RAW/$CH-world-cut.txt
{ header "sh lab/world.sh start '(renamed peers) ./quorate raft ... --reads lease --lease L --drift $DRIFT'; cut london us-east and cut london mumbai at 20 s; heal at 35 s; run 'cat quorate.log'; for L 1000 and 3000  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, tom mumbai; each shop's t= is from the common start on its own clock"
  for L in 1000 3000; do
    echo "--lease $L:"
    grep "^cut-$L:" "$OUT/$CH/world-args"
    cat "$OUT/$CH/world-cut-$L.steps"
    echo "# from t=19.000 to t=27.000: the leaders, the last reads answered alone, leases running out, commits held and made, refused reads, the first reads at the new leader"
    trace "$OUT/$CH/world-cut-$L.out" | awk '{ t = substr($1, 3) + 0 } t >= 19 && t < 27' |
      grep -E ' leader in term | steps down|term [0-9]+ -> |lease ran out|lease may run|commit index [0-9]+ -> |refused request|alone: |confirmed by a majority' |
      awk '
        / alone: / { k = $2 " alone"; last[k] = $0; if (!(k in first)) { first[k] = $0; print; } next }
        { print }
        END { for (k in last) if (last[k] != first[k]) print last[k] }' | sort -s -t= -k2,2n
    echo "# each shop's read answers, from 19 s to 27 s and from 27 s to 43 s"
    for s in ruth alan tom; do waits "$OUT/$CH/world-cut-$L.out" "$s" r 19 27; done
    for s in ruth alan tom; do waits "$OUT/$CH/world-cut-$L.out" "$s" r 27 43; done
    sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-cut-$L.out" | grep '^at the end'
  done
} >"$K"
check_private "$RAW/$CH"-world-*.txt || exit 1
if grep -n -E '([0-9]{1,3}[.]){3}[0-9]{1,3}' "$RAW/$CH"-world-*.txt | grep -v '127[.]0[.]0[.]1'; then
  echo "world-run: a results file shows an address" >&2
  exit 1
fi
grep -q '^world-gcp: nothing' "$S" || { echo "world-run: down did not end with an empty list" >&2; exit 1; }
echo "world-run: done; results in results/raw/$CH-world-*.txt"
