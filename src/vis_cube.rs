//! Cube view: six live faces on a slowly tumbling cube with perspective-correct textures.
//!
//! Every frame the six faces are drawn into their own 256x256 textures (128x128 on DOS; the same drawing
//! code as the big views), then the cube is projected and its visible faces are filled
//! with perspective-correct textures and simple lighting, the way Quake 1 draws its walls
//! (see [`Vis::fill_face`]).

use crate::gfx::*;
use crate::math::*;
use crate::replayer::Player;
use crate::vis::*;

/// Corners of the six faces as vertex indices (tl, tr, br, bl seen from outside, y up);
/// vertex bits: bit 0 = x, bit 1 = y, bit 2 = z.
const FACES: [usize; 24] = [
    6, 7, 5, 4, 3, 2, 0, 1, 7, 3, 1, 5, 2, 6, 4, 0, 2, 3, 7, 6, 4, 5, 1, 0,
];
/// Which texture each face shows.
const FACE_TEX: [usize; 6] = [0, 2, 1, 3, 4, 5];
/// Camera distance in cube half-widths.
const DIST: f64 = 4.2;

/// A projected corner: screen position, 1/depth and texture coordinates.
#[cfg(test)]
struct Vertex {
    x: f64,
    y: f64,
    w: f64,
    u: f64,
    v: f64,
}

/// The eight rotated corners in 3D and on screen.
struct Projected {
    vx: [f64; 8],
    vy: [f64; 8],
    vz: [f64; 8],
    sx: [f64; 8],
    sy: [f64; 8],
    iw: [f64; 8],
}

impl Projected {
    /// Rotates the unit cube about x (`ax`) then y (`ay`) and projects it around
    /// (`cx`, `cy`) with the given focal length.
    fn new(ax: f64, ay: f64, focal: f64, cx: f64, cy: f64) -> Projected {
        let (sxa, cxa, sya, cya) = (sin(ax), cos(ax), sin(ay), cos(ay));
        let mut p = Projected {
            vx: [0.0; 8],
            vy: [0.0; 8],
            vz: [0.0; 8],
            sx: [0.0; 8],
            sy: [0.0; 8],
            iw: [0.0; 8],
        };
        let mut i = 0;
        while i < 8 {
            let x = if i & 1 != 0 { 1.0 } else { -1.0 };
            let yv = if i & 2 != 0 { 1.0 } else { -1.0 };
            let z = if i & 4 != 0 { 1.0 } else { -1.0 };
            let y1 = yv * cxa - z * sxa;
            let z1 = yv * sxa + z * cxa;
            let x2 = x * cya + z1 * sya;
            let z2 = 0.0 - x * sya + z1 * cya;
            p.vx[i] = x2;
            p.vy[i] = y1;
            p.vz[i] = z2;
            let w = 1.0 / (DIST - z2);
            p.iw[i] = w;
            p.sx[i] = cx + x2 * focal * w;
            p.sy[i] = cy - y1 * focal * w;
            i += 1;
        }
        p
    }

    #[cfg(test)]
    fn vertex(&self, i: usize, u: f64, v: f64) -> Vertex {
        Vertex {
            x: self.sx[i],
            y: self.sy[i],
            w: self.iw[i],
            u,
            v,
        }
    }

    /// True if the face with corners a, b, d faces the camera.
    fn visible(&self, a: usize, b: usize, d: usize) -> bool {
        let (sx, sy) = (&self.sx, &self.sy);
        (sx[b] - sx[a]) * (sy[d] - sy[a]) - (sy[b] - sy[a]) * (sx[d] - sx[a]) > 0.0
    }

    /// Brightness (0..256) of the face from its normal and a fixed light direction.
    fn shade(&self, a: usize, b: usize, d: usize) -> u32 {
        let ux = self.vx[b] - self.vx[a];
        let uy = self.vy[b] - self.vy[a];
        let uz = self.vz[b] - self.vz[a];
        let wx = self.vx[d] - self.vx[a];
        let wy = self.vy[d] - self.vy[a];
        let wz = self.vz[d] - self.vz[a];
        let nx = uy * wz - uz * wy;
        let ny = uz * wx - ux * wz;
        let nz = ux * wy - uy * wx;
        let nl = sqrt(nx * nx + ny * ny + nz * nz);
        let lit = 0.45 + 0.55 * maxf(0.0, (0.0 - nx * 0.3 + ny * 0.5 + nz * 0.81) / nl);
        (lit * 256.0) as u32
    }
}

