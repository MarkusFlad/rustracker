//! The codec side of Intel High Definition Audio (HD Audio), for the DOS edition on PCs that
//! have no Sound Blaster.
//!
//! An HD Audio controller sends the samples over a serial link to one or more codecs. A codec
//! is a graph of numbered nodes ("widgets"): digital-to-analog converters (DACs), mixers,
//! selectors and pin complexes, the jacks. Every widget answers "verbs": 32-bit commands with
//! the codec address, the node number and a 20-bit command, which is either a 12-bit verb with
//! an 8-bit payload or a 4-bit verb with a 16-bit payload.
//!
//! This module reads the graph of a codec's audio function group through a function that
//! sends one command and returns the response (on DOS over the controller's command rings,
//! in the tests from a dump of a real codec), finds paths from a DAC to the analog outputs
//! (line out, headphones, speakers) and switches them on: pins as outputs, connections
//! selected, amplifiers unmuted, the DAC listening to a stream. The controller side is in
//! `dos/hda.rs`.
//!
//! Written for the DOS edition's minimal core: `while` instead of `for`, no `Option`, no
//! compound bit operators, arrays instead of slices.

/// Sends 20-bit command `cmd` to node `nid` of the codec and returns its response. `ctx`
/// belongs to the caller (on DOS the codec address, in the tests the dump).
pub(crate) type SendFn = fn(ctx: usize, nid: u32, cmd: u32) -> u32;

// verbs (12-bit verbs shifted by 8, 4-bit verbs by 16)
const GET_PARAM: u32 = 0xF0000;
const SET_CONN_SELECT: u32 = 0x70100;
const GET_CONN_LIST: u32 = 0xF0200;
const SET_POWER: u32 = 0x70500;
const SET_STREAM: u32 = 0x70600;
const SET_PIN_CTL: u32 = 0x70700;
const SET_EAPD: u32 = 0x70C00;
const GET_CONFIG: u32 = 0xF1C00;
const SET_AMP: u32 = 0x30000;
const SET_FORMAT: u32 = 0x20000;

// parameters (GET_PARAM)
const P_VENDOR: u32 = 0x00;
const P_NODES: u32 = 0x04;
const P_FG_TYPE: u32 = 0x05;
const P_WCAPS: u32 = 0x09;
const P_PCM: u32 = 0x0A;
const P_PINCAP: u32 = 0x0C;
const P_AMP_IN: u32 = 0x0D;
const P_CONN_LEN: u32 = 0x0E;
const P_AMP_OUT: u32 = 0x12;

// widget types (bits 23-20 of the widget capabilities)
const W_OUT: u32 = 0;
const W_MIXER: u32 = 2;
const W_SELECTOR: u32 = 3;
const W_PIN: u32 = 4;

// widget capabilities
const C_IN_AMP: u32 = 1 << 1;
const C_OUT_AMP: u32 = 1 << 2;
const C_AMP_OVERRIDE: u32 = 1 << 3;
const C_FORMAT_OVERRIDE: u32 = 1 << 4;
const C_CONN_LIST: u32 = 1 << 8;
const C_DIGITAL: u32 = 1 << 9;
const C_POWER: u32 = 1 << 10;

// pin capabilities
const PC_HP_DRIVE: u32 = 1 << 3;
const PC_OUT: u32 = 1 << 4;
const PC_EAPD: u32 = 1 << 16;

/// Widgets of one function group that are kept (the ALC898 has 37).
pub(crate) const MAX_W: usize = 96;
/// Connections per widget that are kept.
pub(crate) const MAX_CONN: usize = 16;
/// Output pins that get a path.
pub(crate) const MAX_PINS: usize = 4;
/// Nodes per path: pin, up to three mixers or selectors, DAC.
pub(crate) const MAX_DEPTH: usize = 5;
/// Not a widget of this codec.
const NONE: usize = 0xFFFF;

