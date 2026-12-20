#!/bin/sh
# The world lab's provider layer for Google Cloud: `up` makes the machines and
# writes code/lab/world-hosts; `down` deletes everything up made and lists
# what is left (nothing). Called by world.sh (sh lab/world.sh up 5); every
# other world.sh command works from the hosts file alone.
#
# What up makes (appendix-world-lab.md explains each step):
#   - a network of its own, quorate-lab, with one subnet in each region it
#     uses (quorate-lab-london and so on), so no other machine of the
#     project shares it;
#   - two firewall rules on it, both for machines tagged quorate-lab:
#       quorate-lab-peers  tcp and udp 4721-4735 (quorate's peer and
#                          key-value ports) and ICMP (ping), only from
#                          machines tagged quorate-lab;
#       quorate-lab-ssh    tcp 22, only from this Mac's public address;
#     a Google Cloud network refuses every other inbound packet;
#   - 3 or 5 e2-micro machines (the smallest type; quorate needs no more),
#     Debian 12, a 10 GB standard disk, labelled book=consensus, no service
#     account (they can call no Google Cloud API), project-wide SSH keys
#     blocked; the only login is a key made for this lab
#     (code/lab/out/world/id_ed25519, user quorate);
#   - chrony on each machine, set to Google's own time server
#     (metadata.google.internal), by a start-up script: Google's Debian 12
#     image keeps time with systemd-timesyncd, which cannot say how far off
#     the clock is, and world.sh clocks reads chrony's report.
#
# The project is the one gcloud uses now (gcloud config get-value project);
# this script writes neither it nor any address into a file in git, and
# gcloud's own output (which names both) goes to code/lab/out/world/gcloud.log.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"
WORLD_HOSTS=${WORLD_HOSTS:-$LAB/world-hosts}
WORLD_DIR=${WORLD_DIR:-$OUT/world}
WORLD_KEY=${WORLD_KEY:-$WORLD_DIR/id_ed25519}
LOG=$WORLD_DIR/gcloud.log
NET=quorate-lab
LABEL=book=consensus
MACHINE=${WORLD_MACHINE:-e2-micro}
mkdir -p "$WORLD_DIR"

# name, region, zone: the five, in the book's order. A 3-machine run uses
# london, us-east and mumbai (WRITERS.md, The world lab).
ALL="london:europe-west2:europe-west2-b
us-east:us-east1:us-east1-b
us-west:us-west1:us-west1-b
mumbai:asia-south1:asia-south1-b
sydney:australia-southeast1:australia-southeast1-b"
THREE="london us-east mumbai"

die() {
  echo "world-gcp: $*" >&2
  exit 1
}
command -v gcloud >/dev/null 2>&1 || die "gcloud is not installed (https://cloud.google.com/sdk/docs/install)"
PROJECT=$(gcloud config get-value project 2>/dev/null)
[ -n "$PROJECT" ] || die "gcloud has no project: gcloud config set project YOUR-PROJECT"

# g ARGS: gcloud, quiet, its output into the log; on failure the log's last
# lines, with the project's name taken out
g() {
  echo "+ gcloud $*" >>"$LOG"
  if ! gcloud --quiet "$@" >>"$LOG" 2>&1; then
    echo "world-gcp: gcloud $1 $2 $3 failed:" >&2
    tail -n 5 "$LOG" | sed -e "s|$PROJECT|<project>|g" -e "s|$HOME|~|g" -e 's/[0-9]\{1,3\}\(\.[0-9]\{1,3\}\)\{3\}/<addr>/g' >&2
    return 1
  fi
}

# leftovers: everything of the lab's that exists, one line each (empty: none)
leftovers() {
  gcloud compute instances list --filter="labels.book=consensus" --format='value(name)' 2>>"$LOG" | sed 's/^/instance /'
  gcloud compute disks list --filter="name~^quorate- OR labels.book=consensus" --format='value(name)' 2>>"$LOG" | sed 's/^/disk /'
  gcloud compute firewall-rules list --filter="name~^$NET" --format='value(name)' 2>>"$LOG" | sed 's/^/firewall-rule /'
  gcloud compute networks subnets list --filter="network~/$NET\$" --format='value(name)' 2>>"$LOG" | sed 's/^/subnet /'
  gcloud compute networks list --filter="name=$NET" --format='value(name)' 2>>"$LOG" | sed 's/^/network /'
}

up() {
  n=${1:-5}
  case $n in
    3) names=$THREE ;;
    5) names=$(echo "$ALL" | cut -d : -f 1) ;;
    *) die "up takes 3 or 5 machines, not $n" ;;
  esac
  # the guard: one session at a time, and never over an unfinished one
  left=$(leftovers)
  [ -z "$left" ] || die "a session is still up (run sh lab/world.sh down first):
