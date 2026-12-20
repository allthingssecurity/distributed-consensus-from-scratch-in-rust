#!/bin/sh
# Fetches the lab's four outside tools once, checks each download against
# the SHA-256 written below, and unpacks it inside this checkout:
#   the Temurin 25 Java runtime (a JRE: Maelstrom and TLC run on it),
#   Maelstrom 0.2.4 (Jepsen's workbench for testing a node's messages),
#   tla2tools.jar 1.8.0 (TLC, the TLA+ model checker),
#   etcd 3.7.5 (a production Raft cluster to compare with).
# Downloads go to code/lab/cache/, the unpacked tools to code/lab/bin/ (both
# ignored by git). Nothing is installed system-wide and nothing needs
# administrator rights. A file already in the cache with the right SHA-256
# is not downloaded again; a file with the wrong one stops the script.
#   sh code/lab/fetch.sh         (from the book's folder; any folder works)
#
# The pins are for macOS on Apple silicon, the Mac every run in the book
# came from. Maelstrom and tla2tools.jar are the same file on every system.
# On another system the script fetches those two and prints where the Java
# runtime and etcd for that system are published; those were not tested
# for this edition.
#
# Files fetched with curl carry no quarantine mark, so macOS's Gatekeeper
# does not stop the JRE or etcd from running. (A browser download would:
# use this script.)
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/env.sh"

GH=https://github.com
JRE_URL_BASE=$GH/adoptium/temurin25-binaries/releases/download/jdk-25.0.5.1%2B2
ETCD_URL_BASE=$GH/etcd-io/etcd/releases/download/v$ETCD_VERSION

# name|url|sha256|size in bytes (research/probe/REPORT.md, 2026-12-20)
MAELSTROM_PIN="maelstrom.tar.bz2|$GH/jepsen-io/maelstrom/releases/download/v$MAELSTROM_VERSION/maelstrom.tar.bz2|301ec71d6b12af0d765edb413f5cf5aa1046b5609bd4e31376a0b549548e5799|67717921"
TLA_PIN="tla2tools.jar|$GH/tlaplus/tlaplus/releases/download/v$TLA_VERSION/tla2tools.jar|b6cd3c359d6b9f5ee8af6699fb8e0e87606cbbff644954fbe79fd8f4b68da6f7|4515105"
JRE_PIN="OpenJDK25U-jre_aarch64_mac_hotspot_25.0.5.1_2.tar.gz|$JRE_URL_BASE/OpenJDK25U-jre_aarch64_mac_hotspot_25.0.5.1_2.tar.gz|70adbb3ce5cf924c8b60dd84272fdd5fba6d021014aa0c1f5cf66a198bd270c5|56303568"
ETCD_PIN="etcd-v$ETCD_VERSION-darwin-arm64.zip|$ETCD_URL_BASE/etcd-v$ETCD_VERSION-darwin-arm64.zip|a081a6600666139ead6de9b0bc60e05781d59735f910e48c1bd447a4e530f7e1|22931492"

mkdir -p "$CACHE" "$BIN"

# fetch PIN: download NAME into the cache unless it is there with the right
# SHA-256; stop if the hash is wrong.
fetch() {
  _name=$(echo "$1" | cut -d '|' -f 1)
  _url=$(echo "$1" | cut -d '|' -f 2)
  _want=$(echo "$1" | cut -d '|' -f 3)
  _size=$(echo "$1" | cut -d '|' -f 4)
  _file=$CACHE/$_name
  if [ ! -f "$_file" ] || [ "$(sha256 "$_file")" != "$_want" ]; then
    echo "fetch: downloading $_name ($((_size / 1000000)) MB)"
    rm -f "$_file.part"
    curl -fsSL --retry 2 -o "$_file.part" "$_url"
    mv "$_file.part" "$_file"
  fi
  _got=$(sha256 "$_file")
  if [ "$_got" != "$_want" ]; then
    echo "fetch: $_name has SHA-256 $_got, not $_want: the download changed or was damaged" >&2
    rm -f "$_file"
    exit 1
  fi
  echo "fetch: $_name: SHA-256 ok"
}

