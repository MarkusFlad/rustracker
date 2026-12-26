//! A small X11 client, written against the protocol itself: no Xlib, no xcb. It connects
//! over the Unix socket of the display (or TCP), authenticates with the cookie from
//! `~/.Xauthority`, opens one window and puts finished frames into it, through shared memory
//! (MIT-SHM) where the server offers it, else with `PutImage` in strips. Events come back as
//! [`Event`]s.
//!
//! The protocol is little-endian here (the client chooses the byte order). Requests are
//! built in a byte vector and written in one go; replies, errors and events arrive on the same
//! socket and are told apart by their first byte.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

/// One connection to the X server with one window.
pub struct X11 {
    sock: Sock,
    /// Requests sent so far; replies and errors carry the low 16 bits.
    seq: u16,
    id_base: u32,
    id_next: u32,
    /// The lowest bit of the id mask: ids count up in its steps.
    id_step: u32,
    /// Largest request in bytes (without BIG-REQUESTS).
    max_request: usize,
    pub root: u32,
    pub screen_w: u16,
    pub screen_h: u16,
    /// Physical width of the screen in millimetres, as the server reports it.
    pub screen_mm: u16,
    pub depth: u8,
    /// The pixel layout: true for 32 bits per pixel with red in bits 16-23 (BGRX in memory).
    pub bgrx: bool,
    pub window: u32,
    gc: u32,
    min_keycode: u8,
    max_keycode: u8,
    keysyms_per_code: usize,
    keysyms: Vec<u32>,
    wm_protocols: u32,
    wm_delete: u32,
    net_wm_state: u32,
    net_wm_fullscreen: u32,
    /// Events read while waiting for a reply.
    pending: std::collections::VecDeque<[u8; 32]>,
    /// The first error seen (code, sequence, major opcode), for the log.
    pub error: Option<(u8, u16, u8)>,
    shm: Option<Shm>,
    /// Bytes not yet parsed.
    inbuf: Vec<u8>,
}

enum Sock {
    Unix(UnixStream),
    Tcp(std::net::TcpStream),
}

impl Sock {
    fn write_all(&mut self, b: &[u8]) -> std::io::Result<()> {
        match self {
            Sock::Unix(s) => s.write_all(b),
            Sock::Tcp(s) => s.write_all(b),
        }
    }
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Sock::Unix(s) => s.read(b),
            Sock::Tcp(s) => s.read(b),
        }
    }
    /// Reads what is there without waiting (the socket itself stays blocking, so that
    /// large requests are written whole).
    fn read_now(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = unsafe { recv(self.fd(), b.as_mut_ptr(), b.len(), MSG_DONTWAIT) };
        if n < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(n as usize)
    }
    fn fd(&self) -> i32 {
        use std::os::fd::AsRawFd;
        match self {
            Sock::Unix(s) => s.as_raw_fd(),
            Sock::Tcp(s) => s.as_raw_fd(),
        }
    }
}

/// A shared memory segment attached on both sides.
struct Shm {
    seg: u32,
    id: i32,
    ptr: *mut u8,
    bytes: usize,
    major: u8,
}

/// Writes the pixels of a row (y) from a column (x0) on into a buffer, as many as it holds.
pub type RowFill<'a> = dyn FnMut(&mut [u32], usize, usize) + 'a;

/// What the window reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// A key with its keysym (Latin-1 characters as themselves, 0xFFxx for the others).
    Key(u32),
    /// A mouse button pressed at (x, y) in window pixels: 1 left, 2 middle, 3 right, 4/5 wheel.
    Button(u8, i32, i32),
    /// The window has a new size.
    Resize(u32, u32),
    /// Part of the window must be drawn again.
    Expose,
    /// The window manager asks to close the window.
    Close,
}

