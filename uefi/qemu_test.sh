#!/bin/sh
# Boots the UEFI edition (uefi/out/BOOTX64.EFI) in QEMU with the OVMF firmware, a standard
# VGA (GOP) and an Intel HD Audio controller with QEMU's output codec, which writes what it
# plays into a WAV file. RTRACK.CFG makes the program quit after SECONDS of playback and
# switch the machine off. Checks that HD Audio played and that the WAV holds sound.
#   uefi/qemu_test.sh SECONDS OUTDIR [OPTIONS]   (OPTIONS go into RTRACK.CFG, e.g. /N)
# Results in OUTDIR: serial.txt (firmware console with the program's messages), RTRACK.LOG,
# qemu.wav, screen-N.png (a screenshot every 3 s).
set -e
SECS=$1
OUT=$(realpath -m "$2")
OPTS=$3
cd "$(dirname "$0")"
mkdir -p "$OUT"
VOL=$(mktemp -d)
mkdir -p "$VOL/EFI/BOOT"
cp out/BOOTX64.EFI out/NEON.MOD "$VOL/EFI/BOOT/"
printf '/T%s /O %s\r\n' "$SECS" "$OPTS" > "$VOL/EFI/BOOT/RTRACK.CFG"

# the firmware: code and variables (two flash chips), or one combined image
if [ -f /usr/share/OVMF/OVMF_CODE_4M.fd ]; then
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$OUT/vars.fd"
    FW="-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,file=$OUT/vars.fd"
elif [ -f /usr/share/OVMF/OVMF_CODE.fd ]; then
    cp /usr/share/OVMF/OVMF_VARS.fd "$OUT/vars.fd"
    FW="-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE.fd -drive if=pflash,format=raw,file=$OUT/vars.fd"
else
    FW="-bios /usr/share/ovmf/OVMF.fd"
fi
if [ -w /dev/kvm ]; then ACCEL="-accel kvm -cpu host"; else ACCEL="-accel tcg"; fi
echo "QEMU with $ACCEL"

rm -f "$OUT"/screen-*.ppm "$OUT"/screen-*.png "$OUT/qemu.wav"
# shellcheck disable=SC2086
timeout $((SECS + 240)) qemu-system-x86_64 -machine q35 -m 512 $ACCEL $FW \
    -vga std -display none -serial "file:$OUT/serial.txt" \
    -monitor "unix:$OUT/monitor.sock,server,nowait" \
    -drive "format=raw,file=fat:rw:$VOL" \
    -audiodev "wav,id=snd0,path=$OUT/qemu.wav" -device ich9-intel-hda -device hda-output,audiodev=snd0 \
    -nic none -no-reboot &
QEMU=$!
# screenshots over the monitor while it runs
python3 - "$OUT" $QEMU <<'EOF' &
import os, socket, sys, time
out, pid = sys.argv[1], int(sys.argv[2])
n = 0
time.sleep(5)
while os.path.exists('/proc/%d' % pid) and n < 100:
    try:
        s = socket.socket(socket.AF_UNIX)
        s.connect(os.path.join(out, 'monitor.sock'))
        s.sendall(('screendump %s/screen-%02d.ppm\n' % (out, n)).encode())
        time.sleep(0.5)
        s.close()
        n += 1
    except OSError:
        pass
    time.sleep(2.5)
EOF
SHOTS=$!
set +e
wait $QEMU
R=$?
set -e
kill $SHOTS 2>/dev/null || true
cp "$VOL/EFI/BOOT/RTRACK.LOG" "$OUT/" 2>/dev/null || true
for f in "$OUT"/screen-*.ppm; do
    [ -f "$f" ] && python3 -c "import sys; from PIL import Image; Image.open(sys.argv[1]).save(sys.argv[1][:-3] + 'png')" "$f" && rm "$f"
done
rm -rf "$VOL"
echo "QEMU exit code $R"
# the program's messages: in the serial console (firmware text without escape sequences)
tr -d '\033' < "$OUT/serial.txt" | sed 's/\[[0-9;]*[A-Za-z]//g' | tr -d '\r' > "$OUT/serial-clean.txt"
grep -a -E "RUSTRACKER|HD Audio|Screen|Stopped|timer|codec|sound|Pointer|pointer|Mouse|Bye" "$OUT/serial-clean.txt" || true
grep -a -q "Bye!" "$OUT/serial-clean.txt" || { echo "the program did not finish"; exit 1; }
case "$OPTS" in
*/N*) grep -a -q "blocks (timer event)" "$OUT/serial-clean.txt" || { echo "no clock without sound"; exit 1; } ;;
*)
    grep -a -q "blocks (HD Audio)" "$OUT/serial-clean.txt" || { echo "HD Audio did not play"; exit 1; }
    python3 - "$OUT/qemu.wav" "$SECS" <<'EOF'
import struct, sys, wave
w = wave.open(sys.argv[1])
n, rate = w.getnframes(), w.getframerate()
data = w.readframes(n)
s = struct.unpack('<%dh' % (len(data) // 2), data)
loud = sum(1 for i in range(0, len(s) - 1, 2) if abs(s[i]) > 300 or abs(s[i + 1]) > 300)
print('WAV: %.1f s at %d Hz, %.0f %% of the frames loud' % (n / rate, rate, 100.0 * loud / max(n, 1)))
if n < rate * (int(sys.argv[2]) - 2) or loud < n // 4:
    sys.exit('too little sound in the WAV file')
EOF
    ;;
esac
