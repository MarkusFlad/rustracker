//! DOS layer: runs the Rustracker on a PC with a Sound Blaster and VGA, in 32-bit protected
//! mode set up by RTRACK.COM (dos/stub.asm) and dos/entry.asm.
//!
//! * Sound: the song is mixed in the Sound Blaster's interrupt into the half of an
//!   auto-initialising DMA buffer that has just been played (SB16: 16-bit stereo 44.1 kHz,
//!   SB 2.0/Pro: 8-bit mono 22 kHz). Each block of 1024 frames also becomes a renderer slot
//!   (scopes, spectrum), exactly like the worklet's messages in the browser.
//! * Picture: the framebuffer renderer draws 320 x 200 RGBA frames; an adaptive 256-colour
//!   palette follows their colours (the 255 most frequent RGB555 colours, the others mapped
//!   to the nearest), and they are copied into VGA memory during the vertical retrace
//!   (mode 13h).
//! * Keyboard: polled from the keyboard controller (its interrupt stays masked).
//!
//! Memory is addressed through segments with the image's load address as base: physical
//! address `p` is pointer `p - base` (the 4 GB limit makes this wrap around correctly).

use crate::api::*;
use crate::gfx::TextBuf;
use crate::math::round_i32;

extern "C" {
    fn inb(port: u32) -> u32;
    fn outb(port: u32, value: u32);
    fn irq_enable();
    fn irq_disable();
    fn peek32(addr: *const u32) -> u32;
    fn poke32(addr: *mut u32, value: u32);
    fn peek8(addr: *const u8) -> u32;
    fn poke8(addr: *mut u8, value: u32);
    fn peek16(addr: *const u16) -> u32;
    fn poke16(addr: *mut u16, value: u32);
    fn inl(port: u32) -> u32;
    fn outl(port: u32, value: u32);
    fn rt_has_tsc() -> u32;
    fn rt_tsc() -> f64;
}

#[path = "hda.rs"]
mod hda;
use hda::*;
#[path = "play.rs"]
pub(crate) mod play;
use play::*;

/// Normal play waits for the vertical retrace (see `bench_detail` in dos/play.rs).
const RETRACE: bool = true;
/// Blocks in the HD Audio stream's buffer: two halves, as with the Sound Blaster.
const HDA_BLOCKS: u32 = 2;

/// What RTRACK.COM hands over (physical addresses).
#[repr(C)]
pub struct BootInfo {
    /// Physical address of the image (= segment base).
    pub base: u32,
    /// Bytes of memory from `base` on.
    pub mem_size: u32,
    /// The MOD file.
    pub mod_phys: u32,
    pub mod_len: u32,
    /// Conventional memory for the DMA buffer.
    pub dma_phys: u32,
    pub dma_len: u32,
    /// The value of the BLASTER environment variable (ASCIIZ), or 0.
    pub env_phys: u32,
    /// Conventional memory for messages that RTRACK.COM prints after returning to DOS.
    pub log_phys: u32,
    pub log_len: u32,
    /// The value of the RTRACK environment variable (ASCIIZ), or 0: `T<n>` quits after n
    /// seconds of playback (for automatic tests).
    pub opt_phys: u32,
    /// Written by dos/entry.asm on a CPU exception: the faulting EIP and the error code.
    pub exc_eip: u32,
    /// See `exc_eip`.
    pub exc_err: u32,
    /// The DOS command line: a length byte followed by the text (PSP offset 80h).
    pub cmd_phys: u32,
    /// Written here after a benchmark: offset and length of its table in the message
    /// buffer; RTRACK.COM also writes that part to BENCH.TXT.
    pub bench_off: u32,
    /// See `bench_off`.
    pub bench_len: u32,
}

/// Sound Blaster settings (rate, format and buffer are in [`OUT`]).
struct Sb {
    port: u32,
    irq: u32,
    dma8: u32,
    dma16: u32,
}

static mut BASE: u32 = 0;
static mut SB: Sb = Sb {
    port: 0x220,
    irq: 5,
    dma8: 1,
    dma16: 5,
};
static mut LOG_P: u32 = 0;
static mut LOG_LEN: u32 = 0;
static mut LOG_N: u32 = 0;

static mut HIGH_RATE: bool = false; // /H: the Sound Blaster 16 at 44.1 kHz instead of 22.05 kHz
static mut MODEX: bool = false; // /X: mode X with three pages instead of mode 13h
static mut PIT_DIV: u32 = 0; // without sound: divisor of timer 0 for one block
static mut MIXER: u32 = MIX_NONE; // how the volume is set
static mut MIXER_SAVED: [u32; 2] = [0; 2]; // the mixer's master volume before the program
static mut E0: bool = false; // the keyboard sent the prefix of an extended key
                             // mode X: the page drawn next (0..2), and when the last two pages were put on screen (ms)
static mut PAGE: u32 = 0;
static mut T_FLIP1: f64 = -1000.0;
static mut T_FLIP2: f64 = -1000.0;
/// HD Audio's memory: CORB, RIRB, descriptor list, sample buffer, position buffer.
static mut HDA_MEM: [u32; (HDA_MEM_BYTES / 4) as usize] = [0; (HDA_MEM_BYTES / 4) as usize];

// picture: an adaptive 256-colour palette over the colours of RGB555 (see `update_palette`)
static mut BACK: [u8; 64000] = [0; 64000];
/// Colour (RGB555) in each palette slot, or `FREE`.
static mut PAL15: [u32; 256] = [FREE; 256];
/// Slots whose DAC entry still has to be written.
static mut DIRTY: [u8; 256] = [0; 256];
/// Slot + 1 of each RGB555 colour that has a slot of its own, else 0.
static mut SLOT_OF: [u32; 32768] = [0; 32768];
/// Cached slot for each RGB555 colour, `UNKNOWN` until looked up (cleared when the palette
/// changes). One byte per colour keeps the table small enough for the Pentium's cache.
static mut LUT: [u8; 32768] = [0; 32768];
/// Marks an empty `LUT` entry; therefore slot 255 is never used.
const UNKNOWN: u8 = 255;
const SLOTS: usize = 255;
/// Pixels per RGB555 colour in the frame being analysed, and the colours that occur.
static mut COUNT: [u32; 32768] = [0; 32768];
static mut USED: [u32; 32768] = [0; 32768];
/// Colours chosen for the palette (marked with `MARK_ID` in `MARK`).
static mut MARK: [u32; 32768] = [0; 32768];
static mut MARK_ID: u32 = 0;
const FREE: u32 = 0xFFFF_FFFF;
/// Frames between two palette analyses.
const PALETTE_EVERY: u32 = 8;

/// Pointer for a physical address.
fn phys(p: u32) -> usize {
    unsafe { (p - BASE) as usize }
}

// ------------------------------------------------------------------ log

fn log_byte(b: u32) {
    unsafe {
        if LOG_P != 0 && LOG_N + 1 < LOG_LEN {
            *((phys(LOG_P) + LOG_N as usize) as *mut u8) = b as u8;
            LOG_N += 1;
            *((phys(LOG_P) + LOG_N as usize) as *mut u8) = 0;
        }
    }
}

// ------------------------------------------------------------------ entry points

