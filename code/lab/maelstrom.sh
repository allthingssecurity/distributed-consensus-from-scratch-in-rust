#!/bin/sh
# Runs Maelstrom 0.2.4 on the lab's own Java runtime, with the no-op gnuplot
# and the memory cap (env.sh), at low priority so the Mac stays responsive.
# Everything after the script's name goes to Maelstrom, as its own command
# line would take it. From code/:
#   sh lab/maelstrom.sh test -w echo --bin ../target/release/quorate-echo --node-count 1 --time-limit 10
#   sh lab/maelstrom.sh serve -b 127.0.0.1 -p 4780
# Maelstrom writes each run into store/ under the folder it runs in; this
# script runs it in code/lab/out/maelstrom (MAELSTROM_DIR), so runs never
# land in the code. The --bin program is reached through a link in that
# folder, bin/NAME, so Maelstrom's logs name bin/NAME and never your home
# folder. The exit status is Maelstrom's: 0 valid, 1 invalid, 2 unknown.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"
lab_ready
mkdir -p "$MAELSTROM_DIR/bin"
# rewrite --bin PATH as --bin bin/NAME, a link to the program
n=$#
want_bin=
while [ "$n" -gt 0 ]; do
  a=$1
  shift
  n=$((n - 1))
  if [ -n "$want_bin" ]; then
    want_bin=
    case $a in /*) abs=$a ;; *) abs=$(pwd)/$a ;; esac
    if [ ! -x "$abs" ]; then
      echo "maelstrom.sh: $a is not a program (build it first: cargo build --release, from code/)" >&2
      exit 2
    fi
    ln -sf "$abs" "$MAELSTROM_DIR/bin/$(basename "$a")"
    a=bin/$(basename "$a")
  elif [ "$a" = --bin ]; then
    want_bin=1
  fi
  set -- "$@" "$a"
done
cd "$MAELSTROM_DIR"
exec $LOWPRIO "$JAVA" -Djava.awt.headless=true -jar "$MAELSTROM_JAR" "$@"