// requests
const CREATE_WINDOW: u8 = 1;
const MAP_WINDOW: u8 = 8;
const INTERN_ATOM: u8 = 16;
const CHANGE_PROPERTY: u8 = 18;
const SEND_EVENT: u8 = 25;
const GET_INPUT_FOCUS: u8 = 43;
const CREATE_GC: u8 = 55;
const PUT_IMAGE: u8 = 72;
const QUERY_EXTENSION: u8 = 98;
const GET_KEYBOARD_MAPPING: u8 = 101;
// predefined atoms
const ATOM_ATOM: u32 = 4;
const ATOM_STRING: u32 = 31;
const ATOM_WM_NAME: u32 = 39;
const ATOM_WM_CLASS: u32 = 67;
// event masks
const KEY_PRESS: u32 = 1;
const BUTTON_PRESS: u32 = 4;
const EXPOSURE: u32 = 0x8000;
const STRUCTURE_NOTIFY: u32 = 0x20000;

const MSG_DONTWAIT: i32 = 0x40;

extern "C" {
    fn recv(fd: i32, buf: *mut u8, len: usize, flags: i32) -> isize;
    fn shmget(key: i32, size: usize, flags: i32) -> i32;
    fn shmat(id: i32, addr: *const u8, flags: i32) -> *mut u8;
    fn shmdt(addr: *const u8) -> i32;
    fn shmctl(id: i32, cmd: i32, buf: *mut u8) -> i32;
}

fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

