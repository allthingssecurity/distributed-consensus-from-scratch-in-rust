#!/bin/sh
# Chapter 9, "Market day": every run the chapter quotes, saved into
# results/raw/ch09-*.txt and checked. From the top of the book:
#   sh code/ch09-market-day/run.sh
#   RESULTS=/some/scratch sh code/ch09-market-day/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh) for Maelstrom. Uses no ports of its own.
# Exact and checked: the simulator's scenarios (seed swaledale), the
# hunt's counts and shrunk schedules (its seeds are the numbers it names),
# the by-hand numbers. Recorded, never checked against a number: the
# hunt's speed and Maelstrom's runs (the JVM's timing decides how its
# requests interleave), whose verdicts are listed as they came.
# The world lab's session is its own script, world-run.sh, never run here.
# About 5 minutes.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch09
RAW=$RESULTS/raw
MAELSTROM_DIR=$OUT/$CH/maelstrom
export MAELSTROM_DIR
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

# sim NAME [ARGS...]: one simulated run into results/raw/ch09-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim market --scenario market
sim market-accord --scenario market-accord
sim market-crash --scenario market-crash
sim market-recover --scenario market-recover
sim market-far --scenario market-far

# hunt NAME ARGS...: one `quorate hunt --protocol epaxos` into
# results/raw/ch09-NAME.txt.
hunt() {
  _name=$1
  shift
  { header "cargo run -q --release -- hunt --protocol epaxos $* (in code/)"
    echo "# the hunt's seeds are the numbers on its command line; QUORATE_SEED is not used"
    "$QUORATE" hunt --protocol epaxos "$@"; } >"$RAW/$CH-$_name.txt"
}
# §9.7: EPaxos* as it is; a PreAcceptOK that repeats the leader's deps;
# a ValidateOK that names nothing against, over two ranges
hunt hunt --seeds 1..1000
hunt hunt-agree --seeds 1..300 --plant agree-anyway
hunt seed-6-agree --seed 6 --plant agree-anyway
hunt hunt-novalid --seeds 1..2000 --plant no-validation
hunt hunt-novalid-more --seeds 5001..6000 --plant no-validation
hunt seed-5175-novalid --seed 5175 --plant no-validation
# Your turn 9.Y2: the shrunk schedule, with the plant and without
hunt seed-5175-keep --seed 5175 --keep 1,3,5 --plant no-validation
hunt seed-5175-fixed --seed 5175 --keep 1,3,5

# §9.7: how fast the hunt runs, 1,000 seeds, RUNS times (measured)
{ header "cargo run -q --release -- hunt --protocol epaxos --seeds 1..1000 (in code/), timed"
  measured_header
  timed_header "$RUNS"
  timeit "$RUNS" "$QUORATE" hunt --protocol epaxos --seeds 1..1000
} >"$RAW/$CH-hunt-speed.txt"

# --- Maelstrom lin-kv on five shops under partitions, TRIES times ---
TRIES=${MAELSTROM_TRIES:-3}
FLAGS="--node-count 5 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3"
rm -rf "$MAELSTROM_DIR"
mkdir -p "$MAELSTROM_DIR"
i=0
while [ "$i" -lt "$TRIES" ]; do
  i=$((i + 1))
  # one JVM at a time: wait for any other Maelstrom run on this Mac
  while pgrep -f maelstrom.jar >/dev/null 2>&1; do sleep 5; done
  set +e
  # shellcheck disable=SC2086
  sh "$LAB/maelstrom.sh" test -w lin-kv --bin "$BIN/quorate-epaxos-kv" $FLAGS \
    >"$OUT/$CH/try-$i.out" 2>"$OUT/$CH/try-$i.err"
  echo $? >"$OUT/$CH/try-$i.status"
  set -e
  ls -d "$MAELSTROM_DIR"/store/lin-kv/2* | sort | tail -1 >"$OUT/$CH/try-$i.dir"
