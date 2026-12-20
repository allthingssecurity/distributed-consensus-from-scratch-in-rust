#!/bin/sh
# Chapter 8: put Diego Ongaro's raft.tla (github.com/ongardie/raft.tla,
# CC BY 4.0) next to this folder's MCraft.tla and MCraft.cfg, in
# code/lab/out/ch08/raft-tla/, for TLC. The spec is fetched, not kept in
# this repository; the commit is pinned, so every reader checks the same
# file. From the top of the clone:
#   sh code/ch08-finding-the-bug-before-the-customers-do/raft-tla/fetch-raft-tla.sh
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/../../lab/env.sh"
REV=6ecbdbcf1bcde2910367cdfd67f31b0bae447ddd
SRC=$CACHE/raft.tla
RUN=$OUT/ch08/raft-tla
if [ ! -d "$SRC/.git" ]; then
  mkdir -p "$CACHE"
  git clone -q https://github.com/ongardie/raft.tla.git "$SRC"
fi
git -C "$SRC" checkout -q "$REV"
rm -rf "$RUN"
mkdir -p "$RUN"
cp "$SRC/raft.tla" "$HERE/MCraft.tla" "$HERE/MCraft.cfg" "$RUN/"
echo "raft.tla at $(git -C "$SRC" rev-parse --short=12 HEAD): $(wc -l <"$RUN/raft.tla" | tr -d ' ') lines, in $(rel "$RUN")"
