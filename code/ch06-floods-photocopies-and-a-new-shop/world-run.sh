#!/bin/sh
# Chapter 6 on real machines (WRITERS.md, The world lab): a shop killed with
# kill -9 and started again from its disk, and Jess's shop joining from a
# fourth region. One session: up 5, install, rtt, the run, clocks, down.
# Writes results/raw/ch06-world-a-*.txt or ch06-world-b-*.txt. About 7
# minutes, under 1 cent.
# Never needed: run.sh does the same on this Mac's loopback address, and
# `quorate sim --scenario flood` and `--scenario jess-joins` give the same
# shape.
# From the top of the book:
#   sh code/ch06-floods-photocopies-and-a-new-shop/world-run.sh
# The machines: `up` makes 3 or 5, so it makes 5 and the run uses 4 of them
# (a hosts file of four lines in lab/out/ch06, WORLD_HOSTS): london (Ruth's
# shop), us-east (Alan's), us-west (Jess's), mumbai (Tom's). sydney stays
# idle until down.
# The run (75 s): the leader placed in London (--prefer ruth), the shops
# ruth, tom and alan (--shops), every shop's disk in ~/d (--data d); a
# customer at each of the three writes once a second (--writes 1000); at
# 20 s Ruth is asked to let Jess join as a learner, at 30 s to make her a
# voter; at 45 s Tom's process is killed with kill -9 on its own machine,
# and at 50 s the same command starts it again, reading ~/d/tom.wal.
# Two sessions were run, each its own up and down: SESSION=a asks for the
# promotion once, at 30 s (results/raw/ch06-world-a-*.txt); SESSION=b, the
# default, asks every second from 30 s to 36 s (ch06-world-b-*.txt).
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
SESSION=${SESSION:-b}
case $SESSION in
  a) PROMOTE="--change 30000:ruth:promote:jess"; AFTER=31 ;;
  b) PROMOTE="--change 30000:ruth:promote:jess --change 31000:ruth:promote:jess --change 32000:ruth:promote:jess --change 33000:ruth:promote:jess --change 34000:ruth:promote:jess --change 35000:ruth:promote:jess --change 36000:ruth:promote:jess"; AFTER=37 ;;
  *) echo "world-run: SESSION is a or b" >&2; exit 2 ;;
esac
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch06
W="sh $LAB/world.sh"
RAW=$RESULTS/raw
mkdir -p "$RAW" "$OUT/$CH"
FOUR=$OUT/$CH/world-hosts-four
DOWNED=
finish() {
  [ -n "$DOWNED" ] && return
  echo "world-run: stopped early; running down" >&2
  rm -f "$FOUR"
  $W down
}
trap finish EXIT
trap 'exit 1' INT TERM
cd "$CODE"

HOSTS="5 Google Cloud e2-micro machines, Debian 12, one per region, 4 used: london europe-west2, us-east us-east1, us-west us-west1, mumbai asia-south1 (sydney australia-southeast1 idle)"
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
# the hosts' names become the shops' names in QUORATE_PEERS
RENAME='QUORATE_PEERS=$(echo $QUORATE_PEERS | sed -e s/london=/ruth=/ -e s/us-east=/alan=/ -e s/us-west=/jess=/ -e s/mumbai=/tom=/)'
logs() { WORLD_HOSTS=$FOUR $W run 'cat quorate.log' 2>/dev/null; }
# trace FILE: the hosts' traces as one, in time order
trace() {
  sed -n 's/^[a-z-]* *| //p' "$1" | grep '^t=' | sort -s -t= -k2,2n
}
# waits FILE SHOP FROM TO: SHOP's answers given from FROM to before TO
# seconds: the median, the fastest and the slowest
waits() {
  trace "$1" | awk -v s="$2" -v from="$3" -v to="$4" '
    $2 == s && / answers customer.s request / {
      t = substr($1, 3) + 0
      if (t >= from && t < to) { sub(/ ms$/, ""); print $NF }
    }' | sort -n | awk -v s="$2" -v from="$3" -v to="$4" '{ t[NR] = $1 }
      END { if (NR) printf "%s, answers from t=%d to t=%d: %d, median %d ms, fastest %d ms, slowest %d ms\n", s, from, to, NR, t[int((NR + 1) / 2)], t[1], t[NR]
            else printf "%s, answers from t=%d to t=%d: none\n", s, from, to }'
}
# unanswered FILE: the writes that got no answer at all
unanswered() {
  trace "$1" | awk '
    $3 == "customer:" && $4 == "write" { asked[$2 " request " $NF] = 1; order[++n] = $2 " request " $NF }
    / answers customer.s request / { done[$2 " request " $6] = 1 }
    END { out = ""; for (i = 1; i <= n; i++) if (!(order[i] in done)) out = out (out == "" ? "" : ", ") order[i]
          print "never answered: " (out == "" ? "none" : out) }'
}
at() {
  while [ $(( $(ms) - START )) -lt $(( $1 * 1000 )) ]; do sleep 0.2; done
}

W_=$CH-world-$SESSION
S=$RAW/$W_-session.txt
{ header "SESSION=$SESSION sh code/ch06-floods-photocopies-and-a-new-shop/world-run.sh: up 5, install, rtt, the run, clocks, down"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
} >"$S"
T0=$(date +%s)
$W up 5 >>"$S" 2>&1 || exit 1
# the four hosts the run uses, in this order: their peer ports are 4721 to 4724
for h in london us-east us-west mumbai; do
  awk -v h="$h" '$1 == h' "$LAB/world-hosts"
