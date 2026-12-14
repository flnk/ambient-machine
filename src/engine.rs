//! Ambient audio engine: generative scheduler + synth + FX chain.
//! No allocations or locks (apart from a try_lock for the scope) in the audio path.

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------- shared state

pub struct AF(AtomicU32);
impl AF {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Relaxed)
    }
}

pub struct World {
    pub name: &'static str,
    pub root: f32,
    pub scale: &'static [i32],
    pub hue: f32,
    pub bpm: f32,
}

pub const WORLDS: [World; 3] = [
    World { name: "fog", root: 38.0, scale: &[0, 3, 5, 7, 10], hue: 195.0, bpm: 62.0 },
    World { name: "space", root: 36.0, scale: &[0, 2, 4, 6, 7, 9, 11], hue: 270.0, bpm: 72.0 },
    World { name: "night", root: 33.0, scale: &[0, 3, 5, 7, 8, 10], hue: 28.0, bpm: 54.0 },
];

pub const EQ_FREQS: [f32; 8] = [60.0, 130.0, 280.0, 600.0, 1300.0, 2800.0, 6000.0, 13000.0];
pub const EQ_LABELS: [&str; 8] = ["60", "130", "280", "600", "1.3k", "2.8k", "6k", "13k"];
pub const EQ_RANGE: f32 = 15.0;
pub const EQ_PRESETS: [(&str, [f32; 8]); 4] = [
    ("flat", [0.0; 8]),
    ("warm", [5.0, 4.0, 2.0, 0.0, -1.0, -3.0, -5.0, -7.0]),
    ("bright", [-4.0, -3.0, -1.0, 0.0, 2.0, 5.0, 8.0, 9.0]),
    ("bass", [10.0, 7.0, 3.0, 0.0, -1.0, -2.0, -2.0, -2.0]),
];

pub struct Params {
    pub playing: AtomicBool,
    pub world: AtomicUsize,
    pub volume: AF,
    pub fade: AF,
    pub tempo: AF,
    pub rev_mix: AF,
    pub rev_size: AF,
    pub dl_mix: AF,
    pub dl_time: AF,
    pub dl_fb: AF,
    pub dl_sync: AtomicBool,
    pub tone: AF,
    pub eq: [AF; 8],
    // musical character
    pub density: AF,
    pub wander: AF,
    pub register: AF,
    pub timbre: AtomicUsize,
    pub transpose: AF,
    pub drift: AtomicBool,
    pub evolve: AF,
    // manual note request (scale position + 1), and the current key as MIDI (output)
    pub trigger: AtomicU32,
    pub key_now: AF,
}

impl Params {
    pub fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            world: AtomicUsize::new(0),
            volume: AF::new(0.6),
            fade: AF::new(1.0),
            tempo: AF::new(1.0),
            rev_mix: AF::new(65.0),
            rev_size: AF::new(7.0),
            dl_mix: AF::new(25.0),
            dl_time: AF::new(620.0),
            dl_fb: AF::new(38.0),
            dl_sync: AtomicBool::new(false),
            tone: AF::new(700.0),
            eq: std::array::from_fn(|_| AF::new(0.0)),
            density: AF::new(24.0),
            wander: AF::new(30.0),
            register: AF::new(0.0),
            timbre: AtomicUsize::new(0),
            transpose: AF::new(0.0),
            drift: AtomicBool::new(false),
            evolve: AF::new(25.0),
            trigger: AtomicU32::new(0),
            key_now: AF::new(36.0),
        }
    }
    pub fn bpm(&self) -> f32 {
        WORLDS[self.world.load(Relaxed).min(2)].bpm * self.tempo.get()
    }
}

pub enum Ev {
    Pulse,
    Note,
}

/// Mono scope buffer + level, read by the UI.
pub struct Meter {
    pub ring: Mutex<Vec<f32>>,
    pub pos: AtomicUsize,
    pub level: AF,
}
pub const SCOPE: usize = 2048;
impl Meter {
    pub fn new() -> Self {
        Self { ring: Mutex::new(vec![0.0; SCOPE]), pos: AtomicUsize::new(0), level: AF::new(0.0) }
    }
}

// ---------------------------------------------------------------- helpers