/// Called by dos/entry.asm in protected mode. Returns the exit code for RTRACK.COM.
#[no_mangle]
pub extern "C" fn rust_main(base: u32, info_phys: u32) -> u32 {
    unsafe {
        BASE = base;
        let bi = &*(phys(info_phys) as *const BootInfo);
        LOG_P = bi.log_phys;
        LOG_LEN = bi.log_len;
        HAS_TSC = rt_has_tsc() != 0;
        log(b"RUSTRACKER for DOS\r\n");
        log(b"Program at ");
        log_hex(base, 8);
        log(b", song at ");
        log_hex(bi.mod_phys, 8);
        log(b" (");
        log_dec(bi.mod_len);
        log(b" bytes), DMA memory at ");
        log_hex(bi.dma_phys, 8);
        log(b"\r\n");
        if bi.env_phys != 0 {
            parse_blaster(phys(bi.env_phys));
        }
        if !parse_options(phys(bi.cmd_phys)) {
            return 0;
        }
        if bi.opt_phys != 0 {
            let o = phys(bi.opt_phys);
            let c = *(o as *const u8) as u32;
            if c == 84 || c == 116 {
                QUIT_MS = parse_num(o + 1, 10) as f64 * 1000.0;
            } else if c == 66 || c == 98 {
                // B<n>: benchmark with n seconds per scene, then quit (for automatic tests)
                BENCH_SECS = parse_num(o + 1, 10) as f64;
                if BENCH_SECS < 1.0 {
                    BENCH_SECS = 15.0;
                }
                BENCH_QUIT = true;
            }
        }
        let mut no_sb = false;
        if !SILENT && !sb_reset() {
            log(b"No Sound Blaster found at port ");
            log_hex(SB.port, 3);
            log(b" (check the BLASTER variable).\r\n");
            no_sb = true;
        }
        let ver = if SILENT || no_sb { 0 } else { sb_version() };
        if !SILENT && !no_sb && ver < 0x200 {
            log(b"A Sound Blaster with DSP 2.0 or newer is required.\r\n");
            no_sb = true;
        }
        if no_sb {
            // today's PCs: Intel HD Audio, else without sound
            VOLUME = VOL_HDA;
            if hda_init(VOLUME, VOL_MAX) {
                MIXER = MIX_HDA;
                log(b"Volume (keys + and -): ");
                if hda_volume(VOLUME, VOL_MAX) {
                    log(b"amplifier of the codec\r\n");
                } else {
                    VOL_GAIN = VOL_GAINS[VOLUME as usize];
                    log(b"in the mixing\r\n");
                }
            } else {
                log(b"Playing without sound.\r\n");
                SILENT = true;
            }
        }
        if SILENT || HDA {
            // mixed as for a Sound Blaster 16 (without sound into a buffer that nobody
            // plays); the timer's interrupt takes the place of the card's
            OUT.sixteen = true;
            SB.irq = 0;
        } else {
            OUT.sixteen = ver >= 0x400;
            if OUT.sixteen {
                sb16_config();
            }
            volume_init(ver);
        }
        // 22.05 kHz unless /H: mixing at 44.1 kHz took over 40 % of a Pentium 133, and the
        // samples of a MOD file rarely go above 16 kHz anyway
        OUT.rate = if HDA {
            hda_buffer().0 // HD Audio codecs start at 44.1 kHz
        } else if OUT.sixteen && HIGH_RATE {
            44100
        } else if OUT.sixteen {
            22050
        } else {
            1_000_000 / (256 - (256 - 1_000_000 / 22050))
        };
        let n = mp_load_ptr(
            phys(bi.mod_phys) as *const u8,
            bi.mod_len as usize,
            OUT.rate as f32,
        );
        if n <= 0 {
            log(b"Could not read the MOD file.\r\n");
            return 3;
        }
        if !setup_dma_buffer(bi.dma_phys, bi.dma_len) {
            log(b"No suitable DMA buffer.\r\n");
            return 4;
        }
        if HDA {
            let (_, buf, half) = hda_buffer();
            OUT.buf = buf;
            OUT.block_bytes = half;
            PIT_DIV = pit_divisor(OUT.rate) / POLLS;
            log(b"HD Audio, timer 0 polls the stream ");
            log_dec(POLLS);
            log(b" times per block, ");
        } else if SILENT {
            PIT_DIV = pit_divisor(OUT.rate);
            log(b"No sound: timer 0 runs the clock (IRQ 0, divisor ");
            log_dec(PIT_DIV);
            log(b"), ");
        } else {
            log(b"Sound Blaster ");
            if OUT.sixteen {
                log(b"16");
            } else {
                log(b"Pro");
            }
            log(b" at ");
            log_hex(SB.port, 3);
            log(b", IRQ ");
            log_dec(SB.irq);
            log(b", DMA ");
            log_dec(if OUT.sixteen { SB.dma16 } else { SB.dma8 });
            log(b", DSP ");
            log_dec(ver >> 8);
            log(b".");
            log_dec(ver & 255);
            log(b", ");
        }
        log_dec(OUT.rate);
        log(b" Hz, buffer at ");
        log_hex(OUT.buf, 8);
        log(b"\r\n");
        vis_event(2);
        vis_set_playing(1);
        clear_lut();
        log(b"Playback started\r\n");
        if BENCH_SECS > 0.0 {
            vis_bench_start(BENCH_SECS);
        }
        if MODEX {
            modex_init();
        }
        if SILENT || HDA {
            timer_start();
        } else {
            sb_start();
        }
        let hda = HDA;
        let ok = main_loop();
        sound_stop();
        if !ok {
            if hda {
                log(b"The HD Audio stream does not move (its position stays in the first half).\r\n");
            } else if SILENT {
                log(b"Timer 0 has not sent a single interrupt.\r\n");
            } else {
                no_interrupt_help();
            }
            return 5;
        }
        log(b"Stopped after ");
        log_dec(peek32(&raw const N_IRQ));
        if hda {
            log(b" blocks (HD Audio).\r\n");
        } else if SILENT {
            log(b" blocks (timer interrupts).\r\n");
        } else {
            log(b" blocks (Sound Blaster interrupts).\r\n");
        }
        log_bench(info_phys);
        log(b"Bye!\r\n");
        0
    }
}

/// Appends the table of the last benchmark (if any) to the messages and tells RTRACK.COM
/// where it is, so that it also writes it to BENCH.TXT.
unsafe fn log_bench(info_phys: u32) {
    let n = vis_bench_len() as usize;
    if n == 0 {
        return;
    }
    log(b"\r\n");
    let start = LOG_N;
    let p = vis_bench_text() as usize;
    let mut i = 0;
    while i < n {
        log_byte(*((p + i) as *const u8) as u32);
        i += 1;
    }
    log_details();
    let bi = &mut *(phys(info_phys) as *mut BootInfo);
    bi.bench_off = start;
    bi.bench_len = LOG_N - start;
    log(b"(also written to BENCH.TXT)\r\n\r\n");
}

/// A hardware interrupt `irq` (0..15); dos/entry.asm saves the FPU state around it. The Sound
/// Blaster's interrupt mixes the next block; every interrupt is acknowledged at the PIC.
#[no_mangle]
pub extern "C" fn rust_irq(irq: u32) -> u32 {
    unsafe {
        let mut hang = false;
        if irq == SB.irq {
            if HDA {
                // the timer polls: has the stream left the half it was playing?
                if hda_block_left(NEXT_BLOCK) {
                    hang = block_done();
                }
            } else {
                if !SILENT {
                    inb(SB.port + if OUT.sixteen { 0x0F } else { 0x0E }); // acknowledge at the DSP
                }
                hang = block_done();
            }
        }
        if irq >= 8 {
            outb(0xA0, 0x20);
        }
        outb(0x20, 0x20);
        if hang {
            sound_stop();
            log(b"The main loop has not finished a frame for 30 seconds.\r\n");
            return 1; // dos/entry.asm returns to DOS and reports where the loop was
        }
        0
    }
}

// ------------------------------------------------------------------ for dos/play.rs

/// Waits about `us` microseconds for dos/hda.rs (a read of port 80h takes about one on PC
/// hardware).
unsafe fn udelay(us: u32) {
    let mut i = 0;
    while i < us {
        inb(0x80);
        i += 1;
    }
}

/// Memory for dos/hda.rs that the controller at `bus:dev.f` reaches by DMA: its physical
/// address, for the processor and for the controller alike (the image lies below 4 GB).
unsafe fn hda_memory(bus: u32, dev: u32, f: u32, bytes: u32) -> (u32, u32) {
    let _ = (bus, dev, f, bytes); // HDA_MEM holds HDA_MEM_BYTES, for any controller
    let p = BASE + (&raw mut HDA_MEM) as u32;
    (p, p)
}