$left"
  [ ! -f "$WORLD_HOSTS" ] || die "$(rel "$WORLD_HOSTS") exists: a session is up, or the file is yours (run down, or move it)"
  # this Mac's public address, as Google's own name servers see it
  me=$(dig +short -4 TXT o-o.myaddr.l.google.com @ns1.google.com 2>/dev/null | tr -d '"')
  case $me in
    *.*.*.*) ;;
    *) me=$(curl -s -4 --max-time 10 https://checkip.amazonaws.com | tr -d ' \n') ;;
  esac
  case $me in
    *[!0-9.]* | '') die "could not find this Mac's public address" ;;
  esac
  # if anything below fails, delete whatever was made
  trap 'echo "world-gcp: up failed; deleting what it made" >&2; down' EXIT
  echo "$n" >"$WORLD_DIR/session.machines"
  [ -f "$WORLD_KEY" ] || ssh-keygen -q -t ed25519 -N '' -C quorate-lab -f "$WORLD_KEY"
  echo "quorate:$(cat "$WORLD_KEY.pub")" >"$WORLD_DIR/ssh-keys"
  # runs as root at first boot: chrony, from Debian, with Google's server only
  cat >"$WORLD_DIR/startup.sh" <<'EOF2'
#!/bin/sh
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq && apt-get install -y -qq chrony >/dev/null
echo 'server metadata.google.internal prefer iburst' >/etc/chrony/sources.d/google.sources
sed -i 's/^pool /#pool /' /etc/chrony/chrony.conf
systemctl restart chrony
touch /var/lib/quorate-lab-ready
EOF2

  echo "world-gcp: network $NET"
  g compute networks create "$NET" --subnet-mode=custom || exit 1
  # one subnet per region the machines use, 10.71.1.0/24 to 10.71.5.0/24
  i=0
  for name in $names; do
    i=$((i + 1))
    region=$(echo "$ALL" | awk -F : -v n="$name" '$1 == n { print $2 }')
    ( g compute networks subnets create "$NET-$name" --network="$NET" --region="$region" \
        --range="10.71.$i.0/24"; echo $? >"$WORLD_DIR/subnet.$name" ) &
  done
  wait
  for name in $names; do
    [ "$(cat "$WORLD_DIR/subnet.$name")" = 0 ] || exit 1
    rm -f "$WORLD_DIR/subnet.$name"
  done
  echo "world-gcp: firewall $NET-peers: tcp and udp 4721-4735 and ping, between the lab's machines only"
  g compute firewall-rules create "$NET-peers" --network="$NET" --direction=INGRESS \
    --allow="tcp:$(port peer 1)-$(port kv 5),udp:$(port peer 1)-$(port kv 5),icmp" \
    --source-tags="$NET" --target-tags="$NET" || exit 1
  echo "world-gcp: firewall $NET-ssh: ssh from this Mac's public address only"
  g compute firewall-rules create "$NET-ssh" --network="$NET" --direction=INGRESS \
    --allow=tcp:22 --source-ranges="$me/32" --target-tags="$NET" || exit 1

  date -u +%s >"$WORLD_DIR/session.start"
  echo "world-gcp: $n machines ($MACHINE, Debian 12, 10 GB standard disk, label $LABEL)"
  for name in $names; do
    zone=$(echo "$ALL" | awk -F : -v n="$name" '$1 == n { print $3 }')
    ( g compute instances create "quorate-$name" --zone="$zone" --machine-type="$MACHINE" \
        --image-family=debian-12 --image-project=debian-cloud \
        --boot-disk-size=10GB --boot-disk-type=pd-standard \
        --network="$NET" --subnet="$NET-$name" --tags="$NET" --labels="$LABEL" \
        --no-service-account --no-scopes \
        --metadata=block-project-ssh-keys=TRUE \
        --metadata-from-file=ssh-keys="$WORLD_DIR/ssh-keys",startup-script="$WORLD_DIR/startup.sh"
      echo $? >"$WORLD_DIR/create.$name" ) &
  done
  wait
  fail=0
  for name in $names; do
    [ "$(cat "$WORLD_DIR/create.$name" 2>/dev/null)" = 0 ] || fail=1
    rm -f "$WORLD_DIR/create.$name"
  done
  [ "$fail" = 0 ] || exit 1
  for name in $names; do
    gcloud compute instances describe "quorate-$name" \
      --zone="$(echo "$ALL" | awk -F : -v n="$name" '$1 == n { print $3 }')" \
      --format='value(networkInterfaces[0].accessConfigs[0].natIP)' >"$WORLD_DIR/ip.$name" 2>>"$LOG" || fail=1
    [ -s "$WORLD_DIR/ip.$name" ] || fail=1
  done
  [ "$fail" = 0 ] || exit 1
  {
    echo "# written by sh lab/world.sh up $n (Google Cloud); deleted by down. Not in git."
    echo "# name  ssh-target  port"
    for name in $names; do
      echo "$name quorate@$(cat "$WORLD_DIR/ip.$name") 22  # $(echo "$ALL" | awk -F : -v n="$name" '$1 == n { print $2 }')"
      rm -f "$WORLD_DIR/ip.$name"
    done
  } >"$WORLD_HOSTS"
  rm -f "$WORLD_DIR/known_hosts" "$WORLD_DIR/peers"

  # SSH answers once the machine has booted and its guest agent has made the
  # user: about 30 to 60 s
  echo "world-gcp: waiting for ssh"
  i=0
  until sh "$LAB/world.sh" run true >/dev/null 2>&1; do
    i=$((i + 1))
    [ "$i" -lt 36 ] || die "no ssh after 3 minutes"
    sleep 5
  done
  # the start-up script installs chrony: about a minute after boot
  echo "world-gcp: waiting for chrony"
  i=0
  until sh "$LAB/world.sh" run 'test -f /var/lib/quorate-lab-ready' >/dev/null 2>&1; do
    i=$((i + 1))
    [ "$i" -lt 36 ] || die "chrony not installed after 3 minutes"
    sleep 5
  done
  trap - EXIT
  echo "world-gcp: up: $n machines in $(rel "$WORLD_HOSTS"), ssh for user quorate with $(rel "$WORLD_KEY")"
  echo "world-gcp: end the session with: sh lab/world.sh down"
}