pub fn mtof(m: f32) -> f32 {
    440.0 * 2f32.powf((m - 69.0) / 12.0)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn f(&mut self) -> f32 {
        ((self.next() >> 40) as f32) / 16777216.0
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    LowPass,
    HighPass,
    LowShelf,
    HighShelf,
    Peaking,
}

#[derive(Clone, Copy, Default)]
pub struct Coef {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

pub fn eq_kind(i: usize) -> Kind {
    match i {
        0 => Kind::LowShelf,
        7 => Kind::HighShelf,
        _ => Kind::Peaking,
    }
}
pub fn eq_q(i: usize) -> f32 {
    if i == 0 || i == 7 { 0.7 } else { 1.2 }
}

pub fn coef(kind: Kind, f: f32, q: f32, gain_db: f32, sr: f32) -> Coef {
    let w0 = 2.0 * PI * (f / sr).min(0.49);
    let (s, c) = w0.sin_cos();
    let a = 10f32.powf(gain_db / 40.0);
    let alpha = s / (2.0 * q);
    let sa = a.sqrt();
    let sh = s * std::f32::consts::FRAC_1_SQRT_2; // shelf slope S = 1
    let (b0, b1, b2, a0, a1, a2) = match kind {
        Kind::LowPass => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha),
        Kind::HighPass => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + alpha, -2.0 * c, 1.0 - alpha),
        Kind::Peaking => (1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a),
        Kind::LowShelf => (
            a * ((a + 1.0) - (a - 1.0) * c + 2.0 * sa * sh),
            2.0 * a * ((a - 1.0) - (a + 1.0) * c),
            a * ((a + 1.0) - (a - 1.0) * c - 2.0 * sa * sh),
            (a + 1.0) + (a - 1.0) * c + 2.0 * sa * sh,
            -2.0 * ((a - 1.0) + (a + 1.0) * c),
            (a + 1.0) + (a - 1.0) * c - 2.0 * sa * sh,
        ),
        Kind::HighShelf => (
            a * ((a + 1.0) + (a - 1.0) * c + 2.0 * sa * sh),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
            a * ((a + 1.0) + (a - 1.0) * c - 2.0 * sa * sh),
            (a + 1.0) - (a - 1.0) * c + 2.0 * sa * sh,
            2.0 * ((a - 1.0) - (a + 1.0) * c),
            (a + 1.0) - (a - 1.0) * c - 2.0 * sa * sh,
        ),
    };
    Coef { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
}

impl Coef {
    /// magnitude response in dB at frequency `f`
    pub fn mag_db(&self, f: f32, sr: f32) -> f32 {
        let w = 2.0 * PI * f / sr;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-20)).max(1e-20).log10()
    }
}

#[derive(Clone, Copy, Default)]
struct Bq {
    c: Coef,
    z1: f32,
    z2: f32,
}
impl Bq {
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.c.b0 * x + self.z1;
        self.z1 = self.c.b1 * x - self.c.a1 * y + self.z2;
        self.z2 = self.c.b2 * x - self.c.a2 * y;
        y
    }
}

struct Dl {
    buf: Vec<f32>,
    w: usize,
}
impl Dl {
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n.max(4)], w: 0 }
    }
    #[inline]
    fn read(&self, d: f32) -> f32 {
        let n = self.buf.len();
        let mut rp = self.w as f32 - d;
        if rp < 0.0 {
            rp += n as f32;
        }
        let i0 = rp as usize;
        let fr = rp - i0 as f32;
        let i0 = i0 % n;
        let i1 = (i0 + 1) % n;
        self.buf[i0] * (1.0 - fr) + self.buf[i1] * fr
    }
    #[inline]
    fn write(&mut self, x: f32) {
        self.buf[self.w] = x;
        self.w += 1;
        if self.w == self.buf.len() {
            self.w = 0;
        }
    }
}

struct Ap {
    buf: Vec<f32>,
    i: usize,
    g: f32,
}
impl Ap {
    fn new(n: usize, g: f32) -> Self {
        Self { buf: vec![0.0; n.max(2)], i: 0, g }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let d = self.buf[self.i];
        let w = x + self.g * d;
        self.buf[self.i] = w;
        self.i += 1;
        if self.i == self.buf.len() {
            self.i = 0;
        }
        d - self.g * w
    }
}

