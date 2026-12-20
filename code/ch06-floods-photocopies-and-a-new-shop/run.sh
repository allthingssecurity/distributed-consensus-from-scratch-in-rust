#!/bin/sh
# Chapter 6, "Floods, photocopies and a new shop": every run the chapter
# quotes, saved into results/raw/ch06-*.txt and checked. From the top of
# the book:
#   sh code/ch06-floods-photocopies-and-a-new-shop/run.sh
#   RESULTS=/some/scratch sh code/ch06-floods-photocopies-and-a-new-shop/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh) for Maelstrom 0.2.4 and etcd 3.7.5. Simulated runs
# use the book's seed (env.sh: QUORATE_SEED=swaledale) and are checked line
# by line. Everything else is measured and recorded, never checked against
# a number: the time sync_all takes on this Mac, Maelstrom's verdicts (the
# check is only that none was invalid), etcd's learner and the four
# `quorate raft` processes, one of them killed with kill -9 and started
# again from its disk. About 7 minutes, most of it Maelstrom.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch06
RAW=$RESULTS/raw
ETCD_DIR=$OUT/$CH/etcd
export ETCD_DIR
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
lab_ready
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")
BIN=$(dirname "$QUORATE")
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch06-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim forgot-vote --scenario forgot-vote
sim flood --scenario flood
sim stock-take --scenario stock-take
sim jess-joins --scenario jess-joins
sim two-changes --scenario two-changes

# extract NAME SCENARIO WHAT PATTERN [FROM]: the lines of a run that show
# one refusal; with FROM, only from the line that starts with FROM on (the
# second of two runs)
extract() {
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim --scenario $2 (in code/)"
    echo "# shown: $3, from results/raw/$CH-$2.txt"
    awk -v from="${5:-}" 'from == "" || index($0, from) == 1 { on = 1 } on' "$RAW/$CH-$2.txt" |
      grep -E "$4"
  } >"$RAW/$CH-refused-$1.txt"
}
# Write before reply: alan's vote on his disk, then the refusal after his restart.
extract second-vote forgot-vote "the second run: alan's vote, his crash and restart, and tom's request" \
  "^t=0\.36[0-9] alan  .*(on disk|votes for|message 6 to)|^t=0\.3[78]0 |^t=0\.390 alan " \
  "scenario forgot-vote, alan restarts reading its disk"
# One change at a time; a learner that has not caught up.
extract change jess-joins "the refused changes" \
  'customer: change|refused "|change done'
# The 2015 rule: no change before a line of the leader's term is committed,
# and the vote tom refuses ruth because of that line.
extract own-term-first two-changes "the second run: jess's change refused, then made, then ruth's first request to tom" \
  '^t=0\.4[01][0-9] jess |^t=0\.530 jess     commit|^t=0\.710 jess     (customer|writes)|^t=0\.830 jess     change done|^t=0\.941 tom ' \
  "scenario two-changes, the 2015 rule"

# --- what sync_all costs on this Mac ---
F=$RAW/$CH-fsync.txt
FS_TRIES=5
: >"$OUT/$CH/fsync.all"
i=0
while [ "$i" -lt "$FS_TRIES" ]; do
  i=$((i + 1))
  nice -n "$NICE" "$QUORATE" fsync --records 200 --dir "$OUT/$CH/fsync" >"$OUT/$CH/fsync-$i.out"
  echo "run $i: $(sed -n 's/^no sync: *median \([0-9]*\) µs.*/no sync \1 µs/p' "$OUT/$CH/fsync-$i.out"), $(sed -n 's/^sync_all each one: median \([0-9]*\) µs.*/sync_all \1 µs/p' "$OUT/$CH/fsync-$i.out")" >>"$OUT/$CH/fsync.all"
