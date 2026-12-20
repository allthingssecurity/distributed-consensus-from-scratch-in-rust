#!/bin/sh
# The world lab (chapters 3 to 10): quorate on small Linux machines in up to
# five regions, so a round trip takes as long as it does between London and
# Sydney, and a partition is a real one (appendix-world-lab.md).
#
# Two layers:
#   the provider layer makes and deletes the machines: `up` and `down`.
#     Google Cloud is implemented, in lab/world-gcp.sh (WORLD_PROVIDER=gcp,
#     the default).
#   the hosts layer does everything else over SSH, from a plain hosts file,
#     code/lab/world-hosts (git-ignored: it holds addresses). `up` writes it;
#     for machines anywhere else (another cloud, a box at home, a Raspberry
#     Pi) write it by hand, from lab/world-hosts.example.
#
# From code/:
#   sh lab/world.sh up [3|5]        make the machines (Google Cloud), write world-hosts
#   sh lab/world.sh status          one line a host: CPU, system, clock, sudo, firewall tool, quorate
#   sh lab/world.sh install         build quorate for each host's CPU (static, musl) and copy it to ~/quorate
#   sh lab/world.sh run 'CMD'       run CMD on every host at once; each line starts with the host's name
#   sh lab/world.sh put FILE PATH   copy FILE to PATH on every host
#   sh lab/world.sh start 'CMD'     start CMD in the background on every host (log ~/quorate.log)
#   sh lab/world.sh stop            stop what start started
#   sh lab/world.sh ping A B [N]    N pings from host A to host B (default 5)
#   sh lab/world.sh rtt [N]         N pings each way between every pair (default 20): min, median, avg, max
#   sh lab/world.sh clocks          each host's clock as chrony reports it (chronyc tracking)
#   sh lab/world.sh cut A B         a partition: A drops every packet from B, B every packet from A
#   sh lab/world.sh heal            remove every cut
#   sh lab/world.sh down            delete everything `up` made, then list to show nothing is left
#
# Requirements for a host (WRITERS.md, The world lab): Debian or Ubuntu (or
# alike), reachable with `ssh` without a password, `sudo` without a password
# (only cut and heal use it, for the firewall), chrony, ping, nftables or
# iptables, and an x86_64 or arm64 CPU. x86_64 hosts get
# target/x86_64-unknown-linux-musl/release/quorate, arm64 hosts
# target/aarch64-unknown-linux-musl/release/quorate: both are built on the Mac
# with rust-lld (Rust's own linker, shipped with the toolchain), static, so
# they need nothing installed on the host. rustup adds the two targets once:
#   rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl  (in code/)
#
# The hosts file, one line a host: NAME SSH-TARGET [PORT] [PEER-ADDRESS]
#   london  quorate@203.0.113.10  22
# PEER-ADDRESS is the address the other hosts reach this one at; when it is
# missing, world.sh asks the host (`ip route get`): on one cloud network that
# is the private address. Nothing this script prints shows an address: every
# address it knows is replaced by its host's name, and any other IPv4
# address by <addr>.
#
# Ports: quorate on host number N (its line in the hosts file) uses the peer
# port 4720+N and the key-value port 4730+N (env.sh `port peer N`, `port kv
# N`), as on the Mac. Only these ports, ping and SSH are open (world-gcp.sh).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"
WORLD_HOSTS=${WORLD_HOSTS:-$LAB/world-hosts}
WORLD_DIR=${WORLD_DIR:-$OUT/world}        # keys, known hosts, logs (not in git)
WORLD_KEY=${WORLD_KEY:-$WORLD_DIR/id_ed25519}
WORLD_PROVIDER=${WORLD_PROVIDER:-gcp}
export WORLD_HOSTS WORLD_DIR WORLD_KEY
mkdir -p "$WORLD_DIR"

die() {
  echo "world: $*" >&2
  exit 1
}

# --- The hosts file ----------------------------------------------------------

