/* Linux test harness of the UEFI edition: plays the firmware for uefi/uefi.rs, so that the
 * program can run without a PC or an emulator (built by `uefi/build.sh harness`).
 *
 * It provides the boot services the program uses (memory, timer event with priority levels,
 * Stall, protocols), the text console, a Graphics Output Protocol with a framebuffer, the
 * loaded image with its device path, a file system on a host directory, and the program's
 * runtime functions (port I/O, device memory, time stamp counter). With -a it adds an Intel
 * HD Audio controller with a small codec (DAC 2 -> line out 3, like QEMU's hda-output):
 * PCI configuration space, registers, command rings and an output stream that "plays" its
 * buffer in real time, writes it to a WAV file and counts blocks that were played twice
 * without being refilled. The processor's MTRRs, its page attribute table and the page tables
 * around the framebuffer are tables in memory: the program may make the framebuffer
 * write-combining and must leave everything as it found it.
 *
 *   harness DIR [options]       DIR = root of the volume
 *     -p PATH     program's path on the volume, nodes separated by | (\EFI\BOOT\BOOTX64.EFI)
 *     -c TEXT     command line (as from the UEFI shell)
 *     -k KEYS     keys: ms:key,... with key a character or esc, up, down, left, right
 *     -m MODES    screen modes WxH,... (1024x768,640x480,1920x1080,800x600); the first is
 *                 current
 *     -f N        pixel format 0 (RGB), 1 (BGR), 2 (bit masks) or 3 (Blt only)
 *     -s N        extra pixels per framebuffer line
 *     -t US       period of the firmware's timer (10000)
 *     -u          an MTRR already covers the framebuffer (uncached, as on the Haswell)
 *     -P KIND     page tables around the framebuffer: 1g (one 1 GB page, default), 2m, 4k,
 *                 bad (missing: the program must fall back to an MTRR)
 *     -a          HD Audio controller;  -w FILE: write what it plays as WAV
 *     -A          the same controller as on the MSI laptop: Intel 7F50 at 80:1F.3 with
 *                 class 0401 (DSP on) and its registers above 4 GB, after an NVIDIA HDMI
 *                 controller at 01:00.1 whose codec does not answer; both with PCI I/O,
 *                 and DMA protection: the Intel controller reaches only memory mapped for it
 *     -M EVENTS   a mouse: ms:dx,dy,button[,wheel];... (counts as from the firmware, button
 *                 1 down, 0 up), 8 counts per mm; the console's handle gets the combined
 *                 pointer as with EDK2, at 65536 counts per mm, movements converted to it
 *     -j          the mouse only through the combined pointer (as if plugged in later)
 *     -X EVENTS   a touchscreen instead: ms:x,y,touch;... (positions 0 to 4095 across the
 *                 screen, touch 1 or 0)
 *     -S MS       expect silence from MS on (a click paused the song)
 *     -C          expect the mouse pointer in the last picture, where the events took it
 *     -o FILE     the last picture as PPM
 *
 * Exit code: the program's status, or 100 + n if a check fails.
 */
#define _GNU_SOURCE
#include <ctype.h>
#include <dirent.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#include <x86intrin.h>

#define EFIAPI __attribute__((ms_abi))
typedef uint64_t STATUS;
#define OK 0
#define E_INVALID 0x8000000000000002ULL
#define E_UNSUPPORTED 0x8000000000000003ULL
#define E_NOT_READY 0x8000000000000006ULL
#define E_NOT_FOUND 0x800000000000000EULL

typedef struct {
    uint32_t a;
    uint16_t b, c;
    uint8_t d[8];
} Guid;
static const Guid LOADED_IMAGE = {0x5B1B31A1, 0x9562, 0x11D2, {0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B}};
static const Guid FILE_SYSTEM = {0x964E5B22, 0x6459, 0x11D2, {0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B}};
static const Guid GOP_GUID = {0x9042A9DE, 0x23DC, 0x4A38, {0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A}};
static const Guid PCI_IO_GUID = {0x4CF5B200, 0x68B8, 0x4CA5, {0x9E, 0xEC, 0xB2, 0x3E, 0x3F, 0x50, 0x02, 0x9A}};

extern STATUS EFIAPI efi_main(void *image, void *st);

static int failures;
static void fail(const char *what) {
    printf("[harness] CHECK FAILED: %s\n", what);
    failures++;
}

static double now_us(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e6 + t.tv_nsec / 1e3;
}
static double t_start;

/* memory below 4 GB, as the program asks for (device addresses are 32-bit) */
static void *low_alloc(size_t n) {
    void *p = mmap(NULL, n, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_32BIT, -1, 0);
    if (p == MAP_FAILED || (uintptr_t)p + n > 0x100000000ULL) {
        fprintf(stderr, "no memory below 4 GB\n");
        exit(99);
    }
    return p;
}

/* ------------------------------------------------------------------ fake HD Audio */

#define CAD 2             /* codec address, as on the Haswell board */
#define SD0 0x100         /* output stream descriptor 0 (four input streams before it) */
static int hda_on;
static uint8_t cfg[256];
static uint8_t *bar;      /* 16 KB of registers */
static uint32_t cf8;
/* -a: Intel 8C20 at 00:1B.0, as on the Haswell board. -A: like the MSI laptop, Intel 7F50
 * at 80:1F.3 with class 0401 (DSP on) and its registers above 4 GB, after NVIDIA's HDMI
 * audio at 01:00.1, whose codec does not answer (plain memory as its registers) */
static uint32_t hda_bus, hda_dev = 0x1B, hda_fn;
static int laptop;
static uint8_t cfg_gpu[256], cfg_nv[256], cfg_lpc[256];
static uint8_t *nv_regs;
static uint64_t pt_extra;  /* -A: the registers' address, mapped by the page tables too */
static int cg_in_reset;    /* -A: link leaves its reset with dynamic clock gating on (CGCTL bit 6) */
/* -A: DMA protection as on the laptop: the controller reaches only memory mapped for it
 * through PCI I/O (Map); anything else counts as blocked and does not happen */
static uint64_t dma_lo, dma_hi;  /* the Intel controller's mapping, [lo, hi) */
static long dma_blocked;
static int dma_maps, dma_unmaps;
static int dma_ok(uint64_t a, uint64_t n) {
    if (!laptop) return 1;
    if (a >= dma_lo && a + n <= dma_hi) return 1;
    if (!dma_blocked++) printf("[harness] DMA to %llx blocked (not mapped for the controller)\n", (unsigned long long)a);
    cfg[7] |= 0x20;                   /* PCI status: received master abort */
    return 0;
}
static uint32_t corb_rp, rirb_wp;
static int running;
static double run_t0;
static uint64_t played;   /* bytes of the stream played so far */
static uint32_t sums[8];
static int seen[8];
static long stale, blocks_played, loud_frames, frames_out;
static double last_loud_us;  /* when a loud frame was last played */
static FILE *wav;
static uint32_t dac_amp = 0xFFFF, dac_stream = 0xFFFF, dac_fmt, pin_ctl, verbs;
static uint32_t amp_first = 0xFFFF; /* the DAC's first output amplifier setting */

static uint32_t rd32(uint32_t off) { uint32_t v; memcpy(&v, bar + off, 4); return v; }
static void wr32(uint32_t off, uint32_t v) { memcpy(bar + off, &v, 4); }
static uint16_t rd16(uint32_t off) { uint16_t v; memcpy(&v, bar + off, 2); return v; }
static void wr16(uint32_t off, uint16_t v) { memcpy(bar + off, &v, 2); }

static uint32_t param(uint32_t nid, uint32_t p) {
    switch (nid * 256 + p) {
    case 0x000: return 0x1AF40022;           /* vendor and device */
    case 0x004: return (1 << 16) | 1;        /* root: function group 1 */
    case 0x105: return 1;                    /* audio function group */
    case 0x104: return (2 << 16) | 2;        /* widgets 2 and 3 */
    case 0x10A: return (1 << 17) | (1 << 5) | (1 << 6); /* 16 bit, 44.1 and 48 kHz */
    case 0x10B: return 1;                    /* PCM */
    case 0x112: return (3 << 16) | (0x4A << 8) | 0x4A; /* output amp: 75 steps of 0.25*4 dB */
    case 0x209: return 0x000005;             /* DAC: stereo, output amp */
    case 0x309: return 0x400101;             /* pin: stereo, connection list */
    case 0x30C: return 0x10;                 /* pin: output */
    case 0x30E: return 1;                    /* one connection */
    }
    return 0;
}

