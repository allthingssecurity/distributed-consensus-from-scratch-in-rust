#!/bin/sh
# Chapter 7, "How many sacks are left?": every run the chapter quotes,
# saved into results/raw/ch07-*.txt and checked. From the top of the book:
#   sh code/ch07-how-many-sacks-are-left/run.sh
#   RESULTS=/some/scratch sh code/ch07-how-many-sacks-are-left/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh) for Maelstrom 0.2.4. Simulated runs use the
# book's seed (env.sh: QUORATE_SEED=swaledale) and are checked line by
# line. Everything else is measured and recorded, never checked against a
# number: Maelstrom's runs, the checker's and Knossos's times, and three
# `quorate raft` runs on the Mac. What is checked about Maelstrom is exact
# whatever its runs do: that our checker and Knossos give each key the
# same verdict, and that the ReadIndex and lease stores are never found
# invalid. About 8 minutes, most of it Maelstrom (8 runs, one at a time).
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch07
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
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
med() { sort -n | awk '{ t[NR] = $1 } END { print t[int((NR + 1) / 2)] }'; }

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch07-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim stale-read --scenario stale-read
sim lease-drift --scenario lease-drift
sim read-cost --scenario read-cost
# Your turn 7.Y3: another seed, where the cut-off leader's reads are not stale
(QUORATE_SEED=muker
  export QUORATE_SEED
  sim stale-read-muker --scenario stale-read)

# A book-keeper answers a read only after a majority confirms it still
# leads: the ReadIndex run's reads at the replaced leader, refused.
{ header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim --scenario stale-read (in code/)"
  echo "# shown: the second run (ReadIndex): the old leader's reads, from results/raw/$CH-stale-read.txt"
  awk '/^scenario stale-read, ReadIndex/ { on = 1 } /^scenario stale-read, lease/ { on = 0 } on' "$RAW/$CH-stale-read.txt" |
    grep -E '^t=[0-9.]* tom +(customer: read|request [0-9]+: read index|term 1 -> |refused request|to customer: error)'
} >"$RAW/$CH-refused-replaced-leader.txt"

# §7.2's worked example (added by the Part 3 fixer): two three-request
# histories in Maelstrom's history.txt layout, a write of 1 overlapping
# two reads, one told 1 and one told nothing written yet (nil); the reads
# one after the other, then overlapping. Our checker on each.
printf '0\t:invoke\t:write\t[1 1]\n1\t:invoke\t:read\t[1 nil]\n1\t:ok\t:read\t[1 1]\n2\t:invoke\t:read\t[1 nil]\n2\t:ok\t:read\t[1 nil]\n0\t:ok\t:write\t[1 1]\n' \
  >"$OUT/$CH/one-after-the-other.txt"
printf '0\t:invoke\t:write\t[1 1]\n1\t:invoke\t:read\t[1 nil]\n2\t:invoke\t:read\t[1 nil]\n1\t:ok\t:read\t[1 1]\n2\t:ok\t:read\t[1 nil]\n0\t:ok\t:write\t[1 1]\n' \
  >"$OUT/$CH/overlapping.txt"
L=$RAW/$CH-lincheck-overlap.txt
{ header "cargo run -q --release -- lincheck FILE (in code/), for FILE one-after-the-other.txt and overlapping.txt, which run.sh writes"
  for f in one-after-the-other overlapping; do
    echo "# $f.txt:"
    sed 's/^/# | /' "$OUT/$CH/$f.txt"
    "$QUORATE" lincheck "$OUT/$CH/$f.txt"
  done
} >"$L"
grep -q '^key 1: not linearizable: 3 operations' "$L"
grep -q '^key 1: linearizable: 3 operations' "$L"