/// Pointer for the HD Audio registers at physical address `hi`:`lo` (dos/hda.rs), or 0
/// above 4 GB, which the program cannot reach without paging.
fn hda_registers(lo: u32, hi: u32) -> usize {
    if hi != 0 {
        0
    } else {
        phys(lo)
    }
}

/// A scan code from the keyboard controller, or -1.
unsafe fn read_key() -> i32 {
    let st = inb(0x64);
    if st & 1 == 0 {
        return -1;
    }
    let code = inb(0x60) as i32;
    if st & 0x20 != 0 {
        return -1; // mouse data
    }
    code
}

/// No mouse in DOS (see dos/play.rs).
fn next_click() -> i32 {
    -1
}

/// The next key pressed (set-1 make code, plus [`KEY_EXT`] after the prefix E0h), or -1.
/// Key releases are skipped.
unsafe fn next_key() -> i32 {
    let mut k = read_key();
    while k == 0xE0 {
        E0 = true;
        k = read_key();
    }
    if k < 0 {
        return -1;
    }
    let ext = E0;
    E0 = false;
    if k & 0x80 != 0 {
        return -1;
    }
    if ext {
        k + KEY_EXT
    } else {
        k
    }
}

/// Puts frame `fb` (frame number `frame`) on the screen: adaptive palette and conversion to
/// palette indices, then the vertical retrace (except in the benchmark, `bench` = 1) and
/// the copy into video memory, or the next page in mode X.
unsafe fn present(fb: usize, frame: u32, bench: u32) -> (f64, f64, bool) {
    // after a palette change, or on the first frame, everything is converted and copied
    let mut all = frame == 0;
    if frame % PALETTE_EVERY == 0 && update_palette(fb) {
        all = true;
    }
    convert_changed(fb, all);
    let c4 = tsc();
    let c5;
    let mut waited = false;
    if !MODEX {
        if bench != 1 {
            wait_retrace(); // the benchmark measures without waiting for the retrace (70 Hz)
            waited = true;
        }
        c5 = tsc();
        write_dac();
        show_changed(all);
    } else {
        c5 = tsc();
        show_page();
    }
    (c4, c5, waited)
}

/// Frames of the current block played: from timer 0 without sound, else from the DMA
/// controller.
unsafe fn block_position() -> u32 {
    if SILENT {
        pit_position()
    } else {
        dma_position() % BLOCK
    }
}

/// The SB Pro mixer has eight levels: there one volume key is two of our steps.
unsafe fn volume_stride() -> u32 {
    if MIXER == MIX_PRO {
        2
    } else {
        1
    }
}

/// Sets volume step `v` on the card's mixer or the codec's amplifier; false without either.
unsafe fn volume_hw(v: u32) -> bool {
    if MIXER == MIX_SB16 {
        let lvl = if v == 0 { 0 } else { 2 * v + 1 };
        mixer_write(0x30, lvl << 3);
        mixer_write(0x31, lvl << 3);
        true
    } else if MIXER == MIX_PRO {
        mixer_write(0x22, (v << 4) | v);
        true
    } else {
        MIXER == MIX_HDA && hda_volume(v, VOL_MAX)
    }
}

/// Start of the title line of the benchmark details.
fn details_title(t: &mut TextBuf) {
    t.s(b"DOS DETAILS");
}

/// What the columns of the benchmark details mean.
fn details_legend() {
    log(b"IN: audio data and FFT, DRAW: Rust renderer, PAL: palette and\r\n");
    log(b"conversion, VGA: copy to video memory (interrupts included in all four),\r\n");
    log(b"SND%: time in the sound interrupt, 70HZ: frames per second when waiting\r\n");
    log(b"for the vertical retrace as in normal play (mode X with /X does not wait).\r\n");
    log(b"CUBE DRAW: the cube's DRAW split into the face textures, the Mandelbrot\r\n");
    log(b"face (computing and copying) and filling the cube on the screen.\r\n");
}

/// SB16: the card's own IRQ and DMA settings (mixer registers 80h and 81h) take precedence
/// over the BLASTER variable, which is often missing or wrong outside Windows. Without a
/// 16-bit DMA channel the card plays like a Sound Blaster Pro (8 bit).
unsafe fn sb16_config() {
    outb(SB.port + 4, 0x80);
    let irq_bits = inb(SB.port + 5) & 15;
    outb(SB.port + 4, 0x81);
    let dma_bits = inb(SB.port + 5);
    let irq = if irq_bits == 1 {
        9
    } else if irq_bits == 2 {
        5
    } else if irq_bits == 4 {
        7
    } else if irq_bits == 8 {
        10
    } else {
        0
    };
    if irq != 0 && irq != SB.irq {
        log(b"The card uses IRQ ");
        log_dec(irq);
        log(b" (BLASTER: ");
        log_dec(SB.irq);
        log(b")\r\n");
        SB.irq = irq;
    }
    let dma8 = if dma_bits & 2 != 0 {
        1
    } else if dma_bits & 1 != 0 {
        0
    } else if dma_bits & 8 != 0 {
        3
    } else {
        SB.dma8
    };
    if dma8 != SB.dma8 {
        log(b"The card uses DMA ");
        log_dec(dma8);
        log(b" (BLASTER: ");
        log_dec(SB.dma8);
        log(b")\r\n");
        SB.dma8 = dma8;
    }
    let dma16 = if dma_bits & 0x20 != 0 {
        5
    } else if dma_bits & 0x40 != 0 {
        6
    } else if dma_bits & 0x80 != 0 {
        7
    } else {
        0
    };
    if dma16 == 0 {
        if dma_bits & 0x0B != 0 {
            log(b"No 16-bit DMA channel set: 8-bit mono like a Sound Blaster Pro\r\n");
            OUT.sixteen = false;
        }
    } else if dma16 != SB.dma16 {
        log(b"The card uses 16-bit DMA ");
        log_dec(dma16);
        log(b" (BLASTER: H");
        log_dec(SB.dma16);
        log(b")\r\n");
        SB.dma16 = dma16;
    }
}

// ------------------------------------------------------------------ volume

/// No mixer (Sound Blaster 2.0): the volume scales the samples.
const MIX_NONE: u32 = 0;
/// Sound Blaster Pro mixer (CT1345) and compatibles: master volume in register 22h, left in
/// the high nibble, right in the low one; the cards use the upper three bits of each.
const MIX_PRO: u32 = 1;
/// Sound Blaster 16 mixer (CT1745): master volume left and right in registers 30h and 31h,
/// 5 bits each (bits 7-3, 2 dB steps from -62 dB to 0 dB).
const MIX_SB16: u32 = 2;
/// HD Audio (dos/hda.rs): the output amplifier on the codec's path.
const MIX_HDA: u32 = 3;
/// Timer interrupts per block with HD Audio (each looks at the stream position).
const POLLS: u32 = 4;

unsafe fn mixer_read(reg: u32) -> u32 {
    outb(SB.port + 4, reg);
    inb(SB.port + 5)
}

unsafe fn mixer_write(reg: u32, v: u32) {
    outb(SB.port + 4, reg);
    outb(SB.port + 5, v);
}

/// True if mixer register `reg` keeps a changed value in the bits `mask` (a real mixer
/// chip); the register gets its old value back.
unsafe fn mixer_answers(reg: u32, mask: u32) -> bool {
    let old = mixer_read(reg);
    let test = (old ^ mask) & 0xFF;
    mixer_write(reg, test);
    let ok = mixer_read(reg) & mask == test & mask;
    mixer_write(reg, old);
    ok
}

