#!/bin/sh
# The pattern every chapter's run.sh follows. Copy it to
# code/chNN-slug/run.sh, set CH, and replace the runs in the middle with the
# chapter's own. Each run.sh:
#   - builds quorate (release, niced, 2 jobs, this checkout's own target/)
#     and check, so the Mac stays responsive;
#   - runs with the book's seed (env.sh: QUORATE_SEED=swaledale), so every
#     message the simulator drops, delays or duplicates and every election
#     timeout it draws is the book's on every machine;
#   - runs the referees through the lab's scripts (sh lab/maelstrom.sh,
#     sh lab/tlc.sh, sh lab/etcd-cluster.sh), each writing its scratch under
#     code/lab/out/chNN/ (MAELSTROM_DIR, TLC_DIR, ETCD_DIR below), and
#     Maelstrom's lin-kv runs with LIN_KV_FLAGS (env.sh, REPORT.md);
#   - starts any long-running program (quorate's TCP nodes, etcd) on the
#     book's fixed ports (env.sh: port ROLE N, 127.0.0.1 only) after
#     checking port_free, and stops every one with stop_all when it ends,
#     even when a check fails half way (trap);
#   - reruns `check byhand chNN --answers` and every run the chapter
#     quotes, each into results/raw/chNN-NAME.txt under the header (env.sh,
#     header): the command as the chapter writes it, the machine, Rust, the
#     build, the seed, each input with its size and hash, the date. A file
#     that holds a referee's output adds referee_header (the versions); a
#     run whose values are not the same on every machine (Maelstrom's
#     message counts, etcd's leader, any time) adds measured_header; a run
#     that measures time adds timed_header and reports the median of RUNS
#     runs with the fastest and slowest (timeit);
#   - for each safety rule the chapter adds (STYLE.md, Rules as checks),
#     feeds the node one message that breaks it and saves the node's
#     refusal in results/raw/chNN-refused-NAME.txt; checks with grep -q
#     that it was refused, with the words the chapter quotes;
#   - checks the exact facts in those files (grep -q): a seed's trace, a
#     term, a commit index, a test count, a referee's verdict line, so a
#     run.sh that finishes means the chapter's facts still hold. Times,
#     leaders etcd picked and Maelstrom's counts are recorded, never
#     checked;
#   - refuses a results file that names the home folder, the login or the
#     host (env.sh, check_private), or shows a run to localhost or ::1
#     (check_no_localhost). Logs carry UTC times (env.sh sets TZ=UTC).
# As written here it is the smoke test of the lab (code/lab/fetch.sh must
# have run first):
#   sh code/lab/run-template.sh          (writes results/raw/ch00-*.txt)
#   RESULTS=/some/scratch sh code/lab/run-template.sh   (a verify run: the
#     book's results/raw stays as it is)
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../lab/env.sh"
CH=${CH:-ch00}
RAW=$RESULTS/raw
# each referee's scratch under this chapter's own folder
MAELSTROM_DIR=$OUT/$CH/maelstrom
TLC_DIR=$OUT/$CH/tlc
ETCD_DIR=$OUT/$CH/etcd
export MAELSTROM_DIR TLC_DIR ETCD_DIR
mkdir -p "$RAW" "$OUT/$CH"
trap stop_all EXIT INT TERM
lab_ready
cd "$CODE"

nice -n "$NICE" cargo build -q --release -j "$JOBS"
(cd "$CODE/check" && CARGO_TARGET_DIR="$CODE/check/target" nice -n "$NICE" cargo build -q --release --locked -j "$JOBS")

# --- the chapter's runs (replace these) ---
{ header "quorate --version"
  "$QUORATE" --version; } >"$RAW/$CH-version.txt"
{ header "cargo test -q --release (in code/)"
  nice -n "$NICE" cargo test -q --release -j "$JOBS" 2>&1 | grep '^test result:'
} >"$RAW/$CH-test.txt"
{ header "check/target/release/check byhand $CH --answers"
  "$CHECK" byhand "$CH" --answers; } >"$RAW/$CH-byhand.txt"

# Maelstrom: the scaffold's echo node, one node, 10 s. A chapter's node is
# `--bin ../target/release/quorate` with the chapter's subcommand once
# chapter 3 has built the adapter; a lin-kv run is
#   sh lab/maelstrom.sh test -w lin-kv --bin ... $LIN_KV_FLAGS
# The results file keeps Maelstrom's results map and its verdict line (the
# lines before are its log, with the run's full folder name in it).
set +e
sh "$LAB/maelstrom.sh" test -w echo --bin "$QUORATE_ECHO" --node-count 1 \
  --time-limit 10 >"$OUT/$CH/echo.out" 2>"$OUT/$CH/echo.err"
