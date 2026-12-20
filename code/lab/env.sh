# Settings and helpers shared by the chapters' run.sh files, the lab's
# scripts (fetch.sh, maelstrom.sh, tlc.sh, etcd-cluster.sh) and the tools.
# Every value can be overridden from the environment, so you never need to
# edit this file:
#   QUORATE_SEED=other sh code/ch05-the-ledger/run.sh
# Nothing here is secret. Scripts source this file; a reader never does:
# every command the book shows names its tool by its path in the checkout
# (sh lab/maelstrom.sh ..., sh lab/etcd-cluster.sh ...), and sets on the
# line (or exports in that terminal) what it needs.

# The book's root, whichever folder a script is called from (code/lab/,
# code/tools/ or code/chNN-slug/: all two levels below the root). bash sets
# BASH_SOURCE when sourced; zsh and dash set $0 to the script that sources
# this file, which lives two levels below the root too.
_env_here=${BASH_SOURCE:-$0}
BOOK=${BOOK:-$(cd "$(dirname "$_env_here")/../.." && pwd)}
CODE=${CODE:-$BOOK/code}
LAB=${LAB:-$CODE/lab}
RESULTS=${RESULTS:-$BOOK/results}     # a verify run sets RESULTS=<scratch>
OUT=${OUT:-$LAB/out}                  # scratch files a run makes (not in git)
CACHE=${CACHE:-$LAB/cache}            # the downloads (not in git)
BIN=${BIN:-$LAB/bin}                  # the unpacked tools (not in git)
SHIM=${SHIM:-$LAB/shim}               # the no-op gnuplot (in git)
# The build folder of this checkout (code/.cargo/config.toml names the same
# place). Each writer's git worktree builds into its own target/, so two
# chapters built side by side never overwrite each other's quorate.
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$BOOK/target}
export CARGO_TARGET_DIR
QUORATE=${QUORATE:-$CARGO_TARGET_DIR/release/quorate}
# the scaffold's Maelstrom echo node ("Before you start")
QUORATE_ECHO=${QUORATE_ECHO:-$CARGO_TARGET_DIR/release/quorate-echo}
# check, the by-hand calculator: a workspace of its own, built into
# code/check/target/ (cargo build --release --locked in code/check).
CHECK=${CHECK:-$CODE/check/target/release/check}

# --- Pinned versions (research/probe/REPORT.md, 2026-12-20; fetch.sh) ---
RUST=${RUST:-1.100.1}                 # same as code/rust-toolchain.toml
TEMURIN_VERSION=${TEMURIN_VERSION:-25.0.5.1+2}   # the JRE Maelstrom and TLC run on
MAELSTROM_VERSION=${MAELSTROM_VERSION:-0.2.4}
TLA_VERSION=${TLA_VERSION:-1.8.0}     # tla2tools.jar (TLC)
ETCD_VERSION=${ETCD_VERSION:-3.7.5}

# --- The lab's own tools (fetch.sh unpacks them into bin/) ---
# The JRE: macOS's tarball keeps the runtime under Contents/Home, Linux's
# does not. Nothing is installed system-wide.
if [ -d "$BIN/jre/Contents/Home" ]; then
  JAVA_HOME=${JAVA_HOME_LAB:-$BIN/jre/Contents/Home}
else
  JAVA_HOME=${JAVA_HOME_LAB:-$BIN/jre}
fi
export JAVA_HOME
JAVA=${JAVA:-$JAVA_HOME/bin/java}
MAELSTROM_JAR=${MAELSTROM_JAR:-$BIN/maelstrom/lib/maelstrom.jar}
TLA2TOOLS=${TLA2TOOLS:-$BIN/tla2tools.jar}
ETCD=${ETCD:-$BIN/etcd/etcd}
ETCDCTL=${ETCDCTL:-$BIN/etcd/etcdctl}
# Maelstrom runs `gnuplot` for its latency and rate graphs. Without it every
# verdict is ":valid? :unknown" (exit 2), so the lab puts a no-op gnuplot
# first on PATH: it reads the plot and draws nothing (REPORT.md). Maelstrom's
# own launcher runs `java` from PATH and ignores JAVA_HOME, so the JRE's bin
# goes on PATH too.
PATH="$SHIM:$JAVA_HOME/bin:$BIN/maelstrom:$BIN/etcd:$PATH"
export PATH
# Maelstrom's JVM takes a quarter of the Mac's memory by default; these cap
# it at 512 MB with the serial collector (peak about 370 MB instead of 820
# MB, same verdicts: REPORT.md), so an 8 GB Mac stays usable. The JVM then
# prints "Picked up JAVA_TOOL_OPTIONS: ..." on stderr. tlc.sh sets its own.
JAVA_TOOL_OPTIONS=${JAVA_TOOL_OPTIONS:--Xmx512m -XX:+UseSerialGC}
export JAVA_TOOL_OPTIONS
# Logs the book captures (etcd's above all) carry their times in UTC, the
# same on every reader's Mac.
TZ=UTC
export TZ

