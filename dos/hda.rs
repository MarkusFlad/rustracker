//! Intel High Definition Audio for the DOS and UEFI editions: sound on PCs without a Sound
//! Blaster.
//!
//! The controller is a PCI device with its registers in a memory window. The program reads
//! and writes them directly (DOS: 32-bit protected mode without paging, so only below 4 GB;
//! UEFI: the firmware maps memory one to one, above 4 GB too). It sends verbs to the codec over the command rings CORB and RIRB
//! (polled, no interrupts) and plays one output stream: a buffer of `HDA_BLOCKS` blocks,
//! described by a list with one entry per block, which the controller reads by DMA over and
//! over. The controller's interrupt is not used: a timer looks at the stream position several
//! times per block (DOS: timer 0, see `timer_start` in dos.rs; UEFI: a timer event) and
//! [`hda_block_left`] tells when a block has been played, like the Sound Blaster's interrupt
//! after each half. The stream position is also the clock of the display.
//!
//! The platform layer provides `HDA_BLOCKS`, `hda_memory` (memory below 4 GB for the rings
//! and buffers that the controller may reach by DMA, with its address for the processor and
//! for the controller), `hda_registers` (a pointer for the register window) and `udelay`
//! (waiting some microseconds). The codec side (finding the path from a converter to the jacks) is in
//! `src/hda_codec.rs`.

use super::*;
use crate::hda_codec::*;

// controller registers (offsets in the memory window)
const GCAP: u32 = 0x00;
const GCTL: u32 = 0x08;
const STATESTS: u32 = 0x0E;
const CORBLBASE: u32 = 0x40;
const CORBUBASE: u32 = 0x44;
const CORBWP: u32 = 0x48;
const CORBRP: u32 = 0x4A;
const CORBCTL: u32 = 0x4C;
const CORBSIZE: u32 = 0x4E;
const RIRBLBASE: u32 = 0x50;
const RIRBUBASE: u32 = 0x54;
const RIRBWP: u32 = 0x58;
const RINTCNT: u32 = 0x5A;
const RIRBCTL: u32 = 0x5C;
const RIRBSTS: u32 = 0x5D;
const RIRBSIZE: u32 = 0x5E;
const INTCTL: u32 = 0x20;
const INTSTS: u32 = 0x24;
const WALCLK: u32 = 0x30;
const SSYNC: u32 = 0x38;
const DPLBASE: u32 = 0x70;
const DPUBASE: u32 = 0x74;
// stream descriptor registers (offsets from the descriptor)
const SD_CTL: u32 = 0x00;
const SD_STS: u32 = 0x03;
const SD_LPIB: u32 = 0x04;
const SD_CBL: u32 = 0x08;
const SD_LVI: u32 = 0x0C;
const SD_FIFOS: u32 = 0x10;
const SD_FMT: u32 = 0x12;
const SD_BDPL: u32 = 0x18;
const SD_BDPU: u32 = 0x1C;

/// Stream number the DAC listens to.
const TAG: u32 = 1;

pub(super) static mut HDA: bool = false; // sound plays over HD Audio
static mut REGS: usize = 0; // pointer for the register window (from `hda_registers`)
static mut SD: u32 = 0; // offset of the output stream descriptor
static mut CAD: u32 = 0; // codec address
static mut CORB: u32 = 0; // physical addresses (in the memory from `hda_memory`)
static mut RIRB: u32 = 0;
static mut BDL: u32 = 0;
static mut BUF: u32 = 0;
static mut POSBUF: u32 = 0; // DMA position buffer (the controller writes every stream's position)
static mut MEM_HOST: u32 = 0; // the memory from `hda_memory`: address for the processor
static mut MEM_DEV: u32 = 0; // and for the controller (the same unless an IOMMU remaps it)
static mut SI: u32 = 0; // index of the output stream (input streams count first)
static mut USE_POSBUF: bool = false; // position from the position buffer instead of LPIB
static mut PCI_BUS: u32 = 0; // where the controller is (for the diagnosis)
static mut PCI_DEV: u32 = 0;
static mut PCI_FN: u32 = 0;
static mut CMASK: u32 = 0; // ring sizes - 1
static mut RMASK: u32 = 0;
static mut WP: u32 = 0; // CORB write pointer
static mut RP: u32 = 0; // RIRB read pointer
static mut FAILS: u32 = 0; // commands without answer
static mut RUNNING: bool = false;
static mut CODEC: Codec = EMPTY_CODEC;
static mut PLAN: Plan = EMPTY_PLAN;
/// Bytes of memory the driver needs: CORB (1 KB), RIRB (2 KB), the buffer descriptor list
/// (up to 8 entries), the sample buffer (`HDA_BLOCKS` blocks of 16-bit stereo) and the DMA
/// position buffer, each on a 128-byte boundary, plus 128 for the alignment.
pub(super) const HDA_MEM_BYTES: u32 = 3200 + HDA_BLOCKS * BLOCK * 4 + 256 + 128;

