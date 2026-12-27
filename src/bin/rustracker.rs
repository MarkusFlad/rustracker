//! Rustracker for Linux: the player and the framebuffer renderer in a window on X11, sound
//! via ALSA. Like the DOS and UEFI editions it is dependency-free: the few system functions
//! it needs are declared by hand, no crates and no build script.
//!
//!     rustracker [song.mod] [width] [height]
//!
//! Without arguments it plays `www/drozerix_-_neon_techno.mod` in a 1280 x 800 window.
//! Escape quits; space plays/pauses, s stops, v changes the view, 3 the spectrum's
//! dimension, p the palette, r the voxel resolution, f fullscreen, b the benchmark; the
//! left/right arrows step through the order list, the up/down arrows (or + and -) the
//! volume. The buttons of the bar and the entries of the order list are clickable. The
//! environment variable RTRACK with `T<n>` quits after n seconds of playback, the hook the
//! automated tests of the other editions use.

use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ffi::{CStr, CString};
use std::time::{Duration, Instant};

use modplayer::api::*;
use modplayer::vis::{ACT_BENCH, ACT_FULLSCREEN, ACT_OPEN, ACT_PLAY, ACT_SEEK, ACT_STOP};

// ------------------------------------------------------------------ X11

/// X11 handles: window, atom, keysym and graphics context are all XIDs.
type XWindow = c_ulong;
type XAtom = c_ulong;
type XKeySym = c_ulong;

/// Opaque X11 types; the program never looks inside them.
type XDisplay = c_void;
type XVisual = c_void;
type XImage = c_void;

#[repr(C)]
struct XClassHint {
    res_name: *mut c_char,
    res_class: *mut c_char,
}

/// XKeyEvent, XButtonEvent and XConfigureEvent from Xlib.h (the fields the program reads).
#[repr(C)]
struct XKeyEvent {
    typ: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut XDisplay,
    window: XWindow,
    root: XWindow,
    subwindow: XWindow,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    keycode: c_uint,
    same_screen: c_int,
}

#[repr(C)]
struct XButtonEvent {
    typ: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut XDisplay,
    window: XWindow,
    root: XWindow,
    subwindow: XWindow,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    button: c_uint,
    same_screen: c_int,
}

#[repr(C)]
struct XConfigureEvent {
    typ: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut XDisplay,
    event: XWindow,
    window: XWindow,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    above: XWindow,
    override_redirect: c_int,
}

#[repr(C)]
struct XClientMessageEvent {
    typ: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut XDisplay,
    window: XWindow,
    message_type: XAtom,
    format: c_int,
    data: [c_long; 5],
}

