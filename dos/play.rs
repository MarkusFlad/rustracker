//! The part of the Rustracker for bare PC hardware that the DOS edition (dos/dos.rs) and the
//! UEFI edition (uefi/uefi.rs) share: mixing block by block into the output buffer, the
//! renderer slots, the clock of the display, the keys, the main loop and the benchmark
//! details.
//!
//! It is a child module of the platform layer and uses what that provides (`use super::*`):
//!
//! * `log_byte(b)`: one byte of the messages.
//! * `next_key() -> i32`: the next key as a set-1 make code, plus `KEY_EXT` for the
//!   extended keys (arrows), or -1.
//! * `next_click() -> i32`: a click of the mouse as frame column times 65536 plus row, or
//!   -1 (always in DOS, which has no mouse).
//! * `present(fb, frame, bench) -> (f64, f64, bool)`: puts the renderer's 320 x 200 RGBA
//!   frame on the screen. Returns the time stamp after the conversion, the one after the
//!   wait for the screen (both from [`tsc`]) and whether it waited.
//! * `block_position() -> u32`: frames of the current block that have been played, when
//!   not playing over HD Audio.
//! * `volume_stride() -> u32` and `volume_hw(v) -> bool`: how many of our steps one volume
//!   key changes, and setting step `v` on the hardware (false: none, then the mixing does).
//! * `details_title()` and `details_legend()`: the platform's lines of the benchmark details.
//! * `RETRACE`: true if normal play waits for the vertical retrace (the 70HZ column of the
//!   benchmark details then counts whole refreshes).
//! * `irq_disable()`, `irq_enable()`: keep the sound "interrupt" out (the Sound Blaster's or
//!   the timer's in DOS, the timer event in UEFI).
//! * `peek32`, `poke32`, `rt_tsc` and `phys`, and the HD Audio driver (dos/hda.rs).

use super::*;
use crate::api::*;
use crate::gfx::TextBuf;
use crate::vis::{ACT_BENCH, ACT_PLAY, ACT_SEEK, ACT_STOP};
use crate::vis_bench::{BENCH_N, SC_CUBE, SC_NAMES};

/// Frames per block of the output buffer = one renderer slot.
pub(super) const BLOCK: u32 = 1024;
/// Size of the frames the renderer draws in VGA mode 13h.
pub(super) const SW: i32 = 320;
pub(super) const SH: i32 = 200;
/// Size of the frames the renderer draws (320 x 200 unless the platform sets another), and
/// framebuffer pixels per CSS pixel (sets the size of the text).
pub(super) static mut FRAME_W: i32 = SW;
pub(super) static mut FRAME_H: i32 = SH;
pub(super) static mut FRAME_CSS: f64 = 0.5;
/// Added to the code of an extended key by `next_key` (E0h prefix in set 1).
pub(super) const KEY_EXT: i32 = 0x100;

/// The output buffer the blocks are mixed into: `blocks` blocks of `block_bytes` bytes from
/// physical address `buf`, 16-bit stereo (`sixteen`) or 8-bit mono, at `rate` frames per
/// second. Nobody plays it when there is no sound.
pub(super) struct Out {
    pub(super) rate: u32,
    pub(super) sixteen: bool,
    pub(super) buf: u32,
    pub(super) block_bytes: u32,
    pub(super) blocks: u32,
}

pub(super) static mut OUT: Out = Out {
    rate: 22050,
    sixteen: false,
    buf: 0,
    block_bytes: 0,
    blocks: 2,
};

