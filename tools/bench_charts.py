"""Charts for docs/PENTIUM.md from the seven benchmark runs on the Pentium 133.

    python3 tools/bench_charts.py      # writes docs/img/bench-fps.png and docs/img/bench-ms.png
"""
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Patch

SURFACE, INK, INK2, GRID, AXIS = "#ffffff", "#191919", "#666666", "#e7e7e7", "#c2c2c2"
SLOTS = ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac"]
plt.rcParams.update({"font.family": "DejaVu Sans", "font.size": 11, "text.color": INK,
                     "axes.labelcolor": INK2, "xtick.color": INK2, "ytick.color": INK2})

ROUNDS = ["Start", "22 kHz,\nFFT 2048", "Leiste und\nTabelle", "Festkomma-\nMischer", "Mode X\n(1. Versuch)",
          "Mode X\n(2. Versuch)", "Würfel\n(Quake)"]
FPS = {  # frames per second in the benchmark (without waiting for the retrace); runs 5 and 6 in mode X
    "Demoszene":   [17.2, 27.0, 36.7, 41.6, 27.8, 33.8, 42.9],
    "Spektrum 2D": [11.0, 19.1, 23.1, 26.7, 20.1, 22.7, 26.6],
    "Oszilloskop": [12.5, 16.7, 19.2, 21.3, 17.2, 19.0, 23.5],
    "Spektrum 3D": [10.1, 14.2, 15.2, 16.2, 14.6, 15.4, 24.7],
    "Würfel":      [1.65, 2.43, 2.33, 2.67, 2.46, 2.57, 4.92],
}
NUDGE = {"Spektrum 2D": 1.2, "Oszilloskop": -1.4}  # keep the end labels apart

# ---- chart 1: frames per second per round
fig, ax = plt.subplots(figsize=(10.4, 5.4), dpi=110)
fig.patch.set_facecolor(SURFACE)
x = range(len(ROUNDS))
last = len(ROUNDS) - 1
for (name, ys), col in zip(FPS.items(), SLOTS):
    ax.plot(x, ys, color=col, lw=2, marker="o", ms=7, mec=SURFACE, mew=2, label=name, zorder=3)
    fmt = f"{ys[last]:.2f}" if ys[last] < 10 else f"{ys[last]:.1f}"
    ax.annotate(f"{name}  {fmt}".replace(".", ","), (last, ys[last] + NUDGE.get(name, 0)), xytext=(10, 0),
                textcoords="offset points", ha="left", va="center", fontsize=9.5, color=INK)
ax.set_xlim(-0.3, last + 1.5)
ax.set_xticks(list(x), ROUNDS, fontsize=9.5)
ax.set_ylabel("Bilder pro Sekunde")
ax.set_ylim(0, 48)
ax.grid(axis="y", color=GRID, lw=1)
ax.set_axisbelow(True)
for s in ("top", "right", "left"):
    ax.spines[s].set_visible(False)
ax.spines["bottom"].set_color(AXIS)
ax.tick_params(length=0)
ax.set_title("Pentium 133: Bilder pro Sekunde im Benchmark, Runde für Runde", loc="left", fontsize=13, color=INK, pad=28)
ax.legend(loc="upper left", bbox_to_anchor=(0, 1.08), ncol=5, frameon=False, fontsize=9.5, labelcolor=INK2,
          handlelength=1.5)
fig.tight_layout()
fig.savefig("docs/img/bench-fps.png", facecolor=SURFACE)

# ---- chart 2: where the time per frame went (ms), for two views
# measured stages include the time of the sound interrupt; split it off: stage * (1 - snd)
RUNS = ["Start", "22 kHz, FFT 2048", "Leiste und Tabelle", "Festkomma-Mischer", "Mode X (2. Versuch)",
        "Würfel (Quake)"]
DETAIL = {  # IN, DRAW, PAL, VGA, SND% per run
    "Oszilloskop": [(5.7, 57.2, 15.0, 2.4, 42.1), (4.2, 44.1, 10.3, 1.3, 20.8), (3.8, 38.1, 9.0, 1.3, 20.6),
                    (3.3, 34.7, 7.9, 1.0, 12.0), (3.5, 35.1, 8.1, 5.9, 12.0), (3.0, 30.5, 8.0, 1.0, 12.0)],
    "Spektrum 2D": [(31.2, 41.0, 15.8, 2.4, 43.6), (10.6, 29.9, 10.0, 1.6, 21.2), (8.6, 24.9, 8.6, 1.1, 21.1),
                    (7.1, 21.3, 7.9, 1.2, 12.4), (8.3, 21.5, 8.6, 5.5, 12.4), (7.1, 20.7, 8.5, 1.2, 12.4)],
}
PARTS = ["Ton (Interrupt)", "Renderer", "Palette", "Audiodaten und FFT", "VGA-Kopie"]
fig, axes = plt.subplots(1, 2, figsize=(10.4, 5.0), dpi=110, sharey=True)
fig.patch.set_facecolor(SURFACE)
for ax, (view, runs) in zip(axes, DETAIL.items()):
    for row, (inn, draw, pal, vga, snd) in enumerate(runs):
        total = inn + draw + pal + vga
        k = 1 - snd / 100
        segs = [total * snd / 100, draw * k, pal * k, inn * k, vga * k]
        left = 0
        y = len(runs) - 1 - row
        for v, col in zip(segs, SLOTS):
            ax.barh(y, v - 0.5, left=left, height=0.55, color=col, zorder=3)  # 0.5 ms of surface as gap
            left += v
        ax.text(left + 1.5, y, f"{total:.0f} ms".replace(".", ","), va="center", fontsize=9.5, color=INK)
    ax.set_title(view, loc="left", fontsize=12, color=INK)
    ax.set_xlim(0, 100)
    ax.set_xlabel("Millisekunden pro Bild")
    ax.grid(axis="x", color=GRID, lw=1)
    ax.set_axisbelow(True)
    for s in ("top", "right", "left"):
        ax.spines[s].set_visible(False)
    ax.spines["bottom"].set_color(AXIS)
    ax.tick_params(length=0)
axes[0].set_yticks(range(len(RUNS)), list(reversed(RUNS)), fontsize=9.5)
fig.suptitle("Wohin die Zeit eines Bildes ging", x=0.01, ha="left", fontsize=13, color=INK)
fig.legend(handles=[Patch(color=c, label=p) for p, c in zip(PARTS, SLOTS)], loc="lower center", ncol=5,
           frameon=False, fontsize=9.5, labelcolor=INK2, bbox_to_anchor=(0.5, -0.01))
fig.tight_layout(rect=(0, 0.07, 1, 0.97))
fig.savefig("docs/img/bench-ms.png", facecolor=SURFACE)
