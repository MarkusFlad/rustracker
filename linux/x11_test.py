#!/usr/bin/env python3
"""Tests the Linux edition without a desktop (called by linux/test.sh).

Starts Xvfb with an authorization cookie and runs rustracker in it, with a fake
libasound.so.2 (linux/fake_asound.c) that writes the sound into a WAV file. A small X11
client of its own (no libraries, like the program) sends the events a user would cause:
mouse wheel, a click on the pause button, the space key and the window manager's request
to close the window. Checks the messages, the sound over time and the picture in Xvfb's
screen file.

Usage: x11_test.py PROGRAM DIR   (DIR holds libasound.so.2 and gets the outputs, among
them linux-xvfb.png, the window in the first test)
"""
import os, socket, struct, subprocess, sys, threading, time, wave, array, zlib

PROG, DIR = sys.argv[1], sys.argv[2]
DISP = 97
failures = []


def check(ok, what):
    print(("ok    " if ok else "FAIL  ") + what)
    if not ok:
        failures.append(what)


def xauthority(path, cookie):
    """An Xauthority file with one cookie for this host and display DISP."""
    host = socket.gethostname().encode()
    f = lambda b: struct.pack('>H', len(b)) + b
    with open(path, 'wb') as o:
        o.write(struct.pack('>H', 256) + f(host) + f(str(DISP).encode())
                + f(b'MIT-MAGIC-COOKIE-1') + f(cookie))