// shared between the sound "interrupt" and the main loop
pub(super) static mut N_IRQ: u32 = 0; // blocks played
pub(super) static mut NEXT_BLOCK: u32 = 0; // the block the next "interrupt" refills
pub(super) static mut PAUSED: u32 = 0;
pub(super) static mut PEND_READY: u32 = 0;
static mut PENDING: [f32; 10 * 1024] = [0.0; 10 * 1024];
static mut PEND_META: [u32; 7] = [0; 7]; // order, row, pattern, speed, tempo, nch, t (ms)
static mut LAST_T: f64 = 0.0;
pub(super) static mut QUIT_MS: f64 = 0.0; // > 0: quit at this playback time
pub(super) static mut BENCH_SECS: f64 = 0.0; // > 0: start the benchmark with this time per scene
pub(super) static mut BENCH_QUIT: bool = false; // quit when the benchmark has finished
pub(super) static mut SILENT: bool = false; // no sound: a timer drives the clock
pub(super) static mut VOLUME: u32 = VOL_MAX; // volume step, 0 (silent) ..= VOL_MAX
pub(super) static mut VOL_GAIN: i32 = 1024; // without a mixer: gain of the output in 1/1024
static mut SPEC_TURN: u32 = 0;
static mut SPEC_PTR: usize = 0;
// watchdog: frames finished by the main loop, and its state in the "interrupt"
static mut FRAMES_DONE: u32 = 0;
static mut WD_FRAME: u32 = 0;
static mut WD_IRQ: u32 = 0;

/// Steps of the volume above silence, 4 dB apart (60 dB in all).
pub(super) const VOL_MAX: u32 = 15;
/// Volume step at the start with HD Audio (-12 dB: line outs are loud at 0 dB).
pub(super) const VOL_HDA: u32 = 12;
/// Gain of each step without a mixer, in 1/1024 (4 dB steps, step 0 silent).
pub(super) const VOL_GAINS: [i32; 16] = [
    0, 2, 3, 4, 6, 10, 16, 26, 41, 65, 102, 162, 257, 408, 646, 1024,
];

// benchmark details: CPU clock cycles per stage of a frame, summed per scene (`bench_detail`)
pub(super) static mut HAS_TSC: bool = false;
/// Cycles spent in the sound "interrupt" (wraps around; only differences count).
pub(super) static mut IRQ_CYC: u32 = 0;
const BD_IN: usize = 0; // audio data into the renderer, FFT
const BD_DRAW: usize = 1; // the Rust renderer
const BD_PAL: usize = 2; // palette and conversion
const BD_VGA: usize = 3; // copy to the screen
const BD_SND: usize = 4; // in the sound interrupt during the frame
const BD_ALL: usize = 5; // the whole frame
const BD_QMS: usize = 6; // ms the frame would take when waiting for the retrace
const BD_FR: usize = 7; // frames
const BD_CUBE: usize = 8; // cube only: textures, Mandelbrot face, filling (3 slots)
const BD_K: usize = 11;
/// Cycles of the cube's parts in the current frame (textures, Mandelbrot face, filling),
/// added by the renderer (vis_cube.rs) and collected with the benchmark details.
pub(crate) static mut CUBE_T: [f64; 3] = [0.0; 3];
static mut BD: [f64; BENCH_N * BD_K] = [0.0; BENCH_N * BD_K];
static mut BD_STATE: u32 = 0; // benchmark state seen last
static mut BD_C0: f64 = 0.0; // cycles and playback time at the start, for the clock rate
static mut BD_MS0: f64 = 0.0;
pub(super) static mut BD_MHZ: f64 = 0.0;
static mut BD_READY: bool = false;

// ------------------------------------------------------------------ log

pub(super) fn log<const N: usize>(s: &[u8; N]) {
    let mut i = 0;
    while i < N {
        log_byte(s[i] as u32);
        i += 1;
    }
}

pub(super) fn log_hex(v: u32, digits: u32) {
    let mut i = digits;
    while i > 0 {
        i -= 1;
        let d = (v >> (i * 4)) & 15;
        log_byte(if d < 10 { 48 + d } else { 55 + d });
    }
}

pub(super) fn log_dec(v: u32) {
    let mut d = [0u32; 10];
    let mut n = 0;
    let mut x = v;
    while n == 0 || x > 0 {
        d[n] = x % 10;
        x /= 10;
        n += 1;
    }
    while n > 0 {
        n -= 1;
        log_byte(48 + d[n]);
    }
}

