#!/bin/sh
# Tests the Linux edition without a desktop: builds it, a fake libasound.so.2 that writes
# a WAV file (linux/fake_asound.c), and runs linux/x11_test.py, which starts Xvfb and sends
# the program mouse, key and window manager events. Needs cargo, a C compiler, python3, Xvfb.
#   linux/test.sh [OUTDIR]   OUTDIR gets linux-xvfb.png, the window during the first test
set -e
cd "$(dirname "$0")/.."
T=$(mktemp -d)
cargo build --release --bin rustracker
CC=$(command -v cc || command -v clang)
$CC -shared -fPIC -O2 -Wall -o "$T/libasound.so.2" linux/fake_asound.c
python3 linux/x11_test.py target/release/rustracker "$T"
if [ -n "$1" ]; then
    mkdir -p "$1" && cp "$T/linux-xvfb.png" "$1/"
fi