impl Vis {
    /// The texture of face `i` as a surface.
    pub(crate) fn face_surface(&mut self, i: usize) -> Surface {
        Surface {
            p: ((&raw mut self.face) as usize + i * FACE_N * FACE_N * 4) as *mut u32,
            w: FACE_N as i32,
            h: FACE_N as i32,
            stride: FACE_N as i32,
        }
    }

    /// The face title in the top left corner.
    pub(crate) fn face_label<const N: usize>(&self, s: &Surface, label: &[u8; N]) {
        s.fill_a(3, 3, N as i32 * 12 + 6, 18, BLACK, 160);
        s.text(6, 5, label, 2, PHOSPHOR);
    }

    /// Draws the face textures except the Mandelbrot one ([`Vis::face_mandel`]).
    pub(crate) fn draw_faces(&mut self, now: f64, dt: f64, cur: i32, pl: &Player) {
        self.face_master(cur);
        self.face_xy(cur);
        let f = self.face_surface(2);
        f.clear(BG);
        f.grid(0, 0, f.w, f.h);
        self.draw_spec2(&f, dt, cur, false);
        self.face_label(&f, b"SPECTRUM");
        let f = self.face_surface(3);
        f.clear(BG);
        self.draw_spec3(&f, now, cur, false);
        self.face_label(&f, b"3D");
        self.face_notes(cur, pl);
    }

    fn face_master(&mut self, cur: i32) {
        let f = self.face_surface(0);
        f.clear(BG);
        f.grid(0, 0, f.w, f.h);
        if cur >= 0 {
            let k = cur as usize;
            let ml = self.msgs[k].nch as usize * SCOPE_LEN;
            let st = self.trigger(k, ml, 600) - ml;
            self.trace(&f, k, ml + SCOPE_LEN + st, 600, AMBER, 1.6);
            self.trace(&f, k, ml + st, 600, PHOSPHOR, 1.6);
        }
        self.face_label(&f, b"MASTER L/R");
    }

    fn face_xy(&mut self, cur: i32) {
        let f = self.face_surface(1);
        f.clear(BG);
        f.grid(0, 0, f.w, f.h);
        if cur >= 0 {
            self.draw_xy_figure(&f, cur as usize, 1.7, 190);
        }
        self.face_label(&f, b"XY");
    }

    /// The rows around the current one, notes only, at most four channels.
    fn face_notes(&mut self, cur: i32, pl: &Player) {
        let f = self.face_surface(4);
        f.clear(BG);
        if cur >= 0 {
            let m = &self.msgs[cur as usize];
            let (pat, row) = (m.pattern as usize, m.row as i32);
            let span = 12;
            let mut line = 0;
            while line <= 2 * span {
                let r = row - span + line;
                if r >= 0 && r < 64 {
                    face_note_row(&f, pl, pat, r, r == row, 24 + line * 9);
                }
                line += 1;
            }
        }
        self.face_label(&f, b"NOTES");
    }

    /// The finished Mandelbrot buffer, zoomed in a little and without rotation.
    fn face_mandel(&mut self) {
        let f = self.face_surface(5);
        f.clear(BLACK);
        let sz = self.v_size;
        self.v_size = sz * 0.75;
        let fl = self.d_flash;
        self.mb_blit(&f, 0.0, fl);
        self.v_size = sz;
        self.face_label(&f, b"MANDELBROT");
    }