done
med() { sort -n | awk '{ t[NR] = $1 } END { print t[int((NR + 1) / 2)] }'; }
{ header "cargo run -q --release -- fsync --records 200 --dir lab/out/ch06/fsync (in code/), $FS_TRIES runs"
  echo "# measured: on the author's Mac (an internal SSD, APFS); a reader's times will differ"
  timed_header "$FS_TRIES"
  echo "# on macOS Rust's sync_all is fcntl(F_FULLFSYNC) (library/std/src/sys/fs/unix.rs)"
  echo "# shown: run 1 in full, then each run's medians, then the median of the $FS_TRIES"
  cat "$OUT/$CH/fsync-1.out"
  cat "$OUT/$CH/fsync.all"
  echo "median of the $FS_TRIES runs: no sync $(sed 's/.*no sync \([0-9]*\) µs.*/\1/' "$OUT/$CH/fsync.all" | med) µs, sync_all $(sed 's/.*sync_all \([0-9]*\) µs.*/\1/' "$OUT/$CH/fsync.all" | med) µs a record"
} >"$F"

# --- Maelstrom lin-kv, every node writing its disk (QUORATE_DATA) ---
MAELSTROM_TRIES=${MAELSTROM_TRIES:-5}
# shellcheck disable=SC2086
maelstrom_run() {
  _i=$1
  rm -rf "$OUT/$CH/disk-$_i"
  mkdir -p "$OUT/$CH/disk-$_i"
  set +e
  QUORATE_DATA=$OUT/$CH/disk-$_i sh "$LAB/maelstrom.sh" test -w lin-kv --bin "$BIN/quorate-kv" $LIN_KV_FLAGS \
    >"$OUT/$CH/lin-kv-$_i.out" 2>"$OUT/$CH/lin-kv-$_i.err"
  _status=$?
  set -e
  echo "$_status" >"$OUT/$CH/lin-kv-$_i.status"
}
i=0
while [ "$i" -lt "$MAELSTROM_TRIES" ]; do
  i=$((i + 1))
  maelstrom_run "$i"