/// The audio function group of a codec as read by [`read`].
pub(crate) struct Codec {
    /// Vendor and device id (e.g. 0x10EC0899 for the Realtek ALC898).
    pub vendor: u32,
    /// Node of the audio function group.
    pub afg: u32,
    /// Node of the first widget.
    pub first: u32,
    /// Number of widgets.
    pub n: usize,
    /// Widget capabilities.
    pub caps: [u32; MAX_W],
    /// Pin capabilities (pins only).
    pub pincap: [u32; MAX_W],
    /// Pin configuration default: jack, device, colour, association (pins only).
    pub cfg: [u32; MAX_W],
    /// Input amplifier capabilities (0 = none).
    pub amp_in: [u32; MAX_W],
    /// Output amplifier capabilities (0 = none).
    pub amp_out: [u32; MAX_W],
    /// Supported rates and sample sizes (converters).
    pub pcm: [u32; MAX_W],
    /// Number of connections.
    pub nconn: [u32; MAX_W],
    /// Nodes each widget can take its input from, `MAX_CONN` per widget.
    pub conn: [u32; MAX_W * MAX_CONN],
}

/// An empty codec, to be filled by [`read`].
pub(crate) const EMPTY_CODEC: Codec = Codec {
    vendor: 0,
    afg: 0,
    first: 0,
    n: 0,
    caps: [0; MAX_W],
    pincap: [0; MAX_W],
    cfg: [0; MAX_W],
    amp_in: [0; MAX_W],
    amp_out: [0; MAX_W],
    pcm: [0; MAX_W],
    nconn: [0; MAX_W],
    conn: [0; MAX_W * MAX_CONN],
};

/// What [`plan`] found: paths from DACs to output pins, the volume amplifiers and the format.
pub(crate) struct Plan {
    /// Number of paths.
    pub n: usize,
    /// Nodes of each path from the pin to the DAC, `MAX_DEPTH` per path.
    pub nid: [u32; MAX_PINS * MAX_DEPTH],
    /// Connection index each node of a path uses (towards the next node).
    pub sel: [u32; MAX_PINS * MAX_DEPTH],
    /// Length of each path.
    pub len: [usize; MAX_PINS],
    /// Amplifier that sets the volume on each path (the output amplifier with steps that is
    /// closest to the DAC), 0 = none.
    pub vol: [u32; MAX_PINS],
    /// Sample rate (44100, or 48000 if a DAC cannot do 44.1 kHz).
    pub rate: u32,
    /// Stream format: rate, 16 bits, two channels.
    pub format: u32,
}

/// An empty plan, to be filled by [`plan`].
pub(crate) const EMPTY_PLAN: Plan = Plan {
    n: 0,
    nid: [0; MAX_PINS * MAX_DEPTH],
    sel: [0; MAX_PINS * MAX_DEPTH],
    len: [0; MAX_PINS],
    vol: [0; MAX_PINS],
    rate: 0,
    format: 0,
};

fn param(ctx: usize, send: SendFn, nid: u32, p: u32) -> u32 {
    send(ctx, nid, GET_PARAM | p)
}

/// Widget type of capabilities `caps`.
fn wtype(caps: u32) -> u32 {
    (caps >> 20) & 15
}

/// Reads the audio function group of a codec: every widget with its capabilities,
/// amplifiers, pin configuration and connections.
///
/// # Returns
/// False if the codec has no audio function group or too many widgets.
pub(crate) fn read(c: &mut Codec, ctx: usize, send: SendFn) -> bool {
    c.vendor = param(ctx, send, 0, P_VENDOR);
    let root = param(ctx, send, 0, P_NODES);
    let (start, count) = ((root >> 16) & 0xFF, root & 0xFF);
    let mut afg = 0;
    let mut f = start;
    while f < start + count {
        if param(ctx, send, f, P_FG_TYPE) & 0xFF == 1 {
            afg = f;
            break;
        }
        f += 1;
    }
    if afg == 0 {
        return false;
    }
    c.afg = afg;
    let sub = param(ctx, send, afg, P_NODES);
    c.first = (sub >> 16) & 0xFF;
    c.n = (sub & 0xFF) as usize;
    if c.n == 0 || c.n > MAX_W {
        return false;
    }
    let def_in = param(ctx, send, afg, P_AMP_IN);
    let def_out = param(ctx, send, afg, P_AMP_OUT);
    let def_pcm = param(ctx, send, afg, P_PCM);
    let mut i = 0;
    while i < c.n {
        let nid = c.first + i as u32;
        let caps = param(ctx, send, nid, P_WCAPS);
        c.caps[i] = caps;
        let over = caps & C_AMP_OVERRIDE != 0;
        c.amp_in[i] = if caps & C_IN_AMP == 0 {
            0
        } else if over {
            param(ctx, send, nid, P_AMP_IN)
        } else {
            def_in
        };
        c.amp_out[i] = if caps & C_OUT_AMP == 0 {
            0
        } else if over {
            param(ctx, send, nid, P_AMP_OUT)
        } else {
            def_out
        };
        c.pcm[i] = if wtype(caps) == W_OUT && caps & C_FORMAT_OVERRIDE != 0 {
            param(ctx, send, nid, P_PCM)
        } else {
            def_pcm
        };
        if wtype(caps) == W_PIN {
            c.pincap[i] = param(ctx, send, nid, P_PINCAP);
            c.cfg[i] = send(ctx, nid, GET_CONFIG);
        }
        c.nconn[i] = 0;
        if caps & C_CONN_LIST != 0 {
            read_connections(c, i, ctx, send);
        }
        i += 1;
    }
    true
}