unsafe fn r8(off: u32) -> u32 {
    peek8((REGS + off as usize) as *const u8)
}
unsafe fn r16(off: u32) -> u32 {
    peek16((REGS + off as usize) as *const u16)
}
unsafe fn r32(off: u32) -> u32 {
    peek32((REGS + off as usize) as *const u32)
}
unsafe fn w8(off: u32, v: u32) {
    poke8((REGS + off as usize) as *mut u8, v);
}
unsafe fn w16(off: u32, v: u32) {
    poke16((REGS + off as usize) as *mut u16, v);
}
unsafe fn w32(off: u32, v: u32) {
    poke32((REGS + off as usize) as *mut u32, v);
}

/// Waits until `(r8(off) & mask) == want`, at most about 10 ms.
unsafe fn wait8(off: u32, mask: u32, want: u32) -> bool {
    let mut i = 0;
    while i < 10_000 {
        if r8(off) & mask == want {
            return true;
        }
        udelay(1);
        i += 1;
    }
    false
}

unsafe fn pci_addr(bus: u32, dev: u32, f: u32, reg: u32) -> u32 {
    0x8000_0000 | (bus << 16) | (dev << 11) | (f << 8) | (reg & 0xFC)
}
unsafe fn pci_read(bus: u32, dev: u32, f: u32, reg: u32) -> u32 {
    outl(0xCF8, pci_addr(bus, dev, f, reg));
    inl(0xCFC)
}
unsafe fn pci_write(bus: u32, dev: u32, f: u32, reg: u32, v: u32) {
    outl(0xCF8, pci_addr(bus, dev, f, reg));
    outl(0xCFC, v);
}

/// One verb for the codec (the [`SendFn`] of `hda_codec`): into the CORB, then wait for the
/// answer in the RIRB, skipping unsolicited responses (jack events). After three commands
/// without an answer the codec counts as silent and the rest return 0 at once.
fn send(ctx: usize, nid: u32, cmd: u32) -> u32 {
    unsafe {
        if FAILS >= 3 {
            return 0;
        }
        let verb = ((ctx as u32) << 28) | ((nid & 0xFF) << 20) | (cmd & 0xF_FFFF);
        let wp = (WP + 1) & CMASK;
        poke32(phys(CORB + wp * 4) as *mut u32, verb);
        WP = wp;
        w16(CORBWP, wp);
        let mut n = 0;
        while n < 20_000 {
            let rwp = r16(RIRBWP) & RMASK;
            while RP != rwp {
                RP = (RP + 1) & RMASK;
                let resp = peek32(phys(RIRB + RP * 8) as *const u32);
                let ex = peek32(phys(RIRB + RP * 8 + 4) as *const u32);
                w8(RIRBSTS, 0x05);
                if ex & 0x10 == 0 {
                    return resp;
                }
            }
            udelay(1);
            n += 1;
        }
        FAILS += 1;
        0
    }
}

/// Size code and number of entries for a CORB or RIRB size register `cap` (bits 6..4: 256,
/// 16 or 2 entries possible).
fn ring_size(cap: u32) -> (u32, u32) {
    if cap & 0x40 != 0 {
        (2, 256)
    } else if cap & 0x20 != 0 {
        (1, 16)
    } else {
        (0, 2)
    }
}

