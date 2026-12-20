#!/bin/sh
# Chapter 5, "The ledger": every run the chapter quotes, saved into
# results/raw/ch05-*.txt and checked. From the top of the book:
#   sh code/ch05-the-ledger/run.sh
#   RESULTS=/some/scratch sh code/ch05-the-ledger/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh) for Maelstrom 0.2.4. Simulated runs use the book's
# seed (env.sh: QUORATE_SEED=swaledale) and are checked line by line.
# Maelstrom's lin-kv runs pick their own timing and partitions: each run's
# verdict is recorded, and the check is only that none was invalid. The
# three `quorate raft` processes on this Mac are timed: their waits are
# recorded, never checked against a number. About 8 minutes.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch05
RAW=$RESULTS/raw
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
lab_ready
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")
BIN=$(dirname "$QUORATE")

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch05-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim append --scenario append
sim repair --scenario repair
sim figure-8 --scenario figure-8
sim far-writes --scenario far-writes

# extract NAME SCENARIO WHAT PATTERN: the lines of a run that show one refusal
extract() {
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim --scenario $2 (in code/)"
    echo "# shown: $3, from results/raw/$CH-$2.txt"
    grep -E "$4" "$RAW/$CH-$2.txt"
  } >"$RAW/$CH-refused-$1.txt"
}
# The consistency check: tom's ledger holds line 3 from term 1, the new
# leader's from term 2.
extract mismatch repair "the leader's first AppendEntries to tom, his refusal, and the repair" \
  "^t=0\.384 tom|^t=0\.444 alan|^t=0\.504 tom"
# The commit rule: line 2, from term 2, on two shops, held back in term 5.
extract own-term figure-8 "the first run: ruth hears that tom holds line 2" \
  "^t=0\.629 ruth"