# --- Maelstrom's settings (REPORT.md) ---
# lin-kv: three nodes, two clients a node, 50 requests a second for 30 s,
# the network cut into two sides every 3 s on average. The probe's naive
# store failed 3 runs of 3 with these; with the default schedule (every
# 10 s in a 20 s run) it failed once in three.
LIN_KV_FLAGS=${LIN_KV_FLAGS:---node-count 3 --concurrency 2n --rate 50 --time-limit 30 --nemesis partition --nemesis-interval 3}
# Maelstrom writes each run's store/ (history, results, node logs) into the
# folder it runs in; maelstrom.sh runs it in MAELSTROM_DIR.
MAELSTROM_DIR=${MAELSTROM_DIR:-$OUT/maelstrom}
TLC_DIR=${TLC_DIR:-$OUT/tlc}          # TLC's states/ and trace files
ETCD_DIR=${ETCD_DIR:-$OUT/etcd}       # etcd's data and logs

# --- Keep the Mac responsive (WRITERS.md, The lab) ---
# Every build and run is niced; cargo builds with 2 jobs; a program that
# uses threads uses at most THREADS of them. The JVM tools and etcd also run
# in the background band (taskpolicy -b on macOS).
NICE=${NICE:-19}
JOBS=${JOBS:-2}
THREADS=${THREADS:-4}
if command -v taskpolicy >/dev/null 2>&1; then
  LOWPRIO=${LOWPRIO:-nice -n 19 taskpolicy -b}
else
  LOWPRIO=${LOWPRIO:-nice -n 19}
fi

# --- Deterministic outputs (WRITERS.md) ---
# The book's randomness: the simulator's random source (built in chapter
# 1) is seeded from QUORATE_SEED, so every message the simulator loses,
# delays or duplicates, every election timeout and every planted fault is
# the book's on every run and every machine.
QUORATE_SEED=${QUORATE_SEED:-swaledale}
export QUORATE_SEED

# --- Timing (STYLE.md, Numbers) ---
# A timed result is the median of RUNS runs, with the fastest and slowest,
# and its results file carries this warning.
RUNS=${RUNS:-5}
TIMING_WARNING=${TIMING_WARNING:-"measured on one machine with other programs running; a reader's numbers will differ"}

# --- The book's public repository (build.py's REPO; chapter headers link it) ---
REPO=${REPO:-https://github.com/allthingssecurity/distributed-consensus-from-scratch-in-rust}

# ---------------------------------------------------------------------------
# Ports (WRITERS.md, Ports; OUTLINE.md, Lab and ports). Every address is
# 127.0.0.1: on macOS `localhost` is ::1 first, and a client that asks ::1
# never reaches a server bound to 127.0.0.1. Maelstrom and TLC use no port.
LOOPBACK=${LOOPBACK:-127.0.0.1}

# port ROLE [N]: the port of ROLE (N: which member, 1 to 4 or 1 to 5).
#   port etcd-client 2   4702      port etcd-peer 2   4712
#   port peer 3          4723      port kv 3          4733
#   port serve           4780      port scratch       4790 + the chapter
port() {
  _n=${2:-1}
  case $_n in
    '' | *[!0-9]*) echo "port: '$_n' is not a member number" >&2; return 1 ;;
  esac
  case $1 in
    etcd-client) _b=4700; _max=4 ;;   # etcd's client URLs, e1 to e3 (e4 joins in ch06)
    etcd-peer) _b=4710; _max=4 ;;     # etcd's peer URLs
    peer) _b=4720; _max=5 ;;          # quorate's UDP driver, node to node
    kv) _b=4730; _max=5 ;;            # quorate's key-value clients
    serve) echo 4780; return 0 ;;     # maelstrom serve -b 127.0.0.1 -p 4780
    scratch)                          # a writer's own one-off checks
      _c=$(printf '%s' "${CH:-ch00}" | sed 's/^ch0*//')
      echo $((4790 + ${_c:-0})); return 0 ;;
    *) echo "port: no role '$1' (WRITERS.md, Ports)" >&2; return 1 ;;
  esac
  if [ "$_n" -lt 1 ] || [ "$_n" -gt "$_max" ]; then
    echo "port: $1 has members 1 to $_max" >&2
    return 1
  fi
  echo $((_b + _n))
}