    /// The cube view: renders the faces, then projects and rasterises the cube. It
    /// tumbles about two axes so that every face comes to the front, and pulses on beats.
    pub(crate) fn draw_cube(&mut self, s: &Surface, now: f64, dt: f64, cur: i32, pl: &Player) {
        let ts = stamp();
        self.keep_face_mandel_going();
        self.face_mandel();
        let ts = lap(1, ts);
        self.draw_faces(now, dt, cur, pl);
        let ts = lap(0, ts);
        draw_vertical_gradient(s, rgb(11, 23, 18), BG);
        self.pulse *= exp_neg(dt * 6.0);
        let t = (now - self.t0) / 1000.0;
        let ax = (-20.0 + t * 9.0) * PI / 180.0;
        let ay = (t * 14.0) * PI / 180.0;
        let size = imin(s.w, s.h) as f64 * 0.30 * (1.0 + 0.035 * self.pulse);
        let p = Projected::new(ax, ay, size * DIST, s.w as f64 / 2.0, s.h as f64 / 2.0);
        let mut f = 0;
        while f < 6 {
            self.draw_cube_face(s, &p, f);
            f += 1;
        }
        lap(2, ts);
    }

    /// The face Mandelbrot needs a square buffer of its own resolution.
    pub(crate) fn keep_face_mandel_going(&mut self) {
        if self.b_active && !self.b_face {
            self.b_active = false;
        }
        if !self.b_active {
            self.mb_start(FACE_N as i32, FACE_N as i32, true);
        }
        // DOS: a smaller share of Mandelbrot iterations per frame, so the cube keeps turning
        #[cfg(dos)]
        self.mb_work(300_000);
        #[cfg(not(dos))]
        self.mb_work(1_500_000);
    }

    /// Face `f`, textured and shaded, plus its glowing edges, if it is visible.
    fn draw_cube_face(&self, s: &Surface, p: &Projected, f: usize) {
        let (a, b, c, d) = (
            FACES[f * 4],
            FACES[f * 4 + 1],
            FACES[f * 4 + 2],
            FACES[f * 4 + 3],
        );
        if !p.visible(a, b, d) {
            return;
        }
        let shade = p.shade(a, b, d);
        self.fill_face(s, p, [a, b, c, d], FACE_TEX[f], shade);
        let corners: [usize; 4] = [a, b, c, d];
        let mut e = 0;
        while e < 4 {
            let (i, j) = (corners[e], corners[(e + 1) % 4]);
            s.line(
                p.sx[i] as f32,
                p.sy[i] as f32,
                p.sx[j] as f32,
                p.sy[j] as f32,
                PHOSPHOR,
                150,
            );
            e += 1;
        }
    }