/// Puts the controller into reset and out again, with its command rings and streams
/// stopped, and waits until the codecs have announced themselves.
unsafe fn reset() -> bool {
    w8(CORBCTL, 0);
    w8(RIRBCTL, 0);
    let gcap = r16(GCAP);
    let streams = ((gcap >> 8) & 15) + ((gcap >> 12) & 15) + ((gcap >> 3) & 31);
    let mut s = 0;
    while s < streams {
        w8(0x80 + s * 0x20 + SD_CTL, 0);
        s += 1;
    }
    udelay(100);
    w32(GCTL, r32(GCTL) & 0xFFFF_FFFE);
    if !wait8(GCTL, 1, 0) {
        return false;
    }
    udelay(200);
    w32(GCTL, r32(GCTL) | 1);
    if !wait8(GCTL, 1, 1) {
        return false;
    }
    udelay(2000); // codecs need 521 us after the reset before they answer
    true
}

/// Starts the command rings in `MEM` (DMA on, no interrupts).
unsafe fn rings_start() -> bool {
    let (code, n) = ring_size(r8(CORBSIZE));
    w8(CORBSIZE, (r8(CORBSIZE) & 0xFC) | code);
    CMASK = n - 1;
    w32(CORBLBASE, dma(CORB));
    w32(CORBUBASE, 0);
    w16(CORBRP, 0x8000); // reset the read pointer (some controllers want to see it set)
    let mut i = 0;
    while i < 1000 && r16(CORBRP) & 0x8000 == 0 {
        udelay(1);
        i += 1;
    }
    w16(CORBRP, 0);
    i = 0;
    while i < 1000 && r16(CORBRP) & 0x8000 != 0 {
        udelay(1);
        i += 1;
    }
    w16(CORBWP, 0);
    WP = 0;
    let (code, n) = ring_size(r8(RIRBSIZE));
    w8(RIRBSIZE, (r8(RIRBSIZE) & 0xFC) | code);
    RMASK = n - 1;
    w32(RIRBLBASE, dma(RIRB));
    w32(RIRBUBASE, 0);
    w16(RIRBWP, 0x8000); // reset the write pointer
    RP = 0;
    w16(RINTCNT, 0xFF);
    w8(RIRBSTS, 0x05);
    w8(RIRBCTL, 0x02);
    w8(CORBCTL, 0x02);
    wait8(CORBCTL, 2, 2) && wait8(RIRBCTL, 2, 2)
}

/// Stops the command rings and puts the controller into reset (the codecs go silent).
unsafe fn controller_off() {
    w8(CORBCTL, 0);
    w8(RIRBCTL, 0);
    w32(GCTL, r32(GCTL) & 0xFFFF_FFFE);
}

/// Places CORB, RIRB, buffer descriptor list and sample buffer in memory from `hda_memory`
/// for the controller at `bus:dev.f` and clears it; false without memory.
unsafe fn layout(bus: u32, dev: u32, f: u32) -> bool {
    let (p, d) = hda_memory(bus, dev, f, HDA_MEM_BYTES);
    if p == 0 || d == 0 {
        return false;
    }
    MEM_HOST = p;
    MEM_DEV = d;
    let mut i = 0;
    while i < HDA_MEM_BYTES / 4 {
        poke32(phys(p + i * 4) as *mut u32, 0);
        i += 1;
    }
    let a = (p + 127) & 0xFFFF_FF80;
    CORB = a;
    RIRB = a + 1024;
    BDL = a + 3072;
    BUF = a + 3200;
    POSBUF = BUF + HDA_BLOCKS * BLOCK * 4; // 30 streams * 8 bytes at most
    true
}

/// The controller's address for physical address `a` in the memory from `hda_memory`.
unsafe fn dma(a: u32) -> u32 {
    a - MEM_HOST + MEM_DEV
}

unsafe fn log_bdf(bus: u32, dev: u32, f: u32) {
    log_hex(bus, 2);
    log(b":");
    log_hex(dev, 2);
    log(b".");
    log_hex(f, 1);
}