#[link(name = "X11")]
extern "C" {
    fn XOpenDisplay(name: *const c_char) -> *mut XDisplay;
    fn XCloseDisplay(disp: *mut XDisplay) -> c_int;
    fn XDefaultScreen(disp: *const XDisplay) -> c_int;
    fn XRootWindow(disp: *const XDisplay, screen: c_int) -> XWindow;
    fn XDefaultVisual(disp: *const XDisplay, screen: c_int) -> *mut XVisual;
    fn XDefaultDepth(disp: *const XDisplay, screen: c_int) -> c_int;
    fn XBlackPixel(disp: *const XDisplay, screen: c_int) -> c_ulong;
    fn XCreateSimpleWindow(
        disp: *mut XDisplay,
        parent: XWindow,
        x: c_int,
        y: c_int,
        width: c_uint,
        height: c_uint,
        border_width: c_uint,
        border: c_ulong,
        background: c_ulong,
    ) -> XWindow;
    fn XSelectInput(disp: *mut XDisplay, w: XWindow, mask: c_long) -> c_int;
    fn XMapWindow(disp: *mut XDisplay, w: XWindow) -> c_int;
    fn XStoreName(disp: *mut XDisplay, w: XWindow, name: *const c_char) -> c_int;
    fn XSetClassHint(disp: *mut XDisplay, w: XWindow, hints: *const XClassHint) -> c_int;
    fn XSetWMProtocols(
        disp: *mut XDisplay,
        w: XWindow,
        protocols: *mut XAtom,
        count: c_int,
    ) -> c_int;
    fn XCreateGC(disp: *mut XDisplay, d: XWindow, mask: c_ulong, values: *mut c_void) -> c_ulong;
    fn XFreeGC(disp: *mut XDisplay, gc: c_ulong) -> c_int;
    fn XFlush(disp: *mut XDisplay) -> c_int;
    fn XPending(disp: *mut XDisplay) -> c_int;
    fn XNextEvent(disp: *mut XDisplay, ev: *mut c_void);
    fn XLookupString(
        ev: *const XKeyEvent,
        buf: *mut c_char,
        n: c_int,
        keysym: *mut XKeySym,
        status: *mut c_void,
    ) -> c_int;
    fn XCreateImage(
        disp: *mut XDisplay,
        visual: *const XVisual,
        depth: c_int,
        format: c_int,
        offset: c_int,
        data: *mut c_char,
        width: c_int,
        height: c_int,
        bitmap_pad: c_int,
        bytes_per_line: c_int,
    ) -> *mut XImage;
    fn XDestroyImage(img: *mut XImage) -> c_int;
    fn XPutImage(
        disp: *mut XDisplay,
        d: XWindow,
        gc: c_ulong,
        img: *const XImage,
        src_x: c_int,
        src_y: c_int,
        dest_x: c_int,
        dest_y: c_int,
        width: c_uint,
        height: c_uint,
    ) -> c_int;
    fn XSendEvent(
        disp: *mut XDisplay,
        w: XWindow,
        propagate: c_int,
        mask: c_long,
        ev: *const c_void,
    ) -> c_int;
    fn XInternAtom(disp: *mut XDisplay, name: *const c_char, only_if_exists: c_int) -> XAtom;
}

// Event types, event masks and keysyms (X.h, keysymdef.h).
const KEY_PRESS: c_int = 2;
const BUTTON_PRESS: c_int = 4;
const CONFIGURE_NOTIFY: c_int = 22;
const CLIENT_MESSAGE: c_int = 33;
const KEY_PRESS_MASK: c_long = 1;
const BUTTON_PRESS_MASK: c_long = 1 << 2;
const EXPOSURE_MASK: c_long = 1 << 15;
const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
const SUBSTRUCTURE_REDIRECT_MASK: c_long = 1 << 20;
const SUBSTRUCTURE_NOTIFY_MASK: c_long = 1 << 19;
const Z_PIXMAP: c_int = 2;
const XK_ESCAPE: XKeySym = 0xff1b;
const XK_LEFT: XKeySym = 0xff51;
const XK_UP: XKeySym = 0xff52;
const XK_RIGHT: XKeySym = 0xff53;
const XK_DOWN: XKeySym = 0xff54;
const XK_KP_ADD: XKeySym = 0xffab;
const XK_KP_SUBTRACT: XKeySym = 0xffad;

// ------------------------------------------------------------------ ALSA

/// Opaque ALSA PCM handle; the frame counts are `unsigned long` and `long`.
type SndPcm = c_void;
type SndUframes = c_ulong;
type SndSframes = c_long;

#[link(name = "asound")]
extern "C" {
    fn snd_pcm_open(
        pcm: *mut *mut SndPcm,
        name: *const c_char,
        stream: c_int,
        mode: c_int,
    ) -> c_int;
    fn snd_pcm_close(pcm: *mut SndPcm) -> c_int;
    fn snd_pcm_set_params(
        pcm: *mut SndPcm,
        format: c_int,
        access: c_int,
        channels: c_uint,
        rate: c_uint,
        soft_resample: c_int,
        latency: c_uint,
    ) -> c_int;
    fn snd_pcm_avail_update(pcm: *mut SndPcm) -> SndSframes;
    fn snd_pcm_writei(pcm: *mut SndPcm, buf: *const c_void, size: SndUframes) -> SndSframes;
    fn snd_pcm_recover(pcm: *mut SndPcm, err: c_int, silent: c_int) -> c_int;
    fn snd_pcm_prepare(pcm: *mut SndPcm) -> c_int;
    fn snd_pcm_start(pcm: *mut SndPcm) -> c_int;
    fn snd_pcm_state(pcm: *mut SndPcm) -> c_int;
    fn snd_pcm_delay(pcm: *mut SndPcm, delay: *mut SndSframes) -> c_int;
    fn snd_strerror(errnum: c_int) -> *const c_char;
}