done
M=$RAW/$CH-lin-kv.txt
{ header "sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/quorate-epaxos-kv $FLAGS (in code/), $TRIES times, one run at a time; then cargo run -q --release -- lincheck lab/out/$CH/maelstrom/store/lin-kv/RUN/history.txt on each"
  referee_header
  measured_header
  echo "# each run: Maelstrom's exit status and verdict line, ok-fraction, the history's size, Knossos's verdict for each key (results.edn), and our checker's (chapter 7)"
  i=0
  while [ "$i" -lt "$TRIES" ]; do
    i=$((i + 1))
    d=$(cat "$OUT/$CH/try-$i.dir")
    v=$(grep -E '^(Everything looks good|Analysis invalid|Errors occurred)' "$OUT/$CH/try-$i.out" | tail -1)
    ok=$(grep -m 1 ':ok-fraction' "$OUT/$CH/try-$i.out" | sed 's/.*:ok-fraction \([0-9.]*\).*/\1/')
    k=$(perl -0ne 'while (/(\d+) \{:linearizable \{:valid\? (true|false)/g) {
      print "key $1: ", ($2 eq "true" ? "linearizable" : "not linearizable"), "; " }' "$d/results.edn" | sed 's/; $//')
    o=$("$QUORATE" lincheck "$d/history.txt" | grep -E '^(history|verdict):' | tr '\n' ';' | sed 's/;$//; s/;/; /g')
    echo "try $i: exit status $(cat "$OUT/$CH/try-$i.status"), $v"
    echo "  ok-fraction $ok; Knossos: $k"
    echo "  ours: $o"
  done
} >"$M"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.9\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
B=$RAW/$CH-byhand.txt
grep -q '^§9.1 raft, leader in london: tom (mumbai) 395 + 155 = 550 ms$' "$B"
grep -q '^§9.2 fast quorum n - e = 5 - 2 = 3; slow quorum n - f = 5 - 2 = 3$' "$B"
grep -q '^§9.6 accord fast path at ruth (london): the third nearest of 96.5, 155, 301, 395 = 301 ms$' "$B"
S=$RAW/$CH-market.txt
grep -q '^t=0.120 ruth     ruth.1: fast path, 3 of 5 agree on deps {}$' "$S"
grep -q '^t=0.120 ruth     answers customer.s request 1 after 120 ms$' "$S"
grep -q 'depend on each other: executed in name order$' "$S"
grep -q '^t=1.310 tom      answers customer.s request 1 after 310 ms$' "$S"
grep -q '^t=1.300 alan     answers customer.s request 1 after 290 ms$' "$S"
[ "$(grep -c '^  [a-z]* *ruth.1, alan.1, tom.1$' "$S")" = 5 ]
grep -q '^  verdict: linearizable$' "$S"
A=$RAW/$CH-market-accord.txt
[ "$(grep -c '^  verdict: linearizable$' "$A")" = 2 ]
grep -q '^t=1.130 tom      answers customer.s request 1 after 130 ms$' "$A"
C=$RAW/$CH-market-crash.txt
grep -q 'recovers it at ballot' "$C"
grep -q '^  verdict: linearizable$' "$C"
R=$RAW/$CH-market-recover.txt
grep -q '^t=1.120 jess     to customer: it is 10$' "$R"
grep -q '^  verdict: not linearizable (1 of 1 keys)$' "$R"
[ "$(grep -c '^  verdict: linearizable$' "$R")" = 1 ]
grep -q '^  alan     tom.1, ruth.1, jess.1, alan.1$' "$R"
F=$RAW/$CH-market-far.txt
grep -q 'unanswered 0' "$F"
if grep -E 'unanswered [1-9]' "$F"; then
  echo "$CH: a write went unanswered in market-far" >&2
  exit 1
fi
grep -q '^1000 seeds, 2408589 events: 1000 passed, 0 broke a rule$' "$RAW/$CH-hunt.txt"
grep -q '^commands committed by their own leader: 51374 on the fast path, 13605 on the slow path$' "$RAW/$CH-hunt.txt"
grep -q '^  visibility       280 (first: seed 1)$' "$RAW/$CH-hunt-agree.txt"
grep -q '^  agreement        18 (first: seed 6)$' "$RAW/$CH-hunt-agree.txt"
grep -q '^agreement broken: alan committed depot.1 as Nop, deps {}; depot as write key 1 = 54, deps {ruth.1}$' "$RAW/$CH-seed-6-agree.txt"
grep -q '^shrunk in 11 runs: 2 of 9 fault(s) still break agreement:$' "$RAW/$CH-seed-6-agree.txt"
grep -q '^2000 seeds, [0-9]* events: 2000 passed, 0 broke a rule$' "$RAW/$CH-hunt-novalid.txt"
grep -q '(first: seed 5175)$' "$RAW/$CH-hunt-novalid-more.txt"
grep -q '^shrunk in 10 runs: 3 of 7 fault(s) still break visibility:$' "$RAW/$CH-seed-5175-novalid.txt"
grep -q '^replay: cargo run -q --release -- hunt --protocol epaxos --seed 5175 --keep 1,3,5 --plant no-validation$' "$RAW/$CH-seed-5175-novalid.txt"
grep -q '^visibility broken: ruth.1 and tom.1 both write or read key 2, and neither is among the other.s deps$' "$RAW/$CH-seed-5175-keep.txt"
grep -q '^every rule held$' "$RAW/$CH-seed-5175-fixed.txt"
grep -q '^# wall: median ' "$RAW/$CH-hunt-speed.txt"
grep -q '^try 1: exit status' "$M"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
