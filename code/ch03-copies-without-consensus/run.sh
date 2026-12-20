#!/bin/sh
# Chapter 3, "Copies without consensus": every run the chapter quotes,
# saved into results/raw/ch03-*.txt and checked. From the top of the book:
#   sh code/ch03-copies-without-consensus/run.sh
#   RESULTS=/some/scratch sh code/ch03-copies-without-consensus/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh): Maelstrom runs the three chapter 3 nodes, and
# `maelstrom serve` answers once on 127.0.0.1:4780. Simulated runs use the
# book's seed (env.sh: QUORATE_SEED=swaledale); Maelstrom's runs are not
# seeded, so their counts are recorded, never checked. The naive store's
# three-node lin-kv run is tried LIN_KV_3_TRIES times (default 3) with no
# nemesis and PARTITION_TRIES times (default 3) with the partition nemesis;
# every try's verdict is recorded. With no nemesis the verdict depends on
# timing (a copy still on its way when the next request arrives), so it is
# never checked; with the nemesis at least one try must be caught.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch03
RAW=$RESULTS/raw
MAELSTROM_DIR=$OUT/$CH/maelstrom
export MAELSTROM_DIR
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
lab_ready
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")
BIN=$CARGO_TARGET_DIR/release

{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers (in code/)"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# sim NAME [ARGS...]: one simulated run into results/raw/ch03-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim gossip --scenario gossip
sim counter --scenario counter
sim quorum --scenario quorum
sim sunday --scenario sunday
sim naive-store --scenario naive-store
# the counter's one rule: it only grows; an add of -1 is refused
{ header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim --scenario returned-sack (in code/)"
  "$QUORATE" sim --scenario returned-sack; } >"$RAW/$CH-refused-returned-sack.txt"

# The adapter by hand: Maelstrom's lines typed into the naive store.
{ header "cargo run -q --release --bin quorate-naive-kv < ch03-copies-without-consensus/by-hand.txt (in code/)" \
    "$HERE/by-hand.txt"
  "$BIN/quorate-naive-kv" <"$HERE/by-hand.txt" 2>&1; } >"$RAW/$CH-by-hand.txt"

# maelstrom_run NAME WORKLOAD BINARY FLAGS...: one Maelstrom run, its
# output in $OUT/$CH/NAME.out; sets $status and $mcmd (the command).
maelstrom_run() {
  _name=$1 _w=$2 _bin=$3
  shift 3
  set +e
  sh "$LAB/maelstrom.sh" test -w "$_w" --bin "$BIN/$_bin" "$@" \
    >"$OUT/$CH/$_name.out" 2>"$OUT/$CH/$_name.err"
  status=$?
  set -e
  mcmd="sh lab/maelstrom.sh test -w $_w --bin ../target/release/$_bin $*"
}
# verdict NAME: Maelstrom's verdict words for the run NAME
verdict() {
  grep -o -E '^(Everything looks good!|Analysis invalid!|Errors occurred during analysis)' "$OUT/$CH/$1.out" || echo "no verdict"
}
# maelstrom_save NAME FILE [NOTES-FILE]: the run's results map and verdict
# into FILE, under the headers, after the lines of NOTES-FILE.
maelstrom_save() {
  { header "$mcmd (in code/)"
    referee_header
    measured_header
    [ -n "${3:-}" ] && cat "$3"
    echo "# shown: Maelstrom's standard output from its results map to the end; exit status $status"
    sed -n '/jepsen.core {:perf/,$p' "$OUT/$CH/$1.out"
  } >"$2"
}
# maelstrom NAME WORKLOAD BINARY FLAGS...: one run, saved as
# results/raw/ch03-maelstrom-NAME.txt; sets $status.
maelstrom() {
  maelstrom_run "$@"
  maelstrom_save "$1" "$RAW/$CH-maelstrom-$1.txt"
}
# tries NAME N FILE FLAGS...: N runs of the naive store under lin-kv, each
# verdict noted at the top of FILE, which shows the first invalid try (else
# the last). Sets $caught, the number of invalid tries.
tries() {
  _t=$1 _n=$2 _file=$3
  shift 3
  _notes=$OUT/$CH/$_t.notes
  : >"$_notes"
  caught=0 _shown= _shown_status= _try=0
  while [ "$_try" -lt "$_n" ]; do
    _try=$((_try + 1))
    maelstrom_run "$_t-$_try" lin-kv quorate-naive-kv "$@"
    echo "# try $_try of $_n: exit status $status, $(verdict "$_t-$_try")" >>"$_notes"
    if [ "$status" = 1 ] && [ -z "$_shown" ]; then
      _shown=$_try _shown_status=$status
    fi
    [ "$status" = 1 ] && caught=$((caught + 1))
  done
  if [ -z "$_shown" ]; then
    _shown=$_try _shown_status=$status
  fi
  echo "# invalid in $caught of $_n tries; shown below: try $_shown" >>"$_notes"
  status=$_shown_status
  maelstrom_save "$_t-$_shown" "$_file" "$_notes"
}
maelstrom broadcast broadcast quorate-broadcast \
  --node-count 3 --time-limit 20 --rate 10 --nemesis partition
broadcast_status=$status
maelstrom g-counter g-counter quorate-counter \
  --node-count 3 --rate 100 --time-limit 20 --nemesis partition
counter_status=$status
maelstrom lin-kv-1 lin-kv quorate-naive-kv \
  --node-count 1 --concurrency 2n --rate 50 --time-limit 30
one_status=$status
# The naive store on three nodes: with a whole network the checker may or
# may not catch it (timing); with partitions every 3 s it should. Each try's
# verdict is recorded at the top of the results file.
tries lin-kv-3 "${LIN_KV_3_TRIES:-3}" "$RAW/$CH-maelstrom-lin-kv-3-tries.txt" \
  --node-count 3 --concurrency 2n --rate 50 --time-limit 30
# shellcheck disable=SC2086
tries lin-kv-partition "${PARTITION_TRIES:-3}" "$RAW/$CH-maelstrom-lin-kv-partition.txt" \
  $LIN_KV_FLAGS
cut_caught=$caught

# A port: `maelstrom serve` shows every run's results on 127.0.0.1:4780.
SERVE=$(port serve)
if ! port_free "$SERVE"; then
  echo "$CH: port $SERVE is taken; is an earlier maelstrom serve still running?" >&2
  exit 1
fi
start_bg serve sh "$LAB/maelstrom.sh" serve -b "$LOOPBACK" -p "$SERVE"
wait_port "$SERVE" 120
{ header "sh lab/maelstrom.sh serve -b 127.0.0.1 -p 4780, then curl -s http://127.0.0.1:4780/ (in code/)"
  referee_header
  measured_header
  echo "# shown: the line Maelstrom logged, the page's HTTP status and its first heading"
  grep -o 'Listening on .*' "$OUT/$CH/serve.log"
  curl -s -o "$OUT/$CH/serve.html" -w 'HTTP %{http_code}\n' "http://$LOOPBACK:$SERVE/"
  grep -o '<h1>[^<]*</h1>' "$OUT/$CH/serve.html"
} >"$RAW/$CH-serve.txt"
stop_all
rm -f "$OUT/$CH/pids" "$OUT/$CH/serve.html"
port_free "$SERVE"

# The gossip node over UDP, three processes on this Mac's loopback address,
# ports 4721 to 4723 (port peer 1 to 3): ruth, tom and alan.
for n in 1 2 3; do
  if ! port_free "$(port peer "$n")"; then
    echo "$CH: port $(port peer "$n") is taken; is an earlier run still going?" >&2
    exit 1
  fi
done
PEERS=ruth=$(addr peer 1),tom=$(addr peer 2),alan=$(addr peer 3)
START=$(( $(date +%s) * 1000 + 2000 ))
n=0
for shop in ruth tom alan; do
  n=$((n + 1))
  QUORATE_LISTEN=$(addr peer "$n") QUORATE_PEERS=$PEERS nice -n "$NICE" "$QUORATE" gossip \
    --start-at "$START" --until 3 --slip ruth:1:200 --slip alan:2:1000 >"$OUT/$CH/udp-$shop.log" 2>&1 &
done
wait
{ header "QUORATE_LISTEN=127.0.0.1:472N QUORATE_PEERS=$PEERS cargo run -q --release -- gossip --start-at START --until 3 --slip ruth:1:200 --slip alan:2:1000, once for each N (in code/)"
  measured_header
  echo "# shown: the three traces as one, in time order, then what each holds at the end"
  cat "$OUT/$CH"/udp-*.log | grep '^t=' | sort -s -t= -k2,2n
  for shop in ruth tom alan; do grep '^at the end' "$OUT/$CH/udp-$shop.log"; done
} >"$RAW/$CH-udp.txt"
for n in 1 2 3; do port_free "$(port peer "$n")"; done

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.3\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
B=$RAW/$CH-byhand.txt
# §3.2 gossip: every shop ends with every slip, Tom's after the cut heals
G=$RAW/$CH-gossip.txt
grep -q '^t=0.100 sim      message 1 lost: ruth and tom are cut off$' "$G"
grep -q '^t=1.824 tom      message 82 from ruth: gossip: slips 1, 3, 4$' "$G"
grep -q '^  tom      holds 4 slips: 1, 2, 3, 4$' "$G"
grep -q '^every shop holds all 4 slips from t=1.824$' "$G"
# §3.3 the adapter by hand, and the three Maelstrom workloads
H=$RAW/$CH-by-hand.txt
grep -q '^{"body":{"in_reply_to":1,"msg_id":1,"type":"init_ok"},"dest":"c1","src":"n0"}$' "$H"
grep -q '"code":22,"in_reply_to":5,"msg_id":9,"text":"it is 4, not 5","type":"error"' "$H"
grep -q '^quorate-naive-kv: dropped a message from c1: no whole number "key"$' "$H"
[ "$broadcast_status" = 0 ]
grep -q '^Everything looks good!' "$RAW/$CH-maelstrom-broadcast.txt"
grep -q ':lost-count 0,' "$RAW/$CH-maelstrom-broadcast.txt"
# §3.4 the counter: merged by hand, agreed in the simulator and in Maelstrom
grep -q '^§3.4 merge \[ruth 3, tom 1, alan 0\] with \[ruth 2, tom 4, alan 0\]: the larger of each entry = \[ruth 3, tom 4, alan 0\]$' "$B"
grep -q '^§3.4 sacks sold: 3 + 4 + 0 = 7$' "$B"
grep -q '^every copy says 7 sacks sold from t=1.230$' "$RAW/$CH-counter.txt"
grep -q '^  alan     \[ruth 3, tom 3, alan 1\] = 7$' "$RAW/$CH-counter.txt"
grep -q '^t=0.050 ruth     refused add -1: the count only grows$' "$RAW/$CH-refused-returned-sack.txt"
grep -q '^t=0.050 ruth     to customer: error 12: refused add -1: the count only grows$' "$RAW/$CH-refused-returned-sack.txt"
[ "$counter_status" = 0 ]
grep -q '^Everything looks good!' "$RAW/$CH-maelstrom-g-counter.txt"
grep -q '^ *:workload {:valid? true,$' "$RAW/$CH-maelstrom-g-counter.txt"
# §3.5 quorums: R=1 W=1 misses the sale, R=2 W=2 meets it, a lone shop says sorry
Q=$RAW/$CH-quorum.txt
grep -q '^§3.5 R=1 W=1: R + W = 2 is not more than N = 3; 3 of 9 pairs of groups share a shop$' "$B"
grep -q '^§3.5 R=2 W=2: R + W = 4 is more than N = 3; 9 of 9 pairs of groups share a shop$' "$B"
grep -q '^§3.5 f = 1 shop cut off: n = 2f + 1 = 2 × 1 + 1 = 3 shops, a quorum of f + 1 = 2$' "$B"
grep -q '^t=0.200 alan     to customer: 5 left$' "$Q"
grep -q '^t=0.320 alan     to customer: 4 left$' "$Q"
grep -q '^t=0.300 ruth     to customer: sorry, 1 of 2 shops answered$' "$Q"
# §3.6 Sunday: last-writer-wins keeps Ruth's 3 and drops Tom's sale
S=$RAW/$CH-sunday.txt
grep -q '^§3.6 ruth.s stamp is later by 12,590 ms; tom sold 110 − 100 = 10 ms after ruth$' "$B"
grep -q '^t=0.170 alan     drops count 4 \[hlc (10:40:55.910, 0) tom\]: holds a newer one$' "$S"
grep -q '^t=1.120 alan     to customer: 3 left$' "$S"
grep -q '^customers bought 3 of 5 sacks: 2 left; the copies say alan 3, ruth 3, tom 3$' "$S"
# §3.7 the naive store: right whole, wrong cut; and Maelstrom's verdicts
N=$RAW/$CH-naive-store.txt
grep -q '^§3.7 two sales from 5, both done: 5 − 1 − 1 = 3 on the shelf; every copy says 4$' "$B"
grep -q '^t=0.400 tom      to customer: it is 4$' "$N"
grep -q '^t=0.400 tom      to customer: it is 5$' "$N"
grep -q '^t=0.500 tom      to customer: error 22: it is 4, not 5$' "$N"
grep -q '^t=0.500 tom      to customer: done$' "$N"
[ "$one_status" = 0 ]
grep -q '^Everything looks good!' "$RAW/$CH-maelstrom-lin-kv-1.txt"
grep -q '^# try 1 of ' "$RAW/$CH-maelstrom-lin-kv-3-tries.txt"
[ "$cut_caught" -ge 1 ]
grep -q '^Analysis invalid!' "$RAW/$CH-maelstrom-lin-kv-partition.txt"
grep -q ':linearizable {:valid? false,' "$RAW/$CH-maelstrom-lin-kv-partition.txt"
# §3.8 gossip over UDP on loopback: every shop ends with both slips
for shop in ruth tom alan; do
  grep -q "^at the end (t=3\.[0-9]*): $shop holds 2 slips: 1, 2$" "$RAW/$CH-udp.txt"
done
grep -q '^t=0\.2[0-9]* ruth     customer: keep slip 1$' "$RAW/$CH-udp.txt"
# §3.3 a port on the loopback address
grep -q '^Listening on http://127.0.0.1:4780/$' "$RAW/$CH-serve.txt"
grep -q '^HTTP 200$' "$RAW/$CH-serve.txt"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