static uint32_t codec(uint32_t verb) {
    uint32_t nid = (verb >> 20) & 0xFF, pay = verb & 0xFFFFF;
    verbs++;
    if ((verb >> 28) != CAD) return 0;
    uint32_t v4 = pay >> 16;
    if (v4 == 0x2) { if (nid == 2) dac_fmt = pay & 0xFFFF; return 0; }
    if (v4 == 0x3) {
        if (nid == 2 && (pay & 0x8000)) dac_amp = pay & 0x7F;
        if (amp_first == 0xFFFF) amp_first = dac_amp;
        return 0;
    }
    uint32_t id = pay >> 8, data = pay & 0xFF;
    if (id == 0xF00) return param(nid, data);
    if (id == 0xF02) return nid == 3 && data == 0 ? 0x02 : 0;
    if (id == 0xF1C) return nid == 3 ? 0x01014010 : 0; /* line out, green jack */
    if (id == 0x706 && nid == 2) dac_stream = data;
    if (id == 0x707 && nid == 3) pin_ctl = data;
    return 0;
}

static void corb_run(void) {
    if (!(bar[0x4C] & 2) || !(bar[0x5C] & 2)) return;
    uint32_t wp = rd16(0x48) & 0xFF;
    uint64_t corb = rd32(0x40), rirb = rd32(0x50);
    if (!dma_ok(corb, 1024) || !dma_ok(rirb, 2048)) return;
    while (corb_rp != wp) {
        corb_rp = (corb_rp + 1) & 0xFF;
        uint32_t verb;
        memcpy(&verb, (void *)(uintptr_t)(corb + corb_rp * 4), 4);
        uint32_t resp[2] = {codec(verb), CAD};
        rirb_wp = (rirb_wp + 1) & 0xFF;
        memcpy((void *)(uintptr_t)(rirb + rirb_wp * 8), resp, 8);
        wr16(0x58, rirb_wp);
        bar[0x5D] |= 1;
    }
    wr16(0x4A, corb_rp);
}

static uint32_t stream_rate(void) { return rd16(SD0 + 0x12) & 0x4000 ? 44100 : 48000; }

/* the stream "plays" up to now: what lies in its buffer goes to the WAV file; a block
 * that comes round again unchanged (and not silent) was not refilled in time */
static void hda_advance(void) {
    static volatile int busy; /* the timer signal may come while the program reads LPIB */
    if (!running || busy) return;
    busy = 1;
    uint32_t cbl = rd32(SD0 + 8), nb = (rd16(SD0 + 0x0C) & 0xFF) + 1;
    if (cbl == 0 || nb > 8) { busy = 0; return; }
    uint64_t target = (uint64_t)((now_us() - run_t0) * stream_rate() / 1e6) * 4;
    uint64_t bdl = rd32(SD0 + 0x18);
    if (!dma_ok(bdl, 16 * nb)) { busy = 0; return; }
    while (played < target) {
        uint32_t pos = played % cbl, e = 0, off = pos;
        uint32_t ent[4];
        for (;;) {
            memcpy(ent, (void *)(uintptr_t)(bdl + e * 16), 16);
            if (off < ent[2] || e + 1 >= nb) break;
            off -= ent[2];
            e++;
        }
        uint8_t *buf = (uint8_t *)(uintptr_t)ent[0];
        if (!dma_ok(ent[0], ent[2])) break;
        if (off == 0) {
            uint32_t sum = 0, any = 0;
            for (uint32_t i = 0; i < ent[2]; i += 4) {
                uint32_t w;
                memcpy(&w, buf + i, 4);
                sum = sum * 31 + w;
                any |= w;
            }
            if (seen[e] && sum == sums[e] && any) {
                stale++;
                printf("[harness] block %u played again unchanged at %.0f ms (byte %llu)\n", e, (now_us() - t_start) / 1000, (unsigned long long)played);
            }
            sums[e] = sum;
            seen[e] = 1;
            blocks_played++;
        }
        uint32_t n = ent[2] - off;
        if (n > target - played) n = target - played;
        for (uint32_t i = 0; i + 4 <= n; i += 4) {
            int16_t s[2];
            memcpy(s, buf + off + i, 4);
            if (abs(s[0]) > 300 || abs(s[1]) > 300) loud_frames++, last_loud_us = now_us();
            frames_out++;
        }
        if (wav) fwrite(buf + off, 1, n, wav);
        played += n;
    }
    if ((bar[0x70] & 1) && dma_ok(rd32(0x70) & ~0x7Fu, 8 * 8)) { /* DMA position buffer: stream 4 */
        uint32_t lp = played % cbl;
        memcpy((void *)(uintptr_t)(rd32(0x70) & ~0x7Fu) + 4 * 8, &lp, 4);
    }
    busy = 0;
}

static void mmio_write(uint32_t off, int size, uint32_t v) {
    uint32_t old_ctl = rd32(SD0);
    if (off == 0x0E && size == 2) { wr16(0x0E, rd16(0x0E) & ~v); return; } /* STATESTS */
    if (off == 0x5D && size == 1) { bar[0x5D] &= ~v; return; }             /* RIRBSTS */
    if (off == 0x4A) {                                                     /* CORBRP */
        if (v & 0x8000) wr16(0x4A, 0x8000);
        else { corb_rp = 0; wr16(0x4A, 0); }
        return;
    }
    if (off == 0x58) { if (v & 0x8000) { rirb_wp = 0; wr16(0x58, 0); } return; } /* RIRBWP */
    if (off == 0x4E || off == 0x5E) { bar[off] = 0x40 | (v & 3); return; }     /* sizes */
    memcpy(bar + off, &v, size);
    if (off == 0x08 && (v & 1) && laptop && (cfg[0x48] & 0x40)) cg_in_reset++; /* leaving reset */
    if (off == 0x08) { /* GCTL: CRST */
        if (v & 1) wr16(0x0E, 1 << CAD);
        else { wr16(0x0E, 0); corb_rp = rirb_wp = 0; bar[0x4C] = bar[0x5C] = 0; }
    }
    if (off == 0x48) corb_run();
    if (off >= SD0 && off < SD0 + 4) {
        uint32_t ctl = rd32(SD0);
        if (off == SD0 + 3 || size == 4) bar[SD0 + 3] = 0; /* status bits: write 1 to clear */
        if ((ctl & 2) && !(old_ctl & 2)) { running = 1; run_t0 = now_us(); played = 0; memset(seen, 0, sizeof seen); }
        if (!(ctl & 2) && (old_ctl & 2)) { hda_advance(); running = 0; }
    }
}

static uint32_t mmio_read(uint32_t off, int size) {
    if (off == 0x00) wr16(0, 0x4401);      /* GCAP: 4 output, 4 input streams, 64-bit */
    if (off == 0x30) wr32(0x30, (uint32_t)((now_us() - t_start) * 24)); /* WALCLK, 24 MHz */
    if (off == SD0 + 4) {                  /* LPIB */
        hda_advance();
        uint32_t cbl = rd32(SD0 + 8);
        wr32(SD0 + 4, running && cbl ? (uint32_t)(played % cbl) : 0);
    }
    uint32_t v = 0;
    memcpy(&v, bar + off, size);
    return v;
}

static int in_bar(const void *p) {
    return hda_on && (const uint8_t *)p >= bar && (const uint8_t *)p < bar + 0x4000;
}