/// Looks for an HD Audio controller with a codec that has an analog output, sets it up and
/// switches the output on, the volume amplifiers at step `vol` of `vmax`. Tells in the log
/// what it found. Every controller is tried in turn, until one plays (see [`hda_class`]).
///
/// # Returns
/// True if the sound can play over HD Audio (then [`hda_start`] starts it).
pub(super) unsafe fn hda_init(vol: u32, vmax: u32) -> bool {
    // first pass without Intel's display audio at 00:03.0 (Haswell, Broadwell: HDMI only,
    // and it needs the graphics driver's power well), second pass with it
    let mut pass = 0;
    while pass < 2 {
        let mut bus = 0;
        while bus < 256 {
            let mut dev = 0;
            while dev < 32 {
                let mut f = 0;
                while f < 8 {
                    let id = pci_read(bus, dev, f, 0);
                    if id == 0xFFFF_FFFF || id == 0 {
                        if f == 0 {
                            break;
                        }
                    } else {
                        let display = bus == 0 && dev == 3 && id & 0xFFFF == 0x8086;
                        if hda_class(id, pci_read(bus, dev, f, 8))
                            && display == (pass == 1)
                            && controller(bus, dev, f, id, vol, vmax)
                        {
                            return true;
                        }
                        if f == 0 && (pci_read(bus, dev, 0, 0x0C) >> 16) & 0x80 == 0 {
                            break; // not a multi-function device
                        }
                    }
                    f += 1;
                }
                dev += 1;
            }
            bus += 1;
        }
        pass += 1;
    }
    false
}

/// True if the PCI device with vendor and device `id` and class register `class` (offset 8)
/// is an HD Audio controller: class 0403h ("audio device"), or 0401h ("multimedia audio
/// controller") from Intel. Since Skylake, Intel's controller has a DSP for microphones and
/// the like; when the firmware switches it on, the controller reports 0401h (or 0403h with
/// programming interface 80h), but its HD Audio registers work as before. Linux treats it the
/// same way when it uses its ordinary HD Audio driver.
fn hda_class(id: u32, class: u32) -> bool {
    let c = class >> 16;
    c == 0x0403 || (c == 0x0401 && id & 0xFFFF == 0x8086)
}

