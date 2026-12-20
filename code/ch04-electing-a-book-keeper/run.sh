#!/bin/sh
# Chapter 4, "Electing a book-keeper": every run the chapter quotes, saved
# into results/raw/ch04-*.txt and checked. From the top of the book:
#   sh code/ch04-electing-a-book-keeper/run.sh
#   RESULTS=/some/scratch sh code/ch04-electing-a-book-keeper/run.sh
# (a verify run: the book's results/raw stays as it is). Needs the lab
# (sh code/lab/fetch.sh) for etcd 3.7.5. Simulated runs use the book's seed
# (env.sh: QUORATE_SEED=swaledale) and are checked line by line. The runs
# on this Mac's loopback address (three `quorate raft` processes, then
# three etcd members) are timed: their times and leaders are recorded,
# never checked against a fixed number. About 2 minutes.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=ch04
RAW=$RESULTS/raw
ETCD_DIR=$OUT/$CH/etcd
export ETCD_DIR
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

# sim NAME [ARGS...]: one simulated run into results/raw/ch04-NAME.txt.
sim() {
  _name=$1
  shift
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim $* (in code/)"
    "$QUORATE" sim "$@"; } >"$RAW/$CH-$_name.txt"
}
sim election --scenario election
sim split-vote --scenario split-vote
sim rejoin --scenario rejoin
sim partial --scenario partial
sim isolated --scenario isolated
sim one-way --scenario one-way
sim far --scenario far

# The three vote rules, each refusing a request quorate's own nodes sent.
# An old term: the election on a slow network, messages 60 to 400 ms.
sim refused-old-term --scenario election --delay 60..400
# extract FILE NAME WHAT PATTERN: the lines of a run that show one refusal
extract() {
  { header "QUORATE_SEED=$QUORATE_SEED cargo run -q --release -- sim --scenario $2 (in code/)"
    echo "# shown: $3, from results/raw/$CH-$2.txt"
    grep -E "$4" "$RAW/$CH-$2.txt"
  } >"$RAW/$CH-refused-$1.txt"
}
# One vote a term: the first election.
extract second-vote election "the lines of the first election up to tom's win" \
  '^t=0\.(0|1|2[0-8])'
# A ledger behind: tom's request after the cut heals, in the plain run.
extract behind rejoin "the plain run from just before the cut heals to the next leader" \
  '^t=3\.(1[2-9]|[2-6])|^t=3\.7[0-2]'

# --- quorate raft: three processes on 127.0.0.1, ports 4721 to 4723 ---
now_ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
for n in 1 2 3; do
  if ! port_free "$(port peer "$n")"; then
    echo "$CH: port $(port peer "$n") is taken; is an earlier run still going?" >&2
    exit 1
  fi