    /// Fills the convex face with corners `k` (top left, top right, bottom right, bottom
    /// left of the texture) with texture `tex` at brightness `shade` (0..=256),
    /// perspective-correct the way Quake 1 draws its walls.
    ///
    /// u/z, v/z and 1/z are linear on the screen, so they are stepped along each row. Only
    /// every 16 pixels (fewer on faces seen almost edge-on, see [`span_shift`]) are they
    /// divided back into exact texture coordinates; in between,
    /// u and v are stepped linearly in 16.16 fixed point, so the inner loop is integer only.
    /// The division for the next 16 pixels is started before the loop draws the current
    /// ones: the Pentium's FPU works on it while the integer units draw. The face is filled
    /// row by row as one quad, covering the pixels whose centres lie inside it.
    #[inline(never)]
    fn fill_face(&self, s: &Surface, p: &Projected, k: [usize; 4], tex: usize, shade: u32) {
        let (a, b, d) = (k[0], k[1], k[3]);
        let (ax, ay) = (p.sx[a], p.sy[a]);
        let (e1x, e1y) = (p.sx[b] - ax, p.sy[b] - ay);
        let (e2x, e2y) = (p.sx[d] - ax, p.sy[d] - ay);
        let det = e1x * e2y - e1y * e2x;
        if absf(det) < 1e-6 {
            return;
        }
        let id = 1.0 / det;
        // planes q(x, y) = q(a) + gx (x - ax) + gy (y - ay) through a, b and d for
        // w = 1/z, u·w and v·w; u and v in 16.16 texels, u = 1 at b, v = 1 at d
        let hi = ((FACE_N - 1) * 65536) as i32;
        let n = hi as f64;
        let (wa, wb, wd) = (p.iw[a], p.iw[b], p.iw[d]);
        let g = FaceSteps {
            wx: ((wb - wa) * e2y - (wd - wa) * e1y) * id,
            wy: ((wd - wa) * e1x - (wb - wa) * e2x) * id,
            ux: wb * n * e2y * id,
            uy: 0.0 - wb * n * e2x * id,
            vx: 0.0 - wd * n * e1y * id,
            vy: wd * n * e1x * id,
        };
        // brightness as three tables (red, green, blue in place), so the loop needs no
        // multiplication (9 cycles each on the Pentium)
        let mut lut = [0u32; 768];
        let (mut i, mut acc) = (0, 0u32);
        while i < 256 {
            let v = acc >> 8;
            lut[i] = v;
            lut[256 + i] = v << 8;
            lut[512 + i] = 0xff00_0000 | (v << 16);
            acc += shade;
            i += 1;
        }
        let mut ymin = p.sy[a];
        let mut ymax = ymin;
        let mut c = 1;
        while c < 4 {
            ymin = minf(ymin, p.sy[k[c]]);
            ymax = maxf(ymax, p.sy[k[c]]);
            c += 1;
        }
        let y0 = imax(0, (0.0 - floor(0.5 - ymin)) as i32);
        let y1 = imin(s.h - 1, floor(ymax - 0.5) as i32);
        let tbase = (&raw const self.face) as usize + tex * FACE_N * FACE_N * 4;
        let mut y = y0;
        while y <= y1 {
            let py = y as f64 + 0.5;
            let (mut xl, mut xr) = (1e9, -1e9);
            let mut e = 0;
            while e < 4 {
                let (i, j) = (k[e], k[(e + 1) % 4]);
                let (yi, yj) = (p.sy[i], p.sy[j]);
                if (py >= yi && py <= yj) || (py >= yj && py <= yi) {
                    if yi == yj {
                        xl = minf(xl, minf(p.sx[i], p.sx[j]));
                        xr = maxf(xr, maxf(p.sx[i], p.sx[j]));
                    } else {
                        let x = p.sx[i] + (py - yi) * (p.sx[j] - p.sx[i]) / (yj - yi);
                        xl = minf(xl, x);
                        xr = maxf(xr, x);
                    }
                }
                e += 1;
            }
            if xl <= xr {
                let xs = imax(0, (0.0 - floor(0.5 - xl)) as i32);
                let xe = imin(s.w - 1, floor(xr - 0.5) as i32);
                if xs <= xe {
                    let dst = s.p as usize + ((y * s.stride + xs) as usize) * 4;
                    let (fx, fy) = (xs as f64 + 0.5 - ax, py - ay);
                    let w = wa + g.wx * fx + g.wy * fy;
                    let u = g.ux * fx + g.uy * fy;
                    let v = g.vx * fx + g.vy * fy;
                    fill_span(dst, xe - xs + 1, w, u, v, &g, hi, tbase, &lut);
                }
            }
            y += 1;
        }
    }
}

/// At most 2^4 = 16 pixels between two exact perspective divisions, as in Quake 1.
const SPAN_SHIFT: i32 = 4;

/// Segment length (as a power of two) for a row whose 1/z changes by `wx` per pixel and is
/// at least `w`: between the exact points the texture is off by about L² · |wx| / (4 w)
/// pixels, which is kept below half a pixel. Faces seen almost edge-on on a small screen
/// get shorter segments; facing the camera they get the full 16 pixels.
fn span_shift(wx: f64, w: f64) -> i32 {
    let r = absf(wx) * 2.0; // L² · r <= w
    let mut sh = SPAN_SHIFT;
    while sh > 0 && ((1 << (2 * sh)) as f64) * r > w {
        sh -= 1;
    }
    sh
}

/// Steps per pixel in x and y of 1/z (`w`), u/z and v/z (u and v in 16.16 texels).
struct FaceSteps {
    wx: f64,
    wy: f64,
    ux: f64,
    uy: f64,
    vx: f64,
    vy: f64,
}

/// Length of the next segment (at most 2^`sh` pixels) of a row with `left` pixels to go,
/// and the distance from its first pixel to where the exact texture coordinates are taken:
/// the start of the following segment, or the last pixel of the row.
fn segment(left: i32, sh: i32) -> (i32, i32) {
    let span = 1 << sh;
    if left > span {
        (span, span)
    } else {
        (left, left - 1)
    }
}

