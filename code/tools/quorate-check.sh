#!/bin/sh
# Builds quorate the way every chapter must leave it: formatted, no warnings,
# clippy clean (when clippy is installed), tests passing, `quorate
# --version` answering, the build using no crate but quorate itself (std
# only, OUTLINE.md), no unsafe code, and every question bank parsing.
# Niced, 2 jobs, this checkout's build folder (target/), so the Mac stays
# responsive and the disk holds one build.
#   sh code/tools/quorate-check.sh
set -e
CODE=$(cd "$(dirname "$0")/.." && pwd)
[ -f "$CODE/lab/env.sh" ] && . "$CODE/lab/env.sh"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$CODE/../target}
cd "$CODE"
nice -n 19 cargo fmt --check
(cd "$CODE/check" && nice -n 19 cargo fmt --check)   # the by-hand checker too (the Part 2 fixer found ch03.rs unformatted)
# one set of flags for every step, so cargo builds once, not once a step
export RUSTFLAGS="${RUSTFLAGS:-} -D warnings"
nice -n 10 cargo build -q -j 2 --release --all-targets
if cargo clippy --version >/dev/null 2>&1; then
  nice -n 10 cargo clippy -q -j 2 --release --all-targets -- -D warnings
else
  echo "quorate-check: clippy not installed, skipped (rustup component add clippy)"
fi
if ! TESTS=$(nice -n 10 cargo test -q -j 2 --release 2>&1); then
  echo "$TESTS" >&2
  echo "quorate-check: tests failed" >&2
  exit 1
fi
# one summary line: the tests of every target, added up
echo "$TESTS" | awk '/^test result:/ { p += $4; f += $6 }
  END { printf "tests: %d passed, %d failed\n", p, f }'
VERSION=$(nice -n 10 cargo run -q -j 2 --release -- --version)
case $VERSION in
  "quorate "*) ;;
  *) echo "quorate-check: quorate --version printed '$VERSION'" >&2; exit 1 ;;
esac
# From scratch: the standard library only. quorate has no dependency of any
# kind and no feature (OUTLINE.md: std-only), so Cargo.lock names quorate
# alone. code/check, the by-hand calculator, is a workspace of its own and
# never appears here. Chapter 10's SHA-256 and HMAC are files copied into
# quorate/src/vendor/, not a crate.
for section in dependencies build-dependencies dev-dependencies features; do
  if sed -n "/^\[$section\]/,/^\[/p" quorate/Cargo.toml |
    grep -qE '^[A-Za-z0-9_-]+[[:space:]]*='; then
    echo "quorate-check: quorate/Cargo.toml has [$section] entries (std only)" >&2
    exit 1
  fi
done
OTHERS=$(grep '^name = ' Cargo.lock | sed 's/name = "\(.*\)"/\1/' |
  grep -v -x quorate || true)
if [ -n "$OTHERS" ]; then
  echo "quorate-check: Cargo.lock names crates the book does not allow: $OTHERS" >&2
  exit 1
fi
# Unsafe code: none. lib.rs and every binary forbid it, and no file has it.
for f in quorate/src/lib.rs quorate/src/main.rs quorate/src/bin/*.rs; do
  [ -f "$f" ] || continue
  if ! grep -q '^#!\[forbid(unsafe_code)\]' "$f"; then
    echo "quorate-check: $f lost #![forbid(unsafe_code)]" >&2
    exit 1
  fi
done
BAD=$(grep -rlE 'unsafe[[:space:]]*(\{|fn|impl)' quorate/src quorate/examples quorate/tests 2>/dev/null || true)
if [ -n "$BAD" ]; then
  echo "quorate-check: unsafe code in $BAD" >&2
  exit 1
fi
# The copied files (chapter 10 on): each keeps its "Copied unchanged" or
# "Adapted from veil" header (DECISIONS.md lists them).
for f in quorate/src/vendor/*.rs; do
  [ -f "$f" ] || continue
  [ "$(basename "$f")" = mod.rs ] && continue
  if ! head -n 3 "$f" | grep -qE '^// (Copied unchanged|Adapted) from veil'; then
    echo "quorate-check: $f lost its 'Copied unchanged from veil' header" >&2
    exit 1
  fi
done
# Every question bank parses.
for b in quiz/*.txt; do
  [ -f "$b" ] || continue
  name=$(basename "$b" .txt)
  QUORATE_QUIZ="$CODE/quiz" nice -n 10 cargo run -q --release -- quiz "$name" --list >/dev/null
done
echo "$VERSION: builds clean, std only, tests pass ($(rustc --version))"