/// Finds out how the volume can be set on the card with DSP version `ver`, remembers the
/// mixer's master volume (restored by [`volume_restore`]) and starts from it.
unsafe fn volume_init(ver: u32) {
    if ver >= 0x400 && mixer_answers(0x30, 0xF8) {
        MIXER = MIX_SB16;
        MIXER_SAVED = [mixer_read(0x30), mixer_read(0x31)];
        let lvl = (MIXER_SAVED[0] >> 3) & 31; // 31 = 0 dB, 2 dB per level
        VOLUME = (lvl + 1) >> 1;
    } else if ver >= 0x300 && mixer_answers(0x22, 0xEE) {
        MIXER = MIX_PRO;
        let m = mixer_read(0x22);
        MIXER_SAVED = [m, 0];
        VOLUME = (m >> 4) & 15;
    } else {
        MIXER = MIX_NONE;
        VOLUME = VOL_MAX;
    }
    if VOLUME > VOL_MAX {
        VOLUME = VOL_MAX;
    }
    log(b"Volume (keys + and -): ");
    if MIXER == MIX_SB16 {
        log(b"master volume of the SB16 mixer\r\n");
    } else if MIXER == MIX_PRO {
        log(b"master volume of the SB Pro mixer\r\n");
    } else {
        log(b"in the mixing (no mixer)\r\n");
    }
}

/// Gives the mixer back the master volume it had before the program started.
unsafe fn volume_restore() {
    if MIXER == MIX_SB16 {
        mixer_write(0x30, MIXER_SAVED[0]);
        mixer_write(0x31, MIXER_SAVED[1]);
    } else if MIXER == MIX_PRO {
        mixer_write(0x22, MIXER_SAVED[0]);
    }
}

/// Explains a missing interrupt: whether the DMA transfer ran at all, and what to check.
unsafe fn no_interrupt_help() {
    log(b"The Sound Blaster has not sent a single interrupt (IRQ ");
    log_dec(SB.irq);
    log(b", DMA ");
    log_dec(if OUT.sixteen { SB.dma16 } else { SB.dma8 });
    log(b").\r\nPlease compare the BLASTER variable with the settings of the card, e.g.\r\n");
    log(b"SET BLASTER=A220 I5 D1 H5 T6. Under plain DOS, plug-and-play cards must first be\r\n");
    log(b"set up by their driver (Creative: CTCM or DIAGNOSE /S in AUTOEXEC.BAT).\r\n");
}

/// Views without a command-line option: all but Mandelbrot zoom (1), cube (3) and voxel
/// landscape (4), which are slow on a Pentium 133 and in DOSBox.
const DEFAULT_VIEWS: u32 = 0x65; // 0b110_0101

/// Reads the options of the command line `p` (length byte, then the text): /M adds the
/// Mandelbrot zoom, /W the cube, /V the voxel landscape, /? only prints the help. Words without / or -
/// are the song (RTRACK.COM loads it). Returns false when the program should not start.
unsafe fn parse_options(p: usize) -> bool {
    let len = *(p as *const u8) as usize;
    let mut views = DEFAULT_VIEWS;
    let mut i = 1;
    while i <= len {
        let c = *((p + i) as *const u8) as u32;
        let word_start = i == 1 || *((p + i - 1) as *const u8) as u32 <= 32;
        if word_start && (c == 47 || c == 45) && i < len {
            let o = *((p + i + 1) as *const u8) as u32 & 0xDF; // upper case
            if o == 77 {
                views = views | (1 << 1); // M
            } else if o == 86 {
                views = views | (1 << 4); // V
            } else if o == 87 {
                views = views | (1 << 3); // W
            } else if o == 66 {
                BENCH_SECS = 15.0; // B
            } else if o == 72 {
                HIGH_RATE = true; // H
            } else if o == 88 {
                MODEX = true; // X
            } else if o == 78 {
                SILENT = true; // N
            } else {
                log(b"RTRACK [options] [FILE.MOD]\r\n");
                log(b"  /M  add the Mandelbrot zoom (slow)\r\n");
                log(b"  /W  add the cube (slow)\r\n");
                log(b"  /V  add the voxel landscape (very slow)\r\n");
                log(b"  /B  benchmark: every view for 15 s, then a table (also in BENCH.TXT)\r\n");
                log(b"  /H  sound at 44.1 kHz instead of 22 kHz (Sound Blaster 16, costs speed)\r\n");
                log(b"  /X  VGA mode X with three pages instead of mode 13h (no waiting)\r\n");
                log(b"  /N  no sound (the timer runs the clock); without a Sound Blaster or\r\n");
                log(b"      HD Audio (Intel, today's PCs) the program does that by itself\r\n");
                log(b"  /?  this help\r\n");
                return false;
            }
        }
        i += 1;
    }
    vis_set_views(views);
    true
}

/// BLASTER=A220 I5 D1 H5 T6: port, interrupt, 8-bit and 16-bit DMA channels.
unsafe fn parse_blaster(p: usize) {
    let mut i = 0;
    while i < 64 {
        let c = *((p + i) as *const u8) as u32;
        if c == 0 {
            return;
        }
        let up = if c >= 97 { c - 32 } else { c };
        if up == 65 {
            SB.port = parse_num(p + i + 1, 16);
        } else if up == 73 {
            SB.irq = parse_num(p + i + 1, 10);
            if SB.irq == 2 {
                SB.irq = 9; // IRQ 2 of the XT bus arrives as IRQ 9 on an AT
            }
        } else if up == 68 {
            SB.dma8 = parse_num(p + i + 1, 10);
        } else if up == 72 {
            SB.dma16 = parse_num(p + i + 1, 10);
        }
        i += 1;
    }
}

unsafe fn parse_num(p: usize, radix: u32) -> u32 {
    let mut v = 0;
    let mut i = 0;
    while i < 8 {
        let c = *((p + i) as *const u8) as u32;
        let d = if c >= 48 && c <= 57 {
            c - 48
        } else if radix == 16 && c >= 65 && c <= 70 {
            c - 55
        } else if radix == 16 && c >= 97 && c <= 102 {
            c - 87
        } else {
            return v;
        };
        v = v * radix + d;
        i += 1;
    }
    v
}

unsafe fn delay() {
    let mut i = 0;
    while i < 8 {
        inb(0x80);
        i += 1;
    }
}

unsafe fn dsp_write(v: u32) {
    let mut n = 0;
    while inb(SB.port + 0x0C) & 0x80 != 0 && n < 100_000 {
        n += 1;
    }
    outb(SB.port + 0x0C, v);
}

unsafe fn dsp_read() -> u32 {
    let mut n = 0;
    while inb(SB.port + 0x0E) & 0x80 == 0 && n < 100_000 {
        n += 1;
    }
    inb(SB.port + 0x0A)
}

/// Resets the DSP; true if it answers with 0xAA.
unsafe fn sb_reset() -> bool {
    outb(SB.port + 6, 1);
    delay();
    outb(SB.port + 6, 0);
    let mut n = 0;
    while n < 1000 {
        if inb(SB.port + 0x0E) & 0x80 != 0 && inb(SB.port + 0x0A) == 0xAA {
            return true;
        }
        delay();
        n += 1;
    }
    false
}

/// DSP version, major in the high byte.
unsafe fn sb_version() -> u32 {
    dsp_write(0xE1);
    let major = dsp_read();
    let minor = dsp_read();
    (major << 8) | minor
}

/// Places the DMA buffer (two halves) in the conventional memory block so that it does not
/// cross a 64 KB page (128 KB and word aligned for 16-bit DMA).
unsafe fn setup_dma_buffer(p: u32, len: u32) -> bool {
    OUT.block_bytes = if OUT.sixteen { BLOCK * 4 } else { BLOCK };
    let need = 2 * OUT.block_bytes;
    let mut b = (p + 15) & 0xFFFF_FFF0;
    while b + need <= p + len {
        let page = if OUT.sixteen { 0x1_FFFF } else { 0xFFFF };
        if (b | page) == ((b + need - 1) | page) {
            OUT.buf = b;
            return true;
        }
        b += 16;
    }
    false
}