done
M=$RAW/$CH-lin-kv.txt
{ header "QUORATE_DATA=\"\$PWD/lab/out/ch06/disk-N\" sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv $LIN_KV_FLAGS (in code/), $MAELSTROM_TRIES runs"
  referee_header
  measured_header
  echo "# every node puts its term, vote and lines on disk (sync_all) before it replies"
  echo "# shown: run 1's results map from Maelstrom's standard output to the end; then each run's verdict line, exit status and the size of each node's disk file"
  sed -n '/jepsen.core {:perf/,$p' "$OUT/$CH/lin-kv-1.out"
  echo "# every run:"
  i=0
  while [ "$i" -lt "$MAELSTROM_TRIES" ]; do
    i=$((i + 1))
    v=$(grep -E '^(Everything looks good|Analysis invalid|Errors occurred)' "$OUT/$CH/lin-kv-$i.out" | tail -1)
    ok=$(grep -m 1 ':ok-fraction' "$OUT/$CH/lin-kv-$i.out" | sed 's/.*:ok-fraction \([0-9.]*\).*/\1/')
    sizes=$(for f in "$OUT/$CH/disk-$i"/*.wal; do [ -f "$f" ] && printf '%s %d records, ' "$(basename "$f")" "$(wc -l <"$f")"; done | sed 's/, $//')
    echo "run $i: exit status $(cat "$OUT/$CH/lin-kv-$i.status"); ${v:-no verdict line}; ok-fraction ${ok:-?}; ${sizes:-no disk files}"
  done
  n_ok=$(cat "$OUT/$CH"/lin-kv-*.status | grep -c '^0$' || true)
  echo "valid in $n_ok of $MAELSTROM_TRIES runs"
} >"$M"

# Maelstrom 0.2.4's nemeses: only partition. Asking for kill is refused.
set +e
# shellcheck disable=SC2086
sh "$LAB/maelstrom.sh" test -w lin-kv --bin "$BIN/quorate-kv" --node-count 3 --time-limit 10 --nemesis kill \
  >"$OUT/$CH/kill.out" 2>&1
kill_status=$?
set -e
K=$RAW/$CH-maelstrom-kill.txt
{ header "sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv --node-count 3 --time-limit 10 --nemesis kill (in code/)"
  referee_header
  echo "# Maelstrom's own answer, and its exit status"
  grep -v '^[[:space:]]*$' "$OUT/$CH/kill.out" | grep -i 'nemesis\|must be' | head -5
  echo "exit status $kill_status"
} >"$K"

# --- etcd 3.7.5: a learner joins three members, is promoted, a fourth voter ---
ts_ms() {
  perl -MTime::Local=timegm -ne '
    next unless /"ts":"(\d+)-(\d+)-(\d+)T(\d+):(\d+):(\d+)\.(\d{3})\d*Z".*"msg":"([^"]*)"(.*)/;
    my ($ms, $msg, $rest) = (timegm($6, $5, $4, $3, $2 - 1, $1) * 1000 + $7, $8, $9);
    my $extra = "";
    $extra .= " (ready $1, needs $2)" if $rest =~ /"learner-ready-percent":([0-9.]+),"ready-percent-threshold":([0-9.]+)/;
    $extra .= " ($1)" if $rest =~ /"raft-conf-change":"([^"]*)"/;
    printf "%d\t%s%s\n", $ms, $msg, $extra;'
}
E="$ETCDCTL --endpoints=$(addr etcd-client 1) --dial-timeout=2s --command-timeout=5s"
sh "$LAB/etcd-cluster.sh" start >/dev/null
ETCD_STARTED=1
# etcd refuses a membership change until every member has been connected
# for 5 s (its strict reconfiguration check)
sleep 6
t0=$(now_ms)
$E member add e4 --learner --peer-urls="http://$(addr etcd-peer 4)" >"$OUT/$CH/etcd-add.out" 2>&1
id=$($E member list | awk -F', ' '$6 == "true" { print $1 }')
[ -n "$id" ] || { echo "$CH: etcd did not add e4" >&2; exit 1; }
set +e
$E member promote "$id" >"$OUT/$CH/etcd-promote-early.out" 2>&1
set -e
t1=$(now_ms)
sh "$LAB/etcd-cluster.sh" join4 >/dev/null
promoted=
i=0
while [ -z "$promoted" ] && [ "$i" -lt 40 ]; do
  if $E member promote "$id" >"$OUT/$CH/etcd-promote.out" 2>&1; then promoted=$(now_ms); else sleep 0.5; fi
  i=$((i + 1))
done
[ -n "$promoted" ] || { echo "$CH: etcd did not promote e4" >&2; exit 1; }
$E member list -w table >"$OUT/$CH/etcd-list.out"
sh "$LAB/etcd-cluster.sh" status >"$OUT/$CH/etcd-status.out"
sh "$LAB/etcd-cluster.sh" stop >/dev/null
ETCD_STARTED=
for n in 1 2 3 4; do
  ts_ms <"$ETCD_DIR/e$n.log" | awk -F'\t' -v k="$t0" -v e="e$n" '
    $1 >= k && $2 ~ /switched to configuration|rejecting promote learner|promote member|applied a configuration change|added member|published local member/ {
      printf "%d\t+%d ms  %s  %s\n", $1, $1 - k, e, $2 }'
done | sort -s -n -k1,1 | cut -f2- >"$OUT/$CH/etcd-lines.txt"
EL=$RAW/$CH-etcd-learner.txt
{ header "sh lab/etcd-cluster.sh start; etcdctl member add e4 --learner; member promote (at once); sh lab/etcd-cluster.sh join4; member promote until it is done; member list; status; stop (in code/)"
  referee_header
  measured_header
  echo "# etcdctl, in order:"
  echo "\$ etcdctl member add e4 --learner --peer-urls=http://$(addr etcd-peer 4)"
  grep -v '^ETCD_\|^$' "$OUT/$CH/etcd-add.out"
  echo "\$ etcdctl member promote $id   (before e4 has started)"
  grep -v '^{' "$OUT/$CH/etcd-promote-early.out"
  echo "\$ etcdctl member promote $id   (after e4 has caught up)"
  cat "$OUT/$CH/etcd-promote.out"
  echo "\$ etcdctl member list -w table"
  cat "$OUT/$CH/etcd-list.out"
  cat "$OUT/$CH/etcd-status.out"
  echo "# the members' logs from the member add on (+ms after it; ts from each log, UTC; msg, and the promote check's numbers)"
  cat "$OUT/$CH/etcd-lines.txt"
  echo "first promote refused $((t1 - t0)) ms after the add; promoted $((promoted - t0)) ms after the add"
} >"$EL"

# --- quorate raft: four processes on 127.0.0.1, ports 4721 to 4724 ---
for n in 1 2 3 4; do
  if ! port_free "$(port peer "$n")"; then
    echo "$CH: port $(port peer "$n") is taken; is an earlier run still going?" >&2
    exit 1
  fi
done
PEERS=ruth=$(addr peer 1),tom=$(addr peer 2),alan=$(addr peer 3),jess=$(addr peer 4)
D=$OUT/$CH/udp
rm -rf "$D"
mkdir -p "$D"
start=$(( $(now_ms) + 1000 ))
ARGS="--start-at $start --until 16 --prefer ruth --shops ruth,tom,alan --writes 500 --change 4000:ruth:join:jess --change 6000:ruth:promote:jess --data $D/data"
n=0
for shop in ruth tom alan jess; do
  n=$((n + 1))
  # shellcheck disable=SC2086
  QUORATE_LISTEN=$(addr peer "$n") QUORATE_PEERS=$PEERS \
    nice -n "$NICE" "$QUORATE" raft $ARGS >"$D/$shop.log" 2>"$D/$shop.err" &
  echo "$! $shop" >>"$OUT/$CH/pids"
  [ "$shop" = tom ] && TOM=$!
done
# at 9 s tom's process is killed (kill -9: no warning, nothing flushed but
# what was already written); at 11 s it starts again with the same --data
while [ "$(now_ms)" -lt $((start + 9000)) ]; do sleep 0.1; done
kill -9 "$TOM"
grep -v "^$TOM " "$OUT/$CH/pids" >"$OUT/$CH/pids.left" || true
mv "$OUT/$CH/pids.left" "$OUT/$CH/pids"
echo "t=$(echo "$(now_ms) $start" | awk '{ printf "%.3f", ($1 - $2) / 1000 }') mac      kill -9 tom's process" >"$D/steps"
while [ "$(now_ms)" -lt $((start + 11000)) ]; do sleep 0.1; done
cp "$D/data/tom.wal" "$D/tom-at-restart.wal"
echo "t=$(echo "$(now_ms) $start" | awk '{ printf "%.3f", ($1 - $2) / 1000 }') mac      tom's process started again, same command" >>"$D/steps"
# shellcheck disable=SC2086
QUORATE_LISTEN=$(addr peer 2) QUORATE_PEERS=$PEERS \
  nice -n "$NICE" "$QUORATE" raft $ARGS >>"$D/tom.log" 2>>"$D/tom.err" &
echo "$! tom" >>"$OUT/$CH/pids"
wait 2>/dev/null || true
U=$RAW/$CH-udp.txt
{ header "QUORATE_LISTEN=127.0.0.1:472N QUORATE_PEERS=$PEERS cargo run -q --release -- raft --start-at START --until 16 --prefer ruth --shops ruth,tom,alan --writes 500 --change 4000:ruth:join:jess --change 6000:ruth:promote:jess --data lab/out/ch06/udp/data, once for each N; tom's killed at 9 s and started again at 11 s (in code/)"
  measured_header
  echo "# quorate raft's defaults: election timeout 1000..2000 ms (ruth's 500..999 ms), heartbeat 100 ms, PreVote and CheckQuorum on"
  echo "# the Mac's steps:"
  cat "$D/steps"
  echo "# the leader's lines, the changes, and tom's two starts (customers' lines and messages are not shown)"
  cat "$D"/*.log | grep '^t=' | sort -s -t= -k2,2n |
    grep -E ' leader in term |change|refused "|restarts from| follower in term 0'
  cat "$D"/*.log | grep '^at the end'
  echo "# tom's disk when his process started again (lab/out/ch06/udp/data/tom.wal): the first 6 records and the last 2, of $(wc -l <"$D/tom-at-restart.wal" | tr -d ' ')"
  head -6 "$D/tom-at-restart.wal"
  echo "..."
  tail -2 "$D/tom-at-restart.wal"
} >"$U"
for n in 1 2 3 4; do port_free "$(port peer "$n")"; done

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.6\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
B=$RAW/$CH-byhand.txt
grep -q '^§6.5 four shops: a majority is 4 / 2 + 1 = 3$' "$B"
V=$RAW/$CH-forgot-vote.txt
grep -q '^3 leader(s) elected: ruth in term 1 at t=0.420; tom in term 1 at t=0.450; ruth in term 2 at t=0.940$' "$V"
grep -q '^key 1: ruth 5, tom 7, alan 5$' "$V"
grep -q '^t=0.360 alan     on disk: term 1; vote none; vote ruth$' "$V"
grep -q "^t=0.390 alan     refused tom's vote: voted for ruth in term 1$" "$RAW/$CH-refused-second-vote.txt"
grep -q '^key 1: ruth 5, tom 5, alan 5$' "$V"
FL=$RAW/$CH-flood.txt
grep -q '^t=2.300 alan     restarts from 17 records on its disk: term 1, voted for alan, lines 1 to 15, the last from term 1; election timer 272 ms$' "$FL"
grep -q '^key 2: ruth 20, tom 20, alan 20$' "$FL"
S=$RAW/$CH-stock-take.txt
grep -q '^t=4.311 alan     installs tom.s snapshot: lines 1 to 60 (term 1), 3 key(s); its ledger now starts after it$' "$S"
grep -q '^  snapshot 60 1 {"shops":{"learners":\[\],"voters":\["ruth","tom","alan"\]},"store":\[\[1,3\],\[2,28\],\[3,28\]\]}$' "$S"
C=$RAW/$CH-refused-change.txt
grep -q '^t=2.010 tom      refused "jess becomes a voter": the change at line 32 is not committed yet$' "$C"
grep -q '^t=2.121 tom      refused "jess becomes a voter": jess holds lines to 0, the committed lines go to 32: not caught up$' "$C"
grep -q '^t=2.612 tom      change done: jess becomes a voter (line 47)$' "$C"
grep -q '^t=2.513 tom      commit index 43 -> 44: line 44, from term 1, is on tom, alan, ruth$' "$RAW/$CH-jess-joins.txt"
T=$RAW/$CH-two-changes.txt
grep -q '^t=2.219 jess     removes lines 2 to 5 (t2 t2 (shops ruth alan jess) t3 t3): line 2 conflicts with ruth.s, from term 1$' "$T"
grep -q '^key 2: ruth none, tom none, alan 7, jess 7$' "$T"
O=$RAW/$CH-refused-own-term-first.txt
grep -q '^t=0.411 jess     refused "tom leaves": no line of term 2 is committed yet$' "$O"
grep -q "^t=0.941 tom      refused ruth's vote: its last line (2, term 2) is more up to date than ruth's (2, term 1)$" "$O"
# measured: present, never compared with a number
grep -q '^median of the [0-9]* runs: no sync [0-9]* µs, sync_all [0-9]* µs a record$' "$F"
grep -q "^valid in [0-9]* of $MAELSTROM_TRIES runs$" "$M"
if grep -q '^run [0-9]*: exit status 1;' "$M"; then
  echo "$CH: Maelstrom found the Raft store invalid ($(rel "$M"))" >&2
  exit 1
fi
[ "$kill_status" != 0 ] && grep -q 'Must be one of partition' "$K"
grep -q 'added as learner' "$EL"
grep -q 'can only promote a learner member which is in sync with leader' "$EL"
grep -q 'promoted in cluster' "$EL"
[ "$(grep -c '^at the end' "$U")" = 4 ]
grep -q '^t=[0-9.]* tom      restarts from [0-9]* records on its disk: term [1-9][0-9]*, voted for [a-z]*, lines 1 to [0-9]*' "$U"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