/// Appends a line of text plus CR LF to the messages.
pub(super) fn log_text(t: &TextBuf) {
    let mut i = 0;
    while i < t.n {
        log_byte(t.b[i] as u32);
        i += 1;
    }
    log_byte(13);
    log_byte(10);
}

// ------------------------------------------------------------------ the sound "interrupt"

/// A block of the buffer has been played: mix the next one into it. Returns true if the
/// watchdog fires.
pub(super) unsafe fn block_done() -> bool {
    let h = NEXT_BLOCK;
    // block `h` plays again once the rest of the buffer has: `OUT.blocks` after the one that
    // has just ended (number `N_IRQ`)
    let at = N_IRQ + OUT.blocks;
    if HAS_TSC {
        let t = rt_tsc();
        fill_block(h, at);
        let d = (rt_tsc() - t) as u32;
        poke32(&raw mut IRQ_CYC, peek32(&raw const IRQ_CYC) + d);
    } else {
        fill_block(h, at);
    }
    NEXT_BLOCK = (h + 1) % OUT.blocks;
    N_IRQ += 1;
    watchdog()
}

/// Watchdog: true when the main loop has not finished a frame for 30 seconds of playback
/// (the slowest views need a few seconds per frame on a Pentium 133).
unsafe fn watchdog() -> bool {
    let f = FRAMES_DONE;
    if f != WD_FRAME {
        WD_FRAME = f;
        WD_IRQ = N_IRQ;
        return false;
    }
    (N_IRQ - WD_IRQ) as f64 * BLOCK as f64 > 30.0 * OUT.rate as f64
}

// ------------------------------------------------------------------ main loop

/// Keyboard, renderer slots and frames until Escape.
/// Returns false if the sound never sent an interrupt (its clock does not run).
pub(super) unsafe fn main_loop() -> bool {
    let mut first = true;
    let mut frame = 0u32;
    let mut waited = 0u32; // frames that waited for the screen
    let t_start = tsc();
    loop {
        let c0 = tsc();
        let ms0 = audio_ms();
        let irq0 = peek32(&raw const IRQ_CYC);
        let k = next_key();
        if k >= 0 && handle_key((k % KEY_EXT) as u32, k >= KEY_EXT) {
            return true;
        }
        let p = next_click();
        if p >= 0 {
            handle_click(p >> 16, p & 0xFFFF);
        }
        let c1 = tsc();
        if peek32(&raw const PEND_READY) != 0 {
            commit_pending();
        }
        let c2 = tsc();
        let now = audio_ms();
        if QUIT_MS > 0.0 && now >= QUIT_MS {
            return true;
        }
        let bench = vis_bench_state();
        if bench == 2 && BENCH_QUIT {
            return true;
        }
        // after 100 frames without a single interrupt, interrupt or DMA channel of the card
        // are not what we use. A frame normally waits for a vertical retrace (1/70 s); the
        // benchmark does not, and a fast PC draws 100 frames before the first block is
        // over, so there it also takes 10^9 clock cycles (7 s at 133 MHz, 0.3 s at 3.5 GHz)
        if frame >= 100
            && peek32(&raw const N_IRQ) == 0
            && (waited >= 100 || !HAS_TSC || tsc() - t_start > 1e9)
        {
            return false;
        }
        let fb = vis_frame(now, FRAME_W, FRAME_H, FRAME_CSS) as usize;
        let c3 = tsc();
        if first {
            vis_set_fine(0); // coarse voxels (the renderer sets its defaults on the first frame)
            first = false;
        }
        let (c4, c5, w) = present(fb, frame, bench);
        if w {
            waited += 1;
        }
        frame += 1;
        let c6 = tsc();
        poke32(&raw mut FRAMES_DONE, frame);
        let ms1 = audio_ms();
        let snd = (peek32(&raw const IRQ_CYC) - irq0) as f64;
        bench_detail(
            c2 - c1,
            c3 - c2,
            c4 - c3,
            c6 - c5,
            c6 - c0,
            snd,
            ms1 - ms0,
            ms1,
        );
    }
}