/// Texture coordinate in 16.16 from u/z (or v/z) and z, kept inside the texture.
fn texel_fix(q: f64, z: f64, hi: i32) -> i32 {
    iclamp(round_i32(q * z), 0, hi)
}

/// Step per pixel from `d` over `m` pixels (a full segment is 2^`sh`), rounded towards
/// zero, so that the stepped values never overshoot the exact one at the end.
fn step_to(d: i32, m: i32, sh: i32) -> i32 {
    if m == 1 << sh {
        if d < 0 {
            0 - ((0 - d) >> sh)
        } else {
            d >> sh
        }
    } else if m > 0 {
        d / m
    } else {
        0
    }
}

/// One row of a face: `len` pixels from `dst`, with 1/z, u/z and v/z at the centre of the
/// first one; `hi` is the largest texture coordinate in 16.16 and `lut` the brightness table.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn fill_span(
    dst: usize,
    len: i32,
    w: f64,
    u: f64,
    v: f64,
    g: &FaceSteps,
    hi: i32,
    tbase: usize,
    lut: &[u32; 768],
) {
    let sh = span_shift(g.wx, minf(w, w + g.wx * (len - 1) as f64));
    let z = 1.0 / w;
    let mut uf = texel_fix(u, z, hi);
    let mut vf = texel_fix(v, z, hi);
    let (mut cnt, mut m) = segment(len, sh);
    let mf = m as f64;
    let (mut we, mut ue, mut ve) = (w + g.wx * mf, u + g.ux * mf, v + g.vx * mf);
    let ze = 1.0 / we;
    let mut ufe = texel_fix(ue, ze, hi);
    let mut vfe = texel_fix(ve, ze, hi);
    let mut q = dst;
    let mut left = len;
    loop {
        let du = step_to(ufe - uf, m, sh);
        let dv = step_to(vfe - vf, m, sh);
        left -= cnt;
        // the division for the next segment, before this one is drawn
        let (cnt2, m2) = segment(left, sh);
        let m2f = m2 as f64;
        let wn = we + g.wx * m2f;
        let zn = 1.0 / wn;
        let end = q + cnt as usize * 4;
        while q < end {
            unsafe {
                let t = *((tbase + (((vf >> 16) as usize) * FACE_N + (uf >> 16) as usize) * 4)
                    as *const u32);
                *(q as *mut u32) = lut[(t & 255) as usize]
                    | lut[256 + ((t >> 8) & 255) as usize]
                    | lut[512 + ((t >> 16) & 255) as usize];
            }
            uf += du;
            vf += dv;
            q += 4;
        }
        if left <= 0 {
            return;
        }
        uf = ufe;
        vf = vfe;
        ue += g.ux * m2f;
        ve += g.vx * m2f;
        we = wn;
        ufe = texel_fix(ue, zn, hi);
        vfe = texel_fix(ve, zn, hi);
        cnt = cnt2;
        m = m2;
    }
}

/// Time stamp for the cube's part of the benchmark details of the DOS and UEFI editions (0
/// elsewhere).
#[inline(always)]
fn stamp() -> f64 {
    #[cfg(any(dos, uefi))]
    unsafe {
        crate::tsc()
    }
    #[cfg(not(any(dos, uefi)))]
    0.0
}

/// Adds the cycles since `t` to part `i` of the cube's breakdown in the benchmark details
/// of the DOS and UEFI editions (0 textures, 1 Mandelbrot face, 2 filling the cube) and returns a new stamp.
#[inline(always)]
fn lap(i: usize, t: f64) -> f64 {
    #[cfg(any(dos, uefi))]
    {
        let n = stamp();
        unsafe {
            crate::CUBE_T[i] += n - t;
        }
        n
    }
    #[cfg(not(any(dos, uefi)))]
    {
        let _ = i;
        t
    }
}