# hostlines: the hosts file without comments and blank lines
hostlines() {
  [ -f "$WORLD_HOSTS" ] || die "no hosts file $(rel "$WORLD_HOSTS"): run 'sh lab/world.sh up', or write one (lab/world-hosts.example)"
  sed -e 's/#.*//' "$WORLD_HOSTS" | awk 'NF >= 2'
}
names() { hostlines | awk '{ print $1 }'; }

# lookup NAME: set H_TARGET, H_PORT, H_ADDR (empty when not given) and H_N
# (the host's number, 1 to 5)
lookup() {
  _l=$(hostlines | awk -v n="$1" '$1 == n { print NR, $0; exit }')
  [ -n "$_l" ] || die "no host '$1' in $(rel "$WORLD_HOSTS") (hosts: $(names | tr '\n' ' '))"
  # shellcheck disable=SC2086
  set -- $_l
  H_N=$1 H_TARGET=$3 H_PORT=${4:-22} H_ADDR=${5:-}
}

# on NAME CMD: run CMD on host NAME, with QUORATE_NAME set to NAME. Every
# option keeps ssh from asking anything: no password prompt, and a host's key
# is learnt the first time into this lab's own known_hosts file (deleted by
# down). WORLD_KEY, when the file exists, is the key to log in with (up makes
# one); otherwise ssh uses your own keys and ~/.ssh/config.
sshopts() {
  echo "-o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR"
}
on() {
  _h=$1
  shift
  lookup "$_h"
  _cmd="QUORATE_NAME=$_h; export QUORATE_NAME; $*"
  if [ -f "$WORLD_KEY" ]; then set -- -i "$WORLD_KEY" -o IdentitiesOnly=yes; else set --; fi
  # shellcheck disable=SC2046
  ssh -n $(sshopts) -o "UserKnownHostsFile=$WORLD_DIR/known_hosts" "$@" \
    -p "$H_PORT" "$H_TARGET" "$_cmd"
}
copy_to() { # NAME FILE REMOTE-PATH
  lookup "$1"
  _f=$2 _r=$3
  if [ -f "$WORLD_KEY" ]; then set -- -i "$WORLD_KEY" -o IdentitiesOnly=yes; else set --; fi
  # shellcheck disable=SC2046
  scp -q $(sshopts) -o "UserKnownHostsFile=$WORLD_DIR/known_hosts" "$@" \
    -P "$H_PORT" "$_f" "$H_TARGET:$_r"
}

# peers: the file "NAME ADDRESS", one line a host, with each host's peer
# address (the hosts file's fourth column, else asked from the host). Kept in
# WORLD_DIR, never in git.
PEERS=$WORLD_DIR/peers
peers() {
  if [ -f "$PEERS" ] && [ "$PEERS" -nt "$WORLD_HOSTS" ]; then
    return 0
  fi
  for _h in $(names); do
    lookup "$_h"
    if [ -n "$H_ADDR" ]; then
      echo "$_h $H_ADDR" >"$WORLD_DIR/peer.$_h"
    else
      ( _a=$(on "$_h" "ip -4 route get 1.1.1.1" 2>/dev/null |
        sed -n 's/.* src \([0-9.]*\).*/\1/p')
        [ -n "$_a" ] && echo "$_h $_a" >"$WORLD_DIR/peer.$_h" ) &
    fi
  done
  wait
  : >"$PEERS.new"
  for _h in $(names); do
    [ -s "$WORLD_DIR/peer.$_h" ] || { rm -f "$PEERS.new"; die "$_h did not say its address (is it up? sh lab/world.sh status)"; }
    cat "$WORLD_DIR/peer.$_h" >>"$PEERS.new"
    rm -f "$WORLD_DIR/peer.$_h"
  done
  mv "$PEERS.new" "$PEERS"
}
addr_of() { peers; awk -v n="$1" '$1 == n { print $2 }' "$PEERS"; }

