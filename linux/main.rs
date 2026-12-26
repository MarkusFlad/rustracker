//! Rustracker for Linux: the framebuffer renderer of the browser edition in an X11 window,
//! with sound through ALSA. No libraries beyond Rust's own: the X11 protocol is spoken
//! directly over the display's socket (`x11.rs`), and `libasound` is loaded at run time
//! (`alsa.rs`), so without it the program just plays silently.
//!
//! The main loop does what the browser's page and AudioWorklet do: it mixes the song in
//! blocks of 1024 frames whenever ALSA has room, hands every block (channel signals, mix,
//! spectrum) to the renderer with the time it will be heard, and draws a frame about 60
//! times a second. Keys and the mouse go to the renderer as in the browser.

#[cfg(target_os = "linux")]
mod alsa;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The Linux edition of Rustracker needs Linux (X11 and ALSA).");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
fn main() {
    let code = match linux::run() {
        Ok(()) => 0,
        Err(e) => {
            linux::log(&format!("Error: {e}"));
            1
        }
    };
    std::process::exit(code);
}

#[cfg(target_os = "linux")]
mod linux {
    use crate::alsa::Alsa;
    use crate::x11::{Event, X11};
    use modplayer::api::*;
    use modplayer::vis::{
        ACT_BENCH, ACT_FULLSCREEN, ACT_LOOP, ACT_PLAY, ACT_SEEK, ACT_STOP, FB_PIXELS,
    };
    use std::time::Instant;

    /// The default song: "Neon Techno" by Drozerix (public domain), as in the other editions.
    const SONG: &[u8] = include_bytes!("../www/drozerix_-_neon_techno.mod");
    const RATE: u32 = 44100;
    /// Frames per block, as in the browser's worklet.
    const BLOCK: usize = 1024;
    /// How much sound ALSA holds (and the program mixes ahead without ALSA).
    const LATENCY_MS: u32 = 100;
    /// Volume steps: 16 is the browser's level, each step 2.5 dB quieter, 0 silent.
    const VOL_MAX: u32 = 16;
    /// Widest frame of the renderer (`MAXW` in src/vis.rs).
    const MAX_W: usize = 1920;

    const HELP: &str = "\
Rustracker for Linux: plays a ProTracker MOD with visualisations in an X11 window.

Usage: rustracker [SONG.MOD] [options]
  --size WxH     window size (default 1280x800)
  --fullscreen   start in fullscreen
  --fps N        frames per second (default 60)
  --device NAME  ALSA device (default \"default\")
  --no-sound     play without sound
  --no-shm       send frames with PutImage instead of shared memory (MIT-SHM)
  --bench [S]    start the benchmark, S seconds per scene (default 15)
  --seconds S    quit after S seconds
Keys: Esc/Q quit, Space pause, S stop, Left/Right position, Up/Down (+/-) volume,
      V view, 3 spectrum 2D/3D, P colours, R voxels coarse/fine, F view only
      (fullscreen), F11 fullscreen, L loop, B benchmark. Mouse: the buttons and the
      position list as in the browser, the wheel sets the volume.";

    /// Writes a line of the log (stdout, at once).
    pub fn log(s: &str) {
        use std::io::Write;
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{s}");
        let _ = o.flush();
    }

    struct Options {
        song: Option<String>,
        size: (u16, u16),
        fullscreen: bool,
        fps: f64,
        device: String,
        sound: bool,
        shm: bool,
        bench: Option<f64>,
        seconds: Option<f64>,
    }

    fn options() -> Result<Options, String> {
        let mut o = Options {
            song: None,
            size: (1280, 800),
            fullscreen: false,
            fps: 60.0,
            device: "default".into(),
            sound: true,
            shm: true,
            bench: None,
            seconds: None,
        };
        let a: Vec<String> = std::env::args().skip(1).collect();
        let mut i = 0;
        let num = |i: usize, what: &str| -> Result<f64, String> {
            a.get(i)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| *v > 0.0)
                .ok_or(format!("{what} needs a number"))
        };
        while i < a.len() {
            match a[i].as_str() {
                "-h" | "--help" => {
                    println!("{HELP}");
                    std::process::exit(0);
                }
                "--size" => {
                    let s = a.get(i + 1).ok_or("--size needs WxH")?;
                    let (w, h) = s.split_once('x').ok_or("--size needs WxH")?;
                    o.size = (
                        w.parse().map_err(|_| "bad width")?,
                        h.parse().map_err(|_| "bad height")?,
                    );
                    i += 1;
                }
                "--fullscreen" => o.fullscreen = true,
                "--fps" => {
                    o.fps = num(i + 1, "--fps")?;
                    i += 1;
                }
                "--device" => {
                    o.device = a.get(i + 1).ok_or("--device needs a name")?.clone();
                    i += 1;
                }
                "--no-sound" => o.sound = false,
                "--no-shm" => o.shm = false,
                "--bench" => {
                    o.bench = Some(match a.get(i + 1).and_then(|s| s.parse::<f64>().ok()) {
                        Some(s) => {
                            i += 1;
                            s.max(1.0)
                        }
                        None => 15.0,
                    });
                }
                "--seconds" => {
                    o.seconds = Some(num(i + 1, "--seconds")?);
                    i += 1;
                }
                s if s.starts_with('-') => return Err(format!("unknown option {s} (see --help)")),
                s => o.song = Some(s.to_string()),
            }
            i += 1;
        }
        Ok(o)
    }