static void put32(uint8_t *c, int off, uint32_t v) { memcpy(c + off, &v, 4); }
static void hda_setup(int like_laptop) {
    laptop = like_laptop;
    /* the laptop's registers above 4 GB: any heap address of this process */
    bar = laptop ? aligned_alloc(0x4000, 0x4000) : low_alloc(0x4000);
    memset(bar, 0, 0x4000);
    bar[3] = 1;                            /* VMAJ 1, VMIN 0: HD Audio 1.0 */
    bar[0x4E] = bar[0x5E] = 0x42;          /* CORBSIZE, RIRBSIZE: 256 entries */
    memset(cfg, 0, sizeof cfg);
    uint64_t b = (uint64_t)(uintptr_t)bar | 4; /* 64-bit memory window */
    put32(cfg, 0, laptop ? 0x7F508086 : 0x8C208086);
    cfg[6] = 0x10;                         /* status: capability list */
    put32(cfg, 8, laptop ? 0x04010010 : 0x04030005);
    put32(cfg, 0x10, (uint32_t)b);
    put32(cfg, 0x14, (uint32_t)(b >> 32));
    cfg[0x34] = 0x50;
    cfg[0x50] = 1;                         /* power management, D0 */
    cfg[0x54] = 0;
    cfg[0x78] = 0x00; cfg[0x79] = 0x08;    /* DEVC: no snoop set, as some firmware leaves it */
    if (laptop) {
        if ((uint64_t)(uintptr_t)bar < 0x100000000ULL) { fprintf(stderr, "registers below 4 GB\n"); exit(99); }
        hda_bus = 0x80, hda_dev = 0x1F, hda_fn = 3;
        cfg[0x48] = 0x40;                  /* CGCTL: dynamic clock gating on (MISCBDCGE) */
        pt_extra = (uint64_t)(uintptr_t)bar;
        put32(cfg_lpc, 0, 0x7F0C8086);     /* 80:1F.0 eSPI bridge, multi-function */
        put32(cfg_lpc, 8, 0x06010000);
        cfg_lpc[0x0E] = 0x80;
        put32(cfg_gpu, 0, 0x2C5810DE);     /* 01:00.0 the GPU, multi-function */
        put32(cfg_gpu, 8, 0x03000000);
        cfg_gpu[0x0E] = 0x80;
        nv_regs = low_alloc(0x4000);       /* 01:00.1: GCAP and one codec, but no answer */
        nv_regs[0] = 0x01; nv_regs[1] = 0x44; nv_regs[3] = 1; nv_regs[0x0E] = 1;
        put32(cfg_nv, 0, 0x22E910DE);
        put32(cfg_nv, 8, 0x04030000);
        put32(cfg_nv, 0x10, (uint32_t)(uintptr_t)nv_regs);
    }
    hda_on = 1;
}
/* configuration space of bus:dev.fn, or NULL */
static uint8_t *pci_cfg(uint32_t bus, uint32_t dev, uint32_t fn) {
    if (!hda_on) return NULL;
    if (bus == hda_bus && dev == hda_dev && fn == hda_fn) return cfg;
    if (!laptop) return NULL;
    if (bus == 0x80 && dev == 0x1F && fn == 0) return cfg_lpc;
    if (bus == 1 && dev == 0 && fn == 0) return cfg_gpu;
    if (bus == 1 && dev == 0 && fn == 1) return cfg_nv;
    return NULL;
}

/* ------------------------------------------------------------------ the program's runtime */

uint32_t inb(uint32_t port) { (void)port; return port == 0x80 ? 0 : 0xFF; }
void outb(uint32_t port, uint32_t v) { (void)port; (void)v; }
uint32_t inl(uint32_t port) {
    if (port != 0xCFC) return 0xFFFFFFFF;
    uint8_t *c = pci_cfg((cf8 >> 16) & 0xFF, (cf8 >> 11) & 31, (cf8 >> 8) & 7);
    if (!c) return 0xFFFFFFFF;
    uint32_t v;
    memcpy(&v, c + (cf8 & 0xFC), 4);
    return v;
}
void outl(uint32_t port, uint32_t v) {
    if (port == 0xCF8) { cf8 = v; return; }
    if (port != 0xCFC) return;
    uint8_t *c = pci_cfg((cf8 >> 16) & 0xFF, (cf8 >> 11) & 31, (cf8 >> 8) & 7);
    uint32_t reg = cf8 & 0xFC;
    if (c != cfg || reg < 4 || (reg >= 8 && reg < 0x18)) return; /* id, class, BAR stay */
    memcpy(cfg + reg, &v, 4);
}
uint32_t peek8(const uint8_t *a) { return in_bar(a) ? mmio_read(a - bar, 1) : *(volatile uint8_t *)a; }
uint32_t peek16(const uint16_t *a) { return in_bar(a) ? mmio_read((uint8_t *)a - bar, 2) : *(volatile uint16_t *)a; }
uint32_t peek32(const uint32_t *a) { return in_bar(a) ? mmio_read((uint8_t *)a - bar, 4) : *(volatile uint32_t *)a; }
void poke8(uint8_t *a, uint32_t v) { if (in_bar(a)) mmio_write(a - bar, 1, v); else *(volatile uint8_t *)a = v; }
void poke16(uint16_t *a, uint32_t v) { if (in_bar(a)) mmio_write((uint8_t *)a - bar, 2, v); else *(volatile uint16_t *)a = v; }
void poke32(uint32_t *a, uint32_t v) { if (in_bar(a)) mmio_write((uint8_t *)a - bar, 4, v); else *(volatile uint32_t *)a = v; }
double rt_tsc(void) { return (double)__rdtsc(); }
void rt_copy32(uint32_t *dst, const uint32_t *src, size_t n) { while (n--) *dst++ = *src++; }

/* MTRRs: 10 variable ones, write-combining supported, default uncached, two used by the
 * "firmware" for memory (-u: a third one, uncached, over the framebuffer) */
static uint64_t mtrr[20], mtrr0[20];
static int mtrr_writes;
static int uc_over_fb;
static uint64_t pat = 0x0007040600070406ULL;   /* the processor's default */
static const uint64_t pat0 = 0x0007040600070406ULL;
static int pat_writes;
uint64_t rt_rdmsr(uint32_t msr) {
    if (msr == 0x277) return pat;
    if (msr == 0xFE) return 0x50A;
    if (msr == 0x2FF) return 0xC00;
    if (msr >= 0x200 && msr < 0x214) return mtrr[msr - 0x200];
    fprintf(stderr, "[harness] rdmsr %X\n", msr);
    exit(97);
}
void rt_cpuid(uint32_t leaf, uint32_t *out) {
    memset(out, 0, 16);
    if (leaf == 1) out[3] = 1 << 12 | 1 << 16;   /* MTRR, PAT */
    if (leaf == 0x80000000) out[0] = 0x80000008;
    if (leaf == 0x80000008) out[0] = 48;         /* address bits (Linux addresses are high) */
}
void rt_mtrr_write(uint32_t i, uint64_t base, uint64_t mask) {
    printf("[harness] MTRR %u: base %llx mask %llx\n", i, (unsigned long long)base, (unsigned long long)mask);
    mtrr[2 * i] = base;
    mtrr[2 * i + 1] = mask;
    mtrr_writes++;
}
/* page tables: the framebuffer's gigabyte in one 1 GB page, in 2 MB pages or (around the
 * framebuffer) in 4 KB pages; everything else of the address space is missing */
