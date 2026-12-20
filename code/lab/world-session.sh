#!/bin/sh
# One world-lab session that saves what the book quotes: up 5, install,
# status, rtt, clocks, a cut and a heal, down. Writes results/raw/world-*.txt
# and code/lab/world-rtt.tsv. About 8 minutes; costs about one cent
# (WRITERS.md, The world lab). From code/:
#   sh lab/world-session.sh
# Whatever happens, the script ends with down: a trap runs it on any exit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"
W="sh $LAB/world.sh"
RAW=$RESULTS/raw
mkdir -p "$RAW"
DOWNED=
finish() {
  [ -n "$DOWNED" ] && return
  echo "world-session: stopped early; running down" >&2
  $W down
}
trap finish EXIT
trap 'exit 1' INT TERM

REGIONS="london europe-west2, us-east us-east1, us-west us-west1, mumbai asia-south1, sydney australia-southeast1"
# save NAME COMMAND...: the header, the command's output, the time it took
save() {
  _f=$RAW/world-$1.txt
  shift
  {
    header "sh lab/world.sh $*  (in code/)"
    echo "# hosts: 5 Google Cloud e2-micro machines, Debian 12, one per region: $REGIONS"
    echo "# measured: on Google Cloud machines; a reader's round trips, clock offsets and times will differ"
  } >"$_f"
  _s=$(date +%s)
  $W "$@" >>"$_f" 2>&1
  _rc=$?
  echo "# took: $(( $(date +%s) - _s )) s, exit status $_rc" >>"$_f"
  cat "$_f"
  return $_rc
}

# quorate for the Mac too, to compare its simulator's output with the hosts'
(cd "$CODE" && nice -n "$NICE" cargo build -q --release -j "$JOBS" --bin quorate) || exit 1
mac_sim=$(QUORATE_SEED=swaledale "$QUORATE" sim | shasum -a 256 | cut -c 1-16)

T0=$(date +%s)
save up up 5 || exit 1
T_UP=$(date +%s)
save install install || exit 1
{
  echo
  echo "# the same simulator run on every host, compared with the Mac's (sha256 of the output, first 16 digits)"
  printf '%-7s | %s\n' mac "$mac_sim"
  $W run 'QUORATE_SEED=swaledale ./quorate sim | sha256sum | cut -c 1-16'
} >>"$RAW/world-install.txt" 2>&1
save status status
save rtt rtt 20
{
  echo "# world-rtt.tsv: from results/raw/world-rtt.txt; read by the simulator (WRITERS.md, The world lab)"
  grep -v '^# world-rtt.tsv' "$OUT/world/rtt.tsv"
} >"$LAB/world-rtt.tsv"
save clocks clocks

# the cut: london and mumbai lose each other; london still reaches us-east
f=$RAW/world-cut.txt
{
  header "sh lab/world.sh ping london mumbai 5; cut london mumbai; ping london mumbai 5; ping london us-east 5; heal; ping london mumbai 5  (in code/)"
  echo "# hosts: 5 Google Cloud e2-micro machines, Debian 12, one per region: $REGIONS"
  echo "# measured: on Google Cloud machines; a reader's round trips and times will differ"
  $W ping london mumbai 5
  echo
  $W cut london mumbai
  echo
  $W ping london mumbai 5
  echo "# ping's exit status: $?"
  echo
  $W ping london us-east 5
  echo
  $W heal
  echo
  $W ping london mumbai 5
} >"$f" 2>&1
cat "$f"
# chrony needs a few minutes of samples before its skew and dispersion
# settle: the clocks again, at least 4 minutes after up finished
while [ $(( $(date +%s) - T_UP )) -lt 240 ]; do sleep 10; done
save clocks-later clocks
T1=$(date +%s)
save down down
DOWNED=1
awk -v t0="$T0" -v t1="$T1" -v t2="$(date +%s)" 'BEGIN { printf "# session: %.1f min from up to the end of down (up to the last measurement: %.1f min)\n", (t2 - t0) / 60, (t1 - t0) / 60 }' >>"$RAW/world-down.txt"
check_private "$RAW"/world-*.txt "$LAB/world-rtt.tsv" || exit 1
if grep -n -E '([0-9]{1,3}[.]){3}[0-9]{1,3}' "$RAW"/world-*.txt "$LAB/world-rtt.tsv" | grep -v '127[.]0[.]0[.]1'; then
  echo "world-session: a results file shows an address" >&2
  exit 1
fi
echo "world-session: done; results in results/raw/world-*.txt"