    /// Everything the main loop keeps.
    struct App {
        x: X11,
        alsa: Option<Alsa>,
        start: Instant,
        playing: bool,
        looping: bool,
        loops_seen: u32,
        volume: u32,
        channels: usize,
        /// Window size and how the frame sits in it.
        win: (usize, usize),
        scale: usize,
        frame: (usize, usize),
        css: f64,
        dpi: f64,
        /// Draw everything in the next frame (new size, exposed, first frame).
        full: bool,
        /// Without ALSA: the time up to which blocks are mixed.
        mixed_ms: f64,
        /// Samples of the last block not yet in ALSA's buffer, from `pcm_off` on.
        pcm_off: usize,
        blocks: u64,
        frames: u64,
        clicks: u32,
        window_full: bool,
        quit: bool,
        pcm: Vec<i16>,
    }

    impl App {
        fn now(&self) -> f64 {
            self.start.elapsed().as_secs_f64() * 1000.0
        }

        /// Frame size and enlargement for the window: the window's size, or a half, a third
        /// ... of it if the renderer's framebuffer cannot hold it; text as large as on a
        /// screen with `dpi` dots per inch in a browser at 100 %.
        fn layout(&mut self, w: usize, h: usize) {
            let (w, h) = (w.max(320), h.max(200));
            let mut k = 1;
            while (w / k) * (h / k) > FB_PIXELS || w / k > MAX_W {
                k += 1;
            }
            self.win = (w, h);
            self.scale = k;
            self.frame = (w / k, h / k);
            self.css = (self.dpi / 96.0 / k as f64).max(0.5);
            self.full = true;
            log(&format!(
                "Window {w} x {h}, picture {} x {} enlarged {k} times",
                w / k,
                h / k
            ));
        }

        /// Mixes the next block (or silence when paused) and gives it to the renderer to be
        /// shown at `heard` ms; returns the samples for ALSA.
        fn block(&mut self, heard: f64) {
            self.pcm.clear();
            if !self.playing {
                self.pcm.resize(2 * BLOCK, 0);
                return;
            }
            let mix = unsafe { std::slice::from_raw_parts(mp_render(BLOCK), 2 * BLOCK) };
            let chans = mp_channels_ptr();
            let spec = mp_spectrum(4096);
            let n = self.channels.min(8);
            let slot = vis_slot_ptr();
            unsafe {
                std::ptr::copy_nonoverlapping(chans, slot, n * BLOCK);
                for i in 0..BLOCK {
                    *slot.add(n * BLOCK + i) = mix[2 * i];
                    *slot.add((n + 1) * BLOCK + i) = mix[2 * i + 1];
                }
                if !spec.is_null() {
                    std::ptr::copy_nonoverlapping(spec, slot.add(vis_spec_offset() as usize), 2049);
                }
            }
            vis_commit(
                heard,
                mp_order(),
                mp_row(),
                mp_pattern(),
                mp_speed(),
                mp_tempo(),
                n as u32,
                RATE as f64,
            );
            let g = self.gain() * 32767.0;
            self.pcm
                .extend(mix.iter().map(|&v| (v * g).clamp(-32768.0, 32767.0) as i16));
            self.blocks += 1;
            // the song ended: without LOOP stop there, as the browser does (not during the
            // benchmark, which needs it to play on)
            if mp_loops() != self.loops_seen {
                self.loops_seen = mp_loops();
                if !self.looping && vis_bench_state() != 1 {
                    self.playing = false;
                    vis_set_playing(0);
                    vis_event(1);
                }
            }
        }

