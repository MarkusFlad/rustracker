#!/bin/sh
# Packs the built UEFI edition (uefi/build.sh) for the web site: rtrack-uefi.zip with
# EFI/BOOT/BOOTX64.EFI and EFI/BOOT/NEON.MOD (to copy onto a FAT USB stick) and
# README-UEFI.TXT (named so that it does not replace the DOS edition's README.TXT).
#   uefi/package.sh OUTDIR
set -e
OUT=$(realpath -m "$1")
cd "$(dirname "$0")"
mkdir -p "$OUT"
TMP=$(mktemp -d)
mkdir -p "$TMP/EFI/BOOT"
cp out/BOOTX64.EFI out/NEON.MOD "$TMP/EFI/BOOT/"
sed 's/$/\r/' README.TXT > "$TMP/README-UEFI.TXT"
rm -f "$OUT/rtrack-uefi.zip"
(cd "$TMP" && zip -q -9 -r "$OUT/rtrack-uefi.zip" EFI README-UEFI.TXT)
rm -rf "$TMP"
ls -l "$OUT/rtrack-uefi.zip"