// From alsa/pcm.h: playback, interleaved read/write, 16-bit little endian, xrun state.
const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_STATE_RUNNING: c_int = 3;

// ------------------------------------------------------------------ the program

/// Output sample rate in Hz.
const RATE: u32 = 44100;
/// Frames per block: one renderer slot, as in the DOS edition.
const BLOCK: usize = 1024;
/// Requested latency of the card in microseconds. A heavy view slows the loop down and the
/// blocks it misses are written in a burst on the next turn; the bigger buffer gives those
/// bursts room, so the card does not run dry while a frame is being drawn.
const LATENCY_US: c_uint = 120_000;
/// Volume steps above silence, 4 dB apart, and their gain in 1/1024 (as in the DOS edition).
const VOL_MAX: u32 = 15;
const VOL_GAINS: [i32; 16] = [
    0, 2, 3, 4, 6, 10, 16, 26, 41, 65, 102, 162, 257, 408, 646, 1024,
];
/// Milliseconds between two frames (about 60 per second, like the web edition's animation).
const FRAME_MS: f64 = 1000.0 / 60.0;

/// Everything the program keeps between the frames.
struct App {
    disp: *mut XDisplay,
    root: XWindow,
    win: XWindow,
    gc: c_ulong,
    visual: *mut XVisual,
    depth: c_int,
    /// The XImage of the current window size (null until the first frame).
    img: *mut XImage,
    img_w: i32,
    img_h: i32,
    /// The frame in the pixel values X11 wants, one u32 per pixel of the window.
    /// `XCreateImage` takes the buffer over and `XDestroyImage` frees it, so the raw
    /// pointer is Xlib's property; Rust never frees it (a second free would crash).
    xbuf: *mut u32,
    /// The wanted window size; the renderer clamps it to its buffer.
    win_w: i32,
    win_h: i32,
    /// The close protocol: `WM_DELETE_WINDOW` is the request itself, `WM_PROTOCOLS` the
    /// message type XWayland wraps it in.
    wm_delete: XAtom,
    wm_protocols: XAtom,
    net_state: XAtom,
    net_full: XAtom,
    pcm: *mut SndPcm,
    /// One block of 16-bit stereo samples on their way to the card.
    sbuf: Vec<i16>,
    /// Frames handed to the card; the slot clock, it runs through pauses like [`Self::audio_ms`].
    written: u64,
    /// Playback time in ms, never runs backwards.
    last_ms: f64,
    paused: bool,
    volume: u32,
    /// The gain of the current volume step (VOL_GAINS / 1024), applied to the mix.
    gain: f32,
    fullscreen: bool,
    /// The last block for the renderer slots: channel scopes, master L and R.
    pending: Vec<f32>,
    /// order, row, pattern, speed, tempo, nch, t (ms) of the pending block.
    pend_meta: [u32; 7],
    /// Toggles every slot: the spectrum is only computed for every other one.
    spec_turn: bool,
    /// The last spectrum (2049 power values).
    spec: Vec<f32>,
    quit: bool,
}