/// CPU clock cycles since reset, or 0 without a time stamp counter.
pub(crate) unsafe fn tsc() -> f64 {
    if HAS_TSC {
        rt_tsc()
    } else {
        0.0
    }
}

/// Adds the stages of one frame (in cycles; `ms` the whole frame in ms of playback time) to
/// the benchmark details of the scene being measured; notices start and end of the
/// benchmark (`now` = playback time in ms) to work out the clock rate.
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn bench_detail(
    t_in: f64,
    t_draw: f64,
    t_pal: f64,
    t_vga: f64,
    t_all: f64,
    snd: f64,
    ms: f64,
    now: f64,
) {
    let st = vis_bench_state();
    if st == 1 && BD_STATE != 1 {
        let mut i = 0;
        while i < BENCH_N * BD_K {
            BD[i] = 0.0;
            i += 1;
        }
        BD_READY = false;
        BD_C0 = tsc();
        BD_MS0 = now;
    } else if st == 2 && BD_STATE == 1 {
        let span = now - BD_MS0;
        BD_MHZ = if span > 0.0 {
            (tsc() - BD_C0) / (span * 1000.0)
        } else {
            0.0
        };
        BD_READY = true;
    }
    BD_STATE = st;
    let cube: [f64; 3] = [CUBE_T[0], CUBE_T[1], CUBE_T[2]];
    CUBE_T = [0.0; 3];
    let scene = vis_bench_measuring();
    if scene < 0 || !HAS_TSC {
        return;
    }
    let b = scene as usize * BD_K;
    let mut i = 0;
    while i < 3 {
        BD[b + BD_CUBE + i] += cube[i];
        i += 1;
    }
    BD[b + BD_IN] += t_in;
    BD[b + BD_DRAW] += t_draw;
    BD[b + BD_PAL] += t_pal;
    BD[b + BD_VGA] += t_vga;
    BD[b + BD_SND] += snd;
    BD[b + BD_ALL] += t_all;
    // waiting for the retrace rounds every frame up to whole refreshes of 1/70 s; without
    // it, a frame takes at least 1/70 s
    let period = 1000.0 / 70.086;
    if RETRACE {
        let n = (ms / period) as u32;
        let n = if (n as f64) * period < ms { n + 1 } else { n };
        BD[b + BD_QMS] += (if n < 1 { 1 } else { n }) as f64 * period;
    } else {
        BD[b + BD_QMS] += if ms < period { period } else { ms };
    }
    BD[b + BD_FR] += 1.0;
}

/// Appends the table of the benchmark details to the messages.
pub(super) unsafe fn log_details() {
    if !BD_READY {
        return;
    }
    log(b"\r\n");
    if !HAS_TSC || BD_MHZ <= 0.0 {
        log(b"No time stamp counter (386/486): no details per stage.\r\n");
        return;
    }
    let mut t = TextBuf::new();
    details_title(&mut t);
    t.s(b"  CPU ");
    t.num((BD_MHZ + 0.5) as u32, 1, 48);
    t.s(b" MHZ  MS PER FRAME");
    log_text(&t);
    log(b"SCENE           IN  DRAW   PAL   VGA  SND%  70HZ\r\n");
    let k = BD_MHZ * 1000.0; // cycles per ms
    let mut s = 0;
    while s < BENCH_N {
        t.clear();
        let mut c = 0;
        while c < 12 {
            t.ch(SC_NAMES[s * 12 + c]);
            c += 1;
        }
        let b = s * BD_K;
        let fr = BD[b + BD_FR];
        if fr > 0.0 {
            field(&mut t, BD[b + BD_IN] / fr / k);
            field(&mut t, BD[b + BD_DRAW] / fr / k);
            field(&mut t, BD[b + BD_PAL] / fr / k);
            field(&mut t, BD[b + BD_VGA] / fr / k);
            field(&mut t, BD[b + BD_SND] * 100.0 / BD[b + BD_ALL]);
            field(&mut t, fr * 1000.0 / BD[b + BD_QMS]);
        } else {
            t.s(b"     -     -     -     -     -     -");
        }
        log_text(&t);
        s += 1;
    }
    // the cube's DRAW in its parts
    let b = SC_CUBE * BD_K;
    let fr = BD[b + BD_FR];
    if fr > 0.0 && BD[b + BD_CUBE + 2] > 0.0 {
        t.clear();
        t.s(b"CUBE DRAW: FACES");
        field(&mut t, BD[b + BD_CUBE] / fr / k);
        t.s(b"  MANDELBROT");
        field(&mut t, BD[b + BD_CUBE + 1] / fr / k);
        t.s(b"  FILL");
        field(&mut t, BD[b + BD_CUBE + 2] / fr / k);
        log_text(&t);
    }
    details_legend();
}