/// One row of the notes face: row number and the notes of up to four channels.
fn face_note_row(f: &Surface, pl: &Player, pat: usize, r: i32, current: bool, y: i32) {
    if current {
        f.fill(0, y - 1, f.w, 9, PHOSPHOR);
    }
    let col = if current {
        BLACK
    } else if r % 4 == 0 {
        TEXT
    } else {
        MUTED
    };
    let nch = if pl.channels > 4 { 4 } else { pl.channels };
    let mut t = TextBuf::new();
    t.num(r as u32, 2, 48);
    let mut c = 0;
    while c < nch {
        t.ch(32);
        t.note(pl.cell(pat, r as usize, c).period);
        c += 1;
    }
    f.text_buf(4, y, &t, 1, col);
}

/// Fills the surface with a vertical gradient from `top` to `bottom`.
pub(crate) fn draw_vertical_gradient(s: &Surface, top: u32, bottom: u32) {
    let mut y = 0;
    while y < s.h {
        let t = (y * 256 / s.h) as u32;
        s.hline(0, s.w - 1, y, mix(top, bottom, t), 256);
        y += 1;
    }
}

/// The former rasteriser (two triangles, exact division per pixel), kept as the reference
/// for the test of [`Vis::fill_face`].
#[cfg(test)]
impl Vis {
    /// Perspective-correct textured triangle: texture `tex`, brightness `shade` (0..256).
    fn tri(&self, s: &Surface, a: &Vertex, b: &Vertex, c: &Vertex, tex: usize, shade: u32) {
        let minx = maxf(0.0, floor(minf(a.x, minf(b.x, c.x)))) as i32;
        let maxx = minf((s.w - 1) as f64, floor(maxf(a.x, maxf(b.x, c.x))) + 1.0) as i32;
        let miny = maxf(0.0, floor(minf(a.y, minf(b.y, c.y)))) as i32;
        let maxy = minf((s.h - 1) as f64, floor(maxf(a.y, maxf(b.y, c.y))) + 1.0) as i32;
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if absf(area) < 1e-6 {
            return;
        }
        let inv = 1.0 / area;
        let mut y = miny;
        while y <= maxy {
            let py = y as f64 + 0.5;
            let mut x = minx;
            while x <= maxx {
                let px = x as f64 + 0.5;
                let l0 = ((b.x - px) * (c.y - py) - (b.y - py) * (c.x - px)) * inv;
                let l1 = ((c.x - px) * (a.y - py) - (c.y - py) * (a.x - px)) * inv;
                let l2 = 1.0 - l0 - l1;
                if l0 >= 0.0 && l1 >= 0.0 && l2 >= 0.0 {
                    s.set(x, y, dim(self.texel(tex, a, b, c, l0, l1, l2), shade));
                }
                x += 1;
            }
            y += 1;
        }
    }