#define PT_ADDR 0x000FFFFFFFFFF000ULL
static int pt_kind = 1;                 /* 1: 1 GB, 2: 2 MB, 3: 4 KB, 0: missing */
static uint64_t *pml4, *tables[64], *copies[64];
static int n_tables, pt_flushes, wc_full, wc_outside, map_errors;
static uint64_t pt_fb, pt_bytes;
static uint64_t *pt_page(void) {
    uint64_t *p = aligned_alloc(4096, 4096);
    memset(p, 0, 4096);
    tables[n_tables] = p;
    copies[n_tables++] = malloc(4096);
    return p;
}
static int pt_pristine(void) {
    for (int i = 0; i < n_tables; i++)
        if (memcmp(tables[i], copies[i], 4096)) return 0;
    return 1;
}
static void pt_build(uint64_t fb, uint64_t bytes) {
    for (int i = 0; i < n_tables; i++) { free(tables[i]); free(copies[i]); }
    n_tables = 0;
    pt_fb = fb;
    pt_bytes = bytes;
    pml4 = pt_page();
    if (pt_kind) {
        uint64_t *pdpt = pt_page(), g = fb & ~((1ULL << 30) - 1);
        pml4[(fb >> 39) & 511] = (uint64_t)(uintptr_t)pdpt | 3;
        if (pt_kind == 1) pdpt[(fb >> 30) & 511] = g | 0x83;
        else {
            uint64_t *pd = pt_page();
            pdpt[(fb >> 30) & 511] = (uint64_t)(uintptr_t)pd | 3;
            for (int i = 0; i < 512; i++) pd[i] = (g + i * 0x200000ULL) | 0x83;
            if (pt_kind == 3)
                for (uint64_t c = fb & ~0x1FFFFFULL; c < fb + bytes; c += 0x200000) {
                    uint64_t *pt = pt_page();
                    for (int j = 0; j < 512; j++) pt[j] = (c + j * 4096ULL) | 3;
                    pd[(c >> 21) & 511] = (uint64_t)(uintptr_t)pt | 3;
                }
        }
        if (pt_extra) { /* the gigabyte with the registers, uncached (PCD, PWT), unless mapped */
            uint64_t *pdpt, e = pml4[(pt_extra >> 39) & 511];
            if (e & 1) pdpt = (uint64_t *)(uintptr_t)(e & PT_ADDR);
            else {
                pdpt = pt_page();
                pml4[(pt_extra >> 39) & 511] = (uint64_t)(uintptr_t)pdpt | 3;
            }
            if (!(pdpt[(pt_extra >> 30) & 511] & 1))
                pdpt[(pt_extra >> 30) & 511] = (pt_extra & ~((1ULL << 30) - 1)) | 0x9B;
        }
    }
    for (int i = 0; i < n_tables; i++) memcpy(copies[i], tables[i], 4096);
}
/* memory type of address va (PAT entry of its page), -1 if not mapped; *pa its address */
static int pt_type(uint64_t va, uint64_t *pa) {
    uint64_t e = pml4[(va >> 39) & 511];
    if (!(e & 1)) return -1;
    e = ((uint64_t *)(uintptr_t)(e & PT_ADDR))[(va >> 30) & 511];
    if (!(e & 1)) return -1;
    int idx;
    if (e & 0x80) {
        idx = (int)((e >> 12 & 1) << 2 | (e >> 4 & 1) << 1 | (e >> 3 & 1));
        *pa = (e & 0x000FFFFFC0000000ULL) + (va & ((1ULL << 30) - 1));
    } else {
        e = ((uint64_t *)(uintptr_t)(e & PT_ADDR))[(va >> 21) & 511];
        if (!(e & 1)) return -1;
        if (e & 0x80) {
            idx = (int)((e >> 12 & 1) << 2 | (e >> 4 & 1) << 1 | (e >> 3 & 1));
            *pa = (e & 0x000FFFFFFFE00000ULL) + (va & 0x1FFFFF);
        } else {
            e = ((uint64_t *)(uintptr_t)(e & PT_ADDR))[(va >> 12) & 511];
            if (!(e & 1)) return -1;
            idx = (int)((e >> 7 & 1) << 2 | (e >> 4 & 1) << 1 | (e >> 3 & 1));
            *pa = (e & PT_ADDR) + (va & 0xFFF);
        }
    }
    return (int)(pat >> (idx * 8) & 0xFF);
}
/* after each TLB flush: is the whole framebuffer write-combining, nothing outside its 2 MB
 * pages, and every address still mapped to itself? */
static void pt_check(void) {
    if (!pt_kind) return;
    uint64_t pa, lo = pt_fb & ~0x1FFFFFULL, hi = (pt_fb + pt_bytes + 0x1FFFFF) & ~0x1FFFFFULL;
    int all = 1;
    for (uint64_t a = pt_fb; a < pt_fb + pt_bytes; a += 4096) {
        if (pt_type(a, &pa) != 1) all = 0;
        if (pa != a) map_errors++;
    }
    if (all) wc_full = 1;
    uint64_t g = pt_fb & ~((1ULL << 30) - 1);
    for (uint64_t a = g; a < g + (1ULL << 30); a += 0x200000) {
        int t = pt_type(a + 0x1000, &pa);
        if (t < 0 || pa != a + 0x1000) map_errors++;
        else if (t == 1 && (a < lo || a >= hi)) wc_outside++;
    }
}
uint64_t rt_read_cr3(void) { return (uint64_t)(uintptr_t)pml4; }
uint64_t rt_read_cr4(void) { return 0x80; } /* global pages on, 4-level paging */
void rt_write_pt(uint64_t *addr, uint64_t v) { *addr = v; }
void rt_flush_tlb(void) { pt_flushes++; pt_check(); }
void rt_pat_write(uint64_t v) { pat = v; pat_writes++; }

static void mtrr_setup(void) {
    mtrr[0] = 0x06; mtrr[1] = 0xFF80000000ULL | 0x800;           /* 0..2 GB write-back */
    mtrr[2] = 0x80000006; mtrr[3] = 0xFFC0000000ULL | 0x800;     /* 2..3 GB write-back */
    memcpy(mtrr0, mtrr, sizeof mtrr);
}
/* -u: MTRR 2 makes the new framebuffer uncached (before and after: the program may not touch it) */
static void mtrr_cover(uint64_t fb, uint64_t bytes) {
    if (!uc_over_fb) return;
    mtrr[4] = mtrr0[4] = fb;
    mtrr[5] = mtrr0[5] = (0x1000000000000ULL - bytes) | 0x800;
}
/* ------------------------------------------------------------------ boot services */

static void EFIAPI missing(void) {
    fprintf(stderr, "[harness] the program called a service the harness does not have\n");
    exit(98);
}

static volatile int tpl = 4, pending;
static void(EFIAPI *notify)(void *, void *);
static void *notify_ctx;
static long ticks;
static long timer_us = 10000;

static void dispatch(void) {
    int save = tpl;
    tpl = 8;
    notify((void *)0x1000, notify_ctx);
    tpl = save;
}
static void on_alarm(int sig) {
    (void)sig;
    hda_advance();
    ticks++;
    if (!notify) return;
    if (tpl >= 8) pending = 1;
    else dispatch();
}
static uint64_t EFIAPI raise_tpl(uint64_t t) { uint64_t old = tpl; tpl = t; return old; }
static void EFIAPI restore_tpl(uint64_t t) {
    tpl = t;
    while (pending && tpl < 8) { pending = 0; dispatch(); }
}
static STATUS EFIAPI allocate_pages(uint32_t type, uint32_t mem, uint64_t pages, uint64_t *addr) {
    (void)mem;
    if (type != 1 || *addr < 0xFFFFFFFF) return E_INVALID;
    *addr = (uint64_t)(uintptr_t)low_alloc(pages * 4096);
    return OK;
}
static STATUS EFIAPI free_pool(void *p) { free(p); return OK; }
static STATUS EFIAPI create_event(uint32_t type, uint64_t t, void(EFIAPI *fn)(void *, void *), void *ctx, void **ev) {
    if (type != 0x80000200 || t != 8) return E_INVALID;
    notify = fn;
    notify_ctx = ctx;
    *ev = (void *)0x1000;
    return OK;
}
static void set_itimer(long us) {
    struct itimerval it = {{0, us}, {0, us}};
    setitimer(ITIMER_REAL, &it, NULL);
}
static STATUS EFIAPI set_timer(void *ev, uint32_t type, uint64_t t100ns) {
    (void)ev;
    long us = t100ns / 10;
    set_itimer(type == 0 ? 0 : (us > timer_us ? us : timer_us));
    return OK;
}
static STATUS EFIAPI close_event(void *ev) { (void)ev; set_itimer(0); notify = NULL; return OK; }
static STATUS EFIAPI stall(uint64_t us) {
    double end = now_us() + us;
    while (now_us() < end) {}
    return OK;
}
static STATUS EFIAPI set_watchdog(uint64_t t, uint64_t code, uint64_t n, void *d) { (void)code; (void)n; (void)d; return t == 0 ? OK : E_INVALID; }

/* ------------------------------------------------------------------ console */

/* what the program wrote to the console, for the picture's size in its messages */
static char console[65536];
static size_t console_n;

typedef struct { uint16_t scan, ch; } Key;
static struct { long ms; uint16_t scan, ch; } keys[64];
static int n_keys, next_key;
static STATUS EFIAPI in_reset(void *t, uint8_t e) { (void)t; (void)e; return OK; }
static STATUS EFIAPI read_key(void *t, Key *k) {
    (void)t;
    if (next_key < n_keys && (now_us() - t_start) / 1000 >= keys[next_key].ms) {
        k->scan = keys[next_key].scan;
        k->ch = keys[next_key].ch;
        printf("[harness] key %u/%u at %.0f ms\n", k->scan, k->ch, (now_us() - t_start) / 1000);
        next_key++;
        return OK;
    }
    return E_NOT_READY;
}
static STATUS EFIAPI out_string(void *t, const uint16_t *s) {
    (void)t;
    for (; *s; s++)
        if (*s != 13) {
            char c = *s < 128 ? (char)*s : '?';
            putchar(c);
            if (console_n + 1 < sizeof console) console[console_n++] = c;
        }
    fflush(stdout);
    return OK;
}
static STATUS EFIAPI out_ok(void *t) { (void)t; return OK; }
static STATUS EFIAPI out_cursor(void *t, uint8_t on) { (void)t; (void)on; return OK; }

