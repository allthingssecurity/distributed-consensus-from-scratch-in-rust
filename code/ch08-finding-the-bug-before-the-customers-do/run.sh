#!/bin/sh
# Chapter 8, "Finding the bug before the customers do": every run the
# chapter quotes, saved into results/raw/ch08-*.txt and checked. From the
# top of the book:
#   sh code/ch08-finding-the-bug-before-the-customers-do/run.sh
#   RESULTS=/some/scratch sh code/ch08-finding-the-bug-before-the-customers-do/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh) for TLC, and the network once, to fetch Ongaro's
# raft.tla at its pinned commit into code/lab/cache/.
# The hunt's runs are exact: its seeds are the numbers it names (1, 2, 3,
# ...), each run is the seed's, and they are checked line by line.
# Measured and recorded, never checked against a number: the hunt's seeds
# a second, TLC's times, and the two runs of Ongaro's raft.tla (one in
# simulation mode, one exhaustive run stopped after 75 seconds). TLC's
# state counts and verdicts for the book's own spec are exact and checked.
# About 4 minutes.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch08
RAW=$RESULTS/raw
TLC_DIR=$OUT/$CH/tlc
export TLC_DIR
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
lab_ready
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# hunt NAME ARGS...: one `quorate hunt` into results/raw/ch08-NAME.txt.
hunt() {
  _name=$1
  shift
  { header "cargo run -q --release -- hunt $* (in code/)"
    echo "# the hunt's seeds are the numbers on its command line; QUORATE_SEED is not used"
    "$QUORATE" hunt "$@"; } >"$RAW/$CH-$_name.txt"
}
# §8.3: chapter 7's PreVote, put back, over 5,000 seeds; the first seed that
# stalls, shrunk; the stall's trace after the faults stop
hunt hunt-gap --seeds 1..5000 --plant prevote-gap
hunt seed-228-gap --seed 228 --plant prevote-gap
hunt stall-trace --seed 228 --keep 1,2,3,5,7,8,11 --plant prevote-gap --trace 6100..6210
# §8.4: the fix; the same schedule, then the same 5,000 seeds
hunt fixed-trace --seed 228 --keep 1,2,3,5,7,8,11 --trace 6270..6500
hunt fixed-228 --seed 228 --keep 1,2,3,5,7,8,11
hunt hunt --seeds 1..5000
# §8.5: the planted bug
hunt hunt-twice --seeds 1..500 --plant vote-twice
hunt seed-3-twice --seed 3 --plant vote-twice
hunt twice-trace --seed 3 --keep 2 --plant vote-twice --trace 300..400
# Your turn 8.Y1: another range of seeds
hunt hunt-more --seeds 5001..6000 --plant prevote-gap
hunt seed-5576-gap --seed 5576 --plant prevote-gap
hunt hunt-more-fixed --seeds 5001..6000

# §8.2: how fast the hunt runs, 1,000 seeds, RUNS times (measured)
{ header "cargo run -q --release -- hunt --seeds 1..1000 (in code/), timed"
  measured_header
  timed_header "$RUNS"
  timeit "$RUNS" "$QUORATE" hunt --seeds 1..1000
} >"$RAW/$CH-hunt-speed.txt"

# --- TLA+: the book's election spec, as the rules stand and with the bug ---
T=$HERE/tla
# tlc NAME ARGS...: TLC's output through strip_paths, with its exit status
tlc() {
  _name=$1
  shift
  set +e
  sh "$LAB/tlc.sh" "$@" >"$OUT/$CH/$_name.out" 2>&1
  echo $? >"$OUT/$CH/$_name.status"
  set -e
}
(cd "$T" && tlc election -config Election.cfg Election.tla)
(cd "$T" && tlc vote-twice -config ElectionVoteTwice.cfg Election.tla)
for n in election vote-twice; do
  cfg=Election.cfg
  [ "$n" = vote-twice ] && cfg=ElectionVoteTwice.cfg
  { header "sh ../../lab/tlc.sh -config $cfg Election.tla (in code/ch08-finding-the-bug-before-the-customers-do/tla/)" \
      "$T/Election.tla" "$T/$cfg"
    referee_header
    measured_header
    if [ "$n" = vote-twice ]; then
      echo "# TLC's exit status $(cat "$OUT/$CH/$n.status"); exact: the verdict, the depth and the 9-state trace; measured: the dates and times, and the state counts printed when the violation is found (with two workers, how far the search has got depends on scheduling); paths through strip_paths"
    else
      echo "# TLC's exit status $(cat "$OUT/$CH/$n.status"); exact: the verdict, the state counts and depth; measured: the dates and times; paths through strip_paths"
    fi
    grep -v -e '^Parsing file' -e '^Semantic processing' -e '^Linting of module' "$OUT/$CH/$n.out" | strip_paths
  } >"$RAW/$CH-tlc-$n.txt"
done