/// Appends `v` with one decimal, right-aligned in 6 characters.
fn field(t: &mut TextBuf, v: f64) {
    let mut f = TextBuf::new();
    f.dec1(v);
    let mut n = f.n;
    while n < 6 {
        t.ch(32);
        n += 1;
    }
    let mut i = 0;
    while i < f.n {
        t.ch(f.b[i]);
        i += 1;
    }
}

// ------------------------------------------------------------------ keys

/// Carries out a key (set-1 make code, `ext` for the extended keys); true for Escape.
pub(super) unsafe fn handle_key(code: u32, ext: bool) -> bool {
    if code == 0x01 {
        return true;
    }
    if vis_bench_state() == 2 {
        vis_bench_stop(); // any key closes the benchmark result
        return false;
    }
    if code == 0x30 {
        // b: start the benchmark from the beginning of the song, or cancel it
        if vis_key(98) == ACT_BENCH {
            irq_disable();
            mp_set_position(0);
            irq_enable();
            poke32(&raw mut PAUSED, 0);
            vis_set_playing(1);
            vis_event(2);
            vis_set_fine(0); // voxels always coarse, as at the start (R may have changed it)
        }
        return false;
    }
    if ext && (code == 0x4D || code == 0x4B) {
        irq_disable();
        let o = mp_order();
        let n = mp_song_length();
        let next = if code == 0x4D {
            if o + 1 < n {
                o + 1
            } else {
                0
            }
        } else if o > 0 {
            o - 1
        } else {
            0
        };
        mp_set_position(next);
        irq_enable();
        vis_event(2);
        return false;
    }
    // volume: arrow keys up/down, + and - on the keypad, and the + and - keys of the main
    // keyboard on US layouts (= and -) and German layouts (+ and -)
    if !SILENT && (code == 0x48 || code == 0x4E || code == 0x0D || (code == 0x1B && !ext)) {
        volume_step(true);
        return false;
    }
    if !SILENT && (code == 0x50 || code == 0x4A || code == 0x0C || (code == 0x35 && !ext)) {
        volume_step(false);
        return false;
    }
    if code == 0x39 {
        toggle_pause();
    } else if code == 0x1F {
        stop();
    } else if code == 0x2F {
        vis_key(118); // v: next view
    } else if code == 0x04 {
        vis_key(51); // 3: spectrum 2D/3D
    } else if code == 0x19 {
        vis_key(112); // p: palette
    } else if code == 0x13 {
        vis_key(114); // r: voxels coarse/fine
    } else if code == 0x21 {
        vis_key(102); // f: view only (no bar and panel)
    }
    false
}

/// Carries out a click at column `x`, row `y` of the frame: the renderer's buttons (play,
/// stop, view, 3D, colours, coarse/fine, view only), its order list (jump there) and closing
/// the benchmark result. FILE and LOOP have nothing to do here: there is no file dialog, and
/// the song always repeats.
pub(super) unsafe fn handle_click(x: i32, y: i32) {
    let act = vis_pointer(x, y);
    if act == ACT_PLAY {
        toggle_pause();
    } else if act == ACT_STOP {
        stop();
    } else if act == ACT_SEEK {
        seek(vis_action_arg() as u32);
    }
}