class X:
    """Just enough of X11 to send events to another client's window."""

    def __init__(self, cookie):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(f'/tmp/.X11-unix/X{DISP}')
        name = b'MIT-MAGIC-COOKIE-1'
        pad = lambda b: b + b'\0' * (-len(b) % 4)
        self.s.sendall(struct.pack('<BxHHHHxx', 0x6C, 11, 0, len(name), len(cookie))
                       + pad(name) + pad(cookie))
        head = self.read(8)
        body = self.read(struct.unpack('<H', head[6:8])[0] * 4)
        assert head[0] == 1, 'connection refused'
        vendor = struct.unpack('<H', body[16:18])[0]
        nformats = body[21]
        self.min_kc, self.max_kc = body[26], body[27]
        o = 32 + (vendor + 3) // 4 * 4 + 8 * nformats
        self.root = struct.unpack('<I', body[o:o + 4])[0]
        self.seq = 0

    def read(self, n):
        b = b''
        while len(b) < n:
            c = self.s.recv(n - len(b))
            assert c, 'X server closed the connection'
            b += c
        return b

    def request(self, data, reply=False):
        data += b'\0' * (-len(data) % 4)
        data = data[:2] + struct.pack('<H', len(data) // 4) + data[4:]
        self.s.sendall(data)
        self.seq += 1
        if not reply:
            return None
        while True:
            u = self.read(32)
            if u[0] == 1:
                return u + self.read(struct.unpack('<I', u[4:8])[0] * 4)
            assert u[0] != 0, f'X error {u[1]}'

    def atom(self, name):
        r = self.request(struct.pack('<BBHHxx', 16, 0, 0, len(name)) + name.encode(), True)
        return struct.unpack('<I', r[8:12])[0]

    def keycode(self, keysym):
        n = self.max_kc - self.min_kc + 1
        r = self.request(struct.pack('<BxHBBxx', 101, 0, self.min_kc, n), True)
        per = r[1]
        syms = struct.unpack(f'<{(len(r) - 32) // 4}I', r[32:])
        return self.min_kc + syms.index(keysym) // per

    def send(self, win, event):
        """SendEvent with an empty mask: to the client that made the window."""
        self.request(struct.pack('<BBHII', 25, 0, 0, win, 0) + event)

    def button(self, win, b, x, y):
        self.send(win, struct.pack('<BBHIIIIhhhhHBx', 4, b, 0, 0, self.root, win, 0, x, y, x, y, 0, 1))

    def key(self, win, kc):
        self.send(win, struct.pack('<BBHIIIIhhhhHBx', 2, kc, 0, 0, self.root, win, 0, 0, 0, 0, 0, 0, 1))

    def close(self, win):
        p, d = self.atom('WM_PROTOCOLS'), self.atom('WM_DELETE_WINDOW')
        self.send(win, struct.pack('<BBHII5I', 33, 32, 0, win, p, d, 0, 0, 0, 0))


def screen(region):
    """Pixels (r, g, b) of region (x, y, w, h) of Xvfb's screen file (XWD)."""
    d = open(f'{DIR}/fb/Xvfb_screen0', 'rb').read()
    h = struct.unpack('>25I', d[:100])
    off, bpl = h[0] + h[19] * 12, h[12]
    x0, y0, w, ht = region
    return [[(d[off + y * bpl + 4 * x + 2], d[off + y * bpl + 4 * x + 1], d[off + y * bpl + 4 * x])
             for x in range(x0, x0 + w)] for y in range(y0, y0 + ht)]


def png(path, rows):
    """Writes pixel rows of (r, g, b) as a PNG file (no libraries needed)."""
    raw = b''.join(b'\0' + bytes(c for px in row for c in px) for row in rows)
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    with open(path, 'wb') as o:
        o.write(b'\x89PNG\r\n\x1a\n'
                + chunk(b'IHDR', struct.pack('>IIBBBBB', len(rows[0]), len(rows), 8, 2, 0, 0, 0))
                + chunk(b'IDAT', zlib.compress(raw, 6)) + chunk(b'IEND', b''))


def rms(samples, t0, t1, rate=44100):
    seg = samples[int(t0 * rate) * 2:int(t1 * rate) * 2]
    return (sum(v * v for v in seg) / max(1, len(seg))) ** 0.5


def start(args, env, watch=20):
    """Starts the program; returns it, its lines (filled by a thread) and its window id."""
    p = subprocess.Popen([PROG] + args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         env=env, text=True)
    lines = []
    p.reader = threading.Thread(target=lambda: lines.extend(l.rstrip() for l in p.stdout))
    p.reader.start()
    t = time.time()
    while time.time() - t < watch and p.poll() is None:
        for l in list(lines):
            if 'window 0x' in l:
                return p, lines, int(l.split('window ')[1].split(',')[0], 16)
        time.sleep(0.02)
    return p, lines, None


def finish(p, lines, watch=25):
    try:
        p.wait(timeout=watch)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
        lines.append('(killed: did not end)')
    p.reader.join()
    print('\n'.join('    | ' + l for l in lines))
    return p.returncode, '\n'.join(lines)


cookie = os.urandom(16)
xa = f'{DIR}/Xauthority'
xauthority(xa, cookie)
os.makedirs(f'{DIR}/fb', exist_ok=True)
xvfb = subprocess.Popen(['Xvfb', f':{DISP}', '-screen', '0', '2560x1600x24', '-auth', xa,
                         '-nolisten', 'tcp', '-fbdir', f'{DIR}/fb'],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
for _ in range(100):
    if os.path.exists(f'/tmp/.X11-unix/X{DISP}'):
        break
    time.sleep(0.1)
time.sleep(0.5)
env = dict(os.environ, DISPLAY=f':{DISP}', XAUTHORITY=xa, LD_LIBRARY_PATH=DIR,
           FAKE_ALSA_WAV=f'{DIR}/sound.wav')
try:
    x = X(cookie)

    print('== Sound, wheel, a click on pause, the space key, closed by the window manager')
    p, lines, wid = start([], env)
    check(wid is not None, 'the window id is in the messages')
    t0 = time.time()
    plan = [(0.8, lambda: (x.button(wid, 5, 640, 400), x.button(wid, 5, 640, 400))),
            (1.8, lambda: x.button(wid, 1, 15, 12)),          # the pause button
            (2.8, lambda: x.key(wid, x.keycode(0x20))),        # space: play on
            (3.3, lambda: shots.append(screen((0, 0, 1280, 800)))),
            (3.8, lambda: x.close(wid))]
    shots = []
    for at, do in plan:
        time.sleep(max(0, t0 + at - time.time()))
        do()
    code, log = finish(p, lines)
    check(code == 0 and 'Bye!' in log, 'ends cleanly after the request to close')
    check('frames through MIT-SHM' in log, 'frames through shared memory')
    check('ALSA: default, 44100 Hz' in log, 'sound through (the fake) ALSA')
    check('Volume 14 of 16, mouse: 1 clicks' in log, 'two wheel steps down, one click')
    check(', 0 underruns' in log, 'no underrun')
    with wave.open(f'{DIR}/sound.wav') as w:
        s = array.array('h', w.readframes(w.getnframes()))
    print(f'    sound: {len(s) / 2 / 44100:.2f} s, RMS ' + ' '.join(
        f'{rms(s, a / 10, a / 10 + 0.1):.0f}' for a in range(0, int(len(s) / 2 / 4410))))
    check(rms(s, 0.3, 1.6) > 500, 'loud before the pause')
    check(rms(s, 2.25, 2.75) < 20, 'silent while paused')
    check(rms(s, 3.3, 3.7) > 500, 'loud again after the space key')
    img = shots[0] if shots else [[(0, 0, 0)]]
    colours = len({c for row in img for c in row})
    check(colours > 50, f'the picture has {colours} colours')
    if shots:
        png(f'{DIR}/linux-xvfb.png', img)

    print('== No sound, PutImage, 2560 x 1600: enlarged twice')
    p, lines, wid = start(['--no-sound', '--no-shm', '--size', '2560x1600', '--seconds', '3'], env)
    time.sleep(2)
    x.button(wid, 1, 30, 24)
    big = screen((0, 0, 400, 300))
    code, log = finish(p, lines)
    check(code == 0 and 'Bye!' in log, 'ends after --seconds')
    check('picture 1280 x 800 enlarged 2 times' in log, 'a frame of 1280 x 800, enlarged')
    check('frames through PutImage' in log, 'frames through PutImage')
    check('No sound (--no-sound)' in log, 'plays without sound')
    check('mouse: 1 clicks' in log, 'the click lands in the enlarged frame')
    blocks = all(big[y][x] == big[y | 1][x | 1] == big[y][x | 1] == big[y | 1][x]
                 for y in range(0, 300, 2) for x in range(0, 400, 2))
    check(blocks, 'every frame pixel is a 2 x 2 square')
    colours = len({c for row in big for c in row})
    check(colours > 8, f'the enlarged picture is not empty ({colours} colours in its top left)')

    print('== Benchmark, one second per scene')
    p, lines, wid = start(['--no-sound', '--bench', '1', '--seconds', '12'], env)
    code, log = finish(p, lines, 30)
    check('RUSTRACKER BENCHMARK' in log and 'SCORE (GEOMETRIC MEAN OF FPS)' in log,
          'prints the benchmark table')

    print('== Errors: no X server, wrong cookie')
    p, lines, wid = start([], dict(env, DISPLAY=':55'), 5)
    code, log = finish(p, lines)
    check(code == 1 and 'X55' in log, 'says where it found no X server')
    bad = f'{DIR}/bad'
    xauthority(bad, os.urandom(16))
    p, lines, wid = start([], dict(env, XAUTHORITY=bad), 5)
    code, log = finish(p, lines)
    check(code == 1 and 'refused' in log, 'says that the server refused the cookie')
finally:
    xvfb.terminate()

print('LINUX-CHECK-OK' if not failures else f'{len(failures)} check(s) failed')
sys.exit(1 if failures else 0)