# --- Ongaro's raft.tla: fetched at its pinned commit, simulation mode, then
# an exhaustive run stopped after 75 seconds (both measured) ---
R=$OUT/$CH/raft-tla
sh "$HERE/raft-tla/fetch-raft-tla.sh" >"$OUT/$CH/fetch-raft-tla.out"
(cd "$R" && tlc raft-simulate -config MCraft.cfg MCraft.tla -simulate num=1000 -depth 60 -seed 1)
(cd "$R" && set +e && perl -e 'alarm shift; exec @ARGV' 75 sh "$LAB/tlc.sh" -config MCraft.cfg MCraft.tla \
  >"$OUT/$CH/raft-exhaustive.out" 2>&1; echo $? >"$OUT/$CH/raft-exhaustive.status") 2>/dev/null
{ header "sh ../../lab/tlc.sh -config MCraft.cfg MCraft.tla -simulate num=1000 -depth 60 -seed 1 (in code/lab/out/ch08/raft-tla/), then the same without -simulate, stopped after 75 s" \
    "$R/raft.tla" "$R/MCraft.tla" "$R/MCraft.cfg"
  referee_header
  measured_header
  cat "$OUT/$CH/fetch-raft-tla.out"
  echo "# simulation mode: TLC's exit status $(cat "$OUT/$CH/raft-simulate.status")"
  grep -v -e '^Parsing file' -e '^Semantic processing' -e '^Linting of module' "$OUT/$CH/raft-simulate.out" | strip_paths
  echo "# exhaustive: stopped by an alarm after 75 s (exit status $(cat "$OUT/$CH/raft-exhaustive.status")); TLC's lines up to then"
  grep -v -e '^Parsing file' -e '^Semantic processing' -e '^Linting of module' "$OUT/$CH/raft-exhaustive.out" | strip_paths
} >"$RAW/$CH-raft-tla.txt"
# the stopped run leaves its states/ behind: delete it (about 120 MB)
rm -rf "$TLC_DIR/states" "$TLC_DIR/tmp" "$TLC_DIR/spec"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.8\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
grep -q '^§8.2 a sweep: 5000 seeds × 10 s = 50000 s of shop time, about 13.9 hours$' "$RAW/$CH-byhand.txt"
G=$RAW/$CH-hunt-gap.txt
grep -q '^5000 seeds, 7247956 events: 4986 passed, 14 broke a rule$' "$G"
grep -q '^  liveness              14 (first: seed 228)$' "$G"
grep -q '^  election safety       0$' "$G"
S=$RAW/$CH-seed-228-gap.txt
grep -q '^liveness broken at t=9.055: no leader that every running shop follows by t=9.000; alan pre-candidate in term 1, last line (9, term 1); ruth down; tom pre-candidate in term 3, last line (3, term 1)$' "$S"
grep -q '^shrunk in 18 runs: 7 of 11 fault(s) still break liveness:$' "$S"
grep -q '^replay: quorate hunt --seed 228 --keep 1,2,3,5,7,8,11 --plant prevote-gap$' "$S"
grep -q '^t=6.193 tom      refused alan.s pre-vote: term 7 is not after its term 7$' "$RAW/$CH-stall-trace.txt"
grep -q '^t=6.139 alan     refused tom.s pre-vote: its last line (2, term 5) is more up to date than tom.s (0, term 0)$' "$RAW/$CH-stall-trace.txt"
grep -q '^t=6.284 alan     term 5 -> 8: follower$' "$RAW/$CH-fixed-trace.txt"
grep -q '^t=6.480 alan     leader in term 9 with votes from alan, tom$' "$RAW/$CH-fixed-trace.txt"
grep -q '^every rule held$' "$RAW/$CH-fixed-228.txt"
grep -q '^5000 seeds, 7255802 events: 5000 passed, 0 broke a rule$' "$RAW/$CH-hunt.txt"
W=$RAW/$CH-hunt-twice.txt
grep -q '^500 seeds, 561649 events: 377 passed, 123 broke a rule$' "$W"
grep -q '^  election safety       123 (first: seed 3)$' "$W"
grep -q '^election safety broken at t=0.399: ruth and tom are both leaders in term 1$' "$RAW/$CH-seed-3-twice.txt"
grep -q '^shrunk in 5 runs: 1 of 4 fault(s) still break election safety:$' "$RAW/$CH-seed-3-twice.txt"
grep -q '^t=0.322 tom      votes for ruth as well (planted bug; voted for tom in term 1)$' "$RAW/$CH-twice-trace.txt"
grep -q '^  liveness              3 (first: seed 5576)$' "$RAW/$CH-hunt-more.txt"
grep -q '^shrunk in 14 runs: 4 of 10 fault(s) still break liveness:$' "$RAW/$CH-seed-5576-gap.txt"
grep -q '^   6  tom crashes at t=1.534 and stays down$' "$RAW/$CH-seed-5576-gap.txt"
grep -q '^1000 seeds, 1438481 events: 1000 passed, 0 broke a rule$' "$RAW/$CH-hunt-more-fixed.txt"
grep -q '^# wall: median ' "$RAW/$CH-hunt-speed.txt"
E=$RAW/$CH-tlc-election.txt
[ "$(cat "$OUT/$CH/election.status")" = 0 ]
grep -q '^Model checking completed. No error has been found.$' "$E"
grep -q '^243445 states generated, 48393 distinct states found, 0 states left on queue.$' "$E"
grep -q '^The depth of the complete state graph search is 19.$' "$E"
V=$RAW/$CH-tlc-vote-twice.txt
[ "$(cat "$OUT/$CH/vote-twice.status")" = 12 ]
grep -q '^Error: Invariant ElectionSafety is violated.$' "$V"
grep -q '^State 9: ' "$V"
if grep -q '^State 10: ' "$V"; then
  echo "$CH: TLC's trace is longer than 9 states ($(rel "$V"))" >&2
  exit 1
fi
grep -q '^raft.tla at 6ecbdbcf1bcd: 471 lines' "$RAW/$CH-raft-tla.txt"
grep -q '^# simulation mode: TLC.s exit status 0$' "$RAW/$CH-raft-tla.txt"
grep -q '^Progress: [0-9,]* states checked, 2000 traces generated' "$RAW/$CH-raft-tla.txt"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
