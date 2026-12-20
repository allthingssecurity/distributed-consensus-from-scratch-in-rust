#!/bin/sh
# Chapter 10, "Gary fiddles the ledger": every run the chapter quotes,
# saved into results/raw/ch10-*.txt and checked. From the top of the book:
#   sh code/ch10-gary-fiddles-the-ledger/run.sh
#   RESULTS=/some/scratch sh code/ch10-gary-fiddles-the-ledger/run.sh
# (a verify run: the book's results/raw stays as it is). Needs no lab, no
# Java and no ports: every run is the seeded simulator.
# Exact and checked: the scenarios (seed swaledale), the hunt's counts and
# shrunk schedules (its seeds are the numbers it names), the by-hand
# numbers. Recorded, never checked against a number: the hunt's speed.
# About a minute.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch10
RAW=$RESULTS/raw
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "cargo test -q --release -- bft:: vendor:: --list (in code/): the chapter's tests by name"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" --lib -- --list 2>/dev/null |
    grep -E '^(bft|vendor)::' | sort
} >"$RAW/$CH-tests-named.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch10-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim ledger --scenario ledger
sim gary-lies --scenario gary-lies
sim chain --scenario chain
sim dag --scenario dag

# extract NAME SCENARIO WHAT PATTERN: the lines of a run that show one refusal
extract() {
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim --scenario $2 (in code/)"
    echo "# shown: $3, from results/raw/$CH-$2.txt"
    grep -E "$4" "$RAW/$CH-$2.txt"
  } >"$RAW/$CH-refused-$1.txt"
}
# A message whose tag does not check: gary changes his commit to alan
# after tagging it.
extract tag gary-lies "gary's commit to alan, changed after its tag was made, and alan's refusal" \
  '^t=0\.1[28]0 (gary|alan) .*(after tagging|message 21 to alan|tag does not check)'
# One proposal per view and slot: gary's second pre-prepare to ruth.
extract second gary-lies "gary's two pre-prepares to ruth for slot 1 and her refusal of the second" \
  '^t=0\.0[06]0 (gary|ruth) .*(message [12] to ruth|second pre-prepare)'

# hunt NAME ARGS...: one `quorate hunt --protocol pbft` into
# results/raw/ch10-NAME.txt.
hunt() {
  _name=$1
  shift
  { header "cargo run -q --release -- hunt --protocol pbft $* (in code/)"
    echo "# the hunt's seeds are the numbers on its command line; QUORATE_SEED is not used"
    "$QUORATE" hunt --protocol pbft "$@"; } >"$RAW/$CH-$_name.txt"
}
# §10.4: PBFT with a liar, then with a quorum of 2f; seed 1 shrunk, and
# the slot where its shops part
hunt hunt --seeds 1..1000
hunt hunt-2f --seeds 1..1000 --plant quorum-2f
hunt hunt-2f-100 --seeds 1..100 --plant quorum-2f
hunt seed-1-2f --seed 1 --plant quorum-2f
hunt seed-1-2f-trace --seed 1 --keep '' --plant quorum-2f --trace 3583..3606