/// 8-line feedback delay network with input diffusion, damping and slow modulation.
struct Fdn {
    lines: Vec<Dl>,
    len: [f32; 8],
    lp: [f32; 8],
    ph: [f32; 8],
    rate: [f32; 8],
    ap_l: Vec<Ap>,
    ap_r: Vec<Ap>,
    damp: f32,
    g: [f32; 8],
    g_t: [f32; 8],
}
impl Fdn {
    fn new(sr: f32) -> Self {
        let k = sr / 48000.0;
        let base = [1933.0, 2161.0, 2399.0, 2663.0, 2927.0, 3203.0, 3461.0, 3779.0];
        let len: [f32; 8] = std::array::from_fn(|i| (base[i] * k).round());
        let lines = (0..8).map(|i| Dl::new(len[i] as usize + 64)).collect();
        let ap = |v: [f32; 4]| v.iter().map(|&n| Ap::new((n * k) as usize, 0.7)).collect::<Vec<_>>();
        Self {
            lines,
            len,
            lp: [0.0; 8],
            ph: std::array::from_fn(|i| i as f32 * 0.8),
            rate: std::array::from_fn(|i| 2.0 * PI * (0.07 + 0.031 * i as f32) / sr),
            ap_l: ap([142.0, 107.0, 379.0, 277.0]),
            ap_r: ap([151.0, 113.0, 397.0, 263.0]),
            damp: (-2.0 * PI * 6000.0 / sr).exp(),
            g: [0.9; 8],
            g_t: [0.9; 8],
        }
    }
    fn set_rt60(&mut self, rt60: f32, sr: f32) {
        for i in 0..8 {
            self.g_t[i] = 10f32.powf(-3.0 * self.len[i] / (sr * rt60.max(0.2)));
        }
    }
    #[inline]
    fn run(&mut self, il: f32, ir: f32) -> (f32, f32) {
        let mut dl = il;
        for a in self.ap_l.iter_mut() {
            dl = a.run(dl);
        }
        let mut dr = ir;
        for a in self.ap_r.iter_mut() {
            dr = a.run(dr);
        }
        let mut y = [0.0f32; 8];
        for i in 0..8 {
            self.ph[i] += self.rate[i];
            if self.ph[i] > 2.0 * PI {
                self.ph[i] -= 2.0 * PI;
            }
            let v = self.lines[i].read(self.len[i] + 7.0 * self.ph[i].sin() + 8.0);
            self.lp[i] = v * (1.0 - self.damp) + self.lp[i] * self.damp;
            y[i] = self.lp[i];
        }
        let out_l = (y[0] + y[2] + y[4] + y[6]) * 0.5;
        let out_r = (y[1] + y[3] + y[5] + y[7]) * 0.5;
        // Walsh-Hadamard mixing
        let mut h = y;
        let mut s = 1;
        while s < 8 {
            let mut i = 0;
            while i < 8 {
                for j in i..i + s {
                    let (a, b) = (h[j], h[j + s]);
                    h[j] = a + b;
                    h[j + s] = a - b;
                }
                i += s * 2;
            }
            s *= 2;
        }
        for i in 0..8 {
            self.g[i] += (self.g_t[i] - self.g[i]) * 0.0005;
            let inp = if i % 2 == 0 { dl } else { dr };
            let sign = if (i / 2) % 2 == 0 { 1.0 } else { -1.0 };
            self.lines[i].write(inp * 0.35 * sign + h[i] * 0.353_553_4 * self.g[i]);
        }
        (out_l, out_r)
    }
}

#[inline]
fn tri(p: f32) -> f32 {
    4.0 * (p - 0.5).abs() - 1.0
}
#[inline]
fn blep(mut t: f32, dt: f32) -> f32 {
    if t < dt {
        t /= dt;
        2.0 * t - t * t - 1.0
    } else if t > 1.0 - dt {
        t = (t - 1.0) / dt;
        t * t + 2.0 * t + 1.0
    } else {
        0.0
    }
}
#[inline]
fn saw(p: f32, dt: f32) -> f32 {
    2.0 * p - 1.0 - blep(p, dt)
}
#[inline]
fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a < 0.9 { x } else { x.signum() * (0.9 + 0.1 * ((a - 0.9) / 0.1).tanh()) }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    active: bool,
    kind: u8,
    ph: [f32; 3],
    inc: [f32; 3],
    age: f32,
    dur: f32,
    pk: f32,
    gl: f32,
    gr: f32,
}


// ---------------------------------------------------------------- engine

const BLOCK: usize = 32;
const LEVEL: f32 = 1.4;