impl App {
    /// Handles all pending X11 events.
    fn pump(&mut self) {
        while unsafe { XPending(self.disp) } > 0 {
            // the XEvent union is 192 bytes on 64-bit systems; the buffer has room to spare
            let mut ev = [0u64; 32];
            unsafe { XNextEvent(self.disp, ev.as_mut_ptr().cast()) };
            let typ = unsafe { *(ev.as_ptr().cast::<c_int>()) };
            match typ {
                KEY_PRESS => {
                    let e = unsafe { &*(ev.as_ptr().cast::<XKeyEvent>()) };
                    self.key(e);
                }
                BUTTON_PRESS => {
                    let e = unsafe { &*(ev.as_ptr().cast::<XButtonEvent>()) };
                    if e.button == 1 {
                        // the frame may be scaled up to the window; map the click
                        // back to framebuffer pixels of the last frame
                        let act = vis_pointer(
                            e.x * vis_width() / self.win_w.max(1),
                            e.y * vis_height() / self.win_h.max(1),
                        );
                        self.act(act);
                    }
                }
                CONFIGURE_NOTIFY => {
                    let e = unsafe { &*(ev.as_ptr().cast::<XConfigureEvent>()) };
                    // a degenerate size (0 or negative, e.g. while iconified) must never
                    // reach the buffer arithmetic
                    self.win_w = e.width.max(1);
                    self.win_h = e.height.max(1);
                }
                CLIENT_MESSAGE => {
                    let e = unsafe { &*(ev.as_ptr().cast::<XClientMessageEvent>()) };
                    // two shapes of the close request: the ICCCM one carries
                    // WM_DELETE_WINDOW as the message type, XWayland wraps it in a
                    // WM_PROTOCOLS message with WM_DELETE_WINDOW as the first word
                    let close = e.message_type == self.wm_delete
                        || (e.message_type == self.wm_protocols
                            && e.data[0] as XAtom == self.wm_delete);
                    if close {
                        self.quit = true;
                    }
                }
                _ => {}
            }
        }
    }

    /// One key: Escape quits, the arrows step through the order list and the volume, the
    /// characters go to the renderer (it answers with the action to carry out).
    fn key(&mut self, e: &XKeyEvent) {
        let mut buf = [0i8; 32];
        let mut keysym: XKeySym = 0;
        let n = unsafe {
            XLookupString(
                e,
                buf.as_mut_ptr().cast(),
                31,
                &mut keysym,
                core::ptr::null_mut(),
            )
        };
        if keysym == XK_ESCAPE {
            self.quit = true;
            return;
        }
        if keysym == XK_LEFT {
            self.order_step(-1);
            return;
        }
        if keysym == XK_RIGHT {
            self.order_step(1);
            return;
        }
        if keysym == XK_UP || keysym == XK_KP_ADD {
            self.volume_step(true);
            return;
        }
        if keysym == XK_DOWN || keysym == XK_KP_SUBTRACT {
            self.volume_step(false);
            return;
        }
        if n > 0 && (32..127).contains(&buf[0]) {
            let act = vis_key(buf[0] as u32);
            self.act(act);
        }
    }

    /// Carries out an action of the renderer (from [`App::key`] or a click).
    fn act(&mut self, a: i32) {
        match a {
            ACT_PLAY => self.toggle_pause(),
            ACT_STOP => self.stop(),
            ACT_SEEK => {
                let o = vis_action_arg();
                if o >= 0 {
                    self.seek(o as u32);
                }
            }
            ACT_BENCH => {
                // the benchmark plays the song from the beginning, voxels coarse
                mp_set_position(0);
                vis_set_fine(0);
                vis_set_playing(1);
                vis_event(2);
                self.paused = false;
            }
            ACT_FULLSCREEN => self.toggle_fullscreen(),
            ACT_OPEN => println!(
                "rustracker: no file dialog here; the song comes from the command line: \
                 rustracker song.mod"
            ),
            _ => {}
        }
    }