        fn gain(&self) -> f32 {
            if self.volume == 0 {
                0.0
            } else {
                10f32.powf((self.volume as f32 - VOL_MAX as f32) * 2.5 / 20.0)
            }
        }

        /// Keeps the sound going: fills ALSA's buffer, or without ALSA mixes ahead of the
        /// clock, so that the renderer always has the blocks about to be heard. ALSA gets
        /// as much as fits, also part of a block: the device only starts once its buffer is
        /// full, and that need not be a whole number of blocks.
        fn audio(&mut self) {
            let now = self.now();
            if let Some(mut a) = self.alsa.take() {
                loop {
                    let room = a.room();
                    if room == 0 {
                        break;
                    }
                    if self.pcm_off >= self.pcm.len() {
                        // a new block, heard after everything ALSA holds
                        let heard = now + a.delay() as f64 * 1000.0 / RATE as f64;
                        self.block(heard);
                        self.pcm_off = 0;
                    }
                    let n = room.min((self.pcm.len() - self.pcm_off) / 2);
                    a.write(&self.pcm[self.pcm_off..self.pcm_off + 2 * n]);
                    self.pcm_off += 2 * n;
                }
                self.alsa = Some(a);
            } else {
                if self.mixed_ms < now {
                    self.mixed_ms = now; // after a pause in the program (or at the start)
                }
                while self.mixed_ms < now + LATENCY_MS as f64 {
                    let t = self.mixed_ms;
                    self.block(t);
                    self.mixed_ms += BLOCK as f64 * 1000.0 / RATE as f64;
                }
            }
        }

        /// Carries out what the renderer asks for after a key or a click.
        fn act(&mut self, a: i32) {
            match a {
                ACT_PLAY => {
                    self.playing = !self.playing;
                    vis_set_playing(self.playing as i32);
                }
                ACT_STOP => {
                    self.playing = false;
                    mp_set_position(0);
                    vis_set_playing(0);
                    vis_event(2);
                }
                ACT_SEEK => {
                    mp_set_position(vis_action_arg() as u32);
                    vis_event(2);
                }
                ACT_LOOP => self.looping = vis_action_arg() != 0,
                ACT_FULLSCREEN => {
                    self.window_full = vis_action_arg() != 0;
                    let _ = self.x.fullscreen(self.window_full);
                }
                ACT_BENCH => {
                    mp_set_position(0);
                    vis_event(2);
                    self.playing = true;
                    vis_set_playing(1);
                }
                _ => {} // OPEN: there is no file dialog here
            }
        }

        fn volume_step(&mut self, up: bool) {
            if up && self.volume < VOL_MAX {
                self.volume += 1;
            } else if !up && self.volume > 0 {
                self.volume -= 1;
            }
            vis_volume(self.volume, VOL_MAX);
        }

        fn key(&mut self, k: u32) {
            match k {
                0xFF1B | 0x71 | 0x51 => self.quit = true, // Escape, q, Q
                0xFF51 | 0xFF53 => {
                    // Left, Right: previous, next position
                    let (o, n) = (mp_order(), mp_song_length());
                    let next = if k == 0xFF53 {
                        if o + 1 < n {
                            o + 1
                        } else {
                            0
                        }
                    } else {
                        o.saturating_sub(1)
                    };
                    mp_set_position(next);
                    vis_event(2);
                }
                0xFF52 | 0x2B | 0xFFAB => self.volume_step(true), // Up, +, keypad +
                0xFF54 | 0x2D | 0xFFAD => self.volume_step(false), // Down, -, keypad -
                0xFFC8 => {
                    // F11: the window alone in fullscreen, with bar and table
                    self.window_full = !self.window_full;
                    let _ = self.x.fullscreen(self.window_full);
                }
                0x20..=0x7E => {
                    let a = vis_key(k);
                    self.act(a);
                }
                _ => {}
            }
        }