/// Tries the controller at `bus:dev.f` (vendor and device `id`).
unsafe fn controller(bus: u32, dev: u32, f: u32, id: u32, vol: u32, vmax: u32) -> bool {
    let class = pci_read(bus, dev, f, 8);
    let dsp = class >> 16 == 0x0401 || (class >> 8) & 0xFF == 0x80;
    log(b"HD Audio at ");
    log_bdf(bus, dev, f);
    log(b" (");
    log_hex(id & 0xFFFF, 4);
    log(b":");
    log_hex(id >> 16, 4);
    if dsp {
        log(b", with DSP");
    }
    log(b"): ");
    let bar = pci_read(bus, dev, f, 0x10);
    let high = if bar & 6 == 4 {
        pci_read(bus, dev, f, 0x14)
    } else {
        0
    };
    if bar & 1 != 0 || (high == 0 && bar & 0xFFFF_FFF0 == 0) {
        log(b"no memory window\r\n");
        return false;
    }
    REGS = hda_registers(bar & 0xFFFF_FFF0, high);
    if REGS == 0 {
        log(b"registers not reachable (above 4 GB)\r\n");
        return false;
    }
    PCI_BUS = bus;
    PCI_DEV = dev;
    PCI_FN = f;
    let pm = pm_capability();
    if pm != 0 && pci_read(bus, dev, f, pm + 4) & 3 != 0 {
        // the controller sleeps (D3): wake it up (D0) and give it 10 ms
        let c = pci_read(bus, dev, f, pm + 4);
        pci_write(bus, dev, f, pm + 4, c & 0xFFFF_FFFC);
        udelay(10_000);
    }
    // memory window and bus master on (the status bits above stay untouched: 0 = no change)
    let cmd = pci_read(bus, dev, f, 0x04);
    pci_write(bus, dev, f, 0x04, (cmd & 0xFFFF) | 0x06);
    if id & 0xFFFF == 0x8086 {
        // Intel, as Linux does: traffic class 0 (TCSEL), and snooping on (DEVC bit 11 off),
        // so that the controller sees what the CPU wrote, even if it is still in the cache
        let t = pci_read(bus, dev, f, 0x44);
        pci_write(bus, dev, f, 0x44, t & 0xFFFF_FFF8);
        let d = pci_read(bus, dev, f, 0x78);
        pci_write(bus, dev, f, 0x78, d & 0xFFFF_F7FF);
    }
    if dsp && (r8(3) != 1 || r8(2) != 0) {
        // HD Audio 1.0 (VMAJ, VMIN): not some other DSP of class 0401h
        log(b"not HD Audio\r\n");
        return false;
    }
    if !layout(bus, dev, f) {
        log(b"no memory for its buffers\r\n");
        return false;
    }
    // with a DSP (Skylake and later), as Linux does: no dynamic clock gating of the link
    // during its reset (CGCTL bit 6, MISCBDCGE), else the codecs may not announce themselves
    let cgctl = pci_read(bus, dev, f, 0x48);
    if dsp {
        pci_write(bus, dev, f, 0x48, cgctl & 0xFFFF_FFBF);
    }
    let out_of_reset = reset();
    if dsp {
        pci_write(bus, dev, f, 0x48, cgctl);
    }
    if !out_of_reset {
        log(b"does not leave its reset\r\n");
        return false;
    }
    let codecs = r16(STATESTS);
    log(b"codecs ");
    log_hex(codecs & 0x7FFF, 4);
    log(b", ");
    if codecs & 0x7FFF == 0 {
        log(b"no codec\r\n");
        controller_off();
        return false;
    }
    if !rings_start() {
        log(b"command rings do not start\r\n");
        controller_off();
        return false;
    }
    if !stream_setup() {
        log(b"no output stream\r\n");
        controller_off();
        return false;
    }
    let mut a = 0;
    while a < 15 {
        if codecs & (1 << a) != 0 && codec(a, vol, vmax) {
            return true;
        }
        a += 1;
    }
    log(b"\r\n");
    controller_off();
    false
}

/// Tries codec `a`: reads its graph, looks for analog outputs, switches them on and prepares
/// the stream.
unsafe fn codec(a: u32, vol: u32, vmax: u32) -> bool {
    CAD = a;
    FAILS = 0;
    log(b"codec ");
    log_dec(a);
    let ok = read(&mut *(&raw mut CODEC), a as usize, send);
    log(b" (");
    log_hex(CODEC.vendor >> 16, 4);
    log(b":");
    log_hex(CODEC.vendor & 0xFFFF, 4);
    log(b")");
    if !ok || FAILS != 0 {
        log(b" does not answer");
        rings_state();
        log(b"; ");
        return false;
    }
    if !plan(&*(&raw const CODEC), &mut *(&raw mut PLAN)) {
        log(b" no analog output; ");
        return false;
    }
    log(b", ");
    log_dec(PLAN.rate);
    log(b" Hz,");
    let mut p = 0;
    while p < PLAN.n {
        log(b" ");
        let mut d = 0;
        while d < PLAN.len[p] {
            if d > 0 {
                log(b"<");
            }
            log_hex(PLAN.nid[p * MAX_DEPTH + d], 2);
            d += 1;
        }
        p += 1;
    }
    log(b"\r\n");
    w16(SD + SD_FMT, PLAN.format);
    apply(
        &*(&raw const CODEC),
        &*(&raw const PLAN),
        a as usize,
        send,
        TAG,
        vol,
        vmax,
    );
    if FAILS != 0 {
        log(b"The codec did not answer every command.\r\n");
    }
    HDA = true;
    true
}

/// Writes where the command rings stand into the log: whether the controller fetched the
/// commands (CORBRP), whether answers came (RIRBWP), memory errors (CORBSTS, RIRBSTS) and the
/// PCI status (bit 13: the controller's own DMA was refused).
unsafe fn rings_state() {
    field(b" (CORBRP ", r16(CORBRP), 4);
    field(b" CORBWP ", r16(CORBWP), 4);
    field(b" RIRBWP ", r16(RIRBWP), 4);
    field(b" CORBSTS ", r8(0x4D), 2);
    field(b" RIRBSTS ", r8(RIRBSTS), 2);
    field(
        b" PCISTS ",
        pci_read(PCI_BUS, PCI_DEV, PCI_FN, 0x04) >> 16,
        4,
    );
    log(b")");
}