    /// Pauses or plays on (space, the play button).
    fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        vis_set_playing(if self.paused { 0 } else { 1 });
    }

    /// Stops and goes back to the start of the song (s, the stop button).
    fn stop(&mut self) {
        self.paused = true;
        mp_set_position(0);
        vis_set_playing(0);
        vis_event(2);
    }

    /// Jumps to song position `o` (the order list, the arrows).
    fn seek(&mut self, o: u32) {
        mp_set_position(o);
        vis_event(2);
    }

    /// One position further (`dir` +1) or back in the order list, wrapping like the DOS
    /// edition's extended arrow keys.
    fn order_step(&mut self, dir: i32) {
        let o = mp_order();
        let n = mp_song_length();
        let next = if dir > 0 {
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
        self.seek(next);
    }

    /// One step louder (`up`) or quieter; the new volume is shown on the screen.
    fn volume_step(&mut self, up: bool) {
        self.volume = if up {
            core::cmp::min(self.volume + 1, VOL_MAX)
        } else if self.volume == 0 {
            0
        } else {
            self.volume - 1
        };
        self.gain = VOL_GAINS[self.volume as usize] as f32 / 1024.0;
        vis_volume(self.volume, VOL_MAX);
    }

    /// Fullscreen on or off, told to the window manager through the EWMH property.
    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        let ev = XClientMessageEvent {
            typ: CLIENT_MESSAGE,
            serial: 0,
            send_event: 0,
            display: self.disp,
            window: self.root,
            message_type: self.net_state,
            format: 32,
            // 1 add, 2 remove the property; the source indication and timestamp stay 0
            data: [
                if self.fullscreen { 1 } else { 2 },
                self.net_full as c_long,
                0,
                0,
                0,
            ],
        };
        unsafe {
            XSendEvent(
                self.disp,
                self.root,
                0,
                SUBSTRUCTURE_REDIRECT_MASK | SUBSTRUCTURE_NOTIFY_MASK,
                (&ev as *const XClientMessageEvent).cast(),
            )
        };
    }

    /// Fills the card with blocks as long as it has room for one. A heavy view (the
    /// Mandelbrot picture, say) slows the loop down; the next call then writes the blocks
    /// that are missing, like the DOS edition refills the blocks its DMA has consumed. An
    /// error stops the burst; the loop simply tries again on its next turn.
    fn write_audio(&mut self) {
        loop {
            let avail = unsafe { snd_pcm_avail_update(self.pcm) };
            if avail < 0 {
                self.pcm_error(avail as c_int);
                return;
            }
            if (avail as usize) < BLOCK {
                return;
            }
            if !self.fill_block() {
                return;
            }
        }
    }

    /// Recovers the card from an error (`err`, a negative ALSA number) and gets it running
    /// again. After an underrun the card sits prepared but not started, and its writes then
    /// pile up unheard for ever, so any state but running is prepared and started here.
    fn pcm_error(&mut self, err: c_int) {
        unsafe { snd_pcm_recover(self.pcm, err, 1) };
        if unsafe { snd_pcm_state(self.pcm) } != SND_PCM_STATE_RUNNING {
            unsafe { snd_pcm_prepare(self.pcm) };
            unsafe { snd_pcm_start(self.pcm) };
        }
    }

    /// Renders (or silence, when paused) one block, applies the volume, writes it to the
    /// card and captures it for the renderer; `false` when the card rejected the block.
    fn fill_block(&mut self) -> bool {
        if self.paused {
            // silence, so the clock of the display keeps running (like the DOS edition)
            for s in self.sbuf.iter_mut() {
                *s = 0;
            }
            return self.write_samples(BLOCK);
        }
        let mix = mp_render(BLOCK);
        let g = self.gain;
        let src = unsafe { core::slice::from_raw_parts(mix, BLOCK * 2) };
        for (o, s) in self.sbuf.iter_mut().zip(src) {
            let v = (*s * g).clamp(-1.0, 1.0);
            *o = (v * 32767.0) as i16;
        }
        if !self.write_samples(BLOCK) {
            return false;
        }
        // every block is a renderer slot of its own (the ring holds eight of them)
        self.capture(mix);
        self.commit_pending();
        true
    }

    /// Writes one block of the sample buffer (frames, not bytes) to the card.
    fn write_samples(&mut self, frames: usize) -> bool {
        let mut done = 0usize;
        while done < frames {
            let r = unsafe {
                snd_pcm_writei(
                    self.pcm,
                    self.sbuf[done * 2..].as_ptr().cast(),
                    (frames - done) as SndUframes,
                )
            };
            if r < 0 {
                self.pcm_error(r as c_int);
                return false;
            }
            done += r as usize;
        }
        self.written += done as u64;
        true
    }

    /// The block's channel scopes and master signal, and the song position, for the next
    /// renderer slot (like a worklet message).
    fn capture(&mut self, mix: *const f32) {
        let nch = core::cmp::min(mp_num_channels() as usize, 8);
        let ch = mp_channels_ptr();
        let src = unsafe { core::slice::from_raw_parts(ch, nch * 1024) };
        self.pending[..nch * 1024].copy_from_slice(src);
        let m = unsafe { core::slice::from_raw_parts(mix, 1024 * 2) };
        for i in 0..1024 {
            self.pending[nch * 1024 + i] = m[i * 2];
            self.pending[(nch + 1) * 1024 + i] = m[i * 2 + 1];
        }
        self.pend_meta = [
            mp_order(),
            mp_row(),
            mp_pattern(),
            mp_speed(),
            mp_tempo(),
            nch as u32,
            // the card clock (the time this block starts in the frames handed to the
            // card), the same clock as the display (audio_ms): it runs through pauses,
            // while a content clock stops and ages every history row out of the 3D view
            (((self.written - BLOCK as u64) * 1000) / RATE as u64) as u32,
        ];
    }

    /// Copies the captured block into a renderer slot and commits it.
    fn commit_pending(&mut self) {
        let nch = self.pend_meta[5] as usize;
        let slot = vis_slot_ptr() as usize;
        for i in 0..(nch + 2) * 1024 {
            unsafe { *((slot + i * 4) as *mut f32) = self.pending[i] };
        }
        // the FFT is only worth it for the views that show the spectrum (spectrum, cube,
        // lake), and there a new one every other slot; the others get silence
        let off = vis_spec_offset() as usize;
        let view = vis_current_view();
        if view == 2 || view == 3 || view == 5 {
            self.spec_turn = !self.spec_turn;
            if self.spec_turn || self.spec.is_empty() {
                let sp = mp_spectrum(4096);
                self.spec.resize(2049, 0.0);
                self.spec
                    .copy_from_slice(unsafe { core::slice::from_raw_parts(sp, 2049) });
            }
            for i in 0..2049 {
                unsafe { *((slot + (off + i) * 4) as *mut f32) = self.spec[i] };
            }
        } else {
            for i in 0..2049 {
                unsafe { *((slot + (off + i) * 4) as *mut f32) = 0.0 };
            }
        }
        vis_commit(
            self.pend_meta[6] as f64,
            self.pend_meta[0],
            self.pend_meta[1],
            self.pend_meta[2],
            self.pend_meta[3],
            self.pend_meta[4],
            self.pend_meta[5],
            RATE as f64,
        );
    }

    /// The time of the audio being heard (ms since the start): the frames handed to the
    /// card minus the ones still in it; never runs backwards.
    fn audio_ms(&mut self) -> f64 {
        let mut delay: SndSframes = 0;
        let heard = if unsafe { snd_pcm_delay(self.pcm, &mut delay) } == 0 && delay > 0 {
            self.written.saturating_sub(delay as u64)
        } else {
            self.written
        };
        let t = heard as f64 * 1000.0 / RATE as f64;
        if t > self.last_ms {
            self.last_ms = t;
        }
        self.last_ms
    }

    /// (Re)creates the conversion buffer and the XImage for a window of w x h.
    fn make_image(&mut self, w: i32, h: i32) {
        unsafe {
            if !self.img.is_null() {
                // destroys the old image and frees its buffer (Xlib owns it)
                XDestroyImage(self.img);
            }
            let mut buf = vec![0u32; (w as usize) * (h as usize)];
            self.xbuf = buf.as_mut_ptr();
            std::mem::forget(buf);
            self.img = XCreateImage(
                self.disp,
                self.visual,
                self.depth,
                Z_PIXMAP,
                0,
                self.xbuf.cast(),
                w,
                h,
                32,
                w * 4,
            );
        }
        self.img_w = w;
        self.img_h = h;
    }

    /// Draws one frame: the renderer, the pixel conversion and the blit. The renderer
    /// clamps the frame to its buffer; when the window is bigger than that, the
    /// conversion scales the frame up to the window (nearest neighbour), the way the
    /// browser edition stretches its canvas.
    fn present(&mut self, now: f64) {
        let fb = vis_frame(now, self.win_w, self.win_h, 1.0);
        let w = vis_width();
        let h = vis_height();
        let dw = (self.win_w as usize).max(1);
        let dh = (self.win_h as usize).max(1);
        if dw != self.img_w as usize || dh != self.img_h as usize {
            self.make_image(self.win_w.max(1), self.win_h.max(1));
        }
        let src = unsafe { core::slice::from_raw_parts(fb, (w as usize) * (h as usize)) };
        let dst = unsafe { core::slice::from_raw_parts_mut(self.xbuf, dw * dh) };
        if (w as usize, h as usize) == (dw, dh) {
            for (o, p) in dst.iter_mut().zip(src) {
                // the renderer's pixels are 0xaa_bb_gg_rr, X11 TrueColor wants
                // 0x00_rr_gg_bb: swapping brings the red byte up top, shifting drops
                // the alpha
                *o = p.swap_bytes() >> 8;
            }
        } else {
            // nearest neighbour: one source column and row per destination one
            let cx: Vec<usize> = (0..dw).map(|x| x * w as usize / dw).collect();
            for (y, row) in dst.chunks_mut(dw).enumerate() {
                let srow = &src[(y * h as usize / dh) * (w as usize)..];
                for (o, &sx) in row.iter_mut().zip(&cx) {
                    *o = srow[sx].swap_bytes() >> 8;
                }
            }
        }
        unsafe {
            XPutImage(
                self.disp,
                self.win,
                self.gc,
                self.img,
                0,
                0,
                0,
                0,
                self.win_w as c_uint,
                self.win_h as c_uint,
            );
            XFlush(self.disp);
        }
    }
}

