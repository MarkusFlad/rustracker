#!/bin/sh
# Packs the built Linux edition (cargo build --release --bin rustracker) for the web site:
# rustracker-linux.tar.gz with the program and README-LINUX.TXT.
#   linux/package.sh OUTDIR
set -e
OUT=$(realpath -m "$1")
cd "$(dirname "$0")/.."
mkdir -p "$OUT"
TMP=$(mktemp -d)
mkdir -p "$TMP/rustracker"
cp target/release/rustracker "$TMP/rustracker/"
strip "$TMP/rustracker/rustracker" 2>/dev/null || true
cp linux/README.TXT "$TMP/rustracker/README-LINUX.TXT"
tar -C "$TMP" -czf "$OUT/rustracker-linux.tar.gz" rustracker
rm -rf "$TMP"
ls -l "$OUT/rustracker-linux.tar.gz"