/// Reads the connection list of widget `i`: four short (8-bit) or two long (16-bit) entries
/// per response; an entry with the top bit set stands for the whole range from the previous
/// entry up to it.
fn read_connections(c: &mut Codec, i: usize, ctx: usize, send: SendFn) {
    let nid = c.first + i as u32;
    let len = param(ctx, send, nid, P_CONN_LEN);
    let long = len & 0x80 != 0;
    let total = len & 0x7F;
    let (per, bits, range, mask) = if long {
        (2, 16, 0x8000, 0x7FFF)
    } else {
        (4, 8, 0x80, 0x7F)
    };
    let mut k = 0;
    let mut prev = 0;
    while k < total {
        let r = send(ctx, nid, GET_CONN_LIST | k);
        let mut e = 0;
        while e < per && k + e < total {
            let v = (r >> (bits * e)) & ((1 << bits) - 1);
            let id = v & mask;
            if v & range != 0 && prev != 0 {
                let mut x = prev + 1;
                while x <= id {
                    add_connection(c, i, x);
                    x += 1;
                }
            } else {
                add_connection(c, i, id);
            }
            prev = id;
            e += 1;
        }
        k += per;
    }
}

fn add_connection(c: &mut Codec, i: usize, nid: u32) {
    let n = c.nconn[i] as usize;
    if n < MAX_CONN {
        c.conn[i * MAX_CONN + n] = nid;
        c.nconn[i] = n as u32 + 1;
    }
}

/// Index of node `nid` among the widgets, or `NONE`.
fn index(c: &Codec, nid: u32) -> usize {
    if nid >= c.first && ((nid - c.first) as usize) < c.n {
        (nid - c.first) as usize
    } else {
        NONE
    }
}

/// Rank of widget `i` as an output pin (lower first), or `NONE` if it is not one: analog,
/// able to drive, connected to a jack or built in, and a line out (only the first pair of a
/// group; the others carry surround channels), headphone or speaker.
fn out_rank(c: &Codec, i: usize) -> usize {
    let caps = c.caps[i];
    let cfg = c.cfg[i];
    let device = (cfg >> 20) & 15;
    let jack = (cfg >> 16) & 15;
    if wtype(caps) != W_PIN
        || caps & C_DIGITAL != 0
        || c.pincap[i] & PC_OUT == 0
        || cfg >> 30 == 1
        || device > 2
        || jack == 5
        || jack == 6
    {
        return NONE;
    }
    if device == 0 && cfg & 15 != 0 {
        return NONE; // line out, but not the first pair of its group
    }
    let order = if device == 0 {
        0
    } else if device == 2 {
        1
    } else {
        2
    };
    (order * 16 + ((cfg >> 4) & 15)) as usize
}