    /// Texture colour at barycentric coordinates (l0, l1, l2), perspective-corrected.
    #[inline(always)]
    fn texel(
        &self,
        tex: usize,
        a: &Vertex,
        b: &Vertex,
        c: &Vertex,
        l0: f64,
        l1: f64,
        l2: f64,
    ) -> u32 {
        let nmax = (FACE_N - 1) as f64;
        let ww = l0 * a.w + l1 * b.w + l2 * c.w;
        let u = (l0 * a.u * a.w + l1 * b.u * b.w + l2 * c.u * c.w) / ww;
        let v = (l0 * a.v * a.w + l1 * b.v * b.w + l2 * c.v * c.w) / ww;
        let tx = clampf(u * nmax, 0.0, nmax) as usize;
        let ty = clampf(v * nmax, 0.0, nmax) as usize;
        let tbase = (&raw const self.face) as usize + tex * FACE_N * FACE_N * 4;
        unsafe { *((tbase + (ty * FACE_N + tx) * 4) as *const u32) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Quake-style fill must cover the same pixels as the exact triangles and show the
    /// texel of the same or a neighbouring pixel, for many angles and sizes; the brightness
    /// tables must match `dim`.
    #[test]
    fn face_fill_matches_exact_triangles() {
        static mut V: Vis = Vis::new();
        let v = unsafe { &mut *(&raw mut V) };
        // texel colour = its own coordinates (red = x, green = y, blue = face)
        for t in 0..6 {
            let f = v.face_surface(t);
            for y in 0..FACE_N as i32 {
                for x in 0..FACE_N as i32 {
                    f.set(x, y, rgb(x as u32, y as u32, 40 * t as u32));
                }
            }
        }
        let (w, h) = (320usize, 200usize);
        let mut a = vec![0u32; w * h];
        let mut b = vec![0u32; w * h];
        let sa = Surface {
            p: a.as_mut_ptr(),
            w: w as i32,
            h: h as i32,
            stride: w as i32,
        };
        let sb = Surface {
            p: b.as_mut_ptr(),
            w: w as i32,
            h: h as i32,
            stride: w as i32,
        };
        let (mut drawn, mut edge, mut worst, mut moved) = (0, 0, 0, 0);
        for step in 0..90 {
            let (ax, ay) = (step as f64 * 0.37 - 1.0, step as f64 * 0.53);
            let size = 60.0 + step as f64;
            let p = Projected::new(ax, ay, size * DIST, 150.0 + step as f64, 100.0);
            a.fill(0);
            b.fill(0);
            for f in 0..6 {
                let k = [
                    FACES[f * 4],
                    FACES[f * 4 + 1],
                    FACES[f * 4 + 2],
                    FACES[f * 4 + 3],
                ];
                if !p.visible(k[0], k[1], k[3]) {
                    continue;
                }
                let shade = if step % 3 == 0 {
                    p.shade(k[0], k[1], k[3])
                } else {
                    256
                };
                let tex = FACE_TEX[f];
                let vx = |i: usize, u: f64, w: f64| p.vertex(k[i], u, w);
                v.tri(
                    &sa,
                    &vx(0, 0.0, 0.0),
                    &vx(1, 1.0, 0.0),
                    &vx(2, 1.0, 1.0),
                    tex,
                    shade,
                );
                v.tri(
                    &sa,
                    &vx(0, 0.0, 0.0),
                    &vx(2, 1.0, 1.0),
                    &vx(3, 0.0, 1.0),
                    tex,
                    shade,
                );
                v.fill_face(&sb, &p, k, tex, shade);
            }
            for i in 0..w * h {
                let (ca, cb) = (a[i], b[i]);
                if (ca == 0) != (cb == 0) {
                    edge += 1;
                    continue;
                }
                if ca == 0 {
                    continue;
                }
                drawn += 1;
                if step % 3 == 0 {
                    continue; // shaded: the colour is no longer the texel position
                }
                assert_eq!(blue(ca), blue(cb), "same face at pixel {i}");
                // the texel may be off by one, or be the exact one of a neighbouring pixel
                let off = |c: u32| {
                    (red(c) as i32 - red(cb) as i32).abs()
                        + (green(c) as i32 - green(cb) as i32).abs()
                };
                let mut d = off(ca);
                for j in [i.wrapping_sub(1), i + 1] {
                    if j < w * h && a[j] != 0 && blue(a[j]) == blue(cb) {
                        d = d.min(off(a[j]));
                    }
                }
                if d > 2 {
                    moved += 1;
                }
                worst = worst.max(off(ca));
            }
        }
        assert!(drawn > 1_000_000, "{drawn} pixels compared");
        assert!(
            edge * 500 < drawn,
            "{edge} pixels on the edges differ of {drawn}"
        );
        // off by more than one pixel only in a few spots (texels exactly between two)
        assert!(
            moved * 10_000 < drawn,
            "{moved} of {drawn} pixels show a texel too far off"
        );
        assert!(worst <= 8, "texel off by {worst}");
        // brightness: the tables give exactly dim()
        let mut lut = [0u32; 768];
        for (shade, c) in [
            (256u32, rgb(255, 128, 7)),
            (131, rgb(200, 1, 99)),
            (0, WHITE),
        ] {
            let (mut i, mut acc) = (0, 0u32);
            while i < 256 {
                let v = acc >> 8;
                lut[i] = v;
                lut[256 + i] = v << 8;
                lut[512 + i] = 0xff00_0000 | (v << 16);
                acc += shade;
                i += 1;
            }
            let l = lut[(c & 255) as usize]
                | lut[256 + ((c >> 8) & 255) as usize]
                | lut[512 + ((c >> 16) & 255) as usize];
            assert_eq!(l, dim(c, shade));
        }
    }
}
