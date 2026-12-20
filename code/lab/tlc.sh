#!/bin/sh
# Runs TLC, the TLA+ model checker (tla2tools.jar 1.8.0), on the lab's own
# Java runtime, at low priority. Everything after the script's name goes to
# TLC. From the folder that holds the spec:
#   sh ../lab/tlc.sh -config RaftElection.cfg RaftElection.tla
# or, from code/, `sh lab/tlc.sh` with no spec prints TLC's version and usage.
# TLC writes a states/ folder while it runs, and a trace (*_TTrace_*.tla
# and .bin) beside the spec when it finds a violation. So this script
# copies the spec's folder's .tla and .cfg files into code/lab/out/tlc/spec
# (TLC_DIR) and runs TLC there: nothing lands beside your spec. It gives TLC
# 2 worker threads unless you name -workers yourself, a 2 GB heap (TLC takes
# a quarter of the memory otherwise), 2 collector threads (the parallel
# collector uses every core otherwise: REPORT.md), and -cleanup, which
# deletes states/ at the end. The exit status is TLC's: 0 no error, 12 an
# invariant violated. TLC prints the trace file's full path: a results file
# quotes it through strip_paths (env.sh).
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"
lab_ready
SPEC=$TLC_DIR/spec
rm -rf "$SPEC"
mkdir -p "$SPEC"
workers="-workers 2"
n=$#
while [ "$n" -gt 0 ]; do
  a=$1
  shift
  n=$((n - 1))
  case $a in
    -workers) workers= ;;
    *.tla | *.cfg)
      if [ -f "$a" ]; then
        # the spec and its neighbours (a spec may EXTEND another in its folder)
        for f in "$(dirname "$a")"/*.tla "$(dirname "$a")"/*.cfg; do
          [ -f "$f" ] && cp "$f" "$SPEC/"
        done
        a=$(basename "$a")
      fi
      ;;
  esac
  set -- "$@" "$a"
done
cd "$SPEC"
# TLC's own settings, not Maelstrom's: two collectors on one command line
# stop the JVM, so JAVA_TOOL_OPTIONS is cleared.
unset JAVA_TOOL_OPTIONS
# TLC unpacks its standard modules into a temporary folder and prints their
# paths: keep that folder in TLC_DIR too (emptied before each run).
rm -rf "$TLC_DIR/tmp"
mkdir -p "$TLC_DIR/tmp"
exec $LOWPRIO "$JAVA" -Xmx2g -XX:+UseParallelGC -XX:ParallelGCThreads=2 \
  -Djava.io.tmpdir="$TLC_DIR/tmp" -cp "$TLA2TOOLS" tlc2.TLC \
  -cleanup -metadir "$TLC_DIR/states" $workers "$@"