/// Sets up the first output stream: reset, the blocks of the buffer as its descriptor list,
/// stream number `TAG`. Not yet running; the format follows once a codec is chosen.
unsafe fn stream_setup() -> bool {
    let gcap = r16(GCAP);
    let iss = (gcap >> 8) & 15;
    if (gcap >> 12) & 15 == 0 {
        return false;
    }
    SI = iss;
    SD = 0x80 + iss * 0x20;
    // the control register as a whole (32 bits, with the status byte on top), as Linux does
    w32(SD + SD_CTL, 0x1C00_0000);
    wait8(SD + SD_CTL, 2, 0);
    w32(SD + SD_CTL, 1); // stream reset
    if !wait8(SD + SD_CTL, 1, 1) {
        return false;
    }
    w32(SD + SD_CTL, 0);
    if !wait8(SD + SD_CTL, 1, 0) {
        return false;
    }
    let half = BLOCK * 4;
    let mut e = 0;
    while e < HDA_BLOCKS {
        let p = phys(BDL + e * 16);
        poke32(p as *mut u32, dma(BUF + e * half));
        poke32((p + 4) as *mut u32, 0);
        poke32((p + 8) as *mut u32, half);
        poke32((p + 12) as *mut u32, 0); // no interrupt on completion
        e += 1;
    }
    w32(SD + SD_CTL, (TAG << 20) | 0x1C00_0000);
    w32(SD + SD_CBL, HDA_BLOCKS * half);
    w16(SD + SD_LVI, HDA_BLOCKS - 1);
    w32(SD + SD_BDPL, dma(BDL));
    w32(SD + SD_BDPU, 0);
    // the DMA position buffer: a second way to read where the stream is
    w32(DPUBASE, 0);
    w32(DPLBASE, dma(POSBUF) | 1);
    true
}

/// Sample rate of the plan, buffer address and bytes per block for `fill_block`.
pub(super) unsafe fn hda_buffer() -> (u32, u32, u32) {
    (PLAN.rate, BUF, BLOCK * 4)
}

/// Lets the stream run (the buffer is filled) and checks within 100 ms that it moves, in
/// the position register LPIB or in the DMA position buffer (an emulated controller may
/// only move it when its sound output asks for data, every 10 ms or so).
///
/// # Returns
/// False if it does not move: then the log gets the controller's registers and the stream
/// is stopped again.
pub(super) unsafe fn hda_start() -> bool {
    w32(SSYNC, 0);
    w32(SD + SD_CTL, (TAG << 20) | 0x1C00_0000 | 0x1E); // run, interrupt enables as Linux
    RUNNING = true;
    let mut i = 0;
    while i < 100 {
        udelay(1000);
        if r32(SD + SD_LPIB) != 0 {
            USE_POSBUF = false;
            return true;
        }
        if posbuf_position() != 0 {
            USE_POSBUF = true;
            log(b"HD Audio: position from the DMA position buffer (LPIB stays 0).\r\n");
            return true;
        }
        i += 1;
    }
    diagnosis();
    hda_stop();
    false
}

/// Position of the output stream in the DMA position buffer.
unsafe fn posbuf_position() -> u32 {
    peek32(phys(POSBUF + SI * 8) as *const u32)
}

/// One field of the diagnosis: name and value in hex.
unsafe fn field<const N: usize>(name: &[u8; N], v: u32, digits: u32) {
    log(name);
    log_hex(v, digits);
}