/// Fills both halves, programs DMA and DSP, unmasks the interrupt and starts playback.
unsafe fn sb_start() {
    fill_block(0, 0);
    fill_block(1, 1);
    NEXT_BLOCK = 0;
    let bytes = 2 * OUT.block_bytes;
    if OUT.sixteen {
        let c = SB.dma16 - 4;
        outb(0xD4, 4 | c);
        outb(0xD8, 0);
        outb(0xD6, 0x58 | c);
        let addr_port = 0xC0 + c * 4;
        let words = OUT.buf >> 1;
        outb(addr_port, words & 0xFF);
        outb(addr_port, (words >> 8) & 0xFF);
        outb(addr_port + 2, (bytes / 2 - 1) & 0xFF);
        outb(addr_port + 2, ((bytes / 2 - 1) >> 8) & 0xFF);
        outb(dma16_page(SB.dma16), (OUT.buf >> 16) & 0xFE);
        outb(0xD4, c);
    } else {
        let c = SB.dma8;
        outb(0x0A, 4 | c);
        outb(0x0C, 0);
        outb(0x0B, 0x58 | c);
        outb(c * 2, OUT.buf & 0xFF);
        outb(c * 2, (OUT.buf >> 8) & 0xFF);
        outb(c * 2 + 1, (bytes - 1) & 0xFF);
        outb(c * 2 + 1, ((bytes - 1) >> 8) & 0xFF);
        outb(dma8_page(c), (OUT.buf >> 16) & 0xFF);
        outb(0x0A, c);
    }
    unmask_irq(SB.irq);
    irq_enable();
    dsp_write(0xD1); // speaker on
    if OUT.sixteen {
        dsp_write(0x41);
        dsp_write(OUT.rate >> 8);
        dsp_write(OUT.rate & 0xFF);
        let len = BLOCK * 2 - 1; // samples per block (stereo)
        dsp_write(0xB6);
        dsp_write(0x30);
        dsp_write(len & 0xFF);
        dsp_write(len >> 8);
    } else {
        dsp_write(0x40);
        dsp_write(256 - 1_000_000 / 22050);
        let len = BLOCK - 1;
        dsp_write(0x48);
        dsp_write(len & 0xFF);
        dsp_write(len >> 8);
        dsp_write(0x1C);
    }
}

/// Stops playback, masks the interrupt and resets the DSP.
unsafe fn sb_stop() {
    if OUT.sixteen {
        dsp_write(0xD5);
        dsp_write(0xD9);
    } else {
        dsp_write(0xD0);
        dsp_write(0xDA);
    }
    dsp_write(0xD3); // speaker off
    irq_disable();
    mask_irq(SB.irq);
    if OUT.sixteen {
        outb(0xD4, 4 | (SB.dma16 - 4));
    } else {
        outb(0x0A, 4 | SB.dma8);
    }
    sb_reset();
}

/// Stops the sound: the Sound Blaster with its mixer setting, or timer 0 without sound.
unsafe fn sound_stop() {
    if HDA {
        timer_stop();
        hda_stop();
    } else if SILENT {
        timer_stop();
    } else {
        sb_stop();
        volume_restore();
    }
}

// ------------------------------------------------------------------ without sound

/// Input clock of timer 0 (the 8253/8254 of the PC), in Hz.
const PIT_HZ: f64 = 1_193_182.0;

/// Divisor of timer 0 for one block at `rate` frames per second (55411 at 22.05 kHz: an
/// interrupt every 46.4 ms, like the Sound Blaster's after each half of the buffer).
fn pit_divisor(rate: u32) -> u32 {
    let d = (PIT_HZ * BLOCK as f64 / rate as f64 + 0.5) as u32;
    if d > 65535 {
        65535
    } else {
        d
    }
}

/// Frames of the current block that have passed when timer 0, counting down from `div` to
/// 1 (mode 2), reads `count`.
fn pit_frames(count: u32, div: u32) -> u32 {
    let c = if count == 0 || count > div {
        div
    } else {
        count
    };
    (div - c) * BLOCK / div
}

/// Position in the current block from timer 0, like [`dma_position`] with sound.
unsafe fn pit_position() -> u32 {
    outb(0x43, 0x00); // latch the count of timer 0
    let lo = inb(0x40);
    let hi = inb(0x40);
    pit_frames((hi << 8) | lo, PIT_DIV)
}

/// Starts playback without sound: two blocks ahead as with the Sound Blaster, then timer 0
/// interrupts once per block (IRQ 0, otherwise masked during playback) and
/// [`rust_irq`] mixes the next one into the buffer that nobody plays. The renderer gets the
/// same data at the same pace as with sound.
unsafe fn timer_start() {
    fill_block(0, 0);
    fill_block(1, 1);
    NEXT_BLOCK = 0;
    if HDA && !hda_start() {
        // the stream does not move: the pictures go on without sound, clocked by the timer
        log(b"Playing without sound.\r\n");
        SILENT = true;
        MIXER = MIX_NONE;
        PIT_DIV = pit_divisor(OUT.rate);
    }
    outb(0x43, 0x34); // timer 0, low then high byte, mode 2 (rate generator)
    outb(0x40, PIT_DIV & 0xFF);
    outb(0x40, PIT_DIV >> 8);
    unmask_irq(0);
    irq_enable();
}

/// Masks the timer's interrupt again and sets timer 0 back to the BIOS rate (18.2 Hz).
/// RTRACK.COM does that once more on every exit, in case the program stops on an error.
unsafe fn timer_stop() {
    irq_disable();
    mask_irq(0);
    outb(0x43, 0x36);
    outb(0x40, 0);
    outb(0x40, 0);
}

fn dma8_page(c: u32) -> u32 {
    if c == 0 {
        0x87
    } else if c == 1 {
        0x83
    } else if c == 2 {
        0x81
    } else {
        0x82
    }
}

fn dma16_page(c: u32) -> u32 {
    if c == 5 {
        0x8B
    } else if c == 6 {
        0x89
    } else {
        0x8A
    }
}

/// Position of the DMA transfer within the whole buffer, in frames.
unsafe fn dma_position() -> u32 {
    let total_frames = 2 * BLOCK;
    if OUT.sixteen {
        let port = 0xC2 + (SB.dma16 - 4) * 4;
        outb(0xD8, 0);
        let lo = inb(port);
        let hi = inb(port);
        let left = ((hi << 8) | lo) + 1; // words still to transfer
        let done = (2 * OUT.block_bytes) / 2 - (left & 0xFFFF);
        (done / 2) % total_frames
    } else {
        let port = SB.dma8 * 2 + 1;
        outb(0x0C, 0);
        let lo = inb(port);
        let hi = inb(port);
        let left = ((hi << 8) | lo) + 1;
        let done = 2 * OUT.block_bytes - (left & 0xFFFF);
        done % total_frames
    }
}

unsafe fn unmask_irq(irq: u32) {
    if irq < 8 {
        outb(0x21, inb(0x21) & (0xFF ^ (1 << irq)));
    } else {
        outb(0xA1, inb(0xA1) & (0xFF ^ (1 << (irq - 8))));
        outb(0x21, inb(0x21) & (0xFF ^ 4));
    }
}

unsafe fn mask_irq(irq: u32) {
    if irq < 8 {
        outb(0x21, inb(0x21) | (1 << irq));
    } else {
        outb(0xA1, inb(0xA1) | (1 << (irq - 8)));
    }
}

// ------------------------------------------------------------------ picture
//
// VGA mode 13h shows 256 colours at a time, each chosen from 262 144 (6 bits per channel).
// Instead of a fixed palette with dithering, the palette follows the picture: every few
// frames the colours of the frame are counted (in RGB555, 32 768 possible colours) and the
// 255 most frequent ones get a slot (slot 255 marks empty cache entries). Colours that keep their place keep their slot, so only
// new colours change DAC entries (written during the vertical retrace). Pixels whose colour
// has no slot get the nearest slot colour; that search is cached per colour.

/// RGB555 key of an RGBA pixel.
#[inline(always)]
fn key15(c: u32) -> usize {
    (((c & 0xF8) << 7) | ((c >> 6) & 0x3E0) | ((c >> 19) & 0x1F)) as usize
}

