#!/bin/sh
# A three-member etcd 3.7.5 cluster on this Mac, for comparing quorate with a
# production Raft (chapters 4 and 6). Members e1, e2 and e3 listen for
# clients on 127.0.0.1:4701-4703 and for each other on 127.0.0.1:4711-4713.
# Their data and logs go to code/lab/out/etcd (ETCD_DIR); the logs carry
# UTC times (env.sh). From code/:
#   sh lab/etcd-cluster.sh start     start e1 to e3 and wait until they serve
#   sh lab/etcd-cluster.sh status    one line a member: its ID, whether it leads, its term
#   sh lab/etcd-cluster.sh join4     start a fourth member, e4 (127.0.0.1:4704 and 4714),
#                                    after `etcdctl member add e4 --learner
#                                    --peer-urls=http://127.0.0.1:4714` (chapter 6)
#   sh lab/etcd-cluster.sh stop      stop every member, delete their data, keep the logs
# The members run at low priority (about 35 MB and under 1% of a core each
# when idle). Stop the cluster before you start it again: a member that
# finds its ports taken exits at once (REPORT.md).
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"
lab_ready
cluster="e1=http://$(addr etcd-peer 1),e2=http://$(addr etcd-peer 2),e3=http://$(addr etcd-peer 3)"
endpoints="$(addr etcd-client 1),$(addr etcd-client 2),$(addr etcd-client 3)"

pids() {
  for n in 1 2 3 4; do
    [ -f "$ETCD_DIR/e$n.pid" ] && cat "$ETCD_DIR/e$n.pid"
  done
  return 0
}

case "${1:-}" in
start)
  for n in 1 2 3; do
    for p in "$(port etcd-client "$n")" "$(port etcd-peer "$n")"; do
      if ! port_free "$p"; then
        echo "etcd-cluster: port $p is taken: is a cluster still running? (sh lab/etcd-cluster.sh stop)" >&2
        exit 1
      fi
    done
  done
  mkdir -p "$ETCD_DIR"
  for n in 1 2 3; do
    rm -rf "$ETCD_DIR/e$n.etcd"
    $LOWPRIO "$ETCD" --name "e$n" \
      --data-dir "$ETCD_DIR/e$n.etcd" \
      --listen-client-urls "http://$(addr etcd-client "$n")" \
      --advertise-client-urls "http://$(addr etcd-client "$n")" \
      --listen-peer-urls "http://$(addr etcd-peer "$n")" \
      --initial-advertise-peer-urls "http://$(addr etcd-peer "$n")" \
      --initial-cluster "$cluster" \
      --initial-cluster-token swaledale-shops \
      --initial-cluster-state new \
      >"$ETCD_DIR/e$n.log" 2>&1 &
    echo $! >"$ETCD_DIR/e$n.pid"
  done
  # serving once every member answers a health check (about 3.5 s: REPORT.md)
  i=0
  while ! "$ETCDCTL" --endpoints="$endpoints" --dial-timeout=500ms \
    --command-timeout=1s endpoint health >/dev/null 2>&1; do
    i=$((i + 1))
    if [ "$i" -ge 30 ]; then
      echo "etcd-cluster: no healthy cluster after 15 s; logs in $(rel "$ETCD_DIR")" >&2
      sh "$0" stop >/dev/null 2>&1 || true
      exit 1
    fi
    sleep 0.5
  done
  echo "etcd-cluster: e1, e2 and e3 serving on 127.0.0.1:4701-4703, logs in $(rel "$ETCD_DIR")/e1.log to e3.log"
  ;;
join4)
  # e4 joins the running cluster: --initial-cluster names the members as
  # `member add` printed them, e4 included, and --initial-cluster-state
  # existing tells it not to start a cluster of its own
  for p in "$(port etcd-client 4)" "$(port etcd-peer 4)"; do
    if ! port_free "$p"; then
      echo "etcd-cluster: port $p is taken: is e4 still running? (sh lab/etcd-cluster.sh stop)" >&2
      exit 1
    fi
  done
  rm -rf "$ETCD_DIR/e4.etcd"
  $LOWPRIO "$ETCD" --name e4 \
    --data-dir "$ETCD_DIR/e4.etcd" \
    --listen-client-urls "http://$(addr etcd-client 4)" \
    --advertise-client-urls "http://$(addr etcd-client 4)" \
    --listen-peer-urls "http://$(addr etcd-peer 4)" \
    --initial-advertise-peer-urls "http://$(addr etcd-peer 4)" \
    --initial-cluster "$cluster,e4=http://$(addr etcd-peer 4)" \
    --initial-cluster-token swaledale-shops \
    --initial-cluster-state existing \
    >"$ETCD_DIR/e4.log" 2>&1 &
  echo $! >"$ETCD_DIR/e4.pid"
  i=0
  # a learner answers `endpoint status` but not `endpoint health`, whose
  # read a learner may not serve
  while ! "$ETCDCTL" --endpoints="$(addr etcd-client 4)" --dial-timeout=500ms \
    --command-timeout=1s endpoint status >/dev/null 2>&1; do
    i=$((i + 1))
    if [ "$i" -ge 30 ]; then
      echo "etcd-cluster: e4 not answering after 15 s; log in $(rel "$ETCD_DIR")/e4.log" >&2
      exit 1
    fi
    sleep 0.5
  done
  echo "etcd-cluster: e4 serving on 127.0.0.1:4704, log in $(rel "$ETCD_DIR")/e4.log"
  ;;
status)
  # one member at a time with a short dial timeout: a stopped member then
  # costs 0.3 s, not etcdctl's 5 s default (REPORT.md). etcdctl's table has
  # 16 columns; this keeps the five the book reads.
  printf '%-15s  %-17s %-7s %5s %6s\n' endpoint id leader term index
  members="1 2 3"
  [ -f "$ETCD_DIR/e4.pid" ] && members="1 2 3 4"
  for n in $members; do
    if line=$("$ETCDCTL" --endpoints="$(addr etcd-client "$n")" \
      --dial-timeout=300ms --command-timeout=1s endpoint status \
      -w simple 2>/dev/null); then
      # endpoint, ID, version, storage version, DB size, in use, %, quota,
      # is leader, is learner, raft term, raft index, ...
      echo "$line" | awk -F', ' '{ printf "%-15s  %-17s %-7s %5s %6s\n",
        $1, $2, ($9 == "true" ? "yes" : "no"), $11, $12 }'
    else
      printf '%-15s  (no answer)\n' "$(addr etcd-client "$n")"
    fi
  done
  ;;
stop)
  # SIGTERM makes a leader try to hand its job to another member first; with
  # its peers gone that takes about 7 s, so wait for every member to exit.
  all=$(pids)
  if [ -z "$all" ]; then
    echo "etcd-cluster: not running"
    exit 0
  fi
  kill $all 2>/dev/null || true
  i=0
  while [ "$i" -lt 40 ]; do
    alive=
    for p in $all; do kill -0 "$p" 2>/dev/null && alive=1; done
    [ -z "$alive" ] && break
    sleep 0.5
    i=$((i + 1))
  done
  for p in $all; do kill -9 "$p" 2>/dev/null || true; done
  for n in 1 2 3 4; do
    rm -f "$ETCD_DIR/e$n.pid"
    # each member's write-ahead log reserves 61 MB: delete the data
    rm -rf "$ETCD_DIR/e$n.etcd"
  done
  echo "etcd-cluster: stopped; logs kept in $(rel "$ETCD_DIR")"
  ;;
*)
  echo "usage: sh lab/etcd-cluster.sh start|status|join4|stop" >&2
  exit 2
  ;;
esac