done
PEERS=ruth=$(addr peer 1),tom=$(addr peer 2),alan=$(addr peer 3)
# leader_after DIR MS: the first "leader in term" line after MS (ms from
# the start) in DIR's logs, as "SHOP T_MS TERM", or nothing.
leader_after() {
  cat "$1"/*.log | awk -v after="$2" '
    /^t=/ && / leader in term / {
      t = substr($1, 3) * 1000
      if (t > after) print $2, int(t + 0.5), $6
    }' | sort -k2,2n | head -1
}
# raft_rounds TAG ROUNDS ARGS...: ROUNDS clusters, each with its own seed;
# in each the leader is killed with kill -9 a second after it wins, and
# the time to the next leader is measured. One line a round into
# $OUT/$CH/TAG.rounds; round 1's three logs kept in $OUT/$CH/TAG-1.
raft_rounds() {
  _tag=$1 _rounds=$2
  shift 2
  : >"$OUT/$CH/$_tag.rounds"
  _r=0
  while [ "$_r" -lt "$_rounds" ]; do
    _r=$((_r + 1))
    _d=$OUT/$CH/$_tag-$_r
    rm -rf "$_d"
    mkdir -p "$_d"
    _start=$(( $(now_ms) + 1000 ))
    _n=0
    _jobs=
    for shop in ruth tom alan; do
      _n=$((_n + 1))
      # a subshell holds each process, so kill -9 ends it quietly
      ( QUORATE_SEED=swaledale-$_r QUORATE_LISTEN=$(addr peer "$_n") QUORATE_PEERS=$PEERS \
          nice -n "$NICE" "$QUORATE" raft --start-at "$_start" --until 20 "$@" \
          >"$_d/$shop.log" 2>"$_d/$shop.err" &
        echo $! >"$_d/$shop.pid"
        wait ) 2>/dev/null &
      _jobs="$_jobs $!"
    done
    sleep 0.2
    _pids=
    for shop in ruth tom alan; do _pids="$_pids $shop:$(cat "$_d/$shop.pid")"; done
    _first=
    _i=0
    while [ -z "$_first" ] && [ "$_i" -lt 100 ]; do
      sleep 0.1
      _i=$((_i + 1))
      _first=$(leader_after "$_d" -1)
    done
    [ -n "$_first" ] || { echo "$CH: no leader in round $_r of $_tag" >&2; exit 1; }
    sleep 1
    _leader=${_first%% *}
    for p in $_pids; do
      [ "${p%%:*}" = "$_leader" ] && _lpid=${p#*:}
    done
    _killed=$(( $(now_ms) - _start ))
    kill -9 "$_lpid"
    _next=
    _i=0
    while [ -z "$_next" ] && [ "$_i" -lt 100 ]; do
      sleep 0.1
      _i=$((_i + 1))
      _next=$(leader_after "$_d" "$_killed")
    done
    for p in $_pids; do kill -9 "${p#*:}" 2>/dev/null || true; done
    for j in $_jobs; do wait "$j" 2>/dev/null || true; done
    [ -n "$_next" ] || { echo "$CH: no new leader in round $_r of $_tag" >&2; exit 1; }
    echo "$_r $_first $_killed $_next" >>"$OUT/$CH/$_tag.rounds"
    [ "$_r" = 1 ] || rm -rf "$_d"
  done
}
# rounds_report TAG: one line a round, then the median, fastest and slowest.
rounds_report() {
  awk '{
    printf "round %d: %s leader in term %s at t=%.3f; killed at t=%.3f; %s leader in term %s at t=%.3f, %d ms after the kill\n",
      $1, $2, $4, $3 / 1000, $5 / 1000, $6, $8, $7 / 1000, $7 - $5
  }' "$OUT/$CH/$1.rounds"
  awk '{ print $7 - $5 }' "$OUT/$CH/$1.rounds" | sort -n | awk '{ t[NR] = $1 }
    END { printf "re-election after kill -9: median %d ms, fastest %d ms, slowest %d ms, %d rounds\n",
      t[int((NR + 1) / 2)], t[1], t[NR], NR }'
}
raft_rounds etcd-timing 5
raft_rounds paper-timing 5 --timeout 150..300 --heartbeat 50
{ header "QUORATE_SEED=swaledale-N QUORATE_LISTEN=127.0.0.1:472M QUORATE_PEERS=$PEERS cargo run -q --release -- raft --start-at START --until 20, once for each M; the leader killed with kill -9 a second after it wins (in code/)"
  measured_header
  timed_header 5
  echo "# quorate raft's defaults: election timeout 1000..2000 ms, heartbeat 100 ms, PreVote and CheckQuorum on"
  rounds_report etcd-timing
  echo "# round 1, the three traces as one, in time order (heartbeats are not shown)"
  cat "$OUT/$CH"/etcd-timing-1/*.log | grep '^t=' | sort -s -t= -k2,2n
} >"$RAW/$CH-udp.txt"
{ header "the same, with --timeout 150..300 --heartbeat 50 (in code/)"
  measured_header
  timed_header 5
  rounds_report paper-timing
} >"$RAW/$CH-udp-paper.txt"
for n in 1 2 3; do port_free "$(port peer "$n")"; done

# --- etcd 3.7.5: three members on 127.0.0.1; kill the leader 5 times ---
# ts_ms: each JSON log line on stdin as "MS<TAB>msg" (ts is UTC).
ts_ms() {
  perl -MTime::Local=timegm -ne '
    next unless /"ts":"(\d+)-(\d+)-(\d+)T(\d+):(\d+):(\d+)\.(\d{3})\d*Z".*"msg":"([^"]*)"/;
    printf "%d\t%s\n", timegm($6, $5, $4, $3, $2 - 1, $1) * 1000 + $7, $8;'
}
: >"$OUT/$CH/etcd.rounds"
: >"$OUT/$CH/etcd-round1.txt"
r=0
while [ "$r" -lt 5 ]; do
  r=$((r + 1))
  sh "$LAB/etcd-cluster.sh" start >/dev/null
  ETCD_STARTED=1
  st=$(sh "$LAB/etcd-cluster.sh" status)
  m=$(echo "$st" | awk '$3 == "yes" { split($1, a, ":"); print a[2] - 4700 }')
  [ -n "$m" ] || { echo "$CH: etcd has no leader in round $r" >&2; exit 1; }
  sleep 1
  killed=$(now_ms)
  kill -9 "$(cat "$ETCD_DIR/e$m.pid")"
  won=
  i=0
  while [ -z "$won" ] && [ "$i" -lt 100 ]; do
    sleep 0.1
    i=$((i + 1))
    won=$(for n in 1 2 3; do
      [ "$n" = "$m" ] && continue
      ts_ms <"$ETCD_DIR/e$n.log" | awk -F'\t' -v k="$killed" \
        '$1 > k && $2 ~ /became leader at term/ { print $1 }'
    done | sort -n | head -1)
  done
  [ -n "$won" ] || { echo "$CH: etcd elected no new leader in round $r" >&2; exit 1; }
  echo "$r e$m $((won - killed))" >>"$OUT/$CH/etcd.rounds"
  if [ "$r" = 1 ]; then
    echo "$st" >"$OUT/$CH/etcd-status1.txt"
    for n in 1 2 3; do
      [ "$n" = "$m" ] && continue
      ts_ms <"$ETCD_DIR/e$n.log" | awk -F'\t' -v k="$killed" -v e="e$n" '
        $1 > k && $2 ~ /starting a new election|became pre-candidate|received MsgPreVoteResp from|became candidate|received MsgVoteResp from|became leader at term|elected leader/ {
          printf "%d\t+%d ms  %s  %s\n", $1, $1 - k, e, $2 }'
    done | sort -s -n -k1,1 | cut -f2- >"$OUT/$CH/etcd-round1.txt"
  fi
  sh "$LAB/etcd-cluster.sh" stop >/dev/null
  ETCD_STARTED=
done
# CheckQuorum, hard-wired on in etcd: kill both followers, the leader steps down
sh "$LAB/etcd-cluster.sh" start >/dev/null
ETCD_STARTED=1
st=$(sh "$LAB/etcd-cluster.sh" status)
m=$(echo "$st" | awk '$3 == "yes" { split($1, a, ":"); print a[2] - 4700 }')
[ -n "$m" ] || { echo "$CH: etcd has no leader for the CheckQuorum run" >&2; exit 1; }
killed=$(now_ms)
for n in 1 2 3; do
  [ "$n" = "$m" ] || kill -9 "$(cat "$ETCD_DIR/e$n.pid")"
done
down=
i=0
while [ -z "$down" ] && [ "$i" -lt 100 ]; do
  sleep 0.1
  i=$((i + 1))
  down=$(ts_ms <"$ETCD_DIR/e$m.log" | awk -F'\t' -v k="$killed" \
    '$1 > k && $2 ~ /stepped down to follower since quorum is not active/ { printf "+%d ms  %s\n", $1 - k, $2; exit }')
done
sh "$LAB/etcd-cluster.sh" stop >/dev/null
ETCD_STARTED=
{ header "sh lab/etcd-cluster.sh start; status; kill -9 the leader's pid (lab/out/ch04/etcd/eN.pid); read the two other logs; stop: 5 rounds (in code/)"
  referee_header
  measured_header
  timed_header 5
  echo "# etcd's defaults: heartbeat 100 ms, election timeout 1000 ms (each drawn from 1000 to 2000 ms), PreVote and CheckQuorum on"
  echo "# round 1: lab/etcd-cluster.sh status before the kill"
  cat "$OUT/$CH/etcd-status1.txt"
  echo "# round 1: the raft lines of the two members left, after the kill (+ms after kill -9; ts from each log, UTC)"
  cat "$OUT/$CH/etcd-round1.txt"
  awk '{ printf "round %d: killed leader %s; a new leader %d ms after the kill\n", $1, $2, $3 }' "$OUT/$CH/etcd.rounds"
  awk '{ print $3 }' "$OUT/$CH/etcd.rounds" | sort -n | awk '{ t[NR] = $1 }
    END { printf "re-election after kill -9: median %d ms, fastest %d ms, slowest %d ms, %d rounds\n",
      t[int((NR + 1) / 2)], t[1], t[NR], NR }'
  echo "# then a sixth cluster: both followers killed with kill -9; the leader's log"
  echo "${down:-no step-down within 10 s}"
} >"$RAW/$CH-etcd.txt"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.4\.0$' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
B=$RAW/$CH-byhand.txt
grep -q '^§4.1 a majority of 3 shops: 3 / 2 = 1, rounded down, + 1 = 2$' "$B"
# §4.2 the first election: tom stands first and wins term 1
E=$RAW/$CH-election.txt
grep -q '^t=0.161 tom      heard no leader for 161 ms: candidate in term 1, votes for itself; election timer 197 ms$' "$E"
grep -q '^t=0.221 ruth     votes for tom in term 1$' "$E"
grep -q '^t=0.281 tom      leader in term 1 with votes from ruth, tom$' "$E"
# §4.3 the three vote rules, each refused
grep -q "^t=0.420 tom      refused ruth's vote: term 1 is older than its term 2$" "$RAW/$CH-refused-old-term.txt"
grep -q "^t=0.221 alan     refused tom's vote: voted for alan in term 1$" "$RAW/$CH-refused-second-vote.txt"
grep -q "^t=3.188 ruth     refused tom's vote: its last line (3, term 2) is more up to date than tom's (1, term 1)$" "$RAW/$CH-refused-behind.txt"
# §4.5 the split vote: 10 ms apart never elects; 150 ms apart does
S=$RAW/$CH-split-vote.txt
grep -q '^0 leader(s) elected; a shop stood 36 time(s); 0 pre-vote round(s); highest term 12$' "$S"
grep -q '^1 leader(s) elected; a shop stood 2 time(s); 0 pre-vote round(s); highest term 1$' "$S"
# §4.6 PreVote: tom's climbing term, the cut-off shop in the middle
R=$RAW/$CH-rejoin.txt
grep -q '^t=3.144 alan     term 3 -> 15: steps down: follower$' "$R"
grep -q '^2 leader(s) elected; a shop stood 21 time(s); 0 pre-vote round(s); highest term 19$' "$R"
grep -q '^t=3.104 tom      term 2 -> 3: follower$' "$R"
P=$RAW/$CH-partial.txt
grep -q '^14 leader(s) elected; a shop stood 15 time(s); 0 pre-vote round(s); highest term 14$' "$P"
grep -q '^1 leader(s) elected; a shop stood 2 time(s); 25 pre-vote round(s); highest term 1$' "$P"
# §4.7 CheckQuorum: the stuck leader, and the step-down that frees it
O=$RAW/$CH-one-way.txt
grep -q '^  alan leader in term 3 at t=2.033$' "$O"
grep -q '^tom is leader at the end$' "$O"
I=$RAW/$CH-isolated.txt
grep -q '^t=4.101 tom      term 1 -> 2: steps down: follower$' "$I"
grep -q '^t=1.301 tom      steps down in term 1: heard from 1 of 3 shops in 150 ms; election timer 184 ms$' "$I"
# §4.10 far apart: 150..300 ms never elects across 395 ms; 1000..2000 does
F=$RAW/$CH-far.txt
grep -q '^no shop is leader at the end (alan crashed, and counts for nothing)$' "$F"
grep -q '^ruth is leader at the end (alan crashed, and counts for nothing)$' "$F"
# §4.8 and §4.9 the measured runs: a re-election in every round
grep -q '^re-election after kill -9: median [0-9]* ms, fastest [0-9]* ms, slowest [0-9]* ms, 5 rounds$' "$RAW/$CH-udp.txt"
grep -q '^re-election after kill -9: median [0-9]* ms, fastest [0-9]* ms, slowest [0-9]* ms, 5 rounds$' "$RAW/$CH-udp-paper.txt"
grep -q ' pre-candidate for term ' "$RAW/$CH-udp.txt"
grep -q '^re-election after kill -9: median [0-9]* ms, fastest [0-9]* ms, slowest [0-9]* ms, 5 rounds$' "$RAW/$CH-etcd.txt"
grep -q 'became pre-candidate at term' "$RAW/$CH-etcd.txt"
grep -q 'stepped down to follower since quorum is not active' "$RAW/$CH-etcd.txt"
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