        fn event(&mut self, e: Event) {
            match e {
                Event::Key(k) => self.key(k),
                Event::Button(1, x, y) => {
                    // window pixels to frame pixels
                    let (ox, oy) = self.origin();
                    let fx = (x - ox) / self.scale as i32;
                    let fy = (y - oy) / self.scale as i32;
                    if fx >= 0
                        && fy >= 0
                        && (fx as usize) < self.frame.0
                        && (fy as usize) < self.frame.1
                    {
                        self.clicks += 1;
                        let a = vis_pointer(fx, fy);
                        self.act(a);
                    }
                }
                Event::Button(4, ..) => self.volume_step(true),
                Event::Button(5, ..) => self.volume_step(false),
                Event::Button(..) => {}
                Event::Resize(w, h) => {
                    if (w as usize, h as usize) != self.win {
                        self.layout(w as usize, h as usize);
                    }
                }
                Event::Expose => self.full = true,
                Event::Close => self.quit = true,
            }
        }

        /// Where the picture starts in the window (centred, black around it).
        fn origin(&self) -> (i32, i32) {
            let (w, h) = (
                vis_width().max(1) as usize * self.scale,
                vis_height().max(1) as usize * self.scale,
            );
            (
                (self.win.0.saturating_sub(w) / 2) as i32,
                (self.win.1.saturating_sub(h) / 2) as i32,
            )
        }

        /// Draws a frame and puts the parts that changed into the window.
        fn draw(&mut self) -> Result<(), String> {
            let now = self.now();
            let p = vis_frame(now, self.frame.0 as i32, self.frame.1 as i32, self.css);
            let (fw, fh) = (vis_width() as usize, vis_height() as usize);
            let px = unsafe { std::slice::from_raw_parts(p, fw * fh) };
            let k = self.scale;
            let mut rects: Vec<(usize, usize, usize, usize)> = Vec::new();
            if self.full {
                self.x.clear()?;
                rects.push((0, 0, fw * k, fh * k));
                self.full = false;
            } else {
                for i in 0..vis_dirty_count() {
                    let r = |c| vis_dirty_rect(i, c).max(0) as usize;
                    let (x, y, w, h) = (r(0), r(1), r(2), r(3));
                    let (w, h) = (w.min(fw.saturating_sub(x)), h.min(fh.saturating_sub(y)));
                    if w > 0 && h > 0 {
                        rects.push((x * k, y * k, w * k, h * k));
                    }
                }
            }
            let (ox, oy) = self.origin();
            // RGBA from the renderer into the window's BGRX, enlarged k times
            let mut fill = |out: &mut [u32], y: usize, x0: usize| {
                let row = &px[(y / k) * fw..(y / k + 1) * fw];
                for (i, o) in out.iter_mut().enumerate() {
                    let c = row[(x0 + i) / k];
                    *o = ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF);
                }
            };
            self.x.put(fw * k, fh * k, ox, oy, &rects, &mut fill)?;
            self.frames += 1;
            Ok(())
        }
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    extern "C" {
        fn poll(fds: *mut PollFd, n: u64, timeout_ms: i32) -> i32;
    }

    pub fn run() -> Result<(), String> {
        let opt = options()?;
        log("RUSTRACKER for Linux");
        let song = match &opt.song {
            Some(p) => std::fs::read(p).map_err(|e| format!("{p}: {e}"))?,
            None => SONG.to_vec(),
        };
        if song.len() > mp_mod_capacity() {
            return Err("the song is larger than 4 MB".into());
        }
        unsafe { std::ptr::copy_nonoverlapping(song.as_ptr(), mp_mod_buffer(), song.len()) };
        let ch = mp_load(song.len(), RATE as f32);
        if ch <= 0 {
            return Err(format!("not a MOD the player knows (error {ch})"));
        }
        let title: String = song[..20.min(song.len())]
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as char)
            .collect();
        log(&format!(
            "Song \"{}\", {} bytes, {ch} channels",
            title.trim(),
            song.len()
        ));
        vis_event(2);