/// Counts the colours of frame `fb` and gives the most frequent 256 a palette slot.
unsafe fn update_palette(fb: usize) -> bool {
    // histogram, and the list of colours that occur
    let mut n = 0usize;
    let mut i = 0;
    while i < 64000 {
        let k = key15(*((fb + i * 4) as *const u32));
        let cnt = COUNT[k];
        if cnt == 0 {
            USED[n] = k as u32;
            n += 1;
        }
        COUNT[k] = cnt + 1;
        i += 1;
    }
    // the 255 most frequent colours: whole classes of log2(count) from the top
    let mut classes = [0u32; 17];
    i = 0;
    while i < n {
        classes[log2_class(COUNT[USED[i] as usize])] += 1;
        i += 1;
    }
    let mut cut = 16usize; // colours of class > cut all fit
    let mut taken = 0u32;
    while cut > 0 && taken + classes[cut] <= SLOTS as u32 {
        taken += classes[cut];
        cut -= 1;
    }
    let mut room = SLOTS as u32 - taken; // places left for colours of class == cut
    MARK_ID = if MARK_ID == 0xFFFF_FFFF {
        1
    } else {
        MARK_ID + 1
    };
    if MARK_ID == 1 {
        let mut j = 0;
        while j < 32768 {
            MARK[j] = 0;
            j += 1;
        }
    }
    i = 0;
    while i < n {
        let k = USED[i] as usize;
        let cl = log2_class(COUNT[k]);
        if cl > cut || (cl == cut && room > 0) {
            if cl == cut {
                room -= 1;
            }
            MARK[k] = MARK_ID;
        }
        i += 1;
    }
    // free the slots of colours that dropped out, then give new colours a free slot
    let mut s = 0;
    while s < 256 {
        let c = PAL15[s];
        if c != FREE && MARK[c as usize] != MARK_ID {
            SLOT_OF[c as usize] = 0;
            PAL15[s] = FREE;
        }
        s += 1;
    }
    let mut changed = false;
    let mut free = 0;
    i = 0;
    while i < n {
        let k = USED[i] as usize;
        if MARK[k] == MARK_ID && SLOT_OF[k] == 0 {
            while free < SLOTS && PAL15[free] != FREE {
                free += 1;
            }
            if free < SLOTS {
                PAL15[free] = k as u32;
                SLOT_OF[k] = free as u32 + 1;
                DIRTY[free] = 1;
                changed = true;
            }
        }
        COUNT[k] = 0;
        i += 1;
    }
    if changed {
        clear_lut();
    }
    changed
}

/// Empties the colour cache (all entries `UNKNOWN`).
unsafe fn clear_lut() {
    let p = (&raw mut LUT) as usize;
    let mut j = 0;
    while j < 32768 / 4 {
        *((p + j * 4) as *mut u32) = 0xFFFF_FFFF;
        j += 1;
    }
}

/// 0 for a count of 1, 1 for 2..3, 2 for 4..7, ... (at most 15 for 64 000 pixels).
fn log2_class(c: u32) -> usize {
    let mut v = c;
    let mut k = 0;
    while v > 1 {
        v = v >> 1;
        k += 1;
    }
    k
}

/// Palette slot for RGB555 colour `k`: its own slot, else the nearest slot colour (cached).
#[inline(always)]
unsafe fn slot_for(k: usize) -> u8 {
    let cached = LUT[k];
    if cached != UNKNOWN {
        return cached;
    }
    let own = SLOT_OF[k];
    let slot = if own != 0 {
        (own - 1) as u8
    } else {
        nearest_slot(k)
    };
    LUT[k] = slot;
    slot
}

/// The slot whose colour is closest to RGB555 colour `k` (0 if the palette is empty).
unsafe fn nearest_slot(k: usize) -> u8 {
    let (r, g, b) = ((k >> 10) as i32, ((k >> 5) & 31) as i32, (k & 31) as i32);
    let mut best = 0;
    let mut best_d = 0x7FFF_FFFF;
    let mut s = 0;
    while s < SLOTS {
        let c = PAL15[s];
        if c != FREE {
            let dr = (c >> 10) as i32 - r;
            let dg = ((c >> 5) & 31) as i32 - g;
            let db = (c & 31) as i32 - b;
            // weighted like the eye: green counts most, blue least
            let d = 3 * dr * dr + 4 * dg * dg + 2 * db * db;
            if d < best_d {
                best_d = d;
                best = s;
            }
        }
        s += 1;
    }
    best as u8
}

/// RGBA framebuffer of the renderer -> palette indices. Neighbouring pixels often have the
/// same colour (panel, backgrounds, doubled demo pixels): then the index is simply repeated.
unsafe fn convert_frame(fb: usize) {
    convert_all(fb, (&raw mut BACK) as usize);
}

/// Converts the whole frame into palette indices at `back` (layout as in `convert_row`).
unsafe fn convert_all(fb: usize, back: usize) {
    let mut y = 0;
    while y < 200 {
        convert_row(fb, back, y, 0, 320);
        y += 1;
    }
}

/// Converts pixels `x0 .. x0 + w` of row `y` into palette indices at `back`, one byte per
/// pixel in screen order. (Sorting them by mode X plane right here doubled the time on the
/// Pentium 133: four write streams 16 KB apart, and its cache does not take in written data.)
unsafe fn convert_row(fb: usize, back: usize, y: usize, x0: usize, w: usize) {
    let row = fb + y * 320 * 4;
    let out = back + y * 320;
    let mut last = *((row + x0 * 4) as *const u32) ^ 1; // differs from the first pixel
    let mut idx = 0u8;
    let mut x = x0;
    while x < x0 + w {
        let c = *((row + x * 4) as *const u32);
        if c != last {
            last = c;
            idx = slot_for(key15(c));
        }
        *((out + x) as *mut u8) = idx;
        x += 1;
    }
}

/// Converts only the areas the renderer changed in this frame (bar and panel often stay as
/// they were), unless `all`: after a palette change every pixel may need another index.
unsafe fn convert_changed(fb: usize, all: bool) {
    if all {
        convert_frame(fb);
        return;
    }
    let back = (&raw mut BACK) as usize;
    let mut r = 0;
    while r < vis_dirty_count() {
        let x = vis_dirty_rect(r, 0) as usize;
        let y = vis_dirty_rect(r, 1) as usize;
        let w = vis_dirty_rect(r, 2) as usize;
        let h = vis_dirty_rect(r, 3) as usize;
        let mut row = y;
        while row < y + h {
            convert_row(fb, back, row, x, w);
            row += 1;
        }
        r += 1;
    }
}

/// 6-bit DAC value of a 5-bit channel.
fn dac6(v: u32) -> u32 {
    (v << 1) | (v >> 4)
}

/// Writes the changed palette slots to the VGA DAC.
unsafe fn write_dac() {
    let mut s = 0;
    while s < 256 {
        if DIRTY[s] != 0 {
            let c = PAL15[s];
            outb(0x3C8, s as u32);
            outb(0x3C9, dac6(c >> 10));
            outb(0x3C9, dac6((c >> 5) & 31));
            outb(0x3C9, dac6(c & 31));
            DIRTY[s] = 0;
        }
        s += 1;
    }
}

/// Switches the VGA from mode 13h to the unchained 256-colour mode ("mode X" with 200 lines):
/// the 256 KB of video memory become four planes of 64 KB, enough for four pictures of
/// 320 × 200. Then the program draws into a page that is not on screen and only changes the
/// start address, instead of copying into the visible picture during the retrace.
unsafe fn modex_init() {
    outb(0x3C4, 4); // sequencer: memory mode
    outb(0x3C5, 0x06); // chain 4 off, odd/even off
    outb(0x3D4, 0x14); // CRTC: underline location
    outb(0x3D5, 0x00); // doubleword mode off
    outb(0x3D4, 0x17); // CRTC: mode control
    outb(0x3D5, 0xE3); // byte mode
    outb(0x3C4, 2); // sequencer: map mask
    outb(0x3C5, 0x0F); // all four planes
    let vram = phys(0xA0000);
    let mut i = 0;
    while i < 16384 {
        *((vram + i * 4) as *mut u32) = 0;
        i += 1;
    }
    outb(0x3D4, 0x0D); // start address, low byte: 0 for every page
    outb(0x3D5, 0);
    outb(0x3D4, 0x0C);
    outb(0x3D5, 0);
    PAGE = 1;
}