# addr ROLE [N]: 127.0.0.1:PORT.
addr() {
  echo "$LOOPBACK:$(port "$@")"
}

# port_free PORT: true if no program has PORT open.
port_free() {
  ! lsof -nP -i ":$1" >/dev/null 2>&1
}

# wait_port PORT [SECONDS]: wait until a program listens on PORT (default
# 10 seconds); false if none did.
wait_port() {
  _t=$(( ${2:-10} * 10 ))
  while [ "$_t" -gt 0 ]; do
    if ! port_free "$1"; then return 0; fi
    sleep 0.1
    _t=$((_t - 1))
  done
  echo "wait_port: nothing opened port $1" >&2
  return 1
}

# Servers. run.sh starts every long-running program with start_bg and calls
#   trap stop_all EXIT INT TERM
# once, before the first one, so that nothing outlives the run, even when a
# check fails half way (WRITERS.md: nothing left running).
# start_bg NAME CMD [ARGS...]: run CMD niced in the background, its output
# in $OUT/$CH/NAME.log, its process id kept in $OUT/$CH/pids.
start_bg() {
  _name=$1
  shift
  mkdir -p "$OUT/$CH"
  nice -n "$NICE" "$@" >"$OUT/$CH/$_name.log" 2>&1 &
  echo "$! $_name" >>"$OUT/$CH/pids"
}

# stop_all: stop every program start_bg started for this chapter, and the
# etcd cluster if this run started one (ETCD_STARTED=1).
stop_all() {
  if [ "${ETCD_STARTED:-}" = 1 ]; then
    sh "$LAB/etcd-cluster.sh" stop >/dev/null 2>&1 || true
    ETCD_STARTED=
  fi
  [ -f "$OUT/$CH/pids" ] || return 0
  while read -r _pid _name; do
    kill "$_pid" 2>/dev/null || true
  done <"$OUT/$CH/pids"
  while read -r _pid _name; do
    wait "$_pid" 2>/dev/null || true
  done <"$OUT/$CH/pids"
  rm -f "$OUT/$CH/pids"
}

# lab_ready: stop with a message if fetch.sh has not run in this checkout.
lab_ready() {
  for _f in "$JAVA" "$MAELSTROM_JAR" "$TLA2TOOLS" "$ETCD" "$ETCDCTL"; do
    if [ ! -e "$_f" ]; then
      echo "$(rel "$_f") is missing: run sh code/lab/fetch.sh first" >&2
      return 1
    fi
  done
}

# ---------------------------------------------------------------------------
# Helpers for run.sh (code/lab/run-template.sh shows each in use).

# machine: the computer in one line: model, CPU, cores, memory, operating
# system. Never the login name or the host name.
machine() {
  if command -v sw_vers >/dev/null 2>&1; then
    _mem=$(( $(sysctl -n hw.memsize) / 1073741824 ))
    echo "$(sysctl -n machdep.cpu.brand_string), $(sysctl -n hw.ncpu) cores, ${_mem} GiB," \
      "macOS $(sw_vers -productVersion) ($(uname -m)), model $(sysctl -n hw.model)"
  else
    _cpu=$(sed -n 's/^model name[[:space:]]*: //p' /proc/cpuinfo 2>/dev/null | head -n 1)
    [ -n "$_cpu" ] || _cpu=$(uname -m)
    _mem=$(awk '/^MemTotal:/ { printf "%d", $2 / 1048576 }' /proc/meminfo 2>/dev/null)
    echo "$_cpu, $(getconf _NPROCESSORS_ONLN) cores, ${_mem} GiB," \
      "$(. /etc/os-release 2>/dev/null && echo "$PRETTY_NAME"), Linux $(uname -r) ($(uname -m))"
  fi
}