# Maelstrom and TLC: the same files on every system.
fetch "$MAELSTROM_PIN"
fetch "$TLA_PIN"
rm -rf "$BIN/maelstrom"
tar -xjf "$CACHE/maelstrom.tar.bz2" -C "$BIN"
cp "$CACHE/tla2tools.jar" "$BIN/tla2tools.jar"

case "$(uname -s) $(uname -m)" in
  "Darwin arm64")
    fetch "$JRE_PIN"
    fetch "$ETCD_PIN"
    rm -rf "$BIN/jre" "$BIN/jdk-25.0.5.1+2-jre"
    tar -xzf "$CACHE/OpenJDK25U-jre_aarch64_mac_hotspot_25.0.5.1_2.tar.gz" -C "$BIN"
    mv "$BIN/jdk-25.0.5.1+2-jre" "$BIN/jre"
    rm -rf "$BIN/etcd" "$BIN/etcd-v$ETCD_VERSION-darwin-arm64"
    (cd "$BIN" && unzip -q "$CACHE/etcd-v$ETCD_VERSION-darwin-arm64.zip")
    mv "$BIN/etcd-v$ETCD_VERSION-darwin-arm64" "$BIN/etcd"
    ;;
  *)
    # Not pinned here: print where this system's builds are published.
    case "$(uname -s)-$(uname -m)" in
      Linux-x86_64) _jre=x64_linux; _etcd=linux-amd64.tar.gz ;;
      Linux-aarch64 | Linux-arm64) _jre=aarch64_linux; _etcd=linux-arm64.tar.gz ;;
      Darwin-x86_64) _jre=x64_mac; _etcd=darwin-amd64.zip ;;
      *) _jre=; _etcd= ;;
    esac
    echo "fetch: the Java runtime and etcd are pinned for macOS on Apple silicon only."
    if [ -n "$_jre" ]; then
      echo "fetch: for $(uname -s) on $(uname -m), not tested for this edition:"
      echo "  $JRE_URL_BASE/OpenJDK25U-jre_${_jre}_hotspot_25.0.5.1_2.tar.gz"
      echo "    unpack it, and rename its folder jdk-25.0.5.1+2-jre to code/lab/bin/jre"
      echo "  $ETCD_URL_BASE/etcd-v$ETCD_VERSION-$_etcd"
      echo "    unpack it, and rename its folder etcd-v$ETCD_VERSION-... to code/lab/bin/etcd"
      echo "  Check each file's SHA-256 against the one published on its release page."
    fi
    echo "fetch: Maelstrom and TLC are unpacked; then run this script again."
    [ -x "$BIN/jre/bin/java" ] || [ -x "$BIN/jre/Contents/Home/bin/java" ] || exit 1
    [ -x "$BIN/etcd/etcd" ] || exit 1
    ;;
esac

# The versions, as each tool prints them. JAVA_TOOL_OPTIONS is left out
# here so the JVM's "Picked up ..." line does not come between them.
unset JAVA_HOME JAVA
. "$HERE/env.sh"
echo "fetch: unpacked into code/lab/bin:"
env -u JAVA_TOOL_OPTIONS "$JAVA" -version 2>&1 | sed -n 's/^/  /;2p'
echo "  Maelstrom $MAELSTROM_VERSION ($(($(wc -c <"$MAELSTROM_JAR") / 1000000)) MB jar)"
# TLC with no spec prints its version line, then that a module is missing
env -u JAVA_TOOL_OPTIONS "$JAVA" -cp "$TLA2TOOLS" tlc2.TLC 2>&1 |
  sed -n 's/^\(TLC2 Version .*\)/  \1/p' | head -n 1
"$ETCD" --version | sed -n 's/^/  /;1p'
echo "fetch: done; $(du -sh "$CACHE" | cut -f 1) in code/lab/cache, $(du -sh "$BIN" | cut -f 1) in code/lab/bin"