done >"$FOUR"
[ "$(wc -l <"$FOUR" | tr -d ' ')" = 4 ] || { echo "world-run: the hosts file lacks one of the four" >&2; exit 1; }
$W install >>"$S" 2>&1 || exit 1
$W status >>"$S" 2>&1
WORLD_HOSTS=$FOUR $W rtt 10 >"$OUT/$CH/world-rtt.out" 2>&1

START=$(( $(ms) + 10000 ))
KILL=$(( START + 45000 ))
AGAIN=$(( START + 50000 ))
ARGS="--start-at $START --until 75 --prefer ruth --shops ruth,tom,alan --writes 1000 --change 20000:ruth:join:jess $PROMOTE --data d"
# on mumbai: the run in the background, kill -9 at KILL, the same command
# again at AGAIN (date +%s%3N: GNU date's milliseconds)
CMD="$RENAME; rm -rf d; if [ \$QUORATE_NAME = mumbai ]; then ./quorate raft $ARGS & p=\$!; while [ \$(date +%s%3N) -lt $KILL ]; do sleep 0.05; done; kill -9 \$p; echo mumbai: kill -9 at \$(( \$(date +%s%3N) - $START )) ms; while [ \$(date +%s%3N) -lt $AGAIN ]; do sleep 0.05; done; echo mumbai: started again at \$(( \$(date +%s%3N) - $START )) ms; ls -l d; exec ./quorate raft $ARGS; else exec ./quorate raft $ARGS; fi"
QUORATE_SEED=swaledale WORLD_HOSTS=$FOUR $W start "$CMD" >>"$S" 2>&1 || exit 1
at 78
logs >"$OUT/$CH/world-run.out"
WORLD_HOSTS=$FOUR $W run 'wc -l d/*.wal; head -4 d/tom.wal 2>/dev/null' >"$OUT/$CH/world-disks.out" 2>&1
WORLD_HOSTS=$FOUR $W stop >>"$S" 2>&1

WORLD_HOSTS=$FOUR $W clocks >"$OUT/$CH/world-clocks.out" 2>&1
T1=$(date +%s)
rm -f "$FOUR"
$W down >>"$S" 2>&1
DOWNED=1
echo "# session: $(( ($(date +%s) - T0) / 60 )) min from up to the end of down (machines up about $(( (T1 - T0) / 60 )) min; 5 machines: $(echo "$T0 $T1" | awk '{ printf "%.2f", ($2 - $1) * 5 / 3600 }') machine-hours)" >>"$S"

R=$RAW/$W_-rtt.txt
{ header "WORLD_HOSTS=(the four) sh lab/world.sh rtt 10  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips will differ"
  cat "$OUT/$CH/world-rtt.out"
} >"$R"
J=$RAW/$W_-join.txt
{ header "sh lab/world.sh start 'QUORATE_PEERS=(renamed) ./quorate raft --start-at START --until 75 --prefer ruth --shops ruth,tom,alan --writes 1000 --change 20000:ruth:join:jess $PROMOTE --data d'; on mumbai kill -9 at 45 s and the same command at 50 s; then run 'cat quorate.log'  (in code/)"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  echo "# shop to machine: ruth london, alan us-east, jess us-west, tom mumbai; election timeouts 1000..2000 ms (ruth's 500..999 ms), PreVote and CheckQuorum on; seed swaledale"
  echo "# each shop's t= is from the common start on its own machine's clock"
  echo "# the leader, the changes, the commits that name who holds a line just after each change, and tom's two starts:"
  trace "$OUT/$CH/world-run.out" | grep -E ' leader in term |change|refused "|restarts from| follower in term 0'
  sed -n 's/^mumbai *| //p' "$OUT/$CH/world-run.out" | grep '^mumbai:'
  sed -n 's/^[a-z-]* *| //p' "$OUT/$CH/world-run.out" | grep '^at the end'
  echo "# London's answers to its own customer: before Jess joins, while she is a learner, after she is a voter (tom up), and after tom's restart"
  waits "$OUT/$CH/world-run.out" ruth 0 20
  waits "$OUT/$CH/world-run.out" ruth 20 30
  waits "$OUT/$CH/world-run.out" ruth "$AFTER" 45
  waits "$OUT/$CH/world-run.out" ruth 52 75
  echo "# the other shops' answers, the whole run"
  for s in alan tom; do waits "$OUT/$CH/world-run.out" "$s" 0 75; done
  unanswered "$OUT/$CH/world-run.out"
  echo "# each machine's disk at the end (wc -l d/*.wal), and the first records of tom's"
  cat "$OUT/$CH/world-disks.out"
} >"$J"
C=$RAW/$W_-clocks.txt
{ header "WORLD_HOSTS=(the four) sh lab/world.sh clocks  (in code/), right after the run"
  echo "# hosts: $HOSTS"
  echo "# measured: on Google Cloud machines; offsets differ from moment to moment"
  cat "$OUT/$CH/world-clocks.out"
} >"$C"
check_private "$RAW/$W_"-*.txt || exit 1
if grep -n -E '([0-9]{1,3}[.]){3}[0-9]{1,3}' "$RAW/$W_"-*.txt | grep -v '127[.]0[.]0[.]1'; then
  echo "world-run: a results file shows an address" >&2
  exit 1
fi
grep -q '^world-gcp: nothing' "$S" || { echo "world-run: down did not end with an empty list" >&2; exit 1; }
grep -q ' tom      restarts from [0-9]* records on its disk' "$J" || echo "world-run: tom's restart line is missing ($(rel "$J"))" >&2
echo "world-run: done; results in results/raw/$W_-*.txt"
