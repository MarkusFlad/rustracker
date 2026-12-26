//! Sound through ALSA. `libasound.so.2` is loaded when the program starts (`dlopen`), so
//! the program builds and runs without it, just silently. Through the library the program
//! reaches the device "default": on today's desktops PipeWire or PulseAudio behind ALSA's
//! plugin, otherwise the sound card itself.
//!
//! Only the simple part of the API is used: `snd_pcm_set_params` chooses 16-bit stereo and
//! the latency, `snd_pcm_avail_update` says how much fits, `snd_pcm_writei` writes and
//! `snd_pcm_delay` how long it takes until the last frame written is heard.

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};

extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(h: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

type Pcm = c_void;

/// An open playback device.
pub struct Alsa {
    pcm: *mut Pcm,
    writei: unsafe extern "C" fn(*mut Pcm, *const c_void, c_ulong) -> c_long,
    avail: unsafe extern "C" fn(*mut Pcm) -> c_long,
    delay: unsafe extern "C" fn(*mut Pcm, *mut c_long) -> c_int,
    recover: unsafe extern "C" fn(*mut Pcm, c_int, c_int) -> c_int,
    drain: unsafe extern "C" fn(*mut Pcm) -> c_int,
    close: unsafe extern "C" fn(*mut Pcm) -> c_int,
    strerror: unsafe extern "C" fn(c_int) -> *const c_char,
    /// Buffer underruns survived (the device ran dry).
    pub underruns: u32,
}

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_FORMAT_S16_LE: c_int = 2;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
const RTLD_NOW: c_int = 2;
const EPIPE: c_long = 32;

/// A function of the library, or an error naming it.
unsafe fn sym<T>(lib: *mut c_void, name: &CStr) -> Result<T, String> {
    let p = dlsym(lib, name.as_ptr());
    if p.is_null() {
        return Err(format!("libasound has no {}", name.to_string_lossy()));
    }
    Ok(std::mem::transmute_copy(&p))
}

impl Alsa {
    /// Opens `device` for 16-bit stereo at `rate` Hz with about `latency_ms` of buffer.
    pub fn open(device: &str, rate: u32, latency_ms: u32) -> Result<Alsa, String> {
        unsafe {
            let lib = dlopen(c"libasound.so.2".as_ptr(), RTLD_NOW);
            if lib.is_null() {
                let e = dlerror();
                let why = if e.is_null() {
                    "not found".into()
                } else {
                    CStr::from_ptr(e).to_string_lossy()
                };
                return Err(format!("no libasound.so.2 ({why})"));
            }
            let open: unsafe extern "C" fn(*mut *mut Pcm, *const c_char, c_int, c_int) -> c_int =
                sym(lib, c"snd_pcm_open")?;
            let set_params: unsafe extern "C" fn(
                *mut Pcm,
                c_int,
                c_int,
                c_uint,
                c_uint,
                c_int,
                c_uint,
            ) -> c_int = sym(lib, c"snd_pcm_set_params")?;
            let mut a = Alsa {
                pcm: std::ptr::null_mut(),
                writei: sym(lib, c"snd_pcm_writei")?,
                avail: sym(lib, c"snd_pcm_avail_update")?,
                delay: sym(lib, c"snd_pcm_delay")?,
                recover: sym(lib, c"snd_pcm_recover")?,
                drain: sym(lib, c"snd_pcm_drain")?,
                close: sym(lib, c"snd_pcm_close")?,
                strerror: sym(lib, c"snd_strerror")?,
                underruns: 0,
            };
            let name = std::ffi::CString::new(device).map_err(|e| e.to_string())?;
            let r = open(&mut a.pcm, name.as_ptr(), SND_PCM_STREAM_PLAYBACK, 0);
            if r < 0 {
                return Err(format!("{device}: {}", a.error(r)));
            }
            let r = set_params(
                a.pcm,
                SND_PCM_FORMAT_S16_LE,
                SND_PCM_ACCESS_RW_INTERLEAVED,
                2,
                rate,
                1, // let ALSA resample if the device cannot do `rate`
                latency_ms * 1000,
            );
            if r < 0 {
                let e = a.error(r);
                (a.close)(a.pcm);
                a.pcm = std::ptr::null_mut();
                return Err(format!("{device}: {e}"));
            }
            Ok(a)
        }
    }

    fn error(&self, e: c_int) -> String {
        unsafe {
            CStr::from_ptr((self.strerror)(e))
                .to_string_lossy()
                .into_owned()
        }
    }

    /// Frames that can be written now without waiting.
    pub fn room(&mut self) -> usize {
        let n = unsafe { (self.avail)(self.pcm) };
        if n < 0 {
            self.recover_from(n);
            return 0;
        }
        n as usize
    }

    /// Writes interleaved stereo frames (all of them, unless the device fails).
    pub fn write(&mut self, s: &[i16]) {
        let mut o = 0;
        let frames = s.len() / 2;
        while o < frames {
            let n = unsafe {
                (self.writei)(
                    self.pcm,
                    s[2 * o..].as_ptr() as *const c_void,
                    (frames - o) as c_ulong,
                )
            };
            if n < 0 {
                if !self.recover_from(n) {
                    return;
                }
                continue;
            }
            o += n as usize;
        }
    }

    /// After an error: the device starts again (true), or cannot (false).
    fn recover_from(&mut self, n: c_long) -> bool {
        if n == -EPIPE {
            self.underruns += 1;
        }
        unsafe { (self.recover)(self.pcm, n as c_int, 1) >= 0 }
    }

    /// Frames written but not yet heard.
    pub fn delay(&mut self) -> usize {
        let mut d: c_long = 0;
        if unsafe { (self.delay)(self.pcm, &mut d) } < 0 || d < 0 {
            return 0;
        }
        d as usize
    }
}

impl Drop for Alsa {
    fn drop(&mut self) {
        if !self.pcm.is_null() {
            unsafe {
                (self.drain)(self.pcm);
                (self.close)(self.pcm);
            }
        }
    }
}