# --- Maelstrom lin-kv: the Raft store, partitions every 3 seconds ---
MAELSTROM_TRIES=${MAELSTROM_TRIES:-5}
# shellcheck disable=SC2086
maelstrom_run() {
  _i=$1
  set +e
  sh "$LAB/maelstrom.sh" test -w lin-kv --bin "$BIN/quorate-kv" $LIN_KV_FLAGS \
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
{ header "sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv $LIN_KV_FLAGS (in code/), $MAELSTROM_TRIES runs"
  referee_header
  measured_header
  echo "# shown: run 1's results map from Maelstrom's standard output to the end; then each run's verdict line and exit status"
  sed -n '/jepsen.core {:perf/,$p' "$OUT/$CH/lin-kv-1.out"
  echo "# every run:"
  i=0
  while [ "$i" -lt "$MAELSTROM_TRIES" ]; do
    i=$((i + 1))
    v=$(grep -E '^(Everything looks good|Analysis invalid|Errors occurred)' "$OUT/$CH/lin-kv-$i.out" | tail -1)
    ok=$(grep -m 1 ':ok-fraction' "$OUT/$CH/lin-kv-$i.out" | sed 's/.*:ok-fraction \([0-9.]*\).*/\1/')
    echo "run $i: exit status $(cat "$OUT/$CH/lin-kv-$i.status"); ${v:-no verdict line}; ok-fraction ${ok:-?}"
  done
  n_ok=$(cat "$OUT/$CH"/lin-kv-*.status | grep -c '^0$' || true)
  echo "valid in $n_ok of $MAELSTROM_TRIES runs"
} >"$M"

# --- the same store with no nemesis: chapter 3's naive store failed this
# run 3 times in 10 with no cut at all (results/raw/ch03-maelstrom-lin-kv-3-
# tries.txt). Tried LIN_KV_QUIET_TRIES times (default 3); every verdict is
# recorded, and none may be invalid. ---
QUIET_TRIES=${LIN_KV_QUIET_TRIES:-3}
QUIET_FLAGS="--node-count 3 --concurrency 2n --rate 50 --time-limit 30"
i=0
while [ "$i" -lt "$QUIET_TRIES" ]; do
  i=$((i + 1))
  set +e
  # shellcheck disable=SC2086
  sh "$LAB/maelstrom.sh" test -w lin-kv --bin "$BIN/quorate-kv" $QUIET_FLAGS \
    >"$OUT/$CH/quiet-$i.out" 2>"$OUT/$CH/quiet-$i.err"
  echo "$?" >"$OUT/$CH/quiet-$i.status"
  set -e
done
Q=$RAW/$CH-lin-kv-no-nemesis.txt
{ header "sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-kv $QUIET_FLAGS (in code/), $QUIET_TRIES runs"
  referee_header
  measured_header
  echo "# no nemesis: the network is never cut"
  echo "# shown: each run's verdict line, exit status, ok-fraction and request count; then run 1's results map from Maelstrom's standard output to the end"
  i=0
  while [ "$i" -lt "$QUIET_TRIES" ]; do
    i=$((i + 1))
    v=$(grep -E '^(Everything looks good|Analysis invalid|Errors occurred)' "$OUT/$CH/quiet-$i.out" | tail -1)
    ok=$(grep -m 1 ':ok-fraction' "$OUT/$CH/quiet-$i.out" | sed 's/.*:ok-fraction \([0-9.]*\).*/\1/')
    count=$(grep -m 1 ':count [0-9]*' "$OUT/$CH/quiet-$i.out" | sed 's/.*:count \([0-9]*\).*/\1/')
    echo "run $i: exit status $(cat "$OUT/$CH/quiet-$i.status"); ${v:-no verdict line}; ok-fraction ${ok:-?}; ${count:-?} requests"
  done
  n_ok=$(cat "$OUT/$CH"/quiet-*.status | grep -c '^0$' || true)
  echo "valid in $n_ok of $QUIET_TRIES runs"
  echo "# run 1:"
  sed -n '/jepsen.core {:perf/,$p' "$OUT/$CH/quiet-1.out"
} >"$Q"

# --- quorate raft: three processes on 127.0.0.1, ports 4721 to 4723 ---
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
for n in 1 2 3; do
  if ! port_free "$(port peer "$n")"; then
    echo "$CH: port $(port peer "$n") is taken; is an earlier run still going?" >&2
    exit 1
  fi
done
PEERS=ruth=$(addr peer 1),tom=$(addr peer 2),alan=$(addr peer 3)
D=$OUT/$CH/udp
rm -rf "$D"
mkdir -p "$D"
start=$(( $(now_ms) + 1000 ))
n=0
for shop in ruth tom alan; do
  n=$((n + 1))
  QUORATE_LISTEN=$(addr peer "$n") QUORATE_PEERS=$PEERS \
    nice -n "$NICE" "$QUORATE" raft --start-at "$start" --until 12 --prefer ruth --writes 1000 \
    >"$D/$shop.log" 2>"$D/$shop.err" &
done
wait
# waits: each shop's "answers customer's request N after T ms" lines, as
# a median, the fastest and the slowest
waits() {
  for shop in ruth tom alan; do
    grep "^t=[0-9.]* *$shop  *answers customer's request" "$1" | sed 's/.* after \([0-9]*\) ms$/\1/' |
      sort -n | awk -v s="$shop" '{ t[NR] = $1 }
        END { if (NR) printf "%s: %d answers, median %d ms, fastest %d ms, slowest %d ms\n", s, NR, t[int((NR + 1) / 2)], t[1], t[NR]
              else printf "%s: no answers\n", s }'
  done
}
cat "$D"/*.log | grep '^t=' | sort -s -t= -k2,2n >"$D/trace"
{ header "QUORATE_SEED=$QUORATE_SEED QUORATE_LISTEN=127.0.0.1:472N QUORATE_PEERS=$PEERS cargo run -q --release -- raft --start-at START --until 12 --prefer ruth --writes 1000, once for each N (in code/)"
  measured_header
  echo "# quorate raft's defaults: election timeout 1000..2000 ms (ruth's 500..999 ms), heartbeat 100 ms, PreVote and CheckQuorum on"
  echo "# the three traces as one, in time order (heartbeats are not shown)"
  cat "$D/trace"
  cat "$D"/*.log | grep '^at the end'
  echo "# each shop's customer, answered:"
  waits "$D/trace"
} >"$RAW/$CH-udp.txt"
for n in 1 2 3; do port_free "$(port peer "$n")"; done

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.5\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
B=$RAW/$CH-byhand.txt
grep -q '^§5.4 five shops, 9, 7, 7, 5, 3: the 3rd highest: line 7$' "$B"
grep -q '^G5.3 395 + 96.5 = 491.5 ms$' "$B"
A=$RAW/$CH-append.txt
grep -q '^t=1.120 tom      answers customer.s request 1 after 120 ms$' "$A"
grep -q '^t=1.540 alan     answers customer.s request 2 after 240 ms$' "$A"
grep -q '^t=1.840 ruth     to customer: it is 4$' "$A"
grep -q '^alan          t1   t1   t1   t1     commit 4$' "$A"
R=$RAW/$CH-refused-mismatch.txt
grep -q "^t=0.384 tom      refused alan's append: its line 3 is from term 1, not term 2$" "$R"
grep -q "^t=0.504 tom      removes lines 3 to 4 (t1 t1): line 3 conflicts with alan's, from term 2$" "$R"
grep -q '^t=0.444 alan     commit index 0 -> 4: line 4, from term 3, is on alan, ruth$' "$RAW/$CH-repair.txt"
O=$RAW/$CH-refused-own-term.txt
grep -q '^t=0.629 ruth     line 2 is on ruth, tom, but it is from term 2, not term 5: the commit index stays 0$' "$O"
F=$RAW/$CH-figure-8.txt
grep -q '^line 2 at the end: ruth t3, tom t3, alan t3$' "$F"
grep -q '^line 2 at the end: ruth t2, tom t2, alan t2$' "$F"
grep -q '^t=0.749 ruth     commit index 0 -> 3: line 3, from term 5, is on ruth, tom$' "$F"
W=$RAW/$CH-far-writes.txt
grep -q '^  ruth: 7 answers, median 100 ms, fastest 99 ms, slowest 103 ms$' "$W"
grep -q '^  tom: 6 answers, median 508 ms, fastest 498 ms, slowest 529 ms$' "$W"
grep -q '^never answered: alan request 8, ruth request 8, tom request 8, alan request 9$' "$W"
# Maelstrom: every run recorded; none may be invalid
grep -q "^valid in [0-9]* of $MAELSTROM_TRIES runs$" "$M"
if grep -q '^run [0-9]*: exit status 1;' "$M"; then
  echo "$CH: Maelstrom found the Raft store invalid ($(rel "$M"))" >&2
  exit 1
fi
grep -q "^valid in [0-9]* of $QUIET_TRIES runs$" "$Q"
if grep -q '^run [0-9]*: exit status 1;' "$Q"; then
  echo "$CH: Maelstrom found the Raft store invalid with no nemesis ($(rel "$Q"))" >&2
  exit 1
fi
# the Mac's three processes: the run reached its end on every shop
[ "$(grep -c '^at the end' "$RAW/$CH-udp.txt")" = 3 ]
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
