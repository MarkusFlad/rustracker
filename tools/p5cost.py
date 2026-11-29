#!/usr/bin/env python3
"""Rough Pentium (P5) cycle estimate from a callgrind profile made with --dump-instr=yes.

Every executed instruction costs 1 cycle, except the slow ones, which cost their latency on
the P5 (FDIV 39, integer IMUL 9, IDIV 46, FLDCW 8, FISTP 6, ...). Pairing, AGI stalls and
cache misses are ignored: this shows where the slow instructions are, not the exact time.
See docs/PENTIUM.md for how well it matched the real Pentium 133.

    valgrind --tool=callgrind --dump-instr=yes --callgrind-out-file=/tmp/cg \
        dos/out/selftest SONG.MOD /tmp/x.raw 6 163      # view 3 (cube) at 10 frames/s
    python3 tools/p5cost.py /tmp/cg dos/out/selftest 60  # 60 frames
"""
import re
import subprocess
import sys
from collections import defaultdict

COST = {
    "fdiv": 39, "fdivr": 39, "fdivp": 39, "fdivrp": 39, "fidiv": 42, "fidivr": 42,
    "fsqrt": 70, "fldcw": 8, "fnstcw": 2, "fistp": 6, "fist": 6, "fistpll": 6,
    "fistpl": 6, "fistl": 6, "fild": 3, "fildl": 3, "fildll": 3,
    "imul": 9, "mul": 11, "div": 41, "idiv": 46,
}


def mnemonics(binary):
    out = subprocess.run(["objdump", "-d", "--no-show-raw-insn", binary],
                         capture_output=True, text=True).stdout
    m = {}
    for line in out.splitlines():
        r = re.match(r"\s*([0-9a-f]+):\s+(\S+)", line)
        if r:
            m[int(r.group(1), 16)] = r.group(2)
    return m


def cost_of(mn):
    if mn is None:
        return 1
    for k in (mn, mn.rstrip("lswq"), mn[:-1]):
        if k in COST:
            return COST[k]
    return 1


def main():
    path, binary = sys.argv[1], sys.argv[2]
    frames = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    mn = mnemonics(binary)
    names = {}
    fn = None
    pos = 0
    skip_next = False
    ir = defaultdict(int)
    cyc = defaultdict(int)
    slow = defaultdict(lambda: defaultdict(int))
    for line in open(path):
        line = line.rstrip("\n")
        if not line or line.startswith("#"):
            continue
        r = re.match(r"(c?fn)=\((\d+)\)(?: (.*))?", line)
        if r:
            if r.group(3):
                names[r.group(2)] = r.group(3)
            if r.group(1) == "fn":
                fn = names.get(r.group(2), r.group(2))
            continue
        if line.startswith("calls="):
            skip_next = True
            continue
        if "=" in line.split(" ")[0] or ":" in line.split(" ")[0]:
            continue
        parts = line.split()
        p = parts[0]
        if p.startswith("0x"):
            pos = int(p, 16)
        elif p.startswith("+"):
            pos += int(p[1:])
        elif p.startswith("-"):
            pos -= int(p[1:])
        if skip_next:
            skip_next = False
            continue
        n = int(parts[2]) if len(parts) > 2 else 0
        m = mn.get(pos)
        c = cost_of(m)
        ir[fn] += n
        cyc[fn] += n * c
        if c > 1:
            slow[fn][m] += n
    total = sum(cyc.values())
    print(f"{'function':52} {'instr/frame':>12} {'P5 cyc/frame':>13} {'share':>6}")
    for f, c in sorted(cyc.items(), key=lambda kv: -kv[1])[:14]:
        name = re.sub(r"<rtrack::\w+::(\w+)>::", r"\1::", f)[:52]
        print(f"{name:52} {ir[f] / frames:12,.0f} {c / frames:13,.0f} {100 * c / total:5.1f}%")
        s = ", ".join(f"{k} {v / frames:,.0f}" for k, v in
                      sorted(slow[f].items(), key=lambda kv: -kv[1] * cost_of(kv[0]))[:6])
        if s:
            print(f"{'':6}slow per frame: {s}")
    print(f"total P5 cycles per frame ~{total / frames:,.0f} "
          f"(= {total / frames / 133e3:.0f} ms at 133 MHz, without cache misses)")


main()