/// Depth-first search from widget `i` (at position `d` of path `p`) to an analog DAC through
/// mixers and selectors.
fn search(c: &Codec, pl: &mut Plan, p: usize, d: usize, i: usize) -> bool {
    let t = wtype(c.caps[i]);
    pl.nid[p * MAX_DEPTH + d] = c.first + i as u32;
    if t == W_OUT {
        if c.caps[i] & C_DIGITAL != 0 {
            return false;
        }
        pl.len[p] = d + 1;
        return true;
    }
    if d + 1 >= MAX_DEPTH || !(t == W_MIXER || t == W_SELECTOR || (t == W_PIN && d == 0)) {
        return false;
    }
    let mut k = 0;
    while k < c.nconn[i] as usize {
        let j = index(c, c.conn[i * MAX_CONN + k]);
        let mut seen = j == NONE;
        let mut e = 0;
        while e <= d && !seen {
            seen = pl.nid[p * MAX_DEPTH + e] == c.first + j as u32;
            e += 1;
        }
        if !seen {
            pl.sel[p * MAX_DEPTH + d] = k as u32;
            if search(c, pl, p, d + 1, j) {
                return true;
            }
        }
        k += 1;
    }
    false
}

/// Finds the output pins and a path from a DAC to each, chooses the volume amplifiers and a
/// format every DAC on the paths supports.
///
/// # Returns
/// False if there is no analog output (an HDMI codec, for example).
pub(crate) fn plan(c: &Codec, pl: &mut Plan) -> bool {
    pl.n = 0;
    let mut rank = 0;
    while rank < 3 * 16 && pl.n < MAX_PINS {
        let mut i = 0;
        while i < c.n && pl.n < MAX_PINS {
            if out_rank(c, i) == rank && search(c, pl, pl.n, 0, i) {
                pl.n += 1;
            }
            i += 1;
        }
        rank += 1;
    }
    if pl.n == 0 {
        return false;
    }
    let mut r44 = true;
    let mut r48 = true;
    let mut p = 0;
    while p < pl.n {
        let len = pl.len[p];
        let dac = index(c, pl.nid[p * MAX_DEPTH + len - 1]);
        let pcm = c.pcm[dac];
        r44 = r44 && pcm & (1 << 5) != 0 && pcm & (1 << 17) != 0;
        r48 = r48 && pcm & (1 << 6) != 0 && pcm & (1 << 17) != 0;
        // volume: the output amplifier with steps nearest to the DAC
        pl.vol[p] = 0;
        let mut d = len;
        while d > 0 && pl.vol[p] == 0 {
            d -= 1;
            let nid = pl.nid[p * MAX_DEPTH + d];
            if (c.amp_out[index(c, nid)] >> 8) & 0x7F != 0 {
                pl.vol[p] = nid;
            }
        }
        p += 1;
    }
    if r44 || !r48 {
        pl.rate = 44100;
        pl.format = 0x4011; // 44.1 kHz base, 16 bits, two channels
    } else {
        pl.rate = 48000;
        pl.format = 0x0011;
    }
    true
}

/// Amplifier command for output amplifier caps `amp`: both channels, `gain` steps, or muted.
fn amp_out_cmd(amp: u32, gain: u32, mute: bool) -> u32 {
    let steps = (amp >> 8) & 0x7F;
    let g = if gain > steps { steps } else { gain };
    SET_AMP | 0xB000 | if mute { 0x80 } else { g }
}

/// Gain of amplifier caps `amp` for volume step `v` of `vmax`, 4 dB per step down from 0 dB.
fn volume_gain(amp: u32, v: u32, vmax: u32) -> u32 {
    let ofs = amp & 0x7F; // the step at 0 dB
    let quarter_db = ((amp >> 16) & 0x7F) + 1; // step size in 1/4 dB
    let down = (vmax - v) * 16 / quarter_db; // 4 dB = 16 quarters
    if down > ofs {
        0
    } else {
        ofs - down
    }
}