down() {
  trap - EXIT
  # instances first (each deletes its boot disk), then the rules, then the
  # network, which cannot go while anything uses it
  for z in $(gcloud compute instances list --filter="labels.book=consensus" --format='value(zone.basename())' 2>>"$LOG" | sort -u); do
    vms=$(gcloud compute instances list --filter="labels.book=consensus AND zone:($z)" --format='value(name)' 2>>"$LOG")
    echo "world-gcp: deleting $(echo $vms) in $z"
    # shellcheck disable=SC2086
    g compute instances delete $vms --zone="$z" --delete-disks=all &
  done
  wait
  if [ -f "$WORLD_DIR/session.start" ]; then
    s=$(cat "$WORLD_DIR/session.start") e=$(date -u +%s)
    m=$(cat "$WORLD_DIR/session.machines" 2>/dev/null || echo 0)
    awk -v s="$s" -v e="$e" -v m="$m" 'BEGIN { printf "world-gcp: the machines ran %.1f min (from the first create to the last delete): %d x %.1f min = %.3f machine-hours\n", (e - s) / 60, m, (e - s) / 60, m * (e - s) / 3600 }'
    rm -f "$WORLD_DIR/session.start" "$WORLD_DIR/session.machines"
  fi
  for r in $(gcloud compute firewall-rules list --filter="name~^$NET" --format='value(name)' 2>>"$LOG"); do
    echo "world-gcp: deleting firewall rule $r"
    g compute firewall-rules delete "$r" &
  done
  gcloud compute networks subnets list --filter="network~/$NET\$" --format='value(name,region.basename())' 2>>"$LOG" >"$WORLD_DIR/subnets"
  while read -r sn region; do
    echo "world-gcp: deleting subnet $sn"
    g compute networks subnets delete "$sn" --region="$region" &
  done <"$WORLD_DIR/subnets"
  wait
  rm -f "$WORLD_DIR/subnets"
  if [ -n "$(gcloud compute networks list --filter="name=$NET" --format='value(name)' 2>>"$LOG")" ]; then
    echo "world-gcp: deleting network $NET"
    g compute networks delete "$NET"
  fi
  rm -f "$WORLD_HOSTS" "$WORLD_DIR/peers" "$WORLD_DIR/known_hosts" "$WORLD_DIR/ssh-keys" "$WORLD_DIR/startup.sh"
  echo "world-gcp: what is left of the lab (instances labelled $LABEL, disks, firewall rules, subnets and networks named $NET*):"
  left=$(leftovers)
  if [ -z "$left" ]; then
    echo "world-gcp: nothing"
  else
    echo "$left"
    echo "world-gcp: something is left: run sh lab/world.sh down again" >&2
    exit 1
  fi
}

case ${1:-} in
  up) shift; up "$@" ;;
  down) down ;;
  *) echo "usage: sh lab/world-gcp.sh up [3|5] | down (or through sh lab/world.sh)" >&2; exit 2 ;;
esac