/* ------------------------------------------------------------------ graphics output */

typedef struct {
    uint32_t version, w, h, format, masks[4], stride;
} ModeInfo;
typedef struct {
    uint32_t max_mode, mode;
    ModeInfo *info;
    uint64_t info_size, fb_base, fb_size;
} GopMode;
static ModeInfo modes[16], cur_info;
static GopMode gop_mode;
static int n_modes, pix_format = 1, pad;
static uint32_t *fb;        /* also for "Blt only", where the program cannot see it */
static uint64_t fb_alloc;   /* bytes allocated for it (a power of two, aligned to itself) */
static uint32_t *snap;      /* the picture before the last mode change */
static ModeInfo snap_info;

static uint32_t to_native(uint32_t bgr) { /* Blt pixels are B, G, R; format 0 is R, G, B */
    return pix_format == 0 ? ((bgr & 0xFF) << 16) | (bgr & 0xFF00) | ((bgr >> 16) & 0xFF) : bgr;
}
static STATUS EFIAPI gop_query(void *t, uint32_t m, uint64_t *size, ModeInfo **info) {
    (void)t;
    if (m >= (uint32_t)n_modes) return E_INVALID;
    *info = malloc(sizeof(ModeInfo));
    **info = modes[m];
    *size = sizeof(ModeInfo);
    return OK;
}
static STATUS EFIAPI gop_set(void *t, uint32_t m) {
    (void)t;
    if (m >= (uint32_t)n_modes) return E_INVALID;
    if (fb) {
        free(snap);
        snap = fb;
        snap_info = cur_info;
    }
    cur_info = modes[m];
    /* aligned to its size rounded up to a power of two, as an MTRR wants it */
    fb_alloc = 4096;
    while (fb_alloc < (uint64_t)cur_info.stride * cur_info.h * 4) fb_alloc <<= 1;
    if (n_tables && !pt_pristine()) fail("page tables changed when the mode changes");
    if (pat != pat0) fail("PAT changed when the mode changes");
    fb = aligned_alloc(fb_alloc, fb_alloc);
    memset(fb, 0, fb_alloc);
    pt_build((uint64_t)(uintptr_t)fb, (uint64_t)cur_info.stride * cur_info.h * 4);
    mtrr_cover((uint64_t)(uintptr_t)fb, fb_alloc);
    gop_mode.mode = m;
    gop_mode.info = &cur_info;
    gop_mode.fb_base = pix_format <= 2 ? (uint64_t)(uintptr_t)fb : 0;
    gop_mode.fb_size = (uint64_t)cur_info.stride * cur_info.h * 4;
    return OK;
}
static STATUS EFIAPI gop_blt(void *t, uint32_t *buf, uint32_t op, uint64_t sx, uint64_t sy, uint64_t dx, uint64_t dy, uint64_t w, uint64_t h, uint64_t delta) {
    (void)t;
    if (dx + w > cur_info.w || dy + h > cur_info.h) return E_INVALID;
    if (delta == 0) delta = w * 4;
    for (uint64_t y = 0; y < h; y++)
        for (uint64_t x = 0; x < w; x++) {
            uint32_t c = op == 0 ? buf[0] : buf[(sy + y) * (delta / 4) + sx + x];
            if (op == 0 || op == 2) fb[(dy + y) * cur_info.stride + dx + x] = to_native(c);
            else return E_UNSUPPORTED;
        }
    return OK;
}

/* ------------------------------------------------------------------ mouse */

static const Guid SIMPLE_POINTER_GUID = {0x31878C87, 0x0B75, 0x11D5, {0x9A, 0x4F, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D}};
static struct { long ms; int dx, dy, b, dz; } mev[64];
static int n_mev, next_mev, mouse_on, expect_cursor;
static long silence_ms = -1;
static int m_dx, m_dy, m_dz, m_left, m_changed, m_presses;
static int touch_on, t_x, t_y; /* -X: a touchscreen, its last position */
typedef struct { uint64_t rx, ry, rz; uint8_t left, right; } PointerMode;
static PointerMode pointer_mode = {8, 8, 1, 1, 1};
static PointerMode combined_mode = {65536, 65536, 65536, 1, 1};
static int combined_only;  /* -j */
typedef struct { int32_t dx, dy, dz; uint8_t left, right; } PointerState;
static void mouse_advance(void) {
    while (next_mev < n_mev && (now_us() - t_start) / 1000 >= mev[next_mev].ms) {
        m_dx += mev[next_mev].dx, m_dy += mev[next_mev].dy, m_dz += mev[next_mev].dz;
        t_x = mev[next_mev].dx, t_y = mev[next_mev].dy;
        if (mev[next_mev].b && !m_left) m_presses++;
        m_left = mev[next_mev].b;
        m_changed = 1;
        printf("[harness] mouse %d,%d button %d at %.0f ms\n", mev[next_mev].dx, mev[next_mev].dy, m_left, (now_us() - t_start) / 1000);
        next_mev++;
    }
}
static STATUS EFIAPI sp_reset(void *p, uint8_t e) { (void)p; (void)e; m_dx = m_dy = m_dz = 0; return OK; }
static STATUS EFIAPI sp_get_state(void *p, PointerState *st) {
    (void)p;
    mouse_advance();
    if (!m_changed) return E_NOT_READY;
    st->dx = m_dx, st->dy = m_dy, st->dz = m_dz, st->left = (uint8_t)m_left, st->right = 0;
    m_dx = m_dy = m_dz = 0, m_changed = 0;
    return OK;
}
static struct { void *reset, *get_state, *wait; PointerMode *mode; } pointer = {(void *)sp_reset, (void *)sp_get_state, 0, &pointer_mode};
/* EDK2's ConSplitter: each device's movement times 65536 over the device's resolution */
static STATUS EFIAPI combined_get_state(void *p, PointerState *st) {
    STATUS r = sp_get_state(p, st);
    if (r == OK) st->dx = st->dx * 65536 / 8, st->dy = st->dy * 65536 / 8, st->dz = st->dz * 65536;
    return r;
}
static struct { void *reset, *get_state, *wait; PointerMode *mode; } combined = {(void *)sp_reset, (void *)combined_get_state, 0, &combined_mode};

/* -X: the same events as positions of a touchscreen (absolute pointer) */
static const Guid ABSOLUTE_POINTER_GUID = {0x8D59D32B, 0xC655, 0x4AE9, {0x9B, 0x15, 0xF2, 0x59, 0x04, 0x99, 0x2A, 0x43}};
typedef struct { uint64_t min[3], max[3]; uint32_t attributes; } AbsoluteMode;
static AbsoluteMode absolute_mode = {{0, 0, 0}, {4095, 4095, 0}, 0};
typedef struct { uint64_t x, y, z; uint32_t buttons; } AbsoluteState;
static STATUS EFIAPI ap_get_state(void *p, AbsoluteState *st) {
    (void)p;
    mouse_advance();
    if (!m_changed) return E_NOT_READY;
    st->x = (uint64_t)t_x, st->y = (uint64_t)t_y, st->z = 0, st->buttons = (uint32_t)m_left;
    m_changed = 0;
    return OK;
}
static struct { void *reset, *get_state, *wait; AbsoluteMode *mode; } touch = {(void *)sp_reset, (void *)ap_get_state, 0, &absolute_mode};
#define CI_HANDLE ((void *)0x30)
#define MOUSE_HANDLE ((void *)0x31)