status=$?
set -e
{ header "sh lab/maelstrom.sh test -w echo --bin ../target/release/quorate-echo --node-count 1 --time-limit 10 (in code/)"
  referee_header
  measured_header
  echo "# shown: Maelstrom's standard output from its results map to the end; exit status $status"
  sed -n '/jepsen.core {:perf/,$p' "$OUT/$CH/echo.out"
} >"$RAW/$CH-maelstrom-echo.txt"
{ header "the same run's standard error (in code/)"
  referee_header
  cat "$OUT/$CH/echo.err"
} >"$RAW/$CH-maelstrom-stderr.txt"

# TLC: the lab's smoke spec (three sacks, never fewer than none).
set +e
sh "$LAB/tlc.sh" -config "$LAB/smoke/Sacks.cfg" "$LAB/smoke/Sacks.tla" \
  >"$OUT/$CH/tlc.out" 2>&1
tlc_status=$?
set -e
{ header "sh lab/tlc.sh -config lab/smoke/Sacks.cfg lab/smoke/Sacks.tla (in code/)" \
    "$LAB/smoke/Sacks.tla" "$LAB/smoke/Sacks.cfg"
  referee_header
  measured_header
  echo "# exit status $tlc_status; paths through strip_paths"
  strip_paths <"$OUT/$CH/tlc.out"
} >"$RAW/$CH-tlc.txt"

# etcd: three members on 127.0.0.1:4701-4703, one write and one read, then
# stopped (stop_all stops it too if a check below fails first).
for n in 1 2 3; do
  for p in "$(port etcd-client "$n")" "$(port etcd-peer "$n")"; do
    if ! port_free "$p"; then
      echo "$CH: port $p is taken; is an earlier cluster still running?" >&2
      exit 1
    fi
  done
done
{ header "sh lab/etcd-cluster.sh start; status; etcdctl put, get; stop (in code/)"
  referee_header
  measured_header
  ETCD_STARTED=1
  sh "$LAB/etcd-cluster.sh" start
  sh "$LAB/etcd-cluster.sh" status
  "$ETCDCTL" --endpoints="$(addr etcd-client 1)" put flour 12
  "$ETCDCTL" --endpoints="$(addr etcd-client 2)" get flour
  sh "$LAB/etcd-cluster.sh" stop
  ETCD_STARTED=
} >"$RAW/$CH-etcd.txt"

# One safety rule, and the node refusing the message that breaks it. The
# chapter's own test (or a subcommand) builds the message; the refusal is
# the result (here: a vote request from an old term, chapter 4's rule):
# { header "quorate sim --scenario stale-vote --seed swaledale"
#   "$QUORATE" sim --scenario stale-vote 2>&1
# } >"$RAW/$CH-refused-stale-vote.txt"
# grep -q 'refused vote: term 3 is older than my term 4' "$RAW/$CH-refused-stale-vote.txt"

# --- the checks: the facts the chapter quotes are still there ---
grep -q '^quorate 0\.' "$RAW/$CH-version.txt"
grep -q '^test result: ok\.' "$RAW/$CH-test.txt"
if grep '^test result:' "$RAW/$CH-test.txt" | grep -qv '^test result: ok\.'; then
  echo "$CH: a test failed (results/raw/$CH-test.txt)" >&2
  exit 1
fi
grep -q '^§0.3 f = 1: n = 3 × 1 + 1 = 4 shops$' "$RAW/$CH-byhand.txt"
[ "$status" = 0 ]
grep -q '^Everything looks good!' "$RAW/$CH-maelstrom-echo.txt"
grep -q '^ :valid? true}' "$RAW/$CH-maelstrom-echo.txt"
[ "$tlc_status" = 0 ]
grep -q '^Model checking completed. No error has been found.$' "$RAW/$CH-tlc.txt"
grep -q ', 4 distinct states found,' "$RAW/$CH-tlc.txt"
grep -q '^etcd-cluster: e1, e2 and e3 serving' "$RAW/$CH-etcd.txt"
grep -q '^12$' "$RAW/$CH-etcd.txt"
grep -q '^etcd-cluster: stopped' "$RAW/$CH-etcd.txt"
for n in 1 2 3; do
  port_free "$(port etcd-client "$n")"
  port_free "$(port etcd-peer "$n")"
done
check_private "$RAW/$CH"-*.txt
check_no_localhost "$RAW/$CH"-*.txt
echo "$CH: all runs match the book ($(rel "$RAW")/$CH-*.txt)"