pub struct Engine {
    sr: f32,
    p: Arc<Params>,
    rng: Rng,
    tx: Option<SyncSender<Ev>>,
    meter: Option<Arc<Meter>>,
    step: u64,
    counter: f32,
    idle: bool,
    voices: [Voice; 32],
    dph: [f32; 3],
    dfreq: [f32; 3],
    lfo: f32,
    cutoff: f32,
    lp: [Bq; 2],
    hp: [Bq; 2],
    dline: [Dl; 2],
    dlp: [Bq; 2],
    dt: f32,
    dl_gain: f32,
    dl_fb: f32,
    rev_gain: f32,
    fdn: Fdn,
    eq: [[Bq; 2]; 8],
    eq_cur: [f32; 8],
    master: f32,
    env: f32,
    lim_atk: f32,
    lim_rel: f32,
    lev: f32,
    pos: usize,
    key_off: f32,
    drift_left: f32,
    evo: f32,
    evo_dens: f32,
    evo_cut: f32,
}

impl Engine {
    pub fn new(sr: f32, p: Arc<Params>, seed: u64, meter: Option<Arc<Meter>>, tx: Option<SyncSender<Ev>>) -> Self {
        let mut e = Self {
            sr,
            p,
            rng: Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1),
            tx,
            meter,
            step: 0,
            counter: 0.0,
            idle: true,
            voices: [Voice::default(); 32],
            dph: [0.0; 3],
            dfreq: [0.0; 3],
            lfo: 0.0,
            cutoff: 700.0,
            lp: [Bq::default(); 2],
            hp: [Bq::default(); 2],
            dline: [Dl::new((sr * 2.6) as usize), Dl::new((sr * 2.6) as usize)],
            dlp: [Bq::default(); 2],
            dt: sr * 0.62,
            dl_gain: 0.25,
            dl_fb: 0.38,
            rev_gain: 0.975,
            fdn: Fdn::new(sr),
            eq: [[Bq::default(); 2]; 8],
            eq_cur: [0.0; 8],
            master: 0.0,
            env: 0.0,
            lim_atk: (-1.0 / (0.004 * sr)).exp(),
            lim_rel: (-1.0 / (0.3 * sr)).exp(),
            lev: 0.0,
            pos: 6,
            key_off: 0.0,
            drift_left: 90.0 * sr,
            evo: 0.0,
            evo_dens: 1.0,
            evo_cut: 0.0,
        };
        let w = &WORLDS[e.p.world.load(Relaxed).min(2)];
        for (i, iv) in [0.0, 7.0, 12.0].iter().enumerate() {
            e.dfreq[i] = mtof(w.root + iv);
        }
        let hp = coef(Kind::HighPass, 1500.0, 0.707, 0.0, sr);
        let dlp = coef(Kind::LowPass, 3000.0, 0.707, 0.0, sr);
        for c in 0..2 {
            e.hp[c].c = hp;
            e.dlp[c].c = dlp;
            for b in 0..8 {
                e.eq[b][c].c = coef(eq_kind(b), EQ_FREQS[b], eq_q(b), 0.0, sr);
            }
        }
        e
    }

    fn root_eff(&self) -> f32 {
        WORLDS[self.p.world.load(Relaxed).min(2)].root + self.p.transpose.get().round() + self.key_off
    }

    fn spawn_note(&mut self, forced: Option<usize>) {
        let wi = self.p.world.load(Relaxed).min(2);
        let w = &WORLDS[wi];
        let tempo = self.p.tempo.get();
        let len = w.scale.len();
        let total = len * 3;
        let pos = match forced {
            Some(i) => i.min(total - 1),
            None => {
                let wander = self.p.wander.get() / 100.0;
                if self.rng.f() < wander {
                    let mut step: i32 = if self.rng.f() < 0.5 { -1 } else { 1 };
                    if self.rng.f() < 0.3 {
                        step *= 2;
                    }
                    (self.pos as i32 + step).clamp(0, total as i32 - 1) as usize
                } else {
                    ((self.rng.f() * total as f32) as usize).min(total - 1)
                }
            }
        };
        self.pos = pos;
        let reg = self.p.register.get().round().clamp(-1.0, 1.0) * 12.0;
        let f = mtof(self.root_eff() + w.scale[pos % len] as f32 + 12.0 * (1.0 + (pos / len) as f32) + reg);
        let kind = self.p.timbre.load(Relaxed).min(2) as u8;
        let dur = if kind == 1 { 5.0 + self.rng.f() * 5.0 } else { 9.0 + self.rng.f() * 7.0 } / tempo.powf(0.6);
        let pk = 0.05 / tempo.sqrt();
        // find a free voice, else steal the oldest
        let mut idx = 0;
        let mut best = -1.0f32;
        for (i, v) in self.voices.iter().enumerate() {
            if !v.active {
                idx = i;
                break;
            }
            let a = v.age / v.dur;
            if a > best {
                best = a;
                idx = i;
            }
        }
        let cent = |c: f32| 2f32.powf(c / 1200.0);
        let sr = self.sr;
        let pan = (self.rng.f() * 2.0 - 1.0) * 0.5;
        let x = (pan + 1.0) * 0.5 * PI * 0.5;
        let (r0, r1, r2) = (self.rng.f(), self.rng.f(), self.rng.f());
        let (inc, ph) = match kind {
            1 => ([f / sr, f * 3.5 / sr, 0.0], [0.0, 0.0, 0.0]),
            2 => ([f * cent(-9.0) / sr, f / sr, f * cent(9.0) / sr], [r0, r1, r2]),
            _ => ([f * cent(-7.0) / sr, f * cent(7.0) / sr, f * 2.0 * cent(3.0) / sr], [r0, r1, 0.0]),
        };
        self.voices[idx] = Voice {
            active: true,
            kind,
            ph,
            inc,
            age: 0.0,
            dur: dur * sr,
            pk,
            gl: x.cos() * std::f32::consts::SQRT_2,
            gr: x.sin() * std::f32::consts::SQRT_2,
        };
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Ev::Note);
        }
    }

    fn trigger(&mut self) {
        let s = self.step % 16;
        if s % 4 == 0 {
            let dens = (self.p.density.get() / 100.0 * self.evo_dens).clamp(0.0, 1.0);
            if self.step == 0 || self.rng.f() < dens {
                self.spawn_note(None);
            }
            if let Some(tx) = &self.tx {
                let _ = tx.try_send(Ev::Pulse);
            }
        }
        self.step += 1;
    }

    /// Process any number of frames. Output is split stereo.
    pub fn process(&mut self, ol: &mut [f32], or: &mut [f32]) {
        enable_ftz();
        let n = ol.len().min(or.len());
        let mut i = 0;
        while i < n {
            let m = BLOCK.min(n - i);
            self.block(&mut ol[i..i + m], &mut or[i..i + m]);
            i += m;
        }
        // level + scope for the UI
        if let Some(meter) = &self.meter {
            let mut s = 0.0f32;
            for k in 0..n {
                let v = 0.5 * (ol[k] + or[k]);
                s += v * v;
            }
            let rms = (s / n.max(1) as f32).sqrt();
            self.lev += (rms - self.lev) * 0.5;
            meter.level.set(self.lev);
            if let Ok(mut r) = meter.ring.try_lock() {
                let mut pos = meter.pos.load(Relaxed);
                for k in 0..n {
                    r[pos] = 0.5 * (ol[k] + or[k]);
                    pos += 1;
                    if pos == SCOPE {
                        pos = 0;
                    }
                }
                meter.pos.store(pos, Relaxed);
            }
        }
    }

    fn block(&mut self, ol: &mut [f32], or: &mut [f32]) {
        let n = ol.len();
        let nf = n as f32;
        let sr = self.sr;
        let pa = self.p.clone();
        let p = &*pa;
        let playing = p.playing.load(Relaxed);
        let wi = p.world.load(Relaxed).min(2);
        let w = &WORLDS[wi];
        let tempo = p.tempo.get();
        p.key_now.set(self.root_eff());

        // master fade in/out
        let vol = p.volume.get().clamp(0.0, 1.0);
        let target = if playing { 0.9 * vol.powf(1.5) * p.fade.get().clamp(0.0, 1.0) * LEVEL } else { 0.0 };
        let tc = if playing { 1.2 } else { 0.9 };
        self.master += (target - self.master) * (1.0 - (-nf / (sr * tc)).exp());
        if !playing && self.master < 1e-4 {
            ol.fill(0.0);
            or.fill(0.0);
            self.idle = true;
            return;
        }
        if playing && self.idle {
            self.idle = false;
            self.step = 0;
            self.counter = 0.1 * sr;
        }

        // slow macro evolution, key drift, manual notes
        self.evo += 2.0 * PI * nf / (sr * 170.0);
        let a_evo = p.evolve.get() / 100.0;
        self.evo_dens = 1.0 + a_evo * 0.9 * self.evo.sin();
        self.evo_cut = a_evo * 420.0 * (self.evo * 0.37 + 1.3).sin();
        if p.drift.load(Relaxed) {
            self.drift_left -= nf;
            if self.drift_left <= 0.0 {
                let opts = [0.0f32, -5.0, -2.0, 2.0, 5.0, 7.0];
                for _ in 0..8 {
                    let o = opts[(self.rng.f() * opts.len() as f32) as usize % opts.len()];
                    if (o - self.key_off).abs() > 0.1 {
                        self.key_off = o;
                        break;
                    }
                }
                self.drift_left = (70.0 + self.rng.f() * 80.0) * sr;
            }
        } else {
            self.key_off = 0.0;
        }
        p.key_now.set(self.root_eff());
        let tr = p.trigger.swap(0, Relaxed);
        if tr != 0 {
            self.spawn_note(Some(tr as usize - 1));
        }

        // smoothed parameters
        let k12 = 1.0 - (-nf / (sr * 0.12)).exp();
        let k30 = 1.0 - (-nf / (sr * 0.3)).exp();
        let k60 = 1.0 - (-nf / (sr * 0.6)).exp();
        let k25 = 1.0 - (-nf / (sr * 2.5)).exp();
        self.rev_gain += (p.rev_mix.get() / 100.0 * 1.5 - self.rev_gain) * k12;
        self.dl_gain += (p.dl_mix.get() / 100.0 - self.dl_gain) * k12;
        self.dl_fb += (p.dl_fb.get() / 100.0 - self.dl_fb) * k12;
        let bpm = w.bpm * tempo;
        let dt_target = if p.dl_sync.load(Relaxed) { 60.0 / bpm * 0.75 } else { p.dl_time.get() / 1000.0 } * sr;
        self.dt += (dt_target.clamp(32.0, sr * 2.5) - self.dt) * k30;
        self.fdn.set_rt60(p.rev_size.get() * 0.8, sr);
        for (i, iv) in [0.0f32, 7.0, 12.0].iter().enumerate() {
            let t = mtof(self.root_eff() + iv);
            self.dfreq[i] += (t - self.dfreq[i]) * k25;
        }
        let tone = p.tone.get();
        self.cutoff += (tone - self.cutoff) * k60;
        // filter breathing
        self.lfo += 2.0 * PI * 0.05 * tempo * nf / sr;
        if self.lfo > 2.0 * PI {
            self.lfo -= 2.0 * PI;
        }
        let fc = (self.cutoff + self.evo_cut + 260.0 * self.lfo.sin()).clamp(60.0, sr * 0.45);
        let c = coef(Kind::LowPass, fc, 1.0, 0.0, sr);
        self.lp[0].c = c;
        self.lp[1].c = c;
        for b in 0..8 {
            let t = p.eq[b].get().clamp(-EQ_RANGE, EQ_RANGE);
            if (t - self.eq_cur[b]).abs() > 1e-3 {
                self.eq_cur[b] += (t - self.eq_cur[b]) * 0.35;
                if (t - self.eq_cur[b]).abs() < 1e-3 {
                    self.eq_cur[b] = t;
                }
                let c = coef(eq_kind(b), EQ_FREQS[b], eq_q(b), self.eq_cur[b], sr);
                self.eq[b][0].c = c;
                self.eq[b][1].c = c;
            }
        }

        let sps = sr * 60.0 / bpm / 4.0;
        let (pan_a, pan_b) = ((0.2f32 * PI * 0.5).cos(), (0.2f32 * PI * 0.5).sin());
        let master = self.master;

        for i in 0..n {
            self.counter -= 1.0;
            if self.counter <= 0.0 {
                self.trigger();
                self.counter += sps;
            }
            // drone: root (sine) + fifth (triangle) + octave (sine)
            for d in 0..3 {
                self.dph[d] += self.dfreq[d] / sr;
                if self.dph[d] >= 1.0 {
                    self.dph[d] -= 1.0;
                }
            }
            let drone = (2.0 * PI * self.dph[0]).sin() * 0.16 + tri(self.dph[1]) * 0.05 + (2.0 * PI * self.dph[2]).sin() * 0.05;
            let (mut bl, mut br, mut al, mut ar) = (drone, drone, 0.0f32, 0.0f32);
            for v in self.voices.iter_mut() {
                if !v.active {
                    continue;
                }
                let a = v.age / v.dur;
                if a >= 1.0 {
                    v.active = false;
                    continue;
                }
                match v.kind {
                    1 => {
                        let att = 0.015 * sr;
                        let tail = if a > 0.93 { (1.0 - a) / 0.07 } else { 1.0 };
                        let env = if v.age < att { v.age / att } else { (-(v.age - att) / (v.dur * 0.28)).exp() } * tail;
                        let idx = 2.2 * (-v.age / (v.dur * 0.12)).exp() + 0.25;
                        let sv = (2.0 * PI * v.ph[0] + idx * (2.0 * PI * v.ph[1]).sin()).sin();
                        let t = sv * v.pk * env * 2.2;
                        bl += t * v.gl;
                        br += t * v.gr;
                    }
                    2 => {
                        let env = if a < 0.4 { a / 0.4 } else { 1.0 - (a - 0.4) / 0.6 };
                        let t = (saw(v.ph[0], v.inc[0]) + saw(v.ph[1], v.inc[1]) + saw(v.ph[2], v.inc[2])) * v.pk * 0.5 * env;
                        bl += t * v.gl;
                        br += t * v.gr;
                    }
                    _ => {
                        let env = if a < 0.4 { a / 0.4 } else { 1.0 - (a - 0.4) / 0.6 };
                        let t = (tri(v.ph[0]) + tri(v.ph[1])) * v.pk * env;
                        let sw = saw(v.ph[2], v.inc[2]) * v.pk * 0.1 * env;
                        bl += t * v.gl;
                        br += t * v.gr;
                        al += sw;
                        ar += sw;
                    }
                }
                for k in 0..3 {
                    v.ph[k] += v.inc[k];
                    if v.ph[k] >= 1.0 {
                        v.ph[k] -= 1.0;
                    }
                }
                v.age += 1.0;
            }
            let fl = self.lp[0].run(bl);
            let fr = self.lp[1].run(br);
            let al = self.hp[0].run(al);
            let ar = self.hp[1].run(ar);

            // ping-pong delay, repeats get darker
            let dl_out = self.dline[0].read(self.dt);
            let dr_out = self.dline[1].read(self.dt);
            let din = (fl + fr) * 0.5 * self.dl_gain;
            let fb_l = self.dlp[0].run(dl_out) * self.dl_fb;
            let fb_r = self.dlp[1].run(dr_out) * self.dl_fb;
            self.dline[0].write(din + fb_r);
            self.dline[1].write(fb_l);
            let dsl = dl_out * pan_a + dr_out * pan_b;
            let dsr = dl_out * pan_b + dr_out * pan_a;

            let (wl, wr) = self.fdn.run((fl + al + dsl) * self.rev_gain, (fr + ar + dsr) * self.rev_gain);
            let mut sl = (fl * 0.4 + al + dsl + wl * 0.95) * master;
            let mut sr_ = (fr * 0.4 + ar + dsr + wr * 0.95) * master;

            for b in 0..8 {
                sl = self.eq[b][0].run(sl);
                sr_ = self.eq[b][1].run(sr_);
            }

            // limiter (threshold -8 dB, ratio 10, soft knee 6 dB)
            let peak = sl.abs().max(sr_.abs());
            let coef_e = if peak > self.env { self.lim_atk } else { self.lim_rel };
            self.env = peak + coef_e * (self.env - peak);
            let over = 20.0 * (self.env + 1e-9).log10() + 8.0;
            let red = if 2.0 * over < -6.0 {
                0.0
            } else if 2.0 * over.abs() <= 6.0 {
                (0.1 - 1.0) * (over + 3.0).powi(2) / 12.0
            } else {
                (0.1 - 1.0) * over
            };
            let g = 10f32.powf(red / 20.0);
            ol[i] = soft_clip(sl * g);
            or[i] = soft_clip(sr_ * g);
        }
    }
}

#[allow(deprecated)]
#[inline]
fn enable_ftz() {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        _mm_setcsr(_mm_getcsr() | 0x8040);
    }
}