# rel PATH: the path relative to the book's root (results never name the
# home folder).
rel() {
  case $1 in
    "$BOOK"/*) echo "${1#"$BOOK"/}" ;;
    *) echo "$1" ;;
  esac
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  else
    shasum -a 256 "$1" | cut -d ' ' -f 1
  fi
}

# header COMMAND [INPUT...]: the lines every results file starts with: the
# command as the chapter writes it, the machine, the Rust used and the
# build, the seed, each input file with its size and hash, and the date.
header() {
  echo "# command: $1"
  shift
  echo "# machine: $(machine)"
  echo "# rust: $(cd "$CODE" && rustc --version)"
  echo "# build: cargo build --release -j $JOBS, profile release${RUSTFLAGS:+, RUSTFLAGS=$RUSTFLAGS}"
  echo "# seed: QUORATE_SEED=$QUORATE_SEED"
  for _f in "$@"; do
    _s=$(sha256 "$_f")
    echo "# input: $(rel "$_f") ($(wc -c <"$_f" | tr -d ' ') bytes, sha256 $(echo "$_s" | cut -c 1-12))"
  done
  echo "# date: $(date -u +%Y-%m-%d)"
}

# referee_header: one line naming the referees' versions, for a results
# file that holds a referee's output (STYLE.md: version-dependent).
referee_header() {
  echo "# referees: Maelstrom $MAELSTROM_VERSION on Temurin $TEMURIN_VERSION, TLC (tla2tools.jar $TLA_VERSION), etcd $ETCD_VERSION"
}

# measured_header: the line a results file adds when its values come from a
# run that is not deterministic (Maelstrom's clients and nemesis pick their
# own timing, etcd picks its leader and IDs, times vary).
measured_header() {
  echo "# measured: on the author's Mac; a reader's times, leaders and message counts will differ"
}

# timed_header N: the two lines a results file with times in it adds.
timed_header() {
  echo "# runs: $1 (wall time: the median, and the fastest and slowest)"
  echo "# timing: $TIMING_WARNING"
}

# timeit N COMMAND [ARGS...]: run the command N times (niced), print its
# output from the first run, then one line: "# wall: median 0.41 s, min
# 0.40 s, max 0.44 s, 5 runs". The times come from `time -p` (to 0.01 s).
timeit() {
  _n=$1
  shift
  mkdir -p "$OUT"
  _times=$(mktemp "$OUT/timeit.XXXXXX")
  _i=0
  while [ "$_i" -lt "$_n" ]; do
    # time -p writes "real 0.41" to its standard error; the command's own
    # standard error is dropped inside sh -c.
    if [ "$_i" = 0 ]; then
      { /usr/bin/time -p nice -n "$NICE" sh -c 'exec "$@" 2>/dev/null' sh "$@"; } 2>>"$_times"
    else
      { /usr/bin/time -p nice -n "$NICE" sh -c 'exec "$@" 2>/dev/null' sh "$@" >/dev/null; } 2>>"$_times"
    fi
    _i=$((_i + 1))
  done
  awk '$1 == "real" { print $2 }' "$_times" | sort -n | awk '{ t[NR] = $1 }
    END { m = (NR % 2) ? t[(NR + 1) / 2] : (t[NR / 2] + t[NR / 2 + 1]) / 2
          printf "# wall: median %.2f s, min %.2f s, max %.2f s, %d runs\n", m, t[1], t[NR], NR }'
  rm -f "$_times"
}

# check_private FILE...: stop if a results file names the home folder, the
# login or the host (the private-path leak check: STYLE.md, WRITERS.md).
check_private() {
  for _f in "$@"; do
    if grep -q -e "$HOME" -e "/Users/" -e "/home/" -e "$(id -un)" -e "$(hostname -s 2>/dev/null || hostname)" "$_f"; then
      echo "$(rel "$_f") names the home folder, the login or the host" >&2
      return 1
    fi
  done
}

# strip_paths: a filter for the few tools that print a file's full path
# (TLC's trace file, Maelstrom's "Wrote .../results.edn"): the checkout's
# own path becomes a path relative to the book's root, and any other path
# in the home folder starts with ~. The one change a results file may make
# to a tool's output; the results file's header says it was applied.
strip_paths() {
  sed -e "s|$BOOK/||g" -e "s|$HOME|~|g"
}

# check_no_localhost FILE...: stop if a results file shows a run that went
# to `localhost` or ::1, where the book uses 127.0.0.1 (a chapter that
# shows the difference on purpose names that file in ALLOW_LOCALHOST).
check_no_localhost() {
  for _f in "$@"; do
    case " ${ALLOW_LOCALHOST:-} " in *" $(basename "$_f") "*) continue ;; esac
    if grep -q -e 'localhost:[0-9]' -e '\[::1\]' "$_f"; then
      echo "$(rel "$_f") shows localhost or ::1; the book uses 127.0.0.1 (STYLE.md)" >&2
      return 1
    fi
  done
}
