#!/bin/sh
# Builds the UEFI edition into uefi/out: BOOTX64.EFI (x86-64 UEFI application) and a test
# song. Needs rustc (nightly features via RUSTC_BOOTSTRAP), nasm and lld-link (LLVM).
#   uefi/build.sh            build
#   uefi/build.sh harness    also build uefi/out/harness (Linux program that plays the
#                            firmware, see uefi/harness.c; needs clang or cc)
set -e
cd "$(dirname "$0")"
OUT=out
mkdir -p $OUT
FLAGS="--edition 2021 --crate-type lib --emit obj -C opt-level=3 -C panic=abort \
    -C overflow-checks=no --cfg dos --cfg uefi"
# x86_64-pc-windows-msvc: objects in the PE/COFF format of UEFI, with its calling convention
RUSTC_BOOTSTRAP=1 rustc $FLAGS --target x86_64-pc-windows-msvc -o $OUT/rtrack.obj rtrack.rs
nasm -f win64 rt64.asm -o $OUT/rt64.obj
lld-link /nologo /subsystem:efi_application /entry:efi_main /nodefaultlib /machine:x64 \
    /base:0x10000000 /map:$OUT/rtrack.map /out:$OUT/BOOTX64.EFI $OUT/rtrack.obj $OUT/rt64.obj
cp ../www/drozerix_-_neon_techno.mod $OUT/NEON.MOD
if [ "$1" = harness ]; then
    RUSTC_BOOTSTRAP=1 rustc $FLAGS --target x86_64-unknown-linux-gnu -C relocation-model=pic \
        -o $OUT/rtrack_linux.o rtrack.rs
    CC=$(command -v clang || command -v cc)
    $CC -O2 -Wall -o $OUT/harness harness.c $OUT/rtrack_linux.o -lm
fi
ls -l $OUT/BOOTX64.EFI