/// Pauses or plays on (space, the play button).
unsafe fn toggle_pause() {
    let p = peek32(&raw const PAUSED) ^ 1;
    poke32(&raw mut PAUSED, p);
    vis_set_playing(if p != 0 { 0 } else { 1 });
}

/// Stops and goes back to the start of the song (s, the stop button).
unsafe fn stop() {
    poke32(&raw mut PAUSED, 1);
    irq_disable();
    mp_set_position(0);
    irq_enable();
    vis_set_playing(0);
    vis_event(2);
}

/// Jumps to song position `o` (the order list).
unsafe fn seek(o: u32) {
    irq_disable();
    mp_set_position(o);
    irq_enable();
    vis_event(2);
}

/// One step louder (`up`) or quieter; the new volume is shown on the screen for a moment.
/// A mixer with fewer levels may take several of our steps per key (`volume_stride`).
pub(super) unsafe fn volume_step(up: bool) {
    let step = volume_stride();
    let v = if up {
        if VOLUME + step > VOL_MAX {
            VOL_MAX
        } else {
            VOLUME + step
        }
    } else if VOLUME < step {
        0
    } else {
        VOLUME - step
    };
    VOLUME = v;
    if !volume_hw(v) {
        poke32(
            (&raw mut VOL_GAIN) as *mut u32,
            VOL_GAINS[v as usize] as u32,
        );
    }
    vis_volume(v, VOL_MAX);
}

// ------------------------------------------------------------------ renderer slots, clock

/// Copies the block captured in the "interrupt" into a renderer slot.
pub(super) unsafe fn commit_pending() {
    irq_disable();
    let nch = PEND_META[5] as usize;
    let slot = vis_slot_ptr() as usize;
    let mut i = 0;
    while i < (nch + 2) * 1024 {
        *((slot + i * 4) as *mut f32) = PENDING[i];
        i += 1;
    }
    let mut meta = [0u32; 7];
    i = 0;
    while i < 7 {
        meta[i] = PEND_META[i];
        i += 1;
    }
    poke32(&raw mut PEND_READY, 0);
    irq_enable();
    // the FFT costs a lot on a Pentium: only for the views that show the spectrum
    // (spectrum, cube, lake), and there a new one every other slot; the others get silence
    let off = vis_spec_offset() as usize;
    let view = vis_current_view();
    if view == 2 || view == 3 || view == 5 {
        SPEC_TURN = SPEC_TURN ^ 1;
        // 4096 points at 44.1 kHz; at 22 kHz 2048 points cover the same 93 ms with the same
        // 10.8 Hz per bin for less than half the work. The renderer expects the bins of a
        // 4096-point transform: the 1025 bins are spread over them, interpolated.
        let big = OUT.rate > 30000;
        if SPEC_TURN != 0 || SPEC_PTR == 0 {
            SPEC_PTR = mp_spectrum(if big { 4096 } else { 2048 }) as usize;
        }
        let sp = SPEC_PTR;
        i = 0;
        while i < 2049 {
            let v = if big {
                *((sp + i * 4) as *const f32)
            } else if i & 1 == 0 {
                *((sp + i * 2) as *const f32)
            } else {
                let j = i / 2;
                (*((sp + j * 4) as *const f32) + *((sp + j * 4 + 4) as *const f32)) * 0.5
            };
            *((slot + (off + i) * 4) as *mut f32) = v;
            i += 1;
        }
    } else {
        i = 0;
        while i < 2049 {
            *((slot + (off + i) * 4) as *mut f32) = 0.0;
            i += 1;
        }
    }
    vis_commit(
        meta[6] as f64,
        meta[0],
        meta[1],
        meta[2],
        meta[3],
        meta[4],
        meta[5],
        OUT.rate as f64,
    );
}