fn put16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn put32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn get16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn get32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Display number, screen and where to connect, from `DISPLAY` (":0", ":1.0",
/// "host:0", "unix:0").
fn parse_display(d: &str) -> Option<(String, u32, usize)> {
    let colon = d.rfind(':')?;
    let host = d[..colon].to_string();
    let rest = &d[colon + 1..];
    let (num, screen) = match rest.find('.') {
        Some(p) => (&rest[..p], rest[p + 1..].parse().ok()?),
        None => (rest, 0),
    };
    Some((host, num.parse().ok()?, screen))
}

/// The MIT-MAGIC-COOKIE-1 for display `num` from the Xauthority file: an entry for this
/// host (family Local), for any display of any host (FamilyWild), or the only cookie there.
fn cookie(num: u32) -> Option<Vec<u8>> {
    let path = std::env::var("XAUTHORITY")
        .ok()
        .or_else(|| std::env::var("HOME").ok().map(|h| h + "/.Xauthority"))?;
    let data = std::fs::read(path).ok()?;
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_default();
    let mut o = 0;
    let field = |o: &mut usize| -> Option<Vec<u8>> {
        if *o + 2 > data.len() {
            return None;
        }
        let n = u16::from_be_bytes([data[*o], data[*o + 1]]) as usize;
        *o += 2;
        if *o + n > data.len() {
            return None;
        }
        let f = data[*o..*o + n].to_vec();
        *o += n;
        Some(f)
    };
    let mut any = None;
    while o + 2 <= data.len() {
        let family = u16::from_be_bytes([data[o], data[o + 1]]);
        o += 2;
        let (addr, number, name, value) = (
            field(&mut o)?,
            field(&mut o)?,
            field(&mut o)?,
            field(&mut o)?,
        );
        if name != b"MIT-MAGIC-COOKIE-1" {
            continue;
        }
        let number_ok = number.is_empty() || number == num.to_string().as_bytes();
        if family == 0xFFFF || (family == 256 && addr == host.as_bytes() && number_ok) {
            return Some(value);
        }
        if number_ok {
            any = Some(value);
        }
    }
    any
}

impl X11 {
    /// Connects to the display in `DISPLAY` and reads the server's description.
    pub fn connect() -> Result<X11, String> {
        let d = std::env::var("DISPLAY").map_err(|_| "DISPLAY is not set".to_string())?;
        let (host, num, screen) = parse_display(&d).ok_or(format!("cannot read DISPLAY={d}"))?;
        let sock = if host.is_empty() || host == "unix" {
            let path = format!("/tmp/.X11-unix/X{num}");
            match UnixStream::connect(&path) {
                Ok(s) => Sock::Unix(s),
                Err(e) => {
                    // Linux also has the same name in the abstract namespace
                    use std::os::linux::net::SocketAddrExt;
                    let a = std::os::unix::net::SocketAddr::from_abstract_name(path.as_bytes())
                        .map_err(|_| format!("{path}: {e}"))?;
                    Sock::Unix(UnixStream::connect_addr(&a).map_err(|_| format!("{path}: {e}"))?)
                }
            }
        } else {
            Sock::Tcp(
                std::net::TcpStream::connect((host.as_str(), 6000 + num as u16))
                    .map_err(|e| format!("{host}:{}: {e}", 6000 + num))?,
            )
        };
        let mut x = X11 {
            sock,
            seq: 0,
            id_base: 0,
            id_next: 0,
            id_step: 1,
            max_request: 0,
            root: 0,
            screen_w: 0,
            screen_h: 0,
            screen_mm: 0,
            depth: 0,
            bgrx: false,
            window: 0,
            gc: 0,
            min_keycode: 8,
            max_keycode: 255,
            keysyms_per_code: 0,
            keysyms: Vec::new(),
            wm_protocols: 0,
            wm_delete: 0,
            net_wm_state: 0,
            net_wm_fullscreen: 0,
            pending: Default::default(),
            error: None,
            shm: None,
            inbuf: Vec::new(),
        };
        // connection setup: byte order 'l', protocol 11.0, the cookie if there is one
        let auth = cookie(num);
        let name: &[u8] = if auth.is_some() {
            b"MIT-MAGIC-COOKIE-1"
        } else {
            b""
        };
        let data = auth.unwrap_or_default();
        let mut r = vec![b'l', 0];
        put16(&mut r, 11);
        put16(&mut r, 0);
        put16(&mut r, name.len() as u16);
        put16(&mut r, data.len() as u16);
        put16(&mut r, 0);
        r.extend_from_slice(name);
        r.resize(pad4(r.len()), 0);
        r.extend_from_slice(&data);
        r.resize(pad4(r.len()), 0);
        x.sock.write_all(&r).map_err(|e| e.to_string())?;
        let mut head = [0u8; 8];
        x.read_exact(&mut head)?;
        let mut body = vec![0u8; get16(&head, 6) as usize * 4];
        x.read_exact(&mut body)?;
        if head[0] != 1 {
            let n = if head[0] == 0 {
                head[1] as usize
            } else {
                body.len()
            };
            let why = String::from_utf8_lossy(&body[..n.min(body.len())])
                .trim()
                .to_string();
            return Err(format!("the X server refused the connection: {why}"));
        }
        x.setup(&body, screen)?;
        Ok(x)
    }

    fn read_exact(&mut self, b: &mut [u8]) -> Result<(), String> {
        let mut o = 0;
        while o < b.len() {
            let n = self.sock.read(&mut b[o..]).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("the X server closed the connection".into());
            }
            o += n;
        }
        Ok(())
    }

    /// Reads the server description: ids, the screen, its depth and pixel format.
    fn setup(&mut self, b: &[u8], screen: usize) -> Result<(), String> {
        self.id_base = get32(b, 4);
        let id_mask = get32(b, 8);
        self.id_step = id_mask.isolate_lowest_one(); // the lowest bit of the mask
        self.id_next = self.id_step;
        let vendor_len = get16(b, 16) as usize;
        self.max_request = get16(b, 18) as usize * 4;
        let screens = b[20] as usize;
        let formats = b[21] as usize;
        self.min_keycode = b[26];
        self.max_keycode = b[27];
        let mut o = 32 + pad4(vendor_len);
        let mut bpp24 = 0;
        for _ in 0..formats {
            if b[o] == 24 {
                bpp24 = b[o + 1];
            }
            o += 8;
        }
        for s in 0..screens {
            let root = get32(b, o);
            let (w, h, mm) = (get16(b, o + 20), get16(b, o + 22), get16(b, o + 24));
            let visual = get32(b, o + 32);
            let depth = b[o + 38];
            let ndepths = b[o + 39] as usize;
            o += 40;
            let mut red = 0;
            for _ in 0..ndepths {
                let nvis = get16(b, o + 2) as usize;
                o += 8;
                for _ in 0..nvis {
                    if get32(b, o) == visual {
                        red = get32(b, o + 8);
                    }
                    o += 24;
                }
            }
            if s == screen {
                self.root = root;
                self.screen_w = w;
                self.screen_h = h;
                self.screen_mm = mm;
                self.depth = depth;
                self.bgrx = depth == 24 && bpp24 == 32 && red == 0xFF_0000;
            }
        }
        if self.root == 0 {
            return Err(format!("the display has no screen {screen}"));
        }
        if !self.bgrx {
            return Err(format!(
                "the screen has depth {} ({bpp24} bits per pixel): needs 24 bits in 32",
                self.depth
            ));
        }
        self.keyboard_mapping()
    }

    fn new_id(&mut self) -> u32 {
        let id = self.id_base | self.id_next;
        self.id_next += self.id_step;
        id
    }

    /// Sends a request (whose length field is filled in here) and counts it.
    fn send(&mut self, mut r: Vec<u8>) -> Result<u16, String> {
        r.resize(pad4(r.len()), 0);
        let n = (r.len() / 4) as u16;
        r[2..4].copy_from_slice(&n.to_le_bytes());
        self.sock.write_all(&r).map_err(|e| e.to_string())?;
        self.seq = self.seq.wrapping_add(1);
        Ok(self.seq)
    }

    /// Reads one 32-byte unit (with the rest of a long reply), blocking or not.
    fn read_unit(&mut self, block: bool) -> Result<Option<Vec<u8>>, String> {
        loop {
            if self.inbuf.len() >= 32 {
                let extra = if self.inbuf[0] == 1 {
                    get32(&self.inbuf, 4) as usize * 4
                } else {
                    0
                };
                if self.inbuf.len() >= 32 + extra {
                    let u: Vec<u8> = self.inbuf.drain(..32 + extra).collect();
                    return Ok(Some(u));
                }
            }
            let mut b = [0u8; 65536];
            let r = if block {
                self.sock.read(&mut b)
            } else {
                self.sock.read_now(&mut b)
            };
            match r {
                Ok(0) => return Err("the X server closed the connection".into()),
                Ok(n) => self.inbuf.extend_from_slice(&b[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    /// Waits for the reply to request `seq`; events read meanwhile are kept for
    /// [`X11::poll`]. An error for `seq` comes back as `Err`.
    fn reply(&mut self, seq: u16) -> Result<Vec<u8>, String> {
        loop {
            let u = self.read_unit(true)?.unwrap();
            match u[0] {
                1 if get16(&u, 2) == seq => return Ok(u),
                1 => {}
                0 => {
                    self.note_error(&u);
                    if get16(&u, 2) == seq {
                        return Err(format!("X error {} for request {}", u[1], u[10]));
                    }
                }
                _ => {
                    let mut e = [0u8; 32];
                    e.copy_from_slice(&u[..32]);
                    self.pending.push_back(e);
                }
            }
        }
    }

    fn note_error(&mut self, u: &[u8]) {
        if self.error.is_none() {
            self.error = Some((u[1], get16(u, 2), u[10]));
        }
    }

    /// Waits until the server has handled every request so far (a round trip).
    pub fn sync(&mut self) -> Result<(), String> {
        let s = self.send(vec![GET_INPUT_FOCUS, 0, 0, 0])?;
        self.reply(s).map(|_| ())
    }

    fn intern(&mut self, name: &str) -> Result<u32, String> {
        let mut r = vec![INTERN_ATOM, 0, 0, 0];
        put16(&mut r, name.len() as u16);
        put16(&mut r, 0);
        r.extend_from_slice(name.as_bytes());
        let s = self.send(r)?;
        Ok(get32(&self.reply(s)?, 8))
    }

    /// The keysyms of all keys (refreshed when the keyboard layout changes).
    fn keyboard_mapping(&mut self) -> Result<(), String> {
        let count = self.max_keycode - self.min_keycode + 1;
        let s = self.send(vec![
            GET_KEYBOARD_MAPPING,
            0,
            0,
            0,
            self.min_keycode,
            count,
            0,
            0,
        ])?;
        let u = self.reply(s)?;
        self.keysyms_per_code = u[1] as usize;
        self.keysyms = u[32..].chunks(4).map(|c| get32(c, 0)).collect();
        Ok(())
    }

    /// The keysym of `keycode` with the modifiers `state` (Shift chooses the second one).
    fn keysym(&self, keycode: u8, state: u16) -> u32 {
        let n = self.keysyms_per_code;
        let i = (keycode.saturating_sub(self.min_keycode)) as usize * n;
        if n == 0 || i + n > self.keysyms.len() {
            return 0;
        }
        let k = &self.keysyms[i..i + n];
        let lower = k[0];
        let upper = if n > 1 && k[1] != 0 { k[1] } else { lower };
        if state & 1 != 0 {
            upper // Shift
        } else {
            lower
        }
    }

    /// Opens the window (`w` x `h`, titled `title`), with the protocols the window manager
    /// needs to close it, and finds out whether MIT-SHM can be used.
    pub fn open_window(&mut self, w: u16, h: u16, title: &str, shm: bool) -> Result<(), String> {
        self.wm_protocols = self.intern("WM_PROTOCOLS")?;
        self.wm_delete = self.intern("WM_DELETE_WINDOW")?;
        self.net_wm_state = self.intern("_NET_WM_STATE")?;
        self.net_wm_fullscreen = self.intern("_NET_WM_STATE_FULLSCREEN")?;
        let utf8 = self.intern("UTF8_STRING")?;
        let net_wm_name = self.intern("_NET_WM_NAME")?;
        self.window = self.new_id();
        let mut r = vec![CREATE_WINDOW, 0, 0, 0];
        put32(&mut r, self.window);
        put32(&mut r, self.root);
        put16(&mut r, 0);
        put16(&mut r, 0);
        put16(&mut r, w);
        put16(&mut r, h);
        put16(&mut r, 0); // border
        put16(&mut r, 1); // InputOutput
        put32(&mut r, 0); // visual: as the parent
        put32(&mut r, 0x2 | 0x800); // background pixel, event mask
        put32(&mut r, 0); // black
        put32(
            &mut r,
            KEY_PRESS | BUTTON_PRESS | EXPOSURE | STRUCTURE_NOTIFY,
        );
        self.send(r)?;
        let win = self.window;
        self.property(win, ATOM_WM_NAME, ATOM_STRING, 8, title.as_bytes())?;
        self.property(win, net_wm_name, utf8, 8, title.as_bytes())?;
        self.property(
            win,
            ATOM_WM_CLASS,
            ATOM_STRING,
            8,
            b"rustracker\0Rustracker\0",
        )?;
        let del = self.wm_delete.to_le_bytes();
        let wp = self.wm_protocols;
        self.property(win, wp, ATOM_ATOM, 32, &del)?;
        self.gc = self.new_id();
        let mut r = vec![CREATE_GC, 0, 0, 0];
        put32(&mut r, self.gc);
        put32(&mut r, self.window);
        put32(&mut r, 0);
        self.send(r)?;
        let mut r = vec![MAP_WINDOW, 0, 0, 0];
        put32(&mut r, win);
        self.send(r)?;
        if shm {
            self.shm_init()?;
        }
        self.sync()
    }

    fn property(
        &mut self,
        win: u32,
        prop: u32,
        ty: u32,
        format: u8,
        data: &[u8],
    ) -> Result<(), String> {
        let mut r = vec![CHANGE_PROPERTY, 0, 0, 0];
        put32(&mut r, win);
        put32(&mut r, prop);
        put32(&mut r, ty);
        r.extend_from_slice(&[format, 0, 0, 0]);
        put32(&mut r, (data.len() / (format as usize / 8)) as u32);
        r.extend_from_slice(data);
        self.send(r).map(|_| ())
    }

    /// Asks for MIT-SHM. Only the query here; the segment comes with the first frame.
    fn shm_init(&mut self) -> Result<(), String> {
        let mut r = vec![QUERY_EXTENSION, 0, 0, 0];
        put16(&mut r, 7);
        put16(&mut r, 0);
        r.extend_from_slice(b"MIT-SHM");
        let s = self.send(r)?;
        let u = self.reply(s)?;
        if u[8] != 0 {
            self.shm = Some(Shm {
                seg: 0,
                id: -1,
                ptr: std::ptr::null_mut(),
                bytes: 0,
                major: u[9],
            });
        }
        Ok(())
    }

    /// Whether frames go through shared memory.
    pub fn uses_shm(&self) -> bool {
        self.shm.is_some()
    }

    /// A shared segment of at least `bytes`, attached on both sides; false (and no MIT-SHM
    /// from now on) if that fails, for example with a server on another machine.
    fn shm_segment(&mut self, bytes: usize) -> Result<bool, String> {
        let major = match &self.shm {
            Some(s) if s.bytes >= bytes => return Ok(true),
            Some(s) => s.major,
            None => return Ok(false),
        };
        self.shm_free()?;
        let id = unsafe { shmget(0, bytes, 0o1000 | 0o600) };
        let ptr = if id >= 0 {
            unsafe { shmat(id, std::ptr::null(), 0) }
        } else {
            std::ptr::null_mut()
        };
        if id < 0 || ptr as isize == -1 {
            self.shm = None;
            return Ok(false);
        }
        let seg = self.new_id();
        let mut r = vec![major, 1, 0, 0];
        put32(&mut r, seg);
        put32(&mut r, id as u32);
        r.extend_from_slice(&[0, 0, 0, 0]); // read and write
        let s = self.send(r)?;
        let ok = self.sync_checked(s)?;
        unsafe { shmctl(id, 0, std::ptr::null_mut()) }; // gone once both sides detach
        if !ok {
            unsafe { shmdt(ptr) };
            self.shm = None;
            return Ok(false);
        }
        self.shm = Some(Shm {
            seg,
            id,
            ptr,
            bytes,
            major,
        });
        Ok(true)
    }

    /// A round trip after request `s`: false if the server answered `s` with an error (which
    /// is then not kept as the first error).
    fn sync_checked(&mut self, s: u16) -> Result<bool, String> {
        let before = self.error.take();
        self.sync()?;
        let failed = matches!(self.error, Some((_, q, _)) if q == s);
        self.error = if failed {
            before
        } else {
            before.or(self.error)
        };
        Ok(!failed)
    }

    fn shm_free(&mut self) -> Result<(), String> {
        if let Some(s) = &self.shm {
            if s.id >= 0 {
                let (major, seg, ptr) = (s.major, s.seg, s.ptr);
                let mut r = vec![major, 2, 0, 0];
                put32(&mut r, seg);
                self.send(r)?;
                self.sync()?;
                unsafe { shmdt(ptr) };
                self.shm = Some(Shm {
                    seg: 0,
                    id: -1,
                    ptr: std::ptr::null_mut(),
                    bytes: 0,
                    major,
                });
            }
        }
        Ok(())
    }

    /// Puts the parts `rects` (x, y, w, h) of an image `w` x `h` in BGRX order into the window
    /// at (`ox`, `oy`). `fill` writes the pixels of a row into a buffer: row y from column x0
    /// on, as many as the buffer holds.
    pub fn put(
        &mut self,
        w: usize,
        h: usize,
        ox: i32,
        oy: i32,
        rects: &[(usize, usize, usize, usize)],
        fill: &mut RowFill,
    ) -> Result<(), String> {
        if self.shm_segment(w * h * 4)? {
            let (ptr, seg, major) = {
                let s = self.shm.as_ref().unwrap();
                (s.ptr, s.seg, s.major)
            };
            let img = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u32, w * h) };
            for &(x, y, rw, rh) in rects {
                for row in y..y + rh {
                    fill(&mut img[row * w + x..row * w + x + rw], row, x);
                }
                let mut r = vec![major, 3, 0, 0];
                put32(&mut r, self.window);
                put32(&mut r, self.gc);
                put16(&mut r, w as u16);
                put16(&mut r, h as u16);
                put16(&mut r, x as u16);
                put16(&mut r, y as u16);
                put16(&mut r, rw as u16);
                put16(&mut r, rh as u16);
                put16(&mut r, (ox + x as i32) as u16);
                put16(&mut r, (oy + y as i32) as u16);
                r.extend_from_slice(&[self.depth, 2, 0, 0]); // ZPixmap, no completion event
                put32(&mut r, seg);
                put32(&mut r, 0);
                self.send(r)?;
            }
            // the server must have read the segment before the next frame writes into it
            return self.sync();
        }
        // PutImage in strips that fit into the largest request
        let mut buf: Vec<u32> = Vec::new();
        for &(x, y, rw, rh) in rects {
            let rows = ((self.max_request - 24) / (rw * 4)).max(1);
            let mut y0 = y;
            while y0 < y + rh {
                let n = rows.min(y + rh - y0);
                buf.resize(rw * n, 0);
                for k in 0..n {
                    fill(&mut buf[k * rw..(k + 1) * rw], y0 + k, x);
                }
                let mut r = Vec::with_capacity(24 + rw * n * 4);
                r.extend_from_slice(&[PUT_IMAGE, 2, 0, 0]); // ZPixmap
                put32(&mut r, self.window);
                put32(&mut r, self.gc);
                put16(&mut r, rw as u16);
                put16(&mut r, n as u16);
                put16(&mut r, (ox + x as i32) as u16);
                put16(&mut r, (oy + y0 as i32) as u16);
                r.extend_from_slice(&[0, self.depth, 0, 0]);
                for p in &buf {
                    r.extend_from_slice(&p.to_le_bytes());
                }
                self.send(r)?;
                y0 += n;
            }
        }
        self.sync()
    }

    /// Clears the window to black (the border around an enlarged picture).
    pub fn clear(&mut self) -> Result<(), String> {
        let mut r = vec![61, 0, 0, 0]; // ClearArea
        put32(&mut r, self.window);
        r.extend_from_slice(&[0; 8]); // the whole window
        self.send(r).map(|_| ())
    }

    /// Asks the window manager for fullscreen (or back).
    pub fn fullscreen(&mut self, on: bool) -> Result<(), String> {
        let mut r = vec![SEND_EVENT, 0, 0, 0];
        put32(&mut r, self.root);
        put32(&mut r, 0x80000 | 0x100000); // substructure notify and redirect
        let mut e = vec![33, 32, 0, 0]; // ClientMessage, format 32
        put32(&mut e, self.window);
        put32(&mut e, self.net_wm_state);
        put32(&mut e, on as u32); // 1 add, 0 remove
        put32(&mut e, self.net_wm_fullscreen);
        put32(&mut e, 0);
        put32(&mut e, 1); // from a normal application
        put32(&mut e, 0);
        r.extend_from_slice(&e);
        self.send(r).map(|_| ())
    }

    /// The next event, or None if there is none now.
    pub fn poll(&mut self) -> Result<Option<Event>, String> {
        loop {
            let u = match self.pending.pop_front() {
                Some(e) => e.to_vec(),
                None => match self.read_unit(false)? {
                    Some(u) => u,
                    None => return Ok(None),
                },
            };
            match u[0] & 0x7F {
                0 => self.note_error(&u),
                2 => {
                    let k = self.keysym(u[1], get16(&u, 28));
                    if k != 0 {
                        return Ok(Some(Event::Key(k)));
                    }
                }
                4 => {
                    let (x, y) = (get16(&u, 24) as i16 as i32, get16(&u, 26) as i16 as i32);
                    return Ok(Some(Event::Button(u[1], x, y)));
                }
                12 => return Ok(Some(Event::Expose)),
                22 => {
                    return Ok(Some(Event::Resize(
                        get16(&u, 20) as u32,
                        get16(&u, 22) as u32,
                    )))
                }
                33 if get32(&u, 8) == self.wm_protocols && get32(&u, 12) == self.wm_delete => {
                    return Ok(Some(Event::Close));
                }
                34 if u[4] == 1 => self.keyboard_mapping()?, // MappingNotify: a new layout
                _ => {}
            }
        }
    }

    /// The connection's file descriptor, for waiting on events.
    pub fn fd(&self) -> i32 {
        self.sock.fd()
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        let _ = self.shm_free();
    }
}