/// Switches the paths of `pl` on: everything powered, pins as outputs (headphone pins with
/// their amplifier), connections selected, the used mixer inputs unmuted and the others
/// muted, amplifiers at 0 dB (the volume amplifiers at step `v` of `vmax`), the DACs on
/// stream `tag` with the plan's format.
pub(crate) fn apply(c: &Codec, pl: &Plan, ctx: usize, send: SendFn, tag: u32, v: u32, vmax: u32) {
    send(ctx, c.afg, SET_POWER);
    let mut i = 0;
    while i < c.n {
        if c.caps[i] & C_POWER != 0 {
            send(ctx, c.first + i as u32, SET_POWER);
        }
        i += 1;
    }
    let mut p = 0;
    while p < pl.n {
        let mut d = 0;
        while d < pl.len[p] {
            let nid = pl.nid[p * MAX_DEPTH + d];
            let sel = pl.sel[p * MAX_DEPTH + d];
            let i = index(c, nid);
            let t = wtype(c.caps[i]);
            if t == W_PIN {
                let hp = (c.cfg[i] >> 20) & 15 == 2 && c.pincap[i] & PC_HP_DRIVE != 0;
                send(ctx, nid, SET_PIN_CTL | if hp { 0xC0 } else { 0x40 });
                if c.pincap[i] & PC_EAPD != 0 {
                    send(ctx, nid, SET_EAPD | 0x02);
                }
            }
            if (t == W_PIN || t == W_SELECTOR) && c.nconn[i] > 1 {
                send(ctx, nid, SET_CONN_SELECT | sel);
            }
            if t == W_MIXER && c.amp_in[i] != 0 {
                let mut k = 0;
                while k < c.nconn[i] {
                    let a = if k == sel { c.amp_in[i] & 0x7F } else { 0x80 };
                    send(ctx, nid, SET_AMP | 0x7000 | (k << 8) | a);
                    k += 1;
                }
            }
            if c.amp_out[i] != 0 {
                let amp = c.amp_out[i];
                send(ctx, nid, volume_cmd_for(amp, nid == pl.vol[p], v, vmax));
            }
            if t == W_OUT {
                send(ctx, nid, SET_FORMAT | pl.format);
                send(ctx, nid, SET_STREAM | (tag << 4));
            }
            d += 1;
        }
        p += 1;
    }
}

/// Output amplifier command: the volume for a volume amplifier, else 0 dB unmuted.
fn volume_cmd_for(amp: u32, is_vol: bool, v: u32, vmax: u32) -> u32 {
    if is_vol {
        amp_out_cmd(amp, volume_gain(amp, v, vmax), v == 0)
    } else {
        amp_out_cmd(amp, amp & 0x7F, false)
    }
}

/// Sets the volume amplifiers of `pl` to step `v` of `vmax` (4 dB per step, 0 silent).
pub(crate) fn set_volume(c: &Codec, pl: &Plan, ctx: usize, send: SendFn, v: u32, vmax: u32) {
    let mut p = 0;
    while p < pl.n {
        let nid = pl.vol[p];
        let mut dup = nid == 0;
        let mut q = 0;
        while q < p && !dup {
            dup = pl.vol[q] == nid;
            q += 1;
        }
        if !dup {
            send(
                ctx,
                nid,
                volume_cmd_for(c.amp_out[index(c, nid)], true, v, vmax),
            );
        }
        p += 1;
    }
}