# §10.4: how fast the hunt runs, 200 seeds, RUNS times (measured)
{ header "cargo run -q --release -- hunt --protocol pbft --seeds 1..200 (in code/), timed"
  measured_header
  timed_header "$RUNS"
  timeit "$RUNS" "$QUORATE" hunt --protocol pbft --seeds 1..200
} >"$RAW/$CH-hunt-speed.txt"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.10\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
T=$RAW/$CH-tests-named.txt
grep -q '^bft::auth::tests::hmac_sha256_rfc_4231_cases: test$' "$T"
grep -q '^bft::auth::tests::sha256_fips_180_4_examples: test$' "$T"
grep -q '^vendor::hmac::tests::rfc4231_cases: test$' "$T"
B=$RAW/$CH-byhand.txt
grep -q '^§10.1 n = 4, f = 1: wait for n - f = 3; two groups of 3 share at least 3 + 3 - 4 = 2 shops, at least 2 - 1 = 1 correct$' "$B"
grep -q '^§10.1 n = 3, f = 1: wait for n - f = 2; two groups of 2 share at least 2 + 2 - 3 = 1 shop, which may be the liar$' "$B"
grep -q '^§10.3 ledger, n = 4: request 1, pre-prepare n - 1 = 3, prepare (n - 1) × (n - 1) = 9, commit n × (n - 1) = 12: 25 messages$' "$B"
grep -q '^§10.4 quorum 2f + 1 = 3: two quorums share at least 3 + 3 - 4 = 2 shops; quorum 2f = 2: at least 2 + 2 - 4 = 0$' "$B"
grep -q 'b2, b3, b5 commit at 1220 ms (t=1.220)$' "$B"
L=$RAW/$CH-ledger.txt
grep -q '^t=0.060 ruth     primary of view 0: alan.1 flour = 12 goes in slot 1$' "$L"
grep -q '^t=0.240 alan     to customer: written: alan.1 flour = 12, on line 1$' "$L"
[ "$(grep -c 'message [0-9]* to ' "$L")" = 25 ]
[ "$(grep -c 'writes line 1: alan.1 flour = 12 (3 matching commits)$' "$L")" = 4 ]
grep -q '^refused: nothing$' "$L"
G=$RAW/$CH-gary-lies.txt
grep -q '^  ruth     1: flour = 12; 2: eggs = 30$' "$G"
grep -q '^  alan     1: flour = 12; 2: eggs = 30$' "$G"
grep -q '^  jess     1: (blank); 2: eggs = 30$' "$G"
grep -q '^refused: second pre-prepare 1, tag 1$' "$G"
grep -q '^t=0.720 alan     writes line 1: gary.1 flour = 12 (3 matching commits)$' "$G"
grep -q "^t=0.180 alan     refused gary's message: its tag does not check against the key alan shares with gary$" "$RAW/$CH-refused-tag.txt"
grep -q "^t=0.060 ruth     refused gary's second pre-prepare for view 3, slot 1: it already holds gary.1 flour = 12 (digest f69da4a0), not gary.1 flour = 14 (digest 6c527024)$" "$RAW/$CH-refused-second.txt"
C=$RAW/$CH-chain.txt
grep -q '^t=0.360 ruth     commits b1: b1, b2 and b3 are certified, views 1, 2 and 3 in a row$' "$C"
grep -q '^t=0.360 gary     gary keeps back its proposal for view 4$' "$C"
grep -q '^t=0.860 ruth     view 4: no certificate after 500 ms, on to view 5$' "$C"
grep -q '^t=1.220 ruth     commits b2, b3, b5: b5, b6 and b7 are certified, views 5, 6 and 7 in a row$' "$C"
[ "$(grep -c '^  [a-z]* *view 8; locked on b6; committed: b1 flour = 12, b2 oats = 5, b3 eggs = 30, b5 flour = 11$' "$C")" = 4 ]
D=$RAW/$CH-dag.txt
grep -q "refused gary's second block for round 1" "$D"
[ "$(sed -n '/^the order at each shop:$/,$p' "$D" | tail -n +2 | cut -c 12- | sort -u | wc -l | tr -d ' ')" = 1 ]
[ "$(grep -c 'commits anchor ruth/2 (2 votes in round 3)' "$D")" = 4 ]
[ "$(grep -c 'commits anchor alan/4 (2 votes in round 5)' "$D")" = 4 ]
H=$RAW/$CH-hunt.txt
grep -q '^1000 seeds, 2052161 events: 1000 passed, 0 broke a rule$' "$H"
grep -q '^gary was the primary in 268 seeds and lied in 88441 messages; 0 of the seeds that broke a rule had him as the primary$' "$H"
P=$RAW/$CH-hunt-2f.txt
grep -q '^1000 seeds, 1473400 events: 851 passed, 149 broke a rule$' "$P"
grep -q '^gary was the primary in 268 seeds and lied in 53735 messages; 149 of the seeds that broke a rule had him as the primary$' "$P"
grep -q '^  agreement  149 (first: seed 1)$' "$P"
grep -q '^  liveness   0$' "$P"
P=$RAW/$CH-hunt-2f-100.txt
grep -q '^100 seeds, 137934 events: 88 passed, 12 broke a rule$' "$P"
grep -q '^gary was the primary in 28 seeds and lied in 5264 messages; 12 of the seeds that broke a rule had him as the primary$' "$P"
S=$RAW/$CH-seed-1-2f.txt
grep -q '^agreement broken: line 4: alan wrote eggs = 64 (gary), jess wrote eggs = 67 (gary)$' "$S"
grep -q '^shrunk in 1 runs: 0 of 1 network fault(s) still break agreement$' "$S"
grep -q "^replay: cargo run -q --release -- hunt --protocol pbft --seed 1 --keep '' --plant quorum-2f$" "$S"
grep -q '^t=3.603 jess     writes line 17: gary.6 eggs = 48 (3 matching commits)$' "$RAW/$CH-seed-1-2f-trace.txt"
grep -q '^t=3.605 alan     writes line 17: gary.6 eggs = 45 (3 matching commits)$' "$RAW/$CH-seed-1-2f-trace.txt"
grep -q '^# wall: median ' "$RAW/$CH-hunt-speed.txt"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