# mask: every address world.sh knows becomes its host's name, any other IPv4
# address <addr> (127.0.0.1 stays). Results files go through it.
mask() {
  {
    [ -f "$PEERS" ] && cat "$PEERS"
    hostlines 2>/dev/null | awk '{ t = $2; sub(/^.*@/, "", t); print $1, t }'
  } >"$WORLD_DIR/mask.list"
  perl -e '
    open(my $f, "<", shift) or die; my @m;
    while (<$f>) { my ($n, $a) = split; push @m, [quotemeta($a), $n] if defined $a }
    while (my $l = <STDIN>) {
      for my $p (@m) { my ($a, $n) = @$p; $l =~ s/(?<![\w.])$a(?![\w.])/$n/g }
      $l =~ s/(?<![\d.])(\d{1,3}(?:\.\d{1,3}){3})(?![\d.])/$1 eq "127.0.0.1" ? $1 : "<addr>"/ge;
      print $l }' "$WORLD_DIR/mask.list"
}

# each FUNC [ARGS]: run `FUNC NAME ARGS` for every host at once, then print
# each host's output in the hosts file's order, every line prefixed with the
# host's name. The status is 1 if any host's run failed.
each() {
  _w=$(names | awk '{ if (length($1) > w) w = length($1) } END { print w }')
  for _h in $(names); do
    ( "$@" "$_h" >"$WORLD_DIR/each.$_h" 2>&1; echo $? >"$WORLD_DIR/each.$_h.rc" ) &
  done
  wait
  _rc=0
  for _h in $(names); do
    _p=$(printf "%-${_w}s | " "$_h")
    sed "s/^/$_p/" "$WORLD_DIR/each.$_h" | mask
    [ "$(cat "$WORLD_DIR/each.$_h.rc")" = 0 ] || { _rc=1; echo "${_p}(failed, status $(cat "$WORLD_DIR/each.$_h.rc"))"; }
    rm -f "$WORLD_DIR/each.$_h" "$WORLD_DIR/each.$_h.rc"
  done
  return $_rc
}

# --- The commands -------------------------------------------------------------

# status: does each host meet the requirements above?
status_one() {
  on "$1" '
    . /etc/os-release
    sync=$(chronyc -n tracking 2>/dev/null | sed -n "s/^Leap status *: //p")
    if sudo -n true 2>/dev/null; then s=yes; else s=no; fi
    fw=$(sudo -n sh -c "command -v nft || command -v iptables" 2>/dev/null)
    q=$( [ -x ./quorate ] && ./quorate --version 2>/dev/null || echo none)
    echo "$(uname -m), $PRETTY_NAME; chrony: ${sync:-missing}; sudo: $s; firewall: ${fw:-none}; quorate: $q"'
}

# install: one static quorate per CPU kind the hosts have, copied to
# ~/quorate. rust-lld links it; it needs no C compiler and no Linux machine.
target_for() {
  case $1 in
    x86_64) echo x86_64-unknown-linux-musl ;;
    aarch64 | arm64) echo aarch64-unknown-linux-musl ;;
    *) return 1 ;;
  esac
}
arch_one() { on "$1" 'uname -m' >"$WORLD_DIR/arch.$1" 2>&1; }
install_one() {
  _t=$(target_for "$(cat "$WORLD_DIR/arch.$1")") || { echo "unsupported CPU $(cat "$WORLD_DIR/arch.$1")"; return 1; }
  copy_to "$1" "$CARGO_TARGET_DIR/$_t/release/quorate" quorate.new &&
    on "$1" "chmod 755 quorate.new && mv quorate.new quorate && echo \"$_t: \$(./quorate --version)\""
}
install() {
  for _h in $(names); do arch_one "$_h" & done
  wait
  _ts=$(for _h in $(names); do target_for "$(cat "$WORLD_DIR/arch.$_h")"; done | sort -u)
  for _t in $_ts; do
    (cd "$CODE" && rustup target list --installed | grep -qx "$_t") ||
      die "the Rust target $_t is missing: in code/, run rustup target add $_t"
    _v=$(echo "$_t" | tr 'a-z-' 'A-Z_')
    echo "world: building quorate for $_t (rust-lld, release, -j $JOBS)"
    (cd "$CODE" && env "CARGO_TARGET_${_v}_LINKER=rust-lld" nice -n "$NICE" \
      cargo build -q --release -j "$JOBS" --target "$_t" --bin quorate) || die "the build for $_t failed"
  done
  each install_one
  _rc=$?
  for _h in $(names); do rm -f "$WORLD_DIR/arch.$_h"; done
  return $_rc
}