/// True if `pl` has a volume amplifier (else the program scales the samples).
pub(crate) fn has_volume(pl: &Plan) -> bool {
    let mut p = 0;
    while p < pl.n {
        if pl.vol[p] != 0 {
            return true;
        }
        p += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A widget of the dump: node, capabilities, pin capabilities, pin configuration, input
    /// and output amplifier, rates and sizes, connections.
    type Node = (u32, u32, u32, u32, u32, u32, u32, Vec<u32>);

    /// One codec of a dump of `/proc/asound/card*/codec#*` (Linux), answering verbs like the
    /// real chip and recording the ones that set something.
    #[derive(Default)]
    struct Dump {
        vendor: u32,
        first: u32,
        nodes: Vec<Node>,
        def_pcm: u32,
        set: Vec<(u32, u32)>,
    }

    fn hex(s: &str) -> u32 {
        u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap()
    }

    fn amp_caps(line: &str) -> u32 {
        let field = |k: &str| {
            let a = line.find(k).unwrap() + k.len();
            hex(line[a..].split([',', ' ']).next().unwrap())
        };
        field("ofs=") | field("nsteps=") << 8 | field("stepsize=") << 16 | field("mute=") << 31
    }

    /// Parses all codecs of the dump.
    fn parse(text: &str) -> Vec<Dump> {
        let mut out: Vec<Dump> = Vec::new();
        let mut lines = text.lines();
        let mut rates = 0;
        while let Some(l) = lines.next() {
            let t = l.trim();
            if t.starts_with("Codec:") {
                out.push(Dump::default());
                continue;
            }
            let d = out.last_mut().unwrap();
            if let Some(v) = t.strip_prefix("Vendor Id: ") {
                d.vendor = hex(v);
            } else if let Some(r) = t.strip_prefix("Node 0x") {
                let nid = hex(&r[..2]);
                let caps = hex(r.split("wcaps ").nth(1).unwrap().split(':').next().unwrap());
                if d.nodes.is_empty() {
                    d.first = nid;
                }
                d.nodes.push((nid, caps, 0, 0, 0, 0, d.def_pcm, Vec::new()));
            } else if t.starts_with("rates [") {
                rates = hex(&t[7..t.find(']').unwrap()]);
            } else if t.starts_with("bits [") {
                let pcm = rates | hex(&t[6..t.find(']').unwrap()]) << 16;
                match d.nodes.last_mut() {
                    Some(n) => n.6 = pcm,
                    None => d.def_pcm = pcm,
                }
            } else if let Some(n) = d.nodes.last_mut() {
                if t.starts_with("Amp-In caps:") {
                    n.4 = amp_caps(t);
                } else if t.starts_with("Amp-Out caps:") {
                    n.5 = amp_caps(t);
                } else if let Some(v) = t.strip_prefix("Pincap ") {
                    n.2 = hex(v.split(':').next().unwrap());
                } else if let Some(v) = t.strip_prefix("Pin Default ") {
                    n.3 = hex(v.split(':').next().unwrap());
                } else if t.starts_with("Connection: ") && t != "Connection: 0" {
                    let list = lines.next().unwrap();
                    n.7 = list
                        .split_whitespace()
                        .map(|w| hex(w.trim_end_matches('*')))
                        .collect();
                }
            }
        }
        out
    }

    static DUMP: Mutex<Option<Dump>> = Mutex::new(None);

    /// The fake codec: GET_PARAM, GET_CONFIG and GET_CONN_LIST from the dump; every other
    /// verb is recorded.
    fn fake(_ctx: usize, nid: u32, cmd: u32) -> u32 {
        let mut g = DUMP.lock().unwrap();
        let d = g.as_mut().unwrap();
        let node = d.nodes.iter().find(|n| n.0 == nid).cloned();
        let (verb, pay) = (cmd >> 8, cmd & 0xFF);
        match (nid, verb) {
            (0, 0xF00) if pay == P_VENDOR => d.vendor,
            (0, 0xF00) if pay == P_NODES => 1 << 16 | 1,
            (1, 0xF00) if pay == P_FG_TYPE => 1,
            (1, 0xF00) if pay == P_NODES => d.first << 16 | d.nodes.len() as u32,
            (1, 0xF00) if pay == P_PCM => d.def_pcm,
            (1, 0xF00) => 0, // no default amplifiers ("N/A")
            (_, 0xF00) => {
                let n = node.unwrap();
                match pay {
                    P_WCAPS => n.1,
                    P_PINCAP => n.2,
                    P_AMP_IN => n.4,
                    P_AMP_OUT => n.5,
                    P_PCM => n.6,
                    P_CONN_LEN => n.7.len() as u32,
                    _ => 0,
                }
            }
            (_, 0xF1C) => node.unwrap().3,
            (_, 0xF02) => {
                let c = node.unwrap().7;
                (0..4)
                    .map(|e| c.get(pay as usize + e).copied().unwrap_or(0) << (8 * e))
                    .fold(0, |a, b| a | b)
            }
            _ => {
                d.set.push((nid, cmd));
                0
            }
        }
    }

    /// Reads codec `k` of the dump from the user's Haswell (Intel HDMI, Realtek ALC898).
    fn load(k: usize) -> Box<Codec> {
        let text = include_str!("../tests/data/hda-codecs-haswell.txt");
        let d = parse(text).remove(k);
        *DUMP.lock().unwrap() = Some(d);
        let mut c = Box::new(EMPTY_CODEC);
        assert!(read(&mut c, 0, fake));
        c
    }

    /// On the ALC898 the paths go from DAC 02 through mixer 0C to the green line out at the
    /// back (14) and to the headphone jack at the front (1B); mixer 0C sets the volume. The
    /// HDMI codec has no analog output.
    #[test]
    fn finds_the_analog_outputs_of_a_real_codec() {
        let hdmi = load(0);
        let mut pl = Box::new(EMPTY_PLAN);
        assert!(!plan(&hdmi, &mut pl), "HDMI has no analog output");

        let c = load(1);
        assert_eq!(c.vendor, 0x10EC0899);
        assert_eq!(c.n, 0x26 - 0x02 + 1);
        assert_eq!(c.nconn[(0x24 - 0x02) as usize], 12);
        assert!(plan(&c, &mut pl));
        assert_eq!(pl.n, 2);
        assert_eq!(&pl.nid[0..3], &[0x14, 0x0C, 0x02]);
        assert_eq!(&pl.nid[MAX_DEPTH..MAX_DEPTH + 3], &[0x1B, 0x0C, 0x02]);
        assert_eq!((pl.len[0], pl.len[1]), (3, 3));
        assert_eq!((pl.sel[0], pl.sel[1], pl.sel[MAX_DEPTH]), (0, 0, 0));
        assert_eq!((pl.vol[0], pl.vol[1]), (0x0C, 0x0C));
        assert_eq!((pl.rate, pl.format), (44100, 0x4011));

        apply(&c, &pl, 0, fake, 1, 15, 15);
        let set = DUMP.lock().unwrap().as_ref().unwrap().set.clone();
        let has = |nid: u32, cmd: u32| set.contains(&(nid, cmd));
        assert!(has(0x01, SET_POWER));
        assert!(has(0x14, SET_PIN_CTL | 0x40), "line out on");
        assert!(
            has(0x1B, SET_PIN_CTL | 0xC0),
            "headphones with their amplifier"
        );
        assert!(has(0x14, SET_CONN_SELECT) && has(0x1B, SET_CONN_SELECT));
        assert!(
            has(0x0C, SET_AMP | 0x7000),
            "mixer input 0 (the DAC) unmuted"
        );
        assert!(
            has(0x0C, SET_AMP | 0x7180),
            "mixer input 1 (loopback) muted"
        );
        assert!(has(0x0C, SET_AMP | 0xB000 | 0x57), "volume at 0 dB");
        assert!(
            has(0x14, SET_AMP | 0xB000) && has(0x1B, SET_AMP | 0xB000),
            "pins unmuted"
        );
        assert!(has(0x02, SET_FORMAT | 0x4011) && has(0x02, SET_STREAM | 0x10));

        // volume: 4 dB per step in steps of 0.75 dB, silent at 0
        assert_eq!(volume_gain(c.amp_out[(0x0C - 0x02) as usize], 15, 15), 0x57);
        assert_eq!(
            volume_gain(c.amp_out[(0x0C - 0x02) as usize], 12, 15),
            0x57 - 16
        );
        assert!(has_volume(&pl));
        DUMP.lock().unwrap().as_mut().unwrap().set.clear();
        set_volume(&c, &pl, 0, fake, 0, 15);
        let set = DUMP.lock().unwrap().as_ref().unwrap().set.clone();
        assert_eq!(set, vec![(0x0C, SET_AMP | 0xB080)], "one amplifier, muted");
    }

    /// Long connection lists and ranges ("from the previous entry up to this one").
    #[test]
    fn reads_ranges_in_connection_lists() {
        fn ranged(_ctx: usize, nid: u32, cmd: u32) -> u32 {
            match (nid, cmd) {
                (0, 0xF0004) => 1 << 16 | 1,
                (1, 0xF0005) => 1,
                (1, 0xF0004) => 2 << 16 | 1,
                (2, 0xF0009) => W_MIXER << 20 | C_CONN_LIST,
                (2, 0xF000E) => 3,           // three short entries:
                (2, 0xF0200) => 0x0005_8304, // 04, a "range" down to 03 (empty), 05
                _ => 0,
            }
        }
        let mut c = Box::new(EMPTY_CODEC);
        assert!(read(&mut c, 0, ranged));
        assert_eq!(&c.conn[0..c.nconn[0] as usize], &[0x04, 0x05]);
        fn ranged2(_ctx: usize, nid: u32, cmd: u32) -> u32 {
            match (nid, cmd) {
                (2, 0xF0200) => 0x0000_8702, // 02, then range up to 07
                (2, 0xF000E) => 2,
                _ => ranged(0, nid, cmd),
            }
        }
        let mut c = Box::new(EMPTY_CODEC);
        assert!(read(&mut c, 0, ranged2));
        assert_eq!(&c.conn[0..c.nconn[0] as usize], &[2, 3, 4, 5, 6, 7]);
    }
}
