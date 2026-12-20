#!/bin/sh
# Chapter 1, "Two tills, one sack of flour": every run the chapter quotes,
# saved into results/raw/ch01-*.txt and checked. Chapter 1 needs no
# referee (no Maelstrom, TLC or etcd) and no port: only quorate's seeded
# simulator and check, the by-hand calculator. From the top of the book:
#   sh code/ch01-two-tills-one-sack-of-flour/run.sh
#   RESULTS=/some/scratch sh code/ch01-two-tills-one-sack-of-flour/run.sh
# (a verify run: the book's results/raw stays as it is). Every simulated
# run is the seed's (env.sh: QUORATE_SEED=swaledale), the same on every
# machine.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch01
RAW=$RESULTS/raw
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
# check builds into its own target/ (code/check/.cargo/config.toml), where
# $CHECK points; env.sh's CARGO_TARGET_DIR would send it to quorate's
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" \
  nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch01-NAME.txt,
# under the command as the chapter writes it.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim last-sack --scenario last-sack
sim saturday
sim saturday-no-copies --duplicate 0
sim cannot-tell --scenario cannot-tell
sim cut-off --scenario cut-off
"$QUORATE" sim --list >"$OUT/$CH/list.txt"

# One seed, one run: the same seed twice prints the same lines.
"$QUORATE" sim >"$OUT/$CH/saturday-again.txt"
sed -n '/^scenario /,$p' "$RAW/$CH-saturday.txt" | cmp -s - "$OUT/$CH/saturday-again.txt"
rm -f "$OUT/$CH/saturday-again.txt"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.1\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
# §1.2 by hand and §1.4 by the simulator: the same morning
grep -q '^§1.2 step 5 at 180 ms, ruth: message 3; book 0 − 1 = −1$' "$RAW/$CH-byhand.txt"
grep -q '^§1.2 messages sent: 3$' "$RAW/$CH-byhand.txt"
grep -q '^t=0.060 ruth     message 2 to tom: 1 left$' "$RAW/$CH-last-sack.txt"
grep -q '^t=0.090 ruth     book: 0 left$' "$RAW/$CH-last-sack.txt"
grep -q '^t=0.120 tom      message 3 to ruth: sold 1$' "$RAW/$CH-last-sack.txt"
grep -q '^t=0.180 ruth     book: -1 left$' "$RAW/$CH-last-sack.txt"
grep -q '^customers bought 2 sacks; there was 1$' "$RAW/$CH-last-sack.txt"
# §1.5 the seed's faults
grep -q '^t=0.336 ruth     message 2 from alan: any flour left?$' "$RAW/$CH-saturday.txt"
grep -q '^t=0.278 ruth     message 4 from tom: sold 1$' "$RAW/$CH-saturday.txt"
grep -q '^t=0.336 sim      message 5 lost$' "$RAW/$CH-saturday.txt"
grep -q '^t=0.922 sim      message 10 duplicated$' "$RAW/$CH-saturday.txt"
grep -q '^t=1.157 ruth     book: -1 left$' "$RAW/$CH-saturday.txt"
grep -q '^customers bought 2 sacks; there were 2$' "$RAW/$CH-saturday.txt"
grep -q '^  ruth     book says 0 left; sold 0$' "$RAW/$CH-saturday-no-copies.txt"
if grep -q 'duplicated' "$RAW/$CH-saturday-no-copies.txt"; then
  echo "$CH: --duplicate 0 still duplicated a message" >&2
  exit 1
fi
# §1.6 tom's own lines are the same in all three runs
for run in lost slow crashed; do
  sed -n "/^scenario cannot-tell, $run:/,/^customers/p" "$RAW/$CH-cannot-tell.txt" |
    grep '^t=0\.[0-3][0-9][0-9] tom ' >"$OUT/$CH/tom-$run.txt"
done
cmp -s "$OUT/$CH/tom-lost.txt" "$OUT/$CH/tom-slow.txt"
cmp -s "$OUT/$CH/tom-slow.txt" "$OUT/$CH/tom-crashed.txt"
[ "$(wc -l <"$OUT/$CH/tom-lost.txt" | tr -d ' ')" = 5 ]
rm -f "$OUT/$CH/tom-lost.txt" "$OUT/$CH/tom-slow.txt" "$OUT/$CH/tom-crashed.txt"
grep -q '^t=0.800 tom      nobody waiting: the answer came too late$' "$RAW/$CH-cannot-tell.txt"
# §1.7 cut off: tom sells from the count he last heard, alan turns away
grep -q '^t=0.300 tom      to customer: one sack is yours$' "$RAW/$CH-cut-off.txt"
grep -q '^t=0.320 alan     to customer: sorry, no answer from the book$' "$RAW/$CH-cut-off.txt"
grep -q '^customers bought 2 sacks; there was 1$' "$RAW/$CH-cut-off.txt"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