# --- Maelstrom lin-kv: the naive store, chapter 5's, ReadIndex, lease ---
TRIES=${MAELSTROM_TRIES:-3}
# lin_kv NAME BIN: one run, its store/ folder kept as $OUT/$CH/NAME.dir
lin_kv() {
  # one JVM at a time: wait for any other Maelstrom run on this Mac
  while pgrep -f maelstrom.jar >/dev/null 2>&1; do sleep 5; done
  set +e
  # shellcheck disable=SC2086
  sh "$LAB/maelstrom.sh" test -w lin-kv --bin "$BIN/$2" $LIN_KV_FLAGS \
    >"$OUT/$CH/$1.out" 2>"$OUT/$CH/$1.err"
  echo $? >"$OUT/$CH/$1.status"
  set -e
  _run=$(ls -d "$MAELSTROM_DIR"/store/lin-kv/2* | sort | tail -1)
  echo "$_run" >"$OUT/$CH/$1.dir"
}
rm -rf "$MAELSTROM_DIR"
mkdir -p "$MAELSTROM_DIR"
RUNS_LIST="naive-1:quorate-naive-kv kv-1:quorate-kv"
i=0
while [ "$i" -lt "$TRIES" ]; do
  i=$((i + 1))
  RUNS_LIST="$RUNS_LIST index-$i:quorate-kv-index lease-$i:quorate-kv-lease"
done
for r in $RUNS_LIST; do
  lin_kv "${r%%:*}" "${r#*:}"
done

# knossos DIR: Knossos's verdict for each key, from Maelstrom's results.edn
knossos() {
  perl -0ne 'while (/(\d+) \{:linearizable \{:valid\? (true|false)/g) {
    print "key $1: ", ($2 eq "true" ? "linearizable" : "not linearizable"), "\n" }' "$1/results.edn"
}
# ours DIR: our checker's verdict for each key
ours() {
  "$QUORATE" lincheck "$1/history.txt" | sed -nE 's/^(key [0-9]+: (not linearizable|linearizable|gave up)).*/\1/p'
}
# analysis_ms DIR: Maelstrom's analysis (Knossos and its other checkers),
# from jepsen.log's "Analyzing..." to "Analysis complete"
analysis_ms() {
  perl -ne 'if (/^\S+ (\d+):(\d+):(\d+),(\d+).*jepsen\.core: (Analyzing|Analysis complete)/) {
    $t = (($1 * 60 + $2) * 60 + $3) * 1000 + $4; $a = $t if $5 eq "Analyzing"; $b = $t if $5 ne "Analyzing" }
    END { print $b - $a, "\n" }' "$1/jepsen.log"
}
# check_ms DIR: our checker's wall time, ms, the median of RUNS runs (the
# process's start included)
check_ms() {
  _i=0
  : >"$OUT/$CH/check-ms.tmp"
  while [ "$_i" -lt "$RUNS" ]; do
    perl -MTime::HiRes=time -e '$t = time; open(STDOUT, ">/dev/null"); system(@ARGV); printf STDERR "%.1f\n", (time - $t) * 1000' \
      nice -n "$NICE" "$QUORATE" lincheck "$1/history.txt" 2>>"$OUT/$CH/check-ms.tmp"
    _i=$((_i + 1))
  done
  sort -n "$OUT/$CH/check-ms.tmp" | awk '{ t[NR] = $1 } END { printf "%s ms (fastest %s, slowest %s)\n", t[int((NR + 1) / 2)], t[1], t[NR] }'
  rm -f "$OUT/$CH/check-ms.tmp"
}
M=$RAW/$CH-lin-kv.txt
{ header "sh lab/maelstrom.sh test -w lin-kv --bin ../target/release/BIN $LIN_KV_FLAGS (in code/), BIN quorate-naive-kv and quorate-kv once each, quorate-kv-index and quorate-kv-lease $TRIES times each, one run at a time; then cargo run -q --release -- lincheck lab/out/$CH/maelstrom/store/lin-kv/RUN/history.txt on each"
  referee_header
  measured_header
  timed_header "$RUNS"
  echo "# each run: Maelstrom's exit status and verdict line, ok-fraction, the history's size; Knossos's verdict for each key (results.edn) and ours; Maelstrom's analysis time (jepsen.log, Analyzing... to Analysis complete: Knossos and Maelstrom's other checkers, on the JVM) and our checker's (the median of $RUNS runs of the whole program, its start included); the steps our search took with Lowe's cache and without it (the tree search, given up after 10,000,000 steps)"
  for r in $RUNS_LIST; do
    n=${r%%:*}
    d=$(cat "$OUT/$CH/$n.dir")
    v=$(grep -E '^(Everything looks good|Analysis invalid|Errors occurred)' "$OUT/$CH/$n.out" | tail -1)
    ok=$(grep -m 1 ':ok-fraction' "$OUT/$CH/$n.out" | sed 's/.*:ok-fraction \([0-9.]*\).*/\1/')
    k=$(knossos "$d" | tr '\n' ';' | sed 's/;$//; s/;/; /g')
    o=$(ours "$d" | tr '\n' ';' | sed 's/;$//; s/;/; /g')
    same=differ
    [ "$(knossos "$d")" = "$(ours "$d")" ] && same=agree
    steps=$("$QUORATE" lincheck "$d/history.txt" | sed -nE 's/^key [0-9]+: .*, ([0-9]+) steps.*/\1/p' | paste -sd+ - | bc)
    tree=$("$QUORATE" lincheck "$d/history.txt" --tree --most 10000000 | sed -nE 's/^key [0-9]+: (gave up after ([0-9]+) steps|.*, ([0-9]+) steps).*/\2\3/p' | paste -sd+ - | bc)
    gave=$("$QUORATE" lincheck "$d/history.txt" --tree --most 10000000 | grep -c 'gave up' || true)
    echo "$n (${r#*:}): exit status $(cat "$OUT/$CH/$n.status"); ${v:-no verdict line}; ok-fraction ${ok:-?}; $(grep -c . "$d/history.txt") history lines"
    echo "  Knossos: $k"
    echo "  ours:    $o"
    echo "  $same; Maelstrom's analysis $(analysis_ms "$d") ms; our checker $(check_ms "$d"); steps $steps with the cache, $tree without$( [ "$gave" -gt 0 ] && echo " (gave up on $gave key(s))")"
  done
  echo "# the first naive store run's verdict, in full:"
  "$QUORATE" lincheck "$(cat "$OUT/$CH/naive-1.dir")/history.txt"
} >"$M"