/// The text of an ALSA error number.
fn snd_str(err: c_int) -> String {
    let p = unsafe { snd_strerror(err) };
    if p.is_null() {
        return format!("error {err}");
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let song = args
        .next()
        .unwrap_or_else(|| "www/drozerix_-_neon_techno.mod".to_string());
    let width: i32 = args
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1280)
        .max(1);
    let height: i32 = args
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(800)
        .max(1);

    // RTRACK with T<n>: quit after n seconds of playback (the hook of the other editions)
    let mut quit_ms = 0.0f64;
    if let Ok(v) = std::env::var("RTRACK") {
        let b = v.as_bytes();
        if b.len() > 1 && (b[0] == b'T' || b[0] == b't') {
            if let Ok(n) = v[1..].parse::<f64>() {
                quit_ms = n * 1000.0;
            }
        }
    }

    // The player reads the song where it lies, so the bytes stay alive for the whole run.
    let bytes = match std::fs::read(&song) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rustracker: cannot read {song}: {e}");
            std::process::exit(1);
        }
    };
    let nch = unsafe { mp_load_ptr(bytes.as_ptr(), bytes.len(), RATE as f32) };
    if nch <= 0 {
        eprintln!("rustracker: cannot load {song} (error {nch})");
        std::process::exit(1);
    }

    let disp = unsafe { XOpenDisplay(core::ptr::null()) };
    if disp.is_null() {
        eprintln!("rustracker: cannot open the X display (is DISPLAY set?)");
        std::process::exit(1);
    }
    let screen = unsafe { XDefaultScreen(disp) };
    let root = unsafe { XRootWindow(disp, screen) };
    let visual = unsafe { XDefaultVisual(disp, screen) };
    let depth = unsafe { XDefaultDepth(disp, screen) };
    let black = unsafe { XBlackPixel(disp, screen) };
    let win = unsafe {
        XCreateSimpleWindow(
            disp,
            root,
            0,
            0,
            width as c_uint,
            height as c_uint,
            0,
            black,
            black,
        )
    };
    let title = CString::new("Rustracker").unwrap();
    unsafe { XStoreName(disp, win, title.as_ptr()) };
    let cname = CString::new("rustracker").unwrap();
    let clss = CString::new("Rustracker").unwrap();
    let class = XClassHint {
        res_name: cname.as_ptr().cast_mut(),
        res_class: clss.as_ptr().cast_mut(),
    };
    unsafe { XSetClassHint(disp, win, &class) };
    let mut wm_delete = [atom(disp, "WM_DELETE_WINDOW")];
    let wm_protocols = atom(disp, "WM_PROTOCOLS");
    unsafe { XSetWMProtocols(disp, win, wm_delete.as_mut_ptr(), 1) };
    let mask = KEY_PRESS_MASK | BUTTON_PRESS_MASK | EXPOSURE_MASK | STRUCTURE_NOTIFY_MASK;
    unsafe { XSelectInput(disp, win, mask) };
    unsafe { XMapWindow(disp, win) };
    let gc = unsafe { XCreateGC(disp, win, 0, core::ptr::null_mut()) };

    let mut pcm: *mut SndPcm = core::ptr::null_mut();
    let dev = CString::new("default").unwrap();
    let err = unsafe { snd_pcm_open(&mut pcm, dev.as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) };
    if err < 0 {
        eprintln!("rustracker: cannot open the sound card: {}", snd_str(err));
        std::process::exit(1);
    }
    let err = unsafe {
        snd_pcm_set_params(
            pcm,
            SND_PCM_FORMAT_S16_LE,
            SND_PCM_ACCESS_RW_INTERLEAVED,
            2,
            RATE,
            1,
            LATENCY_US,
        )
    };
    if err < 0 {
        eprintln!(
            "rustracker: cannot set the sound parameters: {}",
            snd_str(err)
        );
        std::process::exit(1);
    }
    // The card sits in PREPARED after set_params and the writes do not start it on
    // their own, so start it here; the loop below fills the buffer right away.
    let err = unsafe { snd_pcm_start(pcm) };
    if err < 0 {
        eprintln!("rustracker: cannot start the sound card: {}", snd_str(err));
        std::process::exit(1);
    }

    let mut app = App {
        disp,
        root,
        win,
        gc,
        visual,
        depth,
        img: core::ptr::null_mut(),
        img_w: 0,
        img_h: 0,
        xbuf: core::ptr::null_mut(),
        win_w: width,
        win_h: height,
        wm_delete: wm_delete[0],
        wm_protocols,
        net_state: atom(disp, "_NET_WM_STATE"),
        net_full: atom(disp, "_NET_WM_STATE_FULLSCREEN"),
        pcm,
        sbuf: vec![0i16; BLOCK * 2],
        written: 0,
        last_ms: 0.0,
        paused: false,
        volume: VOL_MAX,
        gain: 1.0,
        fullscreen: false,
        pending: vec![0.0; (8 + 2) * 1024],
        pend_meta: [0; 7],
        spec_turn: false,
        spec: Vec::new(),
        quit: false,
    };

    // start like the other editions: the song plays from the beginning
    vis_event(2);
    vis_set_playing(1);

    let frame = Duration::from_secs_f64(FRAME_MS / 1000.0);
    let mut next = Instant::now() + frame;
    let mut first = true;
    let mut bench_prev = 0u32;
    while !app.quit {
        app.pump();
        if app.quit {
            break;
        }
        app.write_audio();
        let now = app.audio_ms();
        if quit_ms > 0.0 && now >= quit_ms {
            break;
        }
        // the benchmark result goes to stdout when it appears
        let st = vis_bench_state();
        if st == 2 && bench_prev != 2 {
            let txt = vis_bench_text();
            let len = vis_bench_len() as usize;
            if !txt.is_null() && len > 0 {
                let s = unsafe { core::slice::from_raw_parts(txt, len) };
                println!("{}", String::from_utf8_lossy(s));
            }
        }
        bench_prev = st;
        app.present(now);
        if first {
            // coarse voxels (the renderer sets its defaults on the first frame)
            vis_set_fine(0);
            first = false;
        }
        let t = Instant::now();
        if next <= t {
            next = t + frame;
        } else {
            std::thread::sleep(next - t);
        }
    }

    unsafe {
        snd_pcm_close(app.pcm);
        XFreeGC(app.disp, app.gc);
        XCloseDisplay(app.disp);
    }
}

/// An atom by name (interned once).
fn atom(disp: *mut XDisplay, name: &str) -> XAtom {
    let c = CString::new(name).unwrap();
    unsafe { XInternAtom(disp, c.as_ptr(), 0) }
}