/* the picture: black around it, every pixel of the frame a uniform square, not all one colour */
static void check_picture(const uint32_t *p, const ModeInfo *m, const char *ppm) {
    int fw = 320, fh = 200, s = 1;
    const char *t = strstr(console, "picture ");
    if (!t || sscanf(t, "picture %d x %d enlarged %d", &fw, &fh, &s) != 3) fail("no picture size in the messages");
    int ox = (m->w - fw * s) / 2, oy = (m->h - fh * s) / 2;
    long outside = 0, uneven = 0, colours = 0;
    uint32_t first = p[oy * m->stride + ox];
    for (uint32_t y = 0; y < m->h; y++)
        for (uint32_t x = 0; x < m->w; x++) {
            uint32_t c = p[y * m->stride + x] & 0xFFFFFF;
            int in = (int)x >= ox && (int)x < ox + fw * s && (int)y >= oy && (int)y < oy + fh * s;
            if (!in) { if (c) outside++; continue; }
            uint32_t tl = p[(oy + ((int)y - oy) / s * s) * m->stride + ox + ((int)x - ox) / s * s] & 0xFFFFFF;
            if (c != tl) uneven++;
            if (c != (first & 0xFFFFFF)) colours++;
        }
    printf("[harness] screen %ux%u, picture %dx%d enlarged %d times at %d,%d: %ld pixels differ from the first\n", m->w, m->h, fw, fh, s, ox, oy, colours);
    if (outside) fail("pixels outside the picture");
    if (uneven) fail("enlarged pixels are not uniform");
    if (colours < 1000) fail("the picture is (almost) one colour");
    if (expect_cursor) { /* the arrow's tip black, inside it white, where the events took it */
        double fx = fw / 2, fy = fh / 2; /* from the middle, a count is a screen pixel */
        for (int i = 0; i < next_mev; i++) {
            if (touch_on) /* the touch area is the whole screen */
                fx = ((double)mev[i].dx * m->w / 4095 - ox) / s, fy = ((double)mev[i].dy * m->h / 4095 - oy) / s;
            else
                fx += (double)mev[i].dx / s, fy += (double)mev[i].dy / s;
            fx = fx < 0 ? 0 : fx > fw - 1 ? fw - 1 : fx;
            fy = fy < 0 ? 0 : fy > fh - 1 ? fh - 1 : fy;
        }
        int tx = ox + (int)fx * s, ty = oy + (int)fy * s;
        uint32_t tip = p[ty * m->stride + tx] & 0xFFFFFF, in = p[(ty + 3 * s) * m->stride + tx + s] & 0xFFFFFF;
        printf("[harness] pointer expected at %d,%d: tip %06X, inside %06X\n", tx, ty, tip, in);
        if (tip != 0 || in != 0xFFFFFF) fail("no mouse pointer where it should be");
    }
    if (ppm) {
        FILE *f = fopen(ppm, "wb");
        fprintf(f, "P6 %u %u 255\n", m->w, m->h);
        for (uint32_t y = 0; y < m->h; y++)
            for (uint32_t x = 0; x < m->w; x++) {
                uint32_t c = p[y * m->stride + x];
                uint8_t rgb[3] = {c >> 16, c >> 8, c};
                if (pix_format == 0) { rgb[0] = c; rgb[2] = c >> 16; }
                fwrite(rgb, 1, 3, f);
            }
        fclose(f);
    }
}

/* ------------------------------------------------------------------ loaded image, files */

typedef struct {
    uint32_t revision;
    void *parent, *system_table, *device;
    uint8_t *file_path;
    void *reserved;
    uint32_t options_size;
    uint16_t *options;
    void *image_base;
    uint64_t image_size;
    uint32_t code_type, data_type;
    void *unload;
} LoadedImage;

typedef struct File File;
struct File {
    uint64_t revision;
    STATUS(EFIAPI *open)(File *, File **, const uint16_t *, uint64_t, uint64_t);
    STATUS(EFIAPI *close)(File *);
    STATUS(EFIAPI *del)(File *);
    STATUS(EFIAPI *read)(File *, uint64_t *, void *);
    STATUS(EFIAPI *write)(File *, uint64_t *, const void *);
    STATUS(EFIAPI *get_pos)(File *, uint64_t *);
    STATUS(EFIAPI *set_pos)(File *, uint64_t);
    void *get_info, *set_info, *flush;
    FILE *f;
    char path[1024];
};
static const char *root_dir;
static File root;

/* a path on the volume (\ separated, any case, as FAT) in the host directory */
static void host_path(const uint16_t *name, char *out, int create) {
    snprintf(out, 1024, "%s", root_dir);
    char part[256];
    int n = 0;
    for (const uint16_t *s = name;; s++) {
        if (*s == '\\' || *s == '/' || *s == 0) {
            if (n) {
                part[n] = 0;
                int found = 0;
                DIR *d = opendir(out);
                struct dirent *e;
                while (d && (e = readdir(d)))
                    if (!strcasecmp(e->d_name, part)) {
                        size_t l = strlen(out);
                        snprintf(out + l, 1024 - l, "/%s", e->d_name);
                        found = 1;
                        break;
                    }
                if (d) closedir(d);
                if (!found) {
                    size_t l = strlen(out);
                    snprintf(out + l, 1024 - l, "/%s", part);
                    if (!create) return;
                }
                n = 0;
            }
            if (*s == 0) return;
        } else if (n < 255) part[n++] = (char)*s;
    }
}
static STATUS EFIAPI f_close(File *f) { if (f->f) fclose(f->f); free(f); return OK; }
static STATUS EFIAPI f_delete(File *f) { if (f->f) fclose(f->f); remove(f->path); free(f); return OK; }
static STATUS EFIAPI f_read(File *f, uint64_t *n, void *b) { *n = fread(b, 1, *n, f->f); return OK; }
static STATUS EFIAPI f_write(File *f, uint64_t *n, const void *b) { *n = fwrite(b, 1, *n, f->f); return OK; }
static STATUS EFIAPI f_get_pos(File *f, uint64_t *p) { *p = ftell(f->f); return OK; }
static STATUS EFIAPI f_set_pos(File *f, uint64_t p) {
    if (p == ~0ULL) fseek(f->f, 0, SEEK_END);
    else fseek(f->f, p, SEEK_SET);
    return OK;
}
static STATUS EFIAPI f_open(File *dir, File **out, const uint16_t *name, uint64_t mode, uint64_t attr) {
    (void)dir; (void)attr;
    File *f = calloc(1, sizeof(File));
    *f = root;
    host_path(name, f->path, 1);
    if (mode == 1) f->f = fopen(f->path, "rb");
    else if (mode == 0x8000000000000003ULL) {
        f->f = fopen(f->path, "r+b");
        if (!f->f) f->f = fopen(f->path, "w+b");
    } else { free(f); return E_INVALID; }
    if (!f->f) { free(f); return E_NOT_FOUND; }
    *out = f;
    return OK;
}
static STATUS EFIAPI open_volume(void *fs, File **r) { (void)fs; *r = calloc(1, sizeof(File)); **r = root; return OK; }
static struct { uint64_t revision; void *open_volume; } file_system = {0x10000, (void *)open_volume};

/* ------------------------------------------------------------------ tables */

static LoadedImage image;
static int gop_used;
static struct { uint64_t hdr[3]; void *f[44]; } bs;
static struct { uint64_t hdr[3]; void *f[14]; } rs;
static struct { void *reset, *read_key, *wait; } con_in = {(void *)in_reset, (void *)read_key, 0};
static struct { int32_t max_mode, mode, attr, col, row; uint8_t visible; } text_mode = {1, 0, 7, 0, 0, 1};
static struct { void *f[9]; void *mode; } con_out;
static struct { void *query, *set, *blt; GopMode *mode; } gop = {(void *)gop_query, (void *)gop_set, (void *)gop_blt, &gop_mode};
static struct {
    uint64_t hdr[3];
    void *vendor;
    uint32_t revision;
    void *cih, *ci, *coh, *co, *seh, *se, *rt, *bs;
    uint64_t n;
    void *tables;
} st;