/// Time of the audio being heard (ms since the start of playback), from the number of
/// blocks played and the position in the current one; never runs backwards.
pub(super) unsafe fn audio_ms() -> f64 {
    let mut n = peek32(&raw const N_IRQ);
    let pos = if HDA {
        // the stream position, read together with the block count (the poll may come in
        // between); blocks it has left but the poll has not seen yet count too
        let mut h;
        let mut p;
        loop {
            h = peek32(&raw const NEXT_BLOCK);
            p = hda_position();
            let m = peek32(&raw const N_IRQ);
            if m == n {
                break;
            }
            n = m;
        }
        let nb = OUT.blocks;
        let ahead = (p / (BLOCK * 4) + nb - h) % nb;
        ahead * BLOCK + (p / 4) % BLOCK
    } else {
        block_position()
    };
    let t = (n * BLOCK + pos) as f64 * 1000.0 / OUT.rate as f64;
    if t > LAST_T {
        LAST_T = t;
    }
    LAST_T
}

// ------------------------------------------------------------------ mixing

/// Mixes the next block into block `h` of the output buffer and captures it for the
/// renderer. `at` is the time it will be heard, in blocks on the clock of the display
/// (`N_IRQ`, see [`audio_ms`]). That clock runs through pauses, so the time stamps must come
/// from it: a count of the mixed blocks stands still and falls behind.
pub(super) unsafe fn fill_block(h: u32, at: u32) {
    let dst = phys(OUT.buf + h * OUT.block_bytes);
    if peek32(&raw const PAUSED) != 0 {
        let fill = if OUT.sixteen { 0 } else { 0x80 };
        let mut i = 0;
        while i < OUT.block_bytes as usize {
            *((dst + i) as *mut u8) = fill;
            i += 1;
        }
        return;
    }
    let mix = mp_render_int(BLOCK as usize) as usize;
    let g = VOL_GAIN;
    let mut i = 0;
    while i < BLOCK as usize {
        let mut l = *((mix + i * 8) as *const i32);
        let mut r = *((mix + i * 8 + 4) as *const i32);
        if g != 1024 {
            l = soft_volume(l, g);
            r = soft_volume(r, g);
        }
        if OUT.sixteen {
            *((dst + i * 4) as *mut i16) = clamp16(l) as i16;
            *((dst + i * 4 + 2) as *mut i16) = clamp16(r) as i16;
        } else {
            *((dst + i) as *mut u8) = ((clamp16((l + r) >> 1) >> 8) + 128) as u8;
        }
        i += 1;
    }
    capture(mix, at);
}

/// `v` limited to the range of a 16-bit sample.
fn clamp16(v: i32) -> i32 {
    if v > 32767 {
        32767
    } else if v < -32768 {
        -32768
    } else {
        v
    }
}

/// `v` (a mixed sample) times `g`/1024: the volume of cards without a mixer. A sample of
/// up to 32 channels at full level (about 2^20) times 1024 still fits into 32 bits.
pub(super) fn soft_volume(v: i32, g: i32) -> i32 {
    (v * g) >> 10
}

/// The block's channel scopes and master signal (like a worklet message), heard from block
/// `at` of the display's clock on.
unsafe fn capture(mix: usize, at: u32) {
    let nch = mp_num_channels() as usize;
    let n = if nch > 8 { 8 } else { nch };
    let ch = mp_channels_ptr() as usize;
    let mut i = 0;
    while i < n * 1024 {
        PENDING[i] = *((ch + i * 4) as *const f32);
        i += 1;
    }
    i = 0;
    while i < 1024 {
        PENDING[n * 1024 + i] = *((mix + i * 8) as *const i32) as f32 * (1.0 / 32768.0);
        PENDING[(n + 1) * 1024 + i] = *((mix + i * 8 + 4) as *const i32) as f32 * (1.0 / 32768.0);
        i += 1;
    }
    PEND_META = [
        mp_order(),
        mp_row(),
        mp_pattern(),
        mp_speed(),
        mp_tempo(),
        n as u32,
        (at as f64 * BLOCK as f64 * 1000.0 / OUT.rate as f64) as u32,
    ];
    poke32(&raw mut PEND_READY, 1);
}