/// Mode X: copies the picture into the next of three pages and puts it on screen. Plane p
/// holds the pixels with x mod 4 = p; four of them, 4 pixels apart in `BACK`, make one 32-bit
/// write.
///
/// The pages start at 0, 16 KB and 32 KB of each plane, so only the high byte of the
/// start address changes (a half-written address cannot be latched). The VGA takes the new
/// address at the next retrace; the page drawn now was put on screen three frames ago, and
/// it is free as soon as a retrace has passed since the frame before last, which on a
/// Pentium 133 is always the case. Changed palette entries are written in the retrace that
/// shows the new page, so the old page never appears with the new colours.
unsafe fn show_page() {
    if audio_ms() - T_FLIP2 < 15.0 {
        wait_retrace(); // faster than the screen: wait until the old page is gone
    }
    let vram = phys(0xA0000) + PAGE as usize * 16384;
    let back = (&raw const BACK) as usize;
    let mut p = 0;
    while p < 4 {
        outb(0x3C4, 2);
        outb(0x3C5, 1 << (p as u32));
        gather_plane(back, p, vram);
        p += 1;
    }
    outb(0x3D4, 0x0C);
    outb(0x3D5, PAGE * 64); // 16384 / 256
    T_FLIP2 = T_FLIP1;
    T_FLIP1 = audio_ms();
    PAGE = if PAGE == 2 { 0 } else { PAGE + 1 };
    let mut dirty = false;
    let mut s = 0;
    while s < 256 {
        if DIRTY[s] != 0 {
            dirty = true;
        }
        s += 1;
    }
    if dirty {
        wait_retrace();
        write_dac();
    }
}

/// Writes plane `p` of the picture `back` (one byte per pixel in screen order) to `dst`:
/// 16 000 bytes, pixel (x, y) with x mod 4 = p at 80 · y + x / 4, in 32-bit writes.
unsafe fn gather_plane(back: usize, p: usize, dst: usize) {
    let mut src = back + p;
    let mut i = 0;
    while i < 4000 {
        let b0 = *(src as *const u8) as u32;
        let b1 = *((src + 4) as *const u8) as u32;
        let b2 = *((src + 8) as *const u8) as u32;
        let b3 = *((src + 12) as *const u8) as u32;
        *((dst + i * 4) as *mut u32) = b0 | (b1 << 8) | (b2 << 16) | (b3 << 24);
        src += 16;
        i += 1;
    }
}

unsafe fn wait_retrace() {
    let mut n = 0;
    while inb(0x3DA) & 8 != 0 && n < 1_000_000 {
        n += 1;
    }
    n = 0;
    while inb(0x3DA) & 8 == 0 && n < 1_000_000 {
        n += 1;
    }
}

unsafe fn show_frame() {
    copy_span(0, 64000);
}

/// Copies bytes `i0 .. i0 + n` of the picture into video memory, in whole 32-bit words.
unsafe fn copy_span(i0: usize, n: usize) {
    let vram = phys(0xA0000);
    let back = (&raw const BACK) as usize;
    let mut i = i0 / 4;
    let end = (i0 + n + 3) / 4;
    while i < end {
        *((vram + i * 4) as *mut u32) = *((back + i * 4) as *const u32);
        i += 1;
    }
}

/// Copies only the areas changed in this frame into video memory, unless `all`.
unsafe fn show_changed(all: bool) {
    if all {
        show_frame();
        return;
    }
    let mut r = 0;
    while r < vis_dirty_count() {
        let x = vis_dirty_rect(r, 0) as usize;
        let y = vis_dirty_rect(r, 1) as usize;
        let w = vis_dirty_rect(r, 2) as usize;
        let h = vis_dirty_rect(r, 3) as usize;
        if x == 0 && w == 320 {
            copy_span(y * 320, h * 320); // whole rows in one go
        } else {
            let mut row = y;
            while row < y + h {
                copy_span(row * 320 + x, w);
                row += 1;
            }
        }
        r += 1;
    }
}

// ------------------------------------------------------------------ self-test (Linux)

/// Plays `secs` seconds of a song without hardware (16-bit stereo 44.1 kHz into a buffer),
/// drawing 70 frames per second, and writes the last frame as palette indices (64000
/// bytes) followed by the palette (768 bytes, 0..255) to `out`. `view` 0..6 shows that view
/// throughout, 7 steps through all of them, 8 shows the spectrum in 3D, 9 runs the
/// benchmark with one second per scene (the last frame shows its table); plus 16 · n to
/// draw only n frames per second, as on a slow PC. Used by dos/selftest.asm.
#[no_mangle]
pub extern "C" fn rust_selftest(m: *const u8, len: u32, secs: u32, view: u32, out: *mut u8) -> u32 {
    // view (0..6, 7 = all in turn, 8 = spectrum 3D, 9 = benchmark with 1 s per scene)
    // + 16 * fps: draw `fps` frames per second (default 70), like a slow PC;
    // + 4096: 8-bit mono at 22 kHz like a Sound Blaster Pro (otherwise a Sound Blaster 16 at
    //   22.05 kHz); + 8192: only the views without command-line options; + 16384: 44.1 kHz (/H);
    // view 10: compare the fixed-point mixer with the float mixer (exit code 253 if they
    //   differ by more than 1 %)
    // + 32768: check every frame that converting only the changed areas gives the same
    //   picture as converting all of it (exit code 254 if not)
    let check = view >= 32768;
    let view = view % 32768;
    let high = view >= 16384;
    let view = view % 16384;
    let defaults = view >= 8192;
    let view = view % 8192;
    let pro = view >= 4096;
    let view = view % 4096;
    let fps = if view >= 16 { view / 16 } else { 70 };
    let view = view % 16;
    unsafe {
        if check {
            check_rounding();
            check_volume();
            check_silent();
        }
        BASE = 0;
        HAS_TSC = rt_has_tsc() != 0;
        LOG_P = (&raw const SELFTEST_LOG) as u32;
        LOG_LEN = 4096;
        LOG_N = 0;
        OUT.sixteen = !pro;
        OUT.rate = if pro {
            1_000_000 / (1_000_000 / 22050)
        } else if high {
            44100
        } else {
            22050
        };
        static mut FAKE_DMA: [u8; 16384] = [0; 16384];
        if !setup_dma_buffer((&raw const FAKE_DMA) as u32, 16384) {
            return 1;
        }
        if mp_load_ptr(m, len as usize, OUT.rate as f32) <= 0 {
            return 2;
        }
        if view == 10 {
            return mixer_check(m, len, secs);
        }
        vis_event(2);
        vis_set_playing(1);
        if defaults {
            vis_set_views(DEFAULT_VIEWS);
        }
        clear_lut();
        let mut views = 0;
        let target = if view == 8 { 2 } else { view }; // 8: the spectrum in 3D
        let mut presses = 0;
        while target < 7 && vis_current_view() != target && presses < 8 {
            vis_key(118);
            presses += 1;
        }
        if view == 8 {
            vis_key(51);
        }
        if view == 9 {
            vis_bench_start(1.0); // 9: benchmark with one second per scene
        }
        let frames = secs * fps;
        let mut f = 0;
        while f < frames {
            let now = f as f64 * 1000.0 / fps as f64;
            // the "interrupt": a block whenever its half has been played
            while (N_IRQ as f64) * BLOCK as f64 * 1000.0 / OUT.rate as f64 <= now {
                rust_sb_irq_selftest();
            }
            let c1 = tsc();
            if PEND_READY != 0 {
                commit_pending();
            }
            let c2 = tsc();
            if view == 7 && f % (fps * 4) == fps * 4 - 1 && views < 6 {
                vis_key(118);
                views += 1;
            }
            let fb = vis_frame(now, SW, SH, 0.5) as usize;
            let c3 = tsc();
            if f == 0 {
                vis_set_fine(0);
            }
            let mut all = f == 0;
            if f % PALETTE_EVERY == 0 && update_palette(fb) {
                all = true;
            }
            convert_changed(fb, all);
            if check {
                // the partial conversion must give the same picture as a complete one
                convert_all(fb, (&raw mut CHECK) as usize);
                let mut i = 0;
                while i < 64000 {
                    if CHECK[i] != BACK[i] {
                        MISMATCH += 1;
                    }
                    i += 1;
                }
                // and the mode X planes must hold every pixel where the VGA expects it
                let planes = (&raw mut CHECK) as usize;
                let mut p = 0;
                while p < 4 {
                    gather_plane((&raw const BACK) as usize, p, planes + p * 16000);
                    p += 1;
                }
                i = 0;
                while i < 64000 {
                    if CHECK[(i & 3) * 16000 + (i >> 2)] != BACK[i] {
                        MISMATCH += 1;
                    }
                    i += 1;
                }
            }
            let c4 = tsc();
            // simulated time: the clock rate in the details is meaningless here
            bench_detail(
                c2 - c1,
                c3 - c2,
                c4 - c3,
                0.0,
                c4 - c1,
                0.0,
                1000.0 / fps as f64,
                now,
            );
            f += 1;
        }
        if view == 9 && vis_bench_len() > 0 {
            let p = vis_bench_text() as usize;
            let mut i = 0;
            while i < vis_bench_len() as usize {
                log_byte(*((p + i) as *const u8) as u32);
                i += 1;
            }
            log_details();
        }
        let mut i = 0;
        while i < 64000 {
            *((out as usize + i) as *mut u8) = BACK[i];
            i += 1;
        }
        i = 0;
        while i < 256 {
            let c = if PAL15[i] == FREE { 0 } else { PAL15[i] };
            let o = out as usize + 64000 + i * 3;
            *(o as *mut u8) = (dac6(c >> 10) << 2) as u8;
            *((o + 1) as *mut u8) = (dac6((c >> 5) & 31) << 2) as u8;
            *((o + 2) as *mut u8) = (dac6(c & 31) << 2) as u8;
            i += 1;
        }
        if check && MISMATCH > 0 {
            return 254;
        }
        N_IRQ
    }
}