run_one() { on "$1" "$RUN_CMD"; }
put_one() { copy_to "$1" "$PUT_FILE" "$PUT_PATH" && echo "copied $(basename "$PUT_FILE") to $PUT_PATH"; }

# start: CMD runs in the background on every host with QUORATE_NAME (this
# host), QUORATE_LISTEN (its peer address and port) and QUORATE_PEERS (every
# host as NAME=ADDRESS:PORT, comma-separated) in its environment.
# A cloud machine's public address is often not on the machine at all (on
# Google Cloud and AWS the provider's network translates it to the private
# one), so a node cannot listen on it. When a host's peer address is not one
# of its own, the node listens on the address the host sends from, and that
# address replaces the host's own entry in its QUORATE_PEERS; the other
# hosts still reach it at the peer address.
start_one() {
  lookup "$1"
  _a=$(addr_of "$1") _p=$(port peer "$H_N")
  # setsid: CMD and everything it starts form one process group, whose
  # number is the pid saved, so stop ends them all
  on "$1" "if [ -f quorate.pid ] && kill -0 \$(cat quorate.pid) 2>/dev/null; then echo 'already running: sh lab/world.sh stop'; exit 1; fi
    b=$_a
    if ! ip -4 -o addr show | awk -v a=$_a 'index(\$4, a \"/\") == 1 { f = 1 } END { exit !f }'; then
      b=\$(ip -4 route get $_a | sed -n 's/.* src \\([0-9.]*\\).*/\\1/p')
      [ -n \"\$b\" ] || { echo 'no address of its own to listen on'; exit 1; }
    fi
    QUORATE_LISTEN=\$b:$_p QUORATE_PEERS=\$(echo $START_PEERS | sed \"s/\\(^\\|,\\)$1=[^,]*/\\1$1=\$b:$_p/\") QUORATE_SEED=$QUORATE_SEED; export QUORATE_LISTEN QUORATE_PEERS QUORATE_SEED
    setsid sh -c '$START_CMD' >quorate.log 2>&1 </dev/null &
    echo \$! >quorate.pid; echo \"started, pid \$(cat quorate.pid), log ~/quorate.log\""
}
stop_one() {
  on "$1" 'if [ -f quorate.pid ]; then p=$(cat quorate.pid); kill -TERM -- "-$p" 2>/dev/null; rm -f quorate.pid; echo "stopped process group $p"; else echo "not running"; fi'
}

ping_pair() { # A B N
  _b=$(addr_of "$2")
  [ -n "$_b" ] || die "no address for $2"
  on "$1" "ping -n -c $3 -i 0.2 -W 2 $_b"
}

# rtt N: every host pings every other host N times (0.2 s apart), all pairs
# at once. Each reply's time is kept, so the median comes out too, not only
# ping's own min/avg/max.
rtt_pair() { # A B N -> "A B ms" for each reply, "A B lost" for each loss
  ping_pair "$1" "$2" "$3" 2>&1 | awk -v a="$1" -v b="$2" -v n="$3" '
    /time=/ { sub(/.*time=/, ""); sub(/ ms.*/, ""); print a, b, $0; got++ }
    END { for (i = got; i < n; i++) print a, b, "lost" }'
}
# median A B: the median of A and B's replies, both directions together
median() {
  awk -v a="$1" -v b="$2" '(($1 == a && $2 == b) || ($1 == b && $2 == a)) && $3 != "lost" { print $3 }' \
    "$WORLD_DIR/rtt.samples" | sort -n | awk '{ t[NR] = $1 } END { if (NR == 0) print "-";
      else printf "%.1f\n", (NR % 2) ? t[(NR + 1) / 2] : (t[NR / 2] + t[NR / 2 + 1]) / 2 }'
}
# stats A B: one row of the table, A's pings to B
stats() {
  _lost=$(awk -v a="$1" -v b="$2" '$1 == a && $2 == b && $3 == "lost"' "$WORLD_DIR/rtt.samples" | wc -l | tr -d ' ')
  awk -v a="$1" -v b="$2" '$1 == a && $2 == b && $3 != "lost" { print $3 }' "$WORLD_DIR/rtt.samples" | sort -n |
    awk -v a="$1" -v b="$2" -v lost="$_lost" '
    { t[NR] = $1; s += $1 }
    END { n = NR + lost
      if (NR == 0) { printf "%-8s %-8s %5d %5d %7s %7s %7s %7s\n", a, b, n, lost, "-", "-", "-", "-"; exit }
      m = (NR % 2) ? t[(NR + 1) / 2] : (t[NR / 2] + t[NR / 2 + 1]) / 2
      printf "%-8s %-8s %5d %5d %7.1f %7.1f %7.1f %7.1f\n", a, b, n, lost, t[1], m, s / NR, t[NR] }'
}
rtt() {
  _n=${1:-20}
  peers
  _all=$(names)
  for _a in $_all; do
    for _b in $_all; do
      [ "$_a" = "$_b" ] || rtt_pair "$_a" "$_b" "$_n" >"$WORLD_DIR/rtt.$_a.$_b" &
    done
  done
  wait
  for _a in $_all; do for _b in $_all; do
    [ "$_a" = "$_b" ] || { cat "$WORLD_DIR/rtt.$_a.$_b"; rm -f "$WORLD_DIR/rtt.$_a.$_b"; }
  done; done >"$WORLD_DIR/rtt.samples"
  echo "rtt: $_n pings each way between every pair (ICMP, 0.2 s apart), round trip in ms"
  printf '%-8s %-8s %5s %5s %7s %7s %7s %7s\n' from to sent lost min median avg max
  for _a in $_all; do for _b in $_all; do
    [ "$_a" = "$_b" ] || stats "$_a" "$_b"
  done; done
  echo
  echo "median round trip, both directions together, ms"
  printf '%-8s' ''
  for _b in $_all; do printf ' %8s' "$_b"; done
  echo
  for _a in $_all; do
    printf '%-8s' "$_a"
    for _b in $_all; do
      if [ "$_a" = "$_b" ]; then printf ' %8s' -; else printf ' %8s' "$(median "$_a" "$_b")"; fi
    done
    echo
  done
  {
    echo "# world-rtt.tsv: median round trip between two hosts of the world lab, in ms"
    echo "# ($_n ICMP pings each way, 0.2 s apart; both directions' replies together: sh lab/world.sh rtt $_n)"
    echo "# date: $(date -u +%Y-%m-%d)"
    printf 'a\tb\trtt_ms\n'
    _i=0
    for _a in $_all; do
      _i=$((_i + 1)) _j=0
      for _b in $_all; do
        _j=$((_j + 1))
        [ "$_j" -gt "$_i" ] && printf '%s\t%s\t%s\n' "$_a" "$_b" "$(median "$_a" "$_b")"
      done
    done
  } >"$WORLD_DIR/rtt.tsv"
  rm -f "$WORLD_DIR/rtt.samples"
  echo
  echo "rtt: the table for the simulator is in $(rel "$WORLD_DIR/rtt.tsv")"
}

# clocks: chrony's own report of each host's clock against its time source
# (on Google Cloud, the metadata server's NTP). The lines that say how far
# off the clock is and how fast it runs.
clocks_one() {
  on "$1" 'chronyc tracking | grep -E "^(Stratum|System time|Last offset|RMS offset|Frequency|Residual freq|Skew|Root delay|Root dispersion|Leap status)"'
}

# cut A B: A drops every packet that comes from B, and B every packet from A,
# in an nftables table of its own (quorate_cut), or with iptables when the
# host has no nft. Nothing is refused or answered: packets vanish, as in a
# broken link. heal deletes the table on every host.
cut_one() { # HOST OTHER-ADDRESS
  on "$1" "if sudo -n sh -c 'command -v nft' >/dev/null 2>&1; then
      sudo -n nft -f - <<EOF
table inet quorate_cut {
  chain input {
    type filter hook input priority -10; policy accept;
    ip saddr $2 drop
  }
}
EOF
      sudo -n nft list table inet quorate_cut
    else
      sudo -n iptables -I INPUT -s $2 -m comment --comment quorate_cut -j DROP &&
      sudo -n iptables -S INPUT | grep quorate_cut
    fi"
}
cut() {
  [ $# = 2 ] && [ "$1" != "$2" ] || die "usage: sh lab/world.sh cut HOST-A HOST-B (two different hosts)"
  _a=$(addr_of "$1") _b=$(addr_of "$2")
  [ -n "$_a" ] && [ -n "$_b" ] || die "no address for $1 or $2"
  echo "cut: $1 drops every packet from $2"
  cut_one "$1" "$_b" 2>&1 | sed "s/^/$1 | /" | mask
  echo "cut: $2 drops every packet from $1"
  cut_one "$2" "$_a" 2>&1 | sed "s/^/$2 | /" | mask
}
heal_one() {
  on "$1" "if sudo -n sh -c 'command -v nft' >/dev/null 2>&1; then
      if sudo -n nft list table inet quorate_cut >/dev/null 2>&1; then sudo -n nft delete table inet quorate_cut && echo 'cut removed'; else echo 'no cut'; fi
    else
      n=0; while sudo -n iptables -S INPUT | grep -q quorate_cut; do
        sudo -n iptables -D INPUT \$(sudo -n iptables -S INPUT | grep quorate_cut | head -n 1 | sed 's/^-A INPUT //'); n=\$((n + 1)); done
      [ \$n = 0 ] && echo 'no cut' || echo 'cut removed'
    fi"
}

provider() {
  _p=$LAB/world-$WORLD_PROVIDER.sh
  [ -f "$_p" ] || die "no provider script $(rel "$_p") (WORLD_PROVIDER=$WORLD_PROVIDER)"
  sh "$_p" "$@"
}

cmd=${1:-}
[ $# -gt 0 ] && shift
case $cmd in
  up) provider up "$@" ;;
  down) provider down "$@" ;;
  status) each status_one ;;
  install) install ;;
  run)
    [ $# -ge 1 ] || die "usage: sh lab/world.sh run 'CMD'"
    RUN_CMD=$*
    each run_one
    ;;
  put)
    [ $# = 2 ] && [ -f "$1" ] || die "usage: sh lab/world.sh put LOCAL-FILE REMOTE-PATH"
    PUT_FILE=$1 PUT_PATH=$2
    each put_one
    ;;
  start)
    [ $# -ge 1 ] || die "usage: sh lab/world.sh start 'CMD' (for example './quorate ...')"
    peers
    START_CMD=$*
    START_PEERS=$(i=0; for h in $(names); do i=$((i + 1)); printf '%s%s=%s:%s' "${sep:-}" "$h" "$(addr_of "$h")" "$(port peer "$i")"; sep=,; done)
    each start_one
    ;;
  stop) each stop_one ;;
  ping)
    [ $# -ge 2 ] || die "usage: sh lab/world.sh ping HOST-A HOST-B [COUNT]"
    lookup "$1"
    lookup "$2"
    echo "ping: $1 to $2, ${3:-5} pings"
    ping_pair "$1" "$2" "${3:-5}" >"$WORLD_DIR/ping.out" 2>&1
    _rc=$?
    mask <"$WORLD_DIR/ping.out"
    rm -f "$WORLD_DIR/ping.out"
    exit $_rc
    ;;
  rtt) rtt "$@" ;;
  clocks) peers; each clocks_one ;;
  cut)
    [ $# = 2 ] && lookup "$1" && lookup "$2"
    peers
    cut "$@"
    ;;
  heal) peers; each heal_one ;;
  *)
    echo "usage: sh lab/world.sh up [3|5] | status | install | run 'CMD' | put FILE PATH | start 'CMD' | stop | ping A B [N] | rtt [N] | clocks | cut A B | heal | down" >&2
    exit 2
    ;;
esac