/* PCI I/O for the laptop's two audio controllers (handles 0x10 and 0x11) */
typedef struct { void *f[18]; uint64_t rom_size; void *rom; uint32_t bus, dev, fn; } PciIo;
static PciIo pci_ios[2];
static STATUS EFIAPI pio_location(PciIo *p, uint64_t *seg, uint64_t *bus, uint64_t *dev, uint64_t *fn) {
    *seg = 0; *bus = p->bus; *dev = p->dev; *fn = p->fn;
    return OK;
}
static STATUS EFIAPI pio_alloc(PciIo *p, uint32_t type, uint32_t mem, uint64_t pages, void **host, uint64_t attr) {
    (void)p; (void)type;
    if ((mem != 4 && mem != 6) || (attr & ~0x8880ULL)) return E_INVALID;
    *host = low_alloc(pages * 4096);
    return OK;
}
static STATUS EFIAPI pio_free(PciIo *p, uint64_t pages, void *host) { (void)p; munmap(host, pages * 4096); return OK; }
static STATUS EFIAPI pio_map(PciIo *p, uint32_t op, void *host, uint64_t *n, uint64_t *dev, void **map) {
    if (op != 2) return E_UNSUPPORTED;    /* the program maps common buffers only */
    *dev = (uint64_t)(uintptr_t)host;
    *map = (void *)(uintptr_t)(p - pci_ios + 1);
    if (p == &pci_ios[1]) { dma_lo = *dev; dma_hi = *dev + *n; }
    dma_maps++;
    return OK;
}
static STATUS EFIAPI pio_unmap(PciIo *p, void *map) {
    if (map != (void *)(uintptr_t)(p - pci_ios + 1)) return E_INVALID;
    if (p == &pci_ios[1]) dma_lo = dma_hi = 0;
    dma_unmaps++;
    return OK;
}
static STATUS EFIAPI pio_attributes(PciIo *p, uint32_t op, uint64_t attr, uint64_t *result) { (void)p; (void)op; (void)attr; (void)result; return OK; }
static void pci_io_setup(void) {
    for (int i = 0; i < 2; i++) {
        for (int k = 0; k < 18; k++) pci_ios[i].f[k] = (void *)missing;
        pci_ios[i].f[9] = (void *)pio_map;
        pci_ios[i].f[10] = (void *)pio_unmap;
        pci_ios[i].f[11] = (void *)pio_alloc;
        pci_ios[i].f[12] = (void *)pio_free;
        pci_ios[i].f[14] = (void *)pio_location;
        pci_ios[i].f[15] = (void *)pio_attributes;
    }
    pci_ios[0].bus = 1, pci_ios[0].dev = 0, pci_ios[0].fn = 1;
    pci_ios[1].bus = 0x80, pci_ios[1].dev = 0x1F, pci_ios[1].fn = 3;
}
static STATUS EFIAPI locate_handle_buffer(uint32_t type, const Guid *g, void *key, uint64_t *n, void ***buf) {
    (void)key;
    if (mouse_on && type == 2 && !memcmp(g, touch_on ? &ABSOLUTE_POINTER_GUID : &SIMPLE_POINTER_GUID, 16)) {
        *buf = malloc(2 * sizeof(void *)); /* as EDK2: the combined pointer and the mouse */
        (*buf)[0] = CI_HANDLE;
        (*buf)[1] = MOUSE_HANDLE;
        *n = combined_only ? 1 : 2;
        return OK;
    }
    if (!laptop || type != 2 || memcmp(g, &PCI_IO_GUID, 16)) return E_NOT_FOUND;
    *buf = malloc(2 * sizeof(void *));
    (*buf)[0] = (void *)0x10;
    (*buf)[1] = (void *)0x11;
    *n = 2;
    return OK;
}

static STATUS EFIAPI handle_protocol(void *h, const Guid *g, void **out) {
    if (mouse_on && !touch_on && (h == CI_HANDLE || h == MOUSE_HANDLE) && !memcmp(g, &SIMPLE_POINTER_GUID, 16)) {
        *out = h == CI_HANDLE ? (void *)&combined : (void *)&pointer;
        return OK;
    }
    if (touch_on && (h == CI_HANDLE || h == MOUSE_HANDLE) && !memcmp(g, &ABSOLUTE_POINTER_GUID, 16)) {
        *out = &touch;
        return OK;
    }
    if (laptop && (h == (void *)0x10 || h == (void *)0x11) && !memcmp(g, &PCI_IO_GUID, 16)) {
        *out = &pci_ios[(uintptr_t)h - 0x10];
        return OK;
    }
    if (h == (void *)1 && !memcmp(g, &LOADED_IMAGE, 16)) { *out = &image; return OK; }
    if (h == (void *)2 && !memcmp(g, &FILE_SYSTEM, 16)) { *out = &file_system; return OK; }
    return E_UNSUPPORTED;
}
static STATUS EFIAPI locate_protocol(const Guid *g, void *reg, void **out) {
    (void)reg;
    if (!memcmp(g, &GOP_GUID, 16)) { gop_used = 1; *out = &gop; return OK; }
    return E_NOT_FOUND;
}

static void report(STATUS status) {
    set_itimer(0);
    printf("\n[harness] status %llu, %ld timer ticks", (unsigned long long)status, ticks);
    if (mouse_on) {
        char want[64];
        printf(" (mouse: %d presses)", m_presses);
        if (!strstr(console, combined_only ? "No pointer device from the firmware yet" : touch_on ? "Pointer devices from the firmware: 0 relative (mouse), 1 absolute (touch)" : "Pointer devices from the firmware: 1 relative (mouse), 0 absolute (touch)")) fail("the mouse was not found");
        if (!touch_on && !strstr(console, combined_only ? "Mice through the combined pointer, counts per mm 65536/65536/65536" : "Mice one by one, counts per mm 8/8/1")) fail("the mouse was not read the right way");
        snprintf(want, sizeof want, "Mouse: %d click%s, largest step", m_presses, m_presses == 1 ? "" : "s");
        if (status == 0 && !strstr(console, want)) fail("not every press of the button counted as a click");
        int wheel = 0;
        for (int i = 0; i < next_mev && !touch_on; i++) wheel += mev[i].dz;
        if (hda_on && wheel > 0 && !(dac_amp > amp_first)) fail("the wheel did not make it louder");
        if (hda_on && wheel < 0 && !(dac_amp < amp_first)) fail("the wheel did not make it quieter");
    } else if (status == 0 && !strstr(console, "No pointer device from the firmware")) fail("a pointer device where there is none");
    if (hda_on) {
        printf(", %u verbs, DAC stream %02X format %04X amp %u, pin %02X\n", verbs, dac_stream, dac_fmt, dac_amp, pin_ctl);
        printf("[harness] HD Audio played %ld blocks, %ld frames (%ld loud), %ld blocks not refilled\n", blocks_played, frames_out, loud_frames, stale);
        if (dac_stream != 0x10) fail("the DAC does not listen to stream 1");
        if (!(pin_ctl & 0x40)) fail("the line out is not switched on");
        if (dac_fmt != (rd16(SD0 + 0x12) & 0xFFFF)) fail("DAC and stream formats differ");
        if (frames_out < 44100) fail("the stream played less than a second");
        if (loud_frames < frames_out / 4) fail("the stream is mostly silent");
        if (stale) fail("blocks were played twice without being refilled");
        if (running) fail("the stream still runs");
        if (silence_ms >= 0) {
            double last = (last_loud_us - t_start) / 1000;
            printf("[harness] last loud frame at %.0f ms\n", last);
            if (last > silence_ms + 600) fail("still loud after the click that should pause it");
            if (last < silence_ms - 600) fail("silent before the click");
        }
        if (laptop) {
            const char *nv = strstr(console, "HD Audio at 01:00.1 (10DE:22E9): DMA through PCI I/O, codecs 0001, codec 0 (0000:0000) does not answer");
            const char *in = strstr(console, "HD Audio at 80:1F.3 (8086:7F50, with DSP): DMA through PCI I/O, codecs 0004");
            if (!nv) fail("the NVIDIA controller was not tried first");
            if (!in || (nv && in < nv)) fail("the Intel controller with DSP was not used through PCI I/O");
            if (cg_in_reset) fail("the link left its reset with dynamic clock gating on");
            if (!(cfg[0x48] & 0x40)) fail("dynamic clock gating not switched on again");
            if (dma_blocked) fail("the controller's DMA went outside its mapped buffers");
            if (dma_maps != 2 || dma_unmaps != 2) fail("not every DMA mapping was given back");
        }
    } else printf("\n");
    printf("[harness] %d MTRR writes, %d PAT writes, %d TLB flushes, framebuffer %s write-combining\n", mtrr_writes, pat_writes, pt_flushes, wc_full ? "was" : "never");
    if (strstr(console, "write-combining (page attributes") && !wc_full) fail("the framebuffer never became write-combining");
    if (wc_outside) fail("pages outside the framebuffer became write-combining");
    if (map_errors) fail("the page tables no longer map every address to itself");
    if (!pt_pristine()) fail("the page tables are not as before");
    if (pat != pat0) fail("the PAT is not as before");
    if (memcmp(mtrr, mtrr0, sizeof mtrr)) fail("the MTRRs are not as before");
    if (mtrr_writes && uc_over_fb) fail("an MTRR was set although another covers the framebuffer");
    if (wav) {
        long n = ftell(wav) - 44;
        uint32_t h[11] = {0x46464952, (uint32_t)n + 36, 0x45564157, 0x20746D66, 16, 0x00020001, 44100, 176400, 0x00100004, 0x61746164, (uint32_t)n};
        fseek(wav, 0, SEEK_SET);
        fwrite(h, 4, 11, wav);
        fclose(wav);
    }
}