static mut SELFTEST_LOG: [u8; 4096] = [0; 4096];
static mut REF_PLAYER: crate::replayer::Player = crate::replayer::Player::empty();
static mut REF_MIX: [f32; 2048] = [0.0; 2048];
static mut REF_CHAN: [f32; 32 * 1024] = [0.0; 32 * 1024];

/// Self-test view 10: plays `secs` seconds with the fixed-point mixer and with the float
/// mixer of the browser editions side by side and logs how far they differ. Returns 253 if
/// the difference is more than 1 % of the signal (signal-to-difference ratio under 40 dB).
unsafe fn mixer_check(m: *const u8, len: u32, secs: u32) -> u32 {
    let rp = &mut *(&raw mut REF_PLAYER);
    rp.load(m, len as usize, OUT.rate as f32);
    let blocks = secs * OUT.rate / BLOCK;
    let (mut sig, mut diff, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    let mut b = 0;
    while b < blocks {
        let mi = mp_render_int(BLOCK as usize) as usize;
        rp.render(
            (&raw mut REF_MIX) as *mut f32,
            (&raw mut REF_CHAN) as *mut f32,
            BLOCK as usize,
        );
        let mut i = 0;
        while i < 2 * BLOCK as usize {
            let f = REF_MIX[i] as f64 * 32768.0;
            let d = *((mi + i * 4) as *const i32) as f64 - f;
            sig += f * f;
            diff += d * d;
            let a = if d < 0.0 { 0.0 - d } else { d };
            if a > worst {
                worst = a;
            }
            i += 1;
        }
        b += 1;
    }
    let snr = if diff > 0.0 {
        10.0 * crate::math::log10(sig / diff)
    } else {
        200.0
    };
    log(b"Mixer check: fixed point vs float over ");
    log_dec(secs);
    log(b" s: largest difference ");
    log_dec(worst as u32);
    log(b" of 32768, signal to difference ");
    log_dec(snr as u32);
    log(b" dB\r\n");
    if snr < 40.0 {
        253
    } else {
        0
    }
}
static mut CHECK: [u8; 64000] = [0; 64000];
static mut MISMATCH: u32 = 0;

/// Checks the volume of cards without a mixer: no overflow for loud mixes of many channels,
/// halving at gain 512, steps that rise to unity gain, and the keys that change it.
unsafe fn check_volume() {
    if soft_volume(1_000_000, 1024) != 1_000_000
        || soft_volume(-1_000_000, 646) != -630_860
        || soft_volume(-32768, 512) != -16384
        || soft_volume(32767, 0) != 0
        || VOL_GAINS[VOL_MAX as usize] != 1024
        || VOL_GAINS[0] != 0
    {
        MISMATCH += 1;
    }
    let mut i = 1;
    while i <= VOL_MAX as usize {
        if VOL_GAINS[i] <= VOL_GAINS[i - 1] {
            MISMATCH += 1;
        }
        i += 1;
    }
    // the keys: (scan code, extended, volume afterwards); keypad / is not a volume key
    let keys: [(u32, bool, u32); 7] = [
        (0x4A, false, 14),
        (0x50, true, 13),
        (0x35, false, 12),
        (0x35, true, 12),
        (0x0D, false, 13),
        (0x1B, false, 14),
        (0x48, true, 15),
    ];
    VOLUME = VOL_MAX;
    i = 0;
    while i < 7 {
        handle_key(keys[i].0, keys[i].1);
        if VOLUME != keys[i].2 || VOL_GAIN != VOL_GAINS[VOLUME as usize] {
            MISMATCH += 1;
        }
        i += 1;
    }
    handle_key(0x4E, false); // already the loudest
    if VOLUME != VOL_MAX || VOL_GAIN != 1024 {
        MISMATCH += 1;
    }
}

/// Checks the clock without sound: the timer's divisor for one block, the position in the
/// block from its count, and that the volume keys do nothing.
unsafe fn check_silent() {
    if pit_divisor(22050) != 55411
        || pit_divisor(44100) != 27706
        || pit_frames(55411, 55411) != 0
        || pit_frames(27705, 55411) != 512
        || pit_frames(1, 55411) != 1023
        || pit_frames(0, 55411) != 0
        || pit_frames(60000, 55411) != 0
    {
        MISMATCH += 1;
    }
    SILENT = true;
    VOLUME = 9;
    handle_key(0x48, true);
    handle_key(0x4A, false);
    if VOLUME != 9 {
        MISMATCH += 1;
    }
    SILENT = false;
    VOLUME = VOL_MAX;
    VOL_GAIN = 1024;
}

/// Checks [`round_i32`] on the x87 FPU (the native tests run it on SSE): every miss counts
/// as a mismatch.
unsafe fn check_rounding() {
    let mut x = -70_000.3;
    while x < 70_000.0 {
        // no ties here (x is never a whole number plus one half)
        let r = (x + 0.5) as i32;
        let want = if (r as f64) > x + 0.5 { r - 1 } else { r };
        if round_i32(x) != want {
            MISMATCH += 1;
        }
        x += 17.25;
    }
    if round_i32(2.5) != 2 || round_i32(-2.5) != -2 || round_i32(1e9 + 0.7) != 1_000_000_001 {
        MISMATCH += 1;
    }
}

/// The messages of the last self-test (dos/selftest.asm prints them).
///
/// Returns the address of the text; its length goes to `len`.
#[no_mangle]
pub extern "C" fn rust_selftest_log(len: *mut u32) -> u32 {
    unsafe {
        *len = LOG_N;
        (&raw const SELFTEST_LOG) as u32
    }
}

unsafe fn rust_sb_irq_selftest() {
    let h = NEXT_BLOCK;
    fill_block(h, N_IRQ); // heard at once: the test has no buffer ahead
    NEXT_BLOCK = h ^ 1;
    N_IRQ += 1;
}
