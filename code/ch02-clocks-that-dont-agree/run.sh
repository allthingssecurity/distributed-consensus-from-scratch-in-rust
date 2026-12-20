#!/bin/sh
# Chapter 2, "Clocks that don't agree": every run the chapter quotes,
# saved into results/raw/ch02-*.txt and checked. Chapter 2 needs no
# referee (no Maelstrom, TLC or etcd) and no port: only quorate's seeded
# simulator and check, the by-hand calculator. From the top of the book:
#   sh code/ch02-clocks-that-dont-agree/run.sh
#   RESULTS=/some/scratch sh code/ch02-clocks-that-dont-agree/run.sh
# (a verify run: the book's results/raw stays as it is). Every simulated
# run is the seed's (env.sh: QUORATE_SEED=swaledale), the same on every
# machine; the tills' clocks drift by the rates the scenarios set.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch02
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
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch02-NAME.txt,
# under the command as the chapter writes it.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim receipts --scenario receipts
sim drift --scenario drift
sim lamport --scenario receipts --clock lamport
sim vector --scenario receipts --clock vector
sim set-back --scenario set-back --clock hlc
sim delayed --scenario receipts --clock vector --delay 20..300

# One seed, one run: the same seed twice prints the same lines.
"$QUORATE" sim --scenario receipts --clock vector >"$OUT/$CH/vector-again.txt"
sed -n '/^scenario /,$p' "$RAW/$CH-vector.txt" | cmp -s - "$OUT/$CH/vector-again.txt"
rm -f "$OUT/$CH/vector-again.txt"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.2\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
B=$RAW/$CH-byhand.txt
# §2.1 the receipts: tom's till puts his sale 12.57 s before ruth's
grep -q '^§2.1 tom.s receipt is earlier by 10:41:08.490 − 10:40:55.920 = 12,570 ms$' "$B"
grep -q '^t=0.090 ruth     to customer: one sack is yours \[till 10:41:08.490\]$' "$RAW/$CH-receipts.txt"
grep -q '^t=0.120 tom      to customer: one sack is yours \[till 10:40:55.920\]$' "$RAW/$CH-receipts.txt"
grep -q '^customers bought 2 sacks; there was 1$' "$RAW/$CH-receipts.txt"
# §2.2 drift: by hand and by the simulator's till clocks
grep -q '^§2.2 apart after a week: 8,400 + 4,200 = 12,600 ms$' "$B"
grep -q '^1 hour later   11:41:00.050  11:40:59.975  11:41:00.000$' "$RAW/$CH-drift.txt"
grep -q '^1 week later   10:41:08.400  10:40:55.800  10:41:00.000$' "$RAW/$CH-drift.txt"
# §2.4 Lamport: the same stamps by hand and by the simulator
grep -q '^§2.4 tom takes in message 2: the larger of 1 and 3, plus 1 = 4$' "$B"
grep -q '^§2.4 tom sells the sack: 4 + 1 = 5$' "$B"
grep -q '^t=0.120 tom      clock: max(1, 3) + 1 = 4$' "$RAW/$CH-lamport.txt"
grep -q '^t=0.120 tom      to customer: one sack is yours \[lamport 5\]$' "$RAW/$CH-lamport.txt"
grep -q '^t=0.090 ruth     to customer: one sack is yours \[lamport 4\]$' "$RAW/$CH-lamport.txt"
grep -q '^t=0.090 ruth     message 4 to alan: sold 1 \[lamport 6\]$' "$RAW/$CH-lamport.txt"
# §2.5 vector clocks: neither sale came first
grep -q '^§2.5 ruth.s sale \[ruth 3, tom 1, alan 0\] against tom.s sale \[ruth 2, tom 3, alan 0\]: ruth 3 > 2, tom 1 < 3, alan 0 = 0: neither$' "$B"
grep -q '^t=0.090 ruth     to customer: one sack is yours \[ruth 3, tom 1, alan 0\]$' "$RAW/$CH-vector.txt"
grep -q '^t=0.120 tom      to customer: one sack is yours \[ruth 2, tom 3, alan 0\]$' "$RAW/$CH-vector.txt"
grep -q '^t=0.180 alan     clock: \[ruth 5, tom 5, alan 2\]$' "$RAW/$CH-vector.txt"
# §2.6 the hybrid clock: the till goes back, the pair does not
grep -q '^t=0.100 sim      ruth.s till set right: 10:41:08.500 to 10:41:00.100$' "$RAW/$CH-set-back.txt"
grep -q '^t=0.090 ruth     to customer: one sack is yours \[hlc (10:41:08.490, 0)\]$' "$RAW/$CH-set-back.txt"
grep -q '^t=0.180 ruth     clock: till 10:41:00.180; hlc (10:41:08.490, 3)$' "$RAW/$CH-set-back.txt"
grep -q '^t=0.120 tom      to customer: one sack is yours \[hlc (10:41:08.460, 3)\]$' "$RAW/$CH-set-back.txt"
grep -q '^§2.6 ruth takes in message 5, till 10:41:00.180: l stays 10:41:08.490, c = 2 + 1: (10:41:08.490, 3)$' "$B"
grep -q '^§2.6 tom.s sale: l − till = 10:41:08.460 − 10:40:55.920 = 12,540 ms' "$B"
# §2.8 Your turn 2: with seeded delays, ruth's sale comes before tom's "sorry"
grep -q '^t=0.090 ruth     to customer: one sack is yours \[ruth 1, tom 0, alan 0\]$' "$RAW/$CH-delayed.txt"
grep -q '^t=0.233 tom      to customer: sorry, none left \[ruth 5, tom 3, alan 0\]$' "$RAW/$CH-delayed.txt"
grep -q '^customers bought 1 sack; there was 1$' "$RAW/$CH-delayed.txt"
# the clocks ride along: the receipts run's sales are chapter 1's morning
grep -q '^t=0.180 ruth     book: -1 left$' "$RAW/$CH-receipts.txt"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