static void EFIAPI reset_system(uint32_t type, STATUS status, uint64_t n, void *d) {
    (void)n; (void)d;
    printf("[harness] reset_system(%u)\n", type);
    report(status);
    exit(failures ? 100 + failures : (int)status);
}

int main(int argc, char **argv) {
    if (argc < 2) { fprintf(stderr, "usage: harness DIR [options]\n"); return 2; }
    root_dir = argv[1];
    const char *path = "\\EFI\\BOOT\\BOOTX64.EFI", *cmd = NULL, *mode_list = "1024x768,640x480,1920x1080,800x600", *ppm = NULL;
    for (int i = 2; i < argc; i++) {
        const char *a = argv[i], *v = i + 1 < argc ? argv[i + 1] : "";
        if (!strcmp(a, "-p")) path = v, i++;
        else if (!strcmp(a, "-c")) cmd = v, i++;
        else if (!strcmp(a, "-m")) mode_list = v, i++;
        else if (!strcmp(a, "-f")) pix_format = atoi(v), i++;
        else if (!strcmp(a, "-s")) pad = atoi(v), i++;
        else if (!strcmp(a, "-t")) timer_us = atol(v), i++;
        else if (!strcmp(a, "-o")) ppm = v, i++;
        else if (!strcmp(a, "-M") || !strcmp(a, "-X")) {
            mouse_on = 1;
            touch_on = a[1] == 'X';
            for (const char *q = v; q && *q && n_mev < 64;) {
                int k = 0;
                mev[n_mev].dz = 0;
                if (sscanf(q, "%ld:%d,%d,%d%n", &mev[n_mev].ms, &mev[n_mev].dx, &mev[n_mev].dy, &mev[n_mev].b, &k) < 4) { fprintf(stderr, "bad -M\n"); return 99; }
                q += k;
                if (*q == ',') { int k2 = 0; sscanf(q + 1, "%d%n", &mev[n_mev].dz, &k2); q += 1 + k2; }
                n_mev++;
                if (*q == ';') q++;
            }
            i++;
        }
        else if (!strcmp(a, "-S")) silence_ms = atol(v), i++;
        else if (!strcmp(a, "-C")) expect_cursor = 1;
        else if (!strcmp(a, "-j")) combined_only = 1;
        else if (!strcmp(a, "-a")) hda_setup(0);
        else if (!strcmp(a, "-A")) hda_setup(1);
        else if (!strcmp(a, "-u")) uc_over_fb = 1;
        else if (!strcmp(a, "-P")) {
            pt_kind = !strcmp(v, "1g") ? 1 : !strcmp(v, "2m") ? 2 : !strcmp(v, "4k") ? 3 : 0;
            i++;
        }
        else if (!strcmp(a, "-w")) { wav = fopen(v, "wb"); fseek(wav, 44, SEEK_SET); i++; }
        else if (!strcmp(a, "-k")) {
            for (const char *s = v; *s && n_keys < 64;) {
                long ms = strtol(s, (char **)&s, 10);
                if (*s++ != ':') break;
                const char *names[] = {"up", "down", "right", "left", "esc"};
                const uint16_t scans[] = {1, 2, 3, 4, 0x17};
                keys[n_keys].ms = ms;
                keys[n_keys].scan = 0;
                keys[n_keys].ch = (uint16_t)*s;
                for (int k = 0; k < 5; k++)
                    if (!strncmp(s, names[k], strlen(names[k]))) { keys[n_keys].scan = scans[k]; keys[n_keys].ch = 0; s += strlen(names[k]) - 1; }
                s++;
                n_keys++;
                if (*s == ',') s++;
            }
            i++;
        } else { fprintf(stderr, "unknown option %s\n", a); return 2; }
    }
    for (const char *s = mode_list; *s && n_modes < 16;) {
        uint32_t w = strtoul(s, (char **)&s, 10), h = strtoul(s + 1, (char **)&s, 10);
        modes[n_modes] = (ModeInfo){0, w, h, (uint32_t)pix_format, {0xFF0000, 0xFF00, 0xFF, 0}, w + pad};
        n_modes++;
        if (*s == ',') s++;
    }
    gop_mode.max_mode = n_modes;
    mtrr_setup();
    gop_set(NULL, 0);
    free(snap);
    snap = NULL;

    /* device path: one file path node per part of the path, then the end node */
    static uint8_t dp[1024];
    size_t o = 0;
    char p[512];
    snprintf(p, sizeof p, "%s", path);
    for (char *part = strtok(p, "|"); part; part = strtok(NULL, "|")) {
        size_t n = strlen(part), len = 4 + 2 * (n + 1);
        dp[o] = 4; dp[o + 1] = 4; dp[o + 2] = len & 0xFF; dp[o + 3] = len >> 8;
        for (size_t k = 0; k <= n; k++) { dp[o + 4 + 2 * k] = k < n ? part[k] : 0; dp[o + 5 + 2 * k] = 0; }
        o += len;
    }
    dp[o] = 0x7F; dp[o + 1] = 0xFF; dp[o + 2] = 4; dp[o + 3] = 0;
    static uint16_t opts[512];
    image.device = (void *)2;
    image.file_path = dp;
    if (cmd) {
        size_t n = strlen(cmd);
        for (size_t k = 0; k < n && k < 511; k++) opts[k] = (uint8_t)cmd[k];
        image.options = opts;
        image.options_size = 2 * (n + 1);
    }
    root = (File){0x10000, f_open, f_close, f_delete, f_read, f_write, f_get_pos, f_set_pos, NULL, NULL, NULL, NULL, ""};

    for (int i = 0; i < 44; i++) bs.f[i] = (void *)missing;
    for (int i = 0; i < 14; i++) rs.f[i] = (void *)missing;
    bs.f[0] = (void *)raise_tpl;
    bs.f[1] = (void *)restore_tpl;
    bs.f[2] = (void *)allocate_pages;
    bs.f[6] = (void *)free_pool;
    bs.f[7] = (void *)create_event;
    bs.f[8] = (void *)set_timer;
    bs.f[11] = (void *)close_event;
    bs.f[16] = (void *)handle_protocol;
    bs.f[28] = (void *)stall;
    bs.f[29] = (void *)set_watchdog;
    bs.f[36] = (void *)locate_handle_buffer;
    bs.f[37] = (void *)locate_protocol;
    pci_io_setup();
    rs.f[10] = (void *)reset_system;
    for (int i = 0; i < 9; i++) con_out.f[i] = (void *)missing;
    con_out.f[0] = (void *)in_reset;
    con_out.f[1] = (void *)out_string;
    con_out.f[6] = (void *)out_ok;
    con_out.f[8] = (void *)out_cursor;
    con_out.mode = &text_mode;
    st.cih = CI_HANDLE;
    st.ci = &con_in;
    st.co = &con_out;
    st.rt = &rs;
    st.bs = &bs;

    struct sigaction sa;
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_alarm;
    sa.sa_flags = SA_RESTART;
    sigaction(SIGALRM, &sa, NULL);
    t_start = now_us();
    STATUS status = efi_main((void *)1, &st);
    report(status);
    /* the picture: before the mode was given back, else what is on the screen */
    long lit_snap = 0, lit_now = 0;
    for (size_t i = 0; snap && i < (size_t)snap_info.stride * snap_info.h; i++) lit_snap += (snap[i] & 0xFFFFFF) != 0;
    for (size_t i = 0; i < (size_t)cur_info.stride * cur_info.h; i++) lit_now += (fb[i] & 0xFFFFFF) != 0;
    if (status == 0 && gop_used) {
        if (lit_snap > lit_now) check_picture(snap, &snap_info, ppm);
        else check_picture(fb, &cur_info, ppm);
    }
    return failures ? 100 + failures : (int)status;
}