# --- three quorate raft runs on the Mac: ledger, ReadIndex and lease reads ---
for n in 1 2 3; do
  if ! port_free "$(port peer "$n")"; then
    echo "$CH: port $(port peer "$n") is taken; is an earlier run still going?" >&2
    exit 1
  fi
done
PEERS=ruth=$(addr peer 1),tom=$(addr peer 2),alan=$(addr peer 3)
U=$RAW/$CH-udp.txt
{ header "QUORATE_LISTEN=127.0.0.1:472N QUORATE_PEERS=$PEERS cargo run -q --release -- raft --start-at START --until 12 --prefer ruth --read-every 100 --data lab/out/$CH/udp-MODE/data --reads MODE, once for each N, for MODE ledger, index and lease (in code/)"
  measured_header
  echo "# quorate raft's defaults: election timeout 1000..2000 ms (ruth's 500..999 ms), heartbeat 100 ms, PreVote and CheckQuorum on; lease 1000 ms, drift 10 ms"
  echo "# each shop's customer reads every 100 ms from 2.5 s to 10 s; every shop syncs its disk (sync_all) before it replies"
  echo "# shown: for each mode, each shop's read waits (median, fastest, slowest), and the records on each shop's disk at the end"
} >"$U"
for mode in ledger index lease; do
  D=$OUT/$CH/udp-$mode
  rm -rf "$D"
  mkdir -p "$D"
  start=$(( $(now_ms) + 1000 ))
  n=0
  for shop in ruth tom alan; do
    n=$((n + 1))
    QUORATE_LISTEN=$(addr peer "$n") QUORATE_PEERS=$PEERS \
      nice -n "$NICE" "$QUORATE" raft --start-at "$start" --until 12 --prefer ruth \
      --read-every 100 --data "$D/data" --reads "$mode" >"$D/$shop.log" 2>"$D/$shop.err" &
    echo "$! $shop" >>"$OUT/$CH/pids"
  done
  wait 2>/dev/null || true
  rm -f "$OUT/$CH/pids"
  {
    echo "--reads $mode:"
    for shop in ruth tom alan; do
      grep -o "answers customer's request 1000[0-9][0-9] after [0-9]* ms" "$D/$shop.log" |
        sed 's/.* after \([0-9]*\) ms/\1/' | sort -n |
        awk -v s="$shop" '{ t[NR] = $1 } END { printf "  %s: %d reads, median %d ms, fastest %d ms, slowest %d ms\n", s, NR, t[int((NR + 1) / 2)], t[1], t[NR] }'
    done
    for shop in ruth tom alan; do
      echo "  $shop.wal: $(wc -l <"$D/data/$shop.wal" | tr -d ' ') records"
    done
    grep -h '^at the end' "$D"/*.log | sed 's/^/  /'
  } >>"$U"
done
for n in 1 2 3; do port_free "$(port peer "$n")"; done

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.7\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
S=$RAW/$CH-stale-read.txt
grep -q '^t=2.500 tom      reads key 1 for customer.s request 5 from its own copy$' "$S"
grep -q '^t=1.820 alan     to customer: written$' "$S"
grep -q '^  key 1: not linearizable: 6 operations, 4 steps; the longest order places 3, then nothing explains request 4 at tom (t=1.900): read key 1, told 5 (t=1.900)$' "$S"
grep -q '^t=1.721 alan     line 3 is on alan, ruth, but line 2, from term 1, came at t=1.060: its leader.s lease may run to t=2.070; the commit index stays 1$' "$S"
[ "$(grep -c '^  verdict: linearizable$' "$S")" = 2 ]
Y=$RAW/$CH-stale-read-muker.txt
grep -q '^t=1.700 tom      to customer: error 11: no leader known$' "$Y"
grep -q '^t=1.893 tom      leader in term 3 with votes from ruth, tom$' "$Y"
[ "$(grep -c '^  verdict: linearizable$' "$Y")" = 3 ]
R=$RAW/$CH-refused-replaced-leader.txt
grep -q '^t=4.061 tom      refused request 5: term 2 has begun, so it may not be the leader; nothing was read$' "$R"
D=$RAW/$CH-lease-drift.txt
grep -q '^  verdict: not linearizable (1 of 1 keys)$' "$D"
C=$RAW/$CH-read-cost.txt
grep -q '^  ruth: 17 answers, median 0 ms, fastest 0 ms, slowest 0 ms$' "$C"
grep -q '^ruth     102 lines, the last from term 1, commit 102$' "$C"
grep -q '^ruth     52 lines, the last from term 1, commit 52$' "$C"
# Maelstrom: our checker and Knossos agree on every run; the ReadIndex and
# lease stores are never invalid (a correct store's verdict is exact)
if grep -q '^  differ;' "$M"; then
  echo "$CH: our checker and Knossos disagree ($(rel "$M"))" >&2
  exit 1
fi
if grep -E '^(index|lease)-[0-9]+ ' "$M" | grep -qv 'exit status 0; Everything looks good'; then
  echo "$CH: Maelstrom found a ReadIndex or lease run invalid ($(rel "$M"))" >&2
  exit 1
fi
[ "$(grep -c '^  agree;' "$M")" = $((2 + 2 * TRIES)) ]
[ "$(grep -c '^--reads ' "$U")" = 3 ]
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