/// Writes the registers that tell why a stream does not move into the log.
unsafe fn diagnosis() {
    log(b"HD Audio does not play, the stream does not move:\r\n");
    field(b" CTL ", r32(SD + SD_CTL), 8);
    field(b" LPIB ", r32(SD + SD_LPIB), 8);
    field(b" POS ", posbuf_position(), 8);
    field(b" CBL ", r32(SD + SD_CBL), 8);
    field(b" LVI ", r16(SD + SD_LVI), 4);
    field(b" FMT ", r16(SD + SD_FMT), 4);
    field(b" FIFOS ", r16(SD + SD_FIFOS), 4);
    log(b"\r\n");
    let w0 = r32(WALCLK);
    udelay(1000);
    field(b" WALCLK ", w0, 8);
    field(b">", r32(WALCLK), 8);
    field(b" GCTL ", r32(GCTL), 8);
    field(b" INTCTL ", r32(INTCTL), 8);
    field(b" INTSTS ", r32(INTSTS), 8);
    field(b" SSYNC ", r32(SSYNC), 8);
    log(b"\r\n");
    field(b" PCI ", pci_read(PCI_BUS, PCI_DEV, PCI_FN, 0x04), 8);
    field(
        b" TCSEL ",
        pci_read(PCI_BUS, PCI_DEV, PCI_FN, 0x44) & 0xFF,
        2,
    );
    field(
        b" DEVC ",
        pci_read(PCI_BUS, PCI_DEV, PCI_FN, 0x78) & 0xFFFF,
        4,
    );
    field(b" PM D", power_state(), 1);
    field(b" BDL ", r32(SD + SD_BDPL), 8);
    field(b" ", peek32(phys(BDL) as *const u32), 8);
    field(b" ", peek32(phys(BDL + 8) as *const u32), 8);
    log(b"\r\n");
}

/// PCI power state of the controller (0 = D0, 3 = D3), 0xF without power management.
unsafe fn power_state() -> u32 {
    let pm = pm_capability();
    if pm == 0 {
        0xF
    } else {
        pci_read(PCI_BUS, PCI_DEV, PCI_FN, pm + 4) & 3
    }
}

/// Offset of the power management capability in the configuration space, or 0.
unsafe fn pm_capability() -> u32 {
    if (pci_read(PCI_BUS, PCI_DEV, PCI_FN, 0x04) >> 16) & 0x10 == 0 {
        return 0;
    }
    let mut p = pci_read(PCI_BUS, PCI_DEV, PCI_FN, 0x34) & 0xFC;
    let mut n = 0;
    while p != 0 && n < 16 {
        let c = pci_read(PCI_BUS, PCI_DEV, PCI_FN, p);
        if c & 0xFF == 1 {
            return p;
        }
        p = (c >> 8) & 0xFC;
        n += 1;
    }
    0
}

/// Position of the stream in its buffer, in bytes.
pub(super) unsafe fn hda_position() -> u32 {
    let p = if USE_POSBUF {
        posbuf_position()
    } else {
        r32(SD + SD_LPIB)
    };
    p % (HDA_BLOCKS * BLOCK * 4)
}

/// True if the stream has left block `h` (the one it played when the block before was
/// refilled), like the Sound Blaster's interrupt at the end of a half.
pub(super) unsafe fn hda_block_left(h: u32) -> bool {
    hda_position() / (BLOCK * 4) != h
}

/// Sets the volume amplifiers to step `v` of `vmax`; false if the codec has none.
pub(super) unsafe fn hda_volume(v: u32, vmax: u32) -> bool {
    if !has_volume(&*(&raw const PLAN)) {
        return false;
    }
    set_volume(
        &*(&raw const CODEC),
        &*(&raw const PLAN),
        CAD as usize,
        send,
        v,
        vmax,
    );
    true
}

/// Stops the stream and puts the controller into reset.
pub(super) unsafe fn hda_stop() {
    if !HDA {
        return;
    }
    w32(SD + SD_CTL, 0x1C00_0000);
    wait8(SD + SD_CTL, 2, 0);
    w32(DPLBASE, 0);
    controller_off();
    RUNNING = false;
    HDA = false;
}

/// Called on a CPU exception (dos/entry.asm): a running stream would repeat its buffer
/// forever.
#[no_mangle]
pub extern "C" fn rust_cleanup() {
    unsafe {
        if RUNNING {
            hda_stop();
        }
    }
}