        let mut x = X11::connect()?;
        let dpi = if x.screen_mm > 0 {
            x.screen_w as f64 * 25.4 / x.screen_mm as f64
        } else {
            96.0
        };
        let (w, h) = (
            opt.size.0.min(x.screen_w).max(320),
            opt.size.1.min(x.screen_h).max(200),
        );
        x.open_window(w, h, "Rustracker", opt.shm)?;
        log(&format!(
            "X11: screen {} x {} ({:.0} dpi), window {:#010x}, frames through {}",
            x.screen_w,
            x.screen_h,
            dpi,
            x.window,
            if x.uses_shm() { "MIT-SHM" } else { "PutImage" }
        ));
        let alsa = if opt.sound {
            match Alsa::open(&opt.device, RATE, LATENCY_MS) {
                Ok(a) => {
                    log(&format!("ALSA: {}, {RATE} Hz, {LATENCY_MS} ms", opt.device));
                    Some(a)
                }
                Err(e) => {
                    log(&format!(
                        "No sound ({e}): the system clock runs the display"
                    ));
                    None
                }
            }
        } else {
            log("No sound (--no-sound): the system clock runs the display");
            None
        };
        let mut app = App {
            x,
            alsa,
            start: Instant::now(),
            playing: true,
            looping: false,
            loops_seen: 0,
            volume: VOL_MAX,
            channels: ch as usize,
            win: (0, 0),
            scale: 1,
            frame: (0, 0),
            css: 1.0,
            dpi,
            full: true,
            mixed_ms: 0.0,
            pcm_off: 0,
            blocks: 0,
            frames: 0,
            clicks: 0,
            window_full: false,
            quit: false,
            pcm: Vec::with_capacity(2 * BLOCK),
        };
        app.layout(w as usize, h as usize);
        vis_set_playing(1);
        if opt.fullscreen {
            app.window_full = true;
            app.x.fullscreen(true)?;
        }
        if let Some(s) = opt.bench {
            vis_bench_start(s);
            app.act(ACT_BENCH);
        }
        let frame_ms = 1000.0 / opt.fps;
        let mut next_frame = 0.0;
        let mut bench_shown = true;
        while !app.quit {
            app.audio();
            while let Some(e) = app.x.poll()? {
                app.event(e);
            }
            let now = app.now();
            if let Some(s) = opt.seconds {
                if now >= s * 1000.0 {
                    break;
                }
            }
            let measuring = vis_bench_state() == 1;
            if measuring {
                // the benchmark: frames as fast as they come, their cost counts for MS
                let t0 = Instant::now();
                app.draw()?;
                vis_bench_cost(t0.elapsed().as_secs_f64() * 1000.0);
                bench_shown = false;
                next_frame = now + frame_ms;
            } else if now >= next_frame {
                app.draw()?;
                if vis_bench_state() == 2 && !bench_shown {
                    bench_shown = true;
                    let t = unsafe {
                        std::slice::from_raw_parts(vis_bench_text(), vis_bench_len() as usize)
                    };
                    log(&String::from_utf8_lossy(t).replace('\r', ""));
                }
                // keep the rhythm, but do not catch up after a long pause
                next_frame = if now - next_frame > 4.0 * frame_ms {
                    now + frame_ms
                } else {
                    next_frame + frame_ms
                };
            }
            if !measuring {
                // sleep until the next frame, at most 5 ms (the sound wants refilling), or an event
                let wait = (next_frame - app.now()).clamp(0.0, 5.0) as i32;
                let mut fd = PollFd {
                    fd: app.x.fd(),
                    events: 1,
                    revents: 0,
                };
                unsafe { poll(&mut fd, 1, wait) };
            }
        }
        let secs = app.now() / 1000.0;
        log(&format!(
            "Stopped after {:.1} s, {} blocks, {} frames ({:.1} per second){}",
            secs,
            app.blocks,
            app.frames,
            app.frames as f64 / secs.max(0.001),
            match &app.alsa {
                Some(a) => format!(", {} underruns", a.underruns),
                None => String::new(),
            }
        ));
        log(&format!(
            "Volume {} of {VOL_MAX}, mouse: {} clicks",
            app.volume, app.clicks
        ));
        if let Some((code, seq, major)) = app.x.error {
            log(&format!(
                "X11 error {code} for request {major} (sequence {seq})"
            ));
        }
        drop(app);
        log("Bye!");
        Ok(())
    }
}
