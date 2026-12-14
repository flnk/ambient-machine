use crate::audio::{self, Rec};
use crate::engine::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Mesh, Modifiers, Pos2, Rect, Sense, Shape, Stroke, Ui};
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ config

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub world: usize,
    pub vol: f32,
    pub eq: [f32; 8],
    pub tempo: f32,
    pub rev_mix: f32,
    pub rev_size: f32,
    pub dl_mix: f32,
    pub dl_time: f32,
    pub dl_fb: f32,
    pub dl_sync: bool,
    pub panel: bool,
    pub theme: u8,
    pub density: f32,
    pub wander: f32,
    pub register: f32,
    pub timbre: usize,
    pub transpose: f32,
    pub drift: bool,
    pub evolve: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            world: 0,
            vol: 0.6,
            eq: [0.0; 8],
            tempo: 1.0,
            rev_mix: 65.0,
            rev_size: 7.0,
            dl_mix: 25.0,
            dl_time: 620.0,
            dl_fb: 38.0,
            dl_sync: false,
            panel: false,
            theme: 0,
            density: 24.0,
            wander: 30.0,
            register: 0.0,
            timbre: 0,
            transpose: 0.0,
            drift: false,
            evolve: 25.0,
        }
    }
}

fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

impl Config {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("ambient").join("state.json"))
    }
    pub fn load() -> Self {
        let mut c: Config = Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        c.world = c.world.min(2);
        c.vol = clampf(c.vol, 0.0, 1.0);
        c.tempo = clampf(c.tempo, 0.5, 2.0);
        c.rev_mix = clampf(c.rev_mix, 0.0, 100.0);
        c.rev_size = clampf(c.rev_size, 1.0, 12.0);
        c.dl_mix = clampf(c.dl_mix, 0.0, 100.0);
        c.dl_time = clampf(c.dl_time, 60.0, 1200.0);
        c.dl_fb = clampf(c.dl_fb, 0.0, 85.0);
        for g in c.eq.iter_mut() {
            *g = clampf(*g, -EQ_RANGE, EQ_RANGE);
        }
        c.theme = c.theme.min(2);
        c.density = clampf(c.density, 0.0, 100.0);
        c.wander = clampf(c.wander, 0.0, 100.0);
        c.register = clampf(c.register, -1.0, 1.0);
        c.timbre = c.timbre.min(2);
        c.transpose = clampf(c.transpose, -6.0, 6.0);
        c.evolve = clampf(c.evolve, 0.0, 100.0);
        c
    }
    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(s) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, s);
            }
        }
    }
    pub fn apply(&self, p: &Params) {
        p.world.store(self.world, Relaxed);
        p.volume.set(self.vol);
        p.tempo.set(self.tempo);
        p.rev_mix.set(self.rev_mix);
        p.rev_size.set(self.rev_size);
        p.dl_mix.set(self.dl_mix);
        p.dl_time.set(self.dl_time);
        p.dl_fb.set(self.dl_fb);
        p.dl_sync.store(self.dl_sync, Relaxed);
        for i in 0..8 {
            p.eq[i].set(self.eq[i]);
        }
        p.density.set(self.density);
        p.wander.set(self.wander);
        p.register.set(self.register);
        p.timbre.store(self.timbre, Relaxed);
        p.transpose.set(self.transpose);
        p.drift.store(self.drift, Relaxed);
        p.evolve.set(self.evolve);
    }
    fn from_params(p: &Params, panel: bool, theme: u8) -> Self {
        Self {
            world: p.world.load(Relaxed),
            vol: p.volume.get(),
            eq: std::array::from_fn(|i| p.eq[i].get()),
            tempo: p.tempo.get(),
            rev_mix: p.rev_mix.get(),
            rev_size: p.rev_size.get(),
            dl_mix: p.dl_mix.get(),
            dl_time: p.dl_time.get(),
            dl_fb: p.dl_fb.get(),
            dl_sync: p.dl_sync.load(Relaxed),
            panel,
            theme,
            density: p.density.get(),
            wander: p.wander.get(),
            register: p.register.get(),
            timbre: p.timbre.load(Relaxed),
            transpose: p.transpose.get(),
            drift: p.drift.load(Relaxed),
            evolve: p.evolve.get(),
        }
    }
}

// ------------------------------------------------------------------ drawing helpers

fn hsl(h: f32, s: f32, l: f32, a: f32) -> Color32 {
    let (s, l) = (s / 100.0, l / 100.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let q = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(q(r), q(g), q(b), (a * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// Soft radial gradient: solid inside `r_in`, fading linearly to `col_out` at `r_out`.
fn radial(ui: &Ui, c: Pos2, r_in: f32, col_in: Color32, r_out: f32, col_out: Color32, n: usize) {
    let mut m = Mesh::default();
    m.colored_vertex(c, col_in);
    for i in 0..=n {
        let a = 2.0 * PI * i as f32 / n as f32;
        m.colored_vertex(c + vec2(a.cos(), a.sin()) * r_in, col_in);
    }
    for i in 0..=n {
        let a = 2.0 * PI * i as f32 / n as f32;
        m.colored_vertex(c + vec2(a.cos(), a.sin()) * r_out, col_out);
    }
    let ring = (n + 1) as u32;
    for i in 0..n as u32 {
        m.add_triangle(0, 1 + i, 2 + i);
        let (a, b, c2, d) = (1 + i, 2 + i, 1 + ring + i, 2 + ring + i);
        m.add_triangle(a, b, c2);
        m.add_triangle(b, d, c2);
    }
    ui.painter().add(Shape::mesh(m));
}

/// Gradient disc with an off-centre highlight.
fn orb_disc(ui: &Ui, c: Pos2, r: f32, focal: Pos2, col_focal: Color32, col_rim: Color32, n: usize) {
    let mut m = Mesh::default();
    m.colored_vertex(focal, col_focal);
    for i in 0..=n {
        let a = 2.0 * PI * i as f32 / n as f32;
        m.colored_vertex(c + vec2(a.cos(), a.sin()) * r, col_rim);
    }
    for i in 0..n as u32 {
        m.add_triangle(0, 1 + i, 2 + i);
    }
    ui.painter().add(Shape::mesh(m));
}

/// Row of text-only buttons centred in the available width. Returns the clicked index.
fn link_row(ui: &mut Ui, id: &str, items: &[(String, bool)], fg: Color32, size: f32) -> Option<usize> {
    let font = FontId::proportional(size);
    let widths: Vec<f32> =
        items.iter().map(|(s, _)| ui.painter().layout_no_wrap(s.clone(), font.clone(), fg).size().x).collect();
    let gap = 28.0;
    let total: f32 = widths.iter().sum::<f32>() + gap * (items.len().saturating_sub(1)) as f32;
    let h = size + 14.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let mut x = rect.center().x - total / 2.0;
    let mut clicked = None;
    for (i, (label, on)) in items.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(widths[i], h));
        let resp = ui.interact(r, ui.id().with((id, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let a = if *on { 1.0 } else if resp.hovered() { 0.65 } else { 0.35 };
        let col = alpha(fg, a);
        ui.painter().text(pos2(x, rect.top() + 3.0), Align2::LEFT_TOP, label, font.clone(), col);
        if *on {
            let y = rect.top() + 3.0 + size + 3.0;
            ui.painter().line_segment([pos2(x, y), pos2(x + widths[i], y)], Stroke::new(1.0f32, col));
        }
        if resp.clicked() {
            clicked = Some(i);
        }
        x += widths[i] + gap;
    }
    clicked
}

/// Thin hairline slider with label and value. Returns true when changed.
fn slider(ui: &mut Ui, label: &str, val: &str, v: &mut f32, lo: f32, hi: f32, step: f32, enabled: bool, fg: Color32) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, if label.is_empty() { 22.0 } else { 40.0 }), Sense::click_and_drag());
    let x0 = rect.left() + 6.0;
    let x1 = rect.right() - 6.0;
    let y = rect.bottom() - 9.0;
    let mut changed = false;
    if enabled && (resp.dragged() || resp.clicked() || resp.drag_started()) {
        if let Some(p) = resp.interact_pointer_pos() {
            let t = ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let mut nv = lo + t * (hi - lo);
            if step > 0.0 {
                nv = (nv / step).round() * step;
            }
            nv = nv.clamp(lo, hi);
            if (nv - *v).abs() > 1e-6 {
                *v = nv;
                changed = true;
            }
        }
    }
    let hot = enabled && (resp.hovered() || resp.dragged());
    let line_a = if !enabled { 0.15 } else if hot { 0.8 } else { 0.4 };
    let pt = ui.painter();
    if !label.is_empty() {
        pt.text(pos2(rect.left(), rect.top()), Align2::LEFT_TOP, label, FontId::proportional(12.0), alpha(fg, 0.8));
        pt.text(pos2(rect.right(), rect.top()), Align2::RIGHT_TOP, val, FontId::proportional(12.0), alpha(fg, 0.56));
    }
    pt.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(1.0f32, alpha(fg, line_a)));
    let t = ((*v - lo) / (hi - lo)).clamp(0.0, 1.0);
    pt.circle_filled(pos2(x0 + t * (x1 - x0), y), 5.5, alpha(fg, if enabled { 1.0 } else { 0.3 }));
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    changed
}

fn app_icon() -> egui::IconData {
    let n = 128usize;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // rounded square mask, radius 28
            let r = 28.0;
            let cx = fx.clamp(r, n as f32 - r);
            let cy = fy.clamp(r, n as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let a = (r + 0.5 - d).clamp(0.0, 1.0);
            let mut col = [7.0, 9.0, 13.0];
            let od = ((fx - 64.0).powi(2) + (fy - 64.0).powi(2)).sqrt();
            let oa = (30.5 - od).clamp(0.0, 1.0);
            if oa > 0.0 {
                let fd = ((fx - 0.38 * n as f32).powi(2) + (fy - 0.34 * n as f32).powi(2)).sqrt() / (0.8 * n as f32);
                let t = (fd / 0.5).clamp(0.0, 1.0);
                let o = [207.0 + (79.0 - 207.0) * t, 233.0 + (142.0 - 233.0) * t, 238.0 + (160.0 - 238.0) * t];
                for k in 0..3 {
                    col[k] = col[k] * (1.0 - oa) + o[k] * oa;
                }
            }
            let i = (y * n + x) * 4;
            rgba[i] = col[0] as u8;
            rgba[i + 1] = col[1] as u8;
            rgba[i + 2] = col[2] as u8;
            rgba[i + 3] = (a * 255.0) as u8;
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

pub fn viewport() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title("Ambient")
        .with_app_id("ambient")
        .with_inner_size([540.0, 860.0])
        .with_min_inner_size([420.0, 720.0])
        .with_icon(app_icon())
}

// ------------------------------------------------------------------ app

type Writer = hound::WavWriter<BufWriter<std::fs::File>>;

pub struct App {
    p: Arc<Params>,
    meter: Arc<Meter>,
    rx: Receiver<Ev>,
    rec: Arc<Rec>,
    audio_rx: Option<Receiver<Result<f32, String>>>,
    audio_err: Option<String>,
    audio_ready: bool,
    sr: f32,
    tab: usize,
    rng_state: u64,
    dt: f32,
    last_dark: Option<bool>,
    lite: bool,
    lite_forced: bool,
    acc: f32,
    accn: u32,
    fps_log: bool,
    frame_n: u64,
    panel: bool,
    theme: u8,
    dirty: bool,
    last_save: f64,
    // visuals
    lev: f32,
    glow: f32,
    hue: f32,
    pulse: f32,
    ripples: Vec<f64>,
    base_s: f32,
    cy: f32,
    started: bool,
    // eq
    eq_drag: Option<usize>,
    spec: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    win: Vec<f32>,
    fbuf: Vec<Complex<f32>>,
    // sleep
    sleep_idx: usize,
    sleep_at: Option<Instant>,
    // record
    writer: Option<Writer>,
    spare: Vec<f32>,
    rec_since: Instant,
    rec_len: usize,
    status: Option<(String, Instant)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let cfg = Config::load();
        let p = Arc::new(Params::new());
        cfg.apply(&p);
        let meter = Arc::new(Meter::new());
        let (tx, rx) = sync_channel(512);
        let rec = Arc::new(Rec::new());
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        let audio_rx = Some(audio::spawn(p.clone(), meter.clone(), tx, rec.clone(), seed));
        let renderer = {
            use eframe::glow::HasContext;
            cc.gl.as_ref().map(|gl| unsafe { gl.get_parameter_string(eframe::glow::RENDERER) }).unwrap_or_default()
        };
        let fps_log = std::env::var("AMBIENT_FPS").map(|v| v == "1").unwrap_or(false);
        if fps_log {
            eprintln!("renderer: {renderer}");
        }
        let soft = {
            let r = renderer.to_lowercase();
            r.contains("llvmpipe") || r.contains("softpipe") || r.contains("swrast") || r.contains("software") || r.contains("svga3d")
        };
        let (lite, lite_forced) = match std::env::var("AMBIENT_LITE").as_deref() {
            Ok("1") => (true, true),
            Ok("0") => (false, true),
            _ => (soft, false),
        };
        let mut style = (*cc.egui_ctx.style()).clone();
        style.animation_time = 0.12;
        cc.egui_ctx.set_style(style);
        let fft = FftPlanner::<f32>::new().plan_fft_forward(SCOPE);
        let win = (0..SCOPE).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / SCOPE as f32).cos()).collect();
        Self {
            p,
            meter,
            rx,
            rec,
            audio_rx,
            audio_err: None,
            audio_ready: false,
            sr: 48000.0,
            tab: 0,
            rng_state: seed | 1,
            dt: 0.016,
            last_dark: None,
            lite,
            lite_forced,
            acc: 0.0,
            accn: 0,
            fps_log,
            frame_n: 0,
            panel: cfg.panel,
            theme: cfg.theme,
            dirty: false,
            last_save: 0.0,
            lev: 0.0,
            glow: 0.35,
            hue: WORLDS[cfg.world].hue,
            pulse: 0.0,
            ripples: vec![],
            base_s: 60.0,
            cy: -1.0,
            started: false,
            eq_drag: None,
            spec: vec![0.0; SCOPE / 2],
            fft,
            win,
            fbuf: vec![Complex::new(0.0, 0.0); SCOPE],
            sleep_idx: 0,
            sleep_at: None,
            writer: None,
            spare: Vec::with_capacity(48000 * 2 * 4),
            rec_since: Instant::now(),
            rec_len: 0,
            status: None,
        }
    }

    fn playing(&self) -> bool {
        self.p.playing.load(Relaxed)
    }

    fn toggle(&mut self) {
        if self.audio_err.is_some() {
            return;
        }
        let now = !self.playing();
        self.p.playing.store(now, Relaxed);
        self.started = true;
    }

    fn set_world(&mut self, w: usize) {
        self.p.world.store(w, Relaxed);
        self.dirty = true;
    }

    fn set_band(&mut self, i: usize, g: f32) {
        let g = ((g * 2.0).round() / 2.0).clamp(-EQ_RANGE, EQ_RANGE);
        self.p.eq[i].set(g);
        self.dirty = true;
    }

    fn start_rec(&mut self) {
        let dir = dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")).join("Ambient");
        let _ = std::fs::create_dir_all(&dir);
        let name = format!("ambient-{}.wav", chrono::Local::now().format("%Y-%m-%d-%H-%M-%S"));
        let path = dir.join(name);
        let spec = hound::WavSpec { channels: 2, sample_rate: self.sr as u32, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
        match hound::WavWriter::create(&path, spec) {
            Ok(w) => {
                self.writer = Some(w);
                if let Ok(mut b) = self.rec.buf.lock() {
                    b.clear();
                }
                self.rec.on.store(true, Relaxed);
                self.rec_since = Instant::now();
                self.rec_len = 0;
                if !self.playing() {
                    self.toggle();
                }
            }
            Err(e) => self.status = Some((format!("cannot record: {e}"), Instant::now())),
        }
    }

    fn drain_rec(&mut self) {
        if self.writer.is_none() {
            return;
        }
        if let Ok(mut b) = self.rec.buf.lock() {
            std::mem::swap(&mut *b, &mut self.spare);
        }
        if let Some(w) = self.writer.as_mut() {
            for s in &self.spare {
                let _ = w.write_sample((s.clamp(-1.0, 1.0) * 8_388_607.0) as i32);
            }
        }
        self.rec_len += self.spare.len() / 2;
        self.spare.clear();
    }

    fn stop_rec(&mut self) {
        self.rec.on.store(false, Relaxed);
        self.drain_rec();
        if let Some(w) = self.writer.take() {
            let secs = self.rec_len as f32 / self.sr;
            match w.finalize() {
                Ok(_) => self.status = Some((format!("saved {:.0}:{:02.0} to ~/Music/Ambient", (secs / 60.0).floor(), secs % 60.0), Instant::now())),
                Err(e) => self.status = Some((format!("save failed: {e}"), Instant::now())),
            }
        }
    }

    fn save_now(&mut self) {
        Config::from_params(&self.p, self.panel, self.theme).save();
        self.dirty = false;
    }

    fn update_spectrum(&mut self) {
        let pos = self.meter.pos.load(Relaxed) % SCOPE;
        match self.meter.ring.lock() {
            Ok(ring) => {
                for i in 0..SCOPE {
                    self.fbuf[i] = Complex::new(ring[(pos + i) % SCOPE] * self.win[i], 0.0);
                }
            }
            Err(_) => return,
        }
        self.fft.process(&mut self.fbuf);
        for i in 0..SCOPE / 2 {
            let m = self.fbuf[i].norm() / (SCOPE as f32 / 4.0);
            let db = 20.0 * (m + 1e-9).log10();
            let v = ((db + 100.0) / 80.0).clamp(0.0, 1.0);
            self.spec[i] = self.spec[i] * 0.8 + v * 0.2;
        }
    }

    // ---------------------------------------------------------------- panels

    fn orb(&mut self, ui: &mut Ui, fg: Color32, l: f32, t: f64, screen: Rect) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click());
        if resp.clicked() {
            self.toggle();
        }
        if resp.secondary_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let len = WORLDS[self.p.world.load(Relaxed).min(2)].scale.len() * 3;
                let x = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 0.999);
                self.p.trigger.store((x * len as f32) as u32 + 1, Relaxed);
                if !self.playing() {
                    self.toggle();
                }
            }
        }
        if let Some(pos) = resp.hover_pos() {
            let x = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            self.p.tone.set(250.0 + x * x * 3200.0);
        }
        let playing = self.playing();
        let dt = self.dt;
        let kk = |rate: f32| 1.0 - (-rate * dt).exp();
        self.lev += (self.meter.level.get() * 3.2 - self.lev) * kk(2.45);
        self.glow += ((if playing { 1.0 } else { 0.35 }) - self.glow) * kk(1.21);
        self.hue += (WORLDS[self.p.world.load(Relaxed).min(2)].hue - self.hue) * kk(1.21);
        let avail_h = rect.height().max(120.0);
        let target = (screen.width().min(screen.height()) * 0.13).min(avail_h * 0.2).max(26.0);
        self.base_s += (target - self.base_s) * kk(7.7);
        let base = self.base_s;
        let cy_t = rect.top() + avail_h * 0.5;
        if self.cy < 0.0 {
            self.cy = cy_t;
        }
        self.cy += (cy_t - self.cy) * kk(7.7);
        let c = pos2(rect.center().x, self.cy);
        self.pulse *= (-5.0 * dt).exp();
        let r = base * (1.0 + self.lev.min(1.0) * 0.8 + self.pulse * 0.07) + (t as f32 * 0.7).sin() * base * 0.04;
        let g = self.glow;
        let hue = self.hue;
        let (seg, halo) = if self.lite { (32usize, 3.0f32) } else { (64, 5.5) };
        radial(ui, c, r * 0.3, hsl(hue, 45.0, l, 0.32 * g), r * halo, hsl(hue, 45.0, l, 0.0), seg);
        self.ripples.retain(|p| t - p < 10.0);
        for p in &self.ripples {
            let k = ((t - p) / 10.0) as f32;
            let rr = r + k * rect.width().min(rect.height()) * 0.5;
            ui.painter().circle_stroke(c, rr, Stroke::new(1.0f32, hsl(hue, 40.0, l, 0.4 * (1.0 - k) * (1.0 - k))));
        }
        orb_disc(
            ui,
            c,
            r,
            pos2(c.x - r * 0.28, c.y - r * 0.32),
            hsl(hue, 40.0, (l + 24.0).min(95.0), 0.95 * g + 0.05),
            hsl(hue, 50.0, l, 0.8 * g + 0.1),
            seg,
        );
        let hint = if self.audio_err.is_some() {
            "no audio output found".to_string()
        } else if !self.audio_ready {
            "starting audio...".to_string()
        } else if self.started {
            "tap anywhere to resume".to_string()
        } else {
            "tap anywhere to begin".to_string()
        };
        let ha = ui.ctx().animate_bool_with_time(egui::Id::new("hint"), !playing || self.audio_err.is_some(), 1.6);
        if ha > 0.01 {
            ui.painter().text(pos2(c.x, c.y + base * 1.75), Align2::CENTER_TOP, hint, FontId::proportional(15.0), alpha(fg, 0.55 * ha));
        }
    }

    fn eq_canvas(&mut self, ui: &mut Ui, fg: Color32) {
        let w = ui.available_width();
        let h = (ui.ctx().screen_rect().height() * 0.14).clamp(90.0, 130.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
        let (padx, padt, padb) = (18.0, 16.0, 22.0);
        let f2x = |f: f32| rect.left() + padx + (f / 20.0).ln() / 1000f32.ln() * (w - 2.0 * padx);
        let g2y = |g: f32| rect.top() + padt + (EQ_RANGE - g) / (2.0 * EQ_RANGE) * (h - padt - padb);
        let y2g = |y: f32| EQ_RANGE - (y - rect.top() - padt) / (h - padt - padb) * 2.0 * EQ_RANGE;
        let nearest = |x: f32| {
            let mut b = 0;
            let mut d = f32::MAX;
            for (i, f) in EQ_FREQS.iter().enumerate() {
                let k = (f2x(*f) - x).abs();
                if k < d {
                    d = k;
                    b = i;
                }
            }
            b
        };
        if resp.drag_started() || resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let i = nearest(p.x);
                self.eq_drag = Some(i);
                self.set_band(i, y2g(p.y));
            }
        }
        if resp.dragged() {
            if let (Some(i), Some(p)) = (self.eq_drag, resp.interact_pointer_pos()) {
                self.set_band(i, y2g(p.y));
            }
        }
        if resp.double_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                self.set_band(nearest(p.x), 0.0);
            }
        }
        if !resp.dragged() && !resp.is_pointer_button_down_on() {
            self.eq_drag = None;
        }
        let pt = ui.painter_at(rect);
        for g in [-10.0f32, 10.0] {
            pt.line_segment([pos2(rect.left() + padx, g2y(g)), pos2(rect.right() - padx, g2y(g))], Stroke::new(1.0f32, alpha(fg, 0.12)));
        }
        pt.line_segment([pos2(rect.left() + padx, g2y(0.0)), pos2(rect.right() - padx, g2y(0.0))], Stroke::new(1.0f32, alpha(fg, 0.3)));
        // live spectrum
        if self.playing() {
            let bot = rect.bottom() - padb;
            let hh = (h - padt - padb) * 0.9;
            let mut m = Mesh::default();
            let col = alpha(fg, 0.14);
            let nyq = self.sr / 2.0;
            let mut cnt = 0u32;
            for i in 1..SCOPE / 2 {
                let f = i as f32 / (SCOPE / 2) as f32 * nyq;
                if f < 20.0 {
                    continue;
                }
                if f > 20000.0 {
                    break;
                }
                let x = f2x(f);
                m.colored_vertex(pos2(x, bot), col);
                m.colored_vertex(pos2(x, bot - self.spec[i] * hh), col);
                if cnt > 0 {
                    let b = cnt * 2;
                    m.add_triangle(b - 2, b - 1, b);
                    m.add_triangle(b - 1, b + 1, b);
                }
                cnt += 1;
            }
            pt.add(Shape::mesh(m));
        }
        // response curve
        let gains: [f32; 8] = std::array::from_fn(|i| self.p.eq[i].get());
        let cs: Vec<Coef> = (0..8).map(|b| coef(eq_kind(b), EQ_FREQS[b], eq_q(b), gains[b], self.sr)).collect();
        let pts: Vec<Pos2> = (0..200)
            .map(|i| {
                let f = 20.0 * 1000f32.powf(i as f32 / 199.0);
                let db: f32 = cs.iter().map(|c| c.mag_db(f, self.sr)).sum();
                pos2(f2x(f), g2y(db.clamp(-EQ_RANGE, EQ_RANGE)))
            })
            .collect();
        pt.add(Shape::line(pts, Stroke::new(1.5f32, alpha(fg, 0.85))));
        for i in 0..8 {
            let x = f2x(EQ_FREQS[i]);
            let y = g2y(gains[i]);
            let on = self.eq_drag == Some(i);
            pt.text(pos2(x, rect.bottom() - 6.0), Align2::CENTER_BOTTOM, EQ_LABELS[i], FontId::proportional(11.0), alpha(fg, 0.35));
            pt.circle_filled(pos2(x, y), if on { 6.0 } else { 4.5 }, alpha(fg, if on { 1.0 } else { 0.8 }));
            if on {
                let ty = if y < rect.top() + padt + 14.0 { y + 20.0 } else { y - 12.0 };
                pt.text(pos2(x, ty), Align2::CENTER_CENTER, format!("{}{:.1} dB", if gains[i] > 0.0 { "+" } else { "" }, gains[i]), FontId::proportional(11.0), alpha(fg, 0.9));
            }
        }
    }

    fn page_sound(&mut self, ui: &mut Ui, fg: Color32) {
            ui.add_space(6.0);
            self.eq_canvas(ui, fg);
            ui.add_space(8.0);
            let presets: Vec<(String, bool)> = EQ_PRESETS
                .iter()
                .map(|(n, g)| (n.to_string(), (0..8).all(|i| (self.p.eq[i].get() - g[i]).abs() < 0.01)))
                .collect();
            if let Some(i) = link_row(ui, "presets", &presets, fg, 13.0) {
                for b in 0..8 {
                    self.set_band(b, EQ_PRESETS[i].1[b]);
                }
            }
            ui.add_space(6.0);
            let p = self.p.clone();
            let mut ch = false;
            ui.columns(2, |c| {
                let mut v = p.tempo.get() * 100.0;
                if slider(&mut c[0], "tempo", &format!("{} bpm", p.bpm().round() as i32), &mut v, 50.0, 200.0, 1.0, true, fg) {
                    p.tempo.set(v / 100.0);
                    ch = true;
                }
                let mut v = p.rev_mix.get();
                if slider(&mut c[1], "reverb", &format!("{}%", v.round() as i32), &mut v, 0.0, 100.0, 1.0, true, fg) {
                    p.rev_mix.set(v);
                    ch = true;
                }
            });
            ui.columns(2, |c| {
                let mut v = p.rev_size.get();
                if slider(&mut c[0], "reverb size", &format!("{} s", v), &mut v, 1.0, 12.0, 0.5, true, fg) {
                    p.rev_size.set(v);
                    ch = true;
                }
                let mut v = p.dl_mix.get();
                if slider(&mut c[1], "delay", &format!("{}%", v.round() as i32), &mut v, 0.0, 100.0, 1.0, true, fg) {
                    p.dl_mix.set(v);
                    ch = true;
                }
            });
            let sync = p.dl_sync.load(Relaxed);
            ui.columns(2, |c| {
                let mut v = p.dl_time.get();
                let shown = if sync { 60.0 / p.bpm() * 0.75 * 1000.0 } else { v };
                if slider(&mut c[0], "delay time", &format!("{} ms", shown.round() as i32), &mut v, 60.0, 1200.0, 10.0, !sync, fg) {
                    p.dl_time.set(v);
                    ch = true;
                }
                let mut v = p.dl_fb.get();
                if slider(&mut c[1], "feedback", &format!("{}%", v.round() as i32), &mut v, 0.0, 85.0, 1.0, true, fg) {
                    p.dl_fb.set(v);
                    ch = true;
                }
            });
            if link_row(ui, "sync", &[("sync delay to tempo".to_string(), sync)], fg, 13.0).is_some() {
                p.dl_sync.store(!sync, Relaxed);
                ch = true;
            }
            if ch {
                self.dirty = true;
            }
    }

    fn page_music(&mut self, ui: &mut Ui, fg: Color32) {
        let p = self.p.clone();
        let tim = p.timbre.load(Relaxed);
        let items: Vec<(String, bool)> = ["soft", "bell", "pad"].iter().enumerate().map(|(i, n)| (n.to_string(), i == tim)).collect();
        if let Some(i) = link_row(ui, "timbre", &items, fg, 14.0) {
            p.timbre.store(i, Relaxed);
            self.dirty = true;
        }
        let mut ch = false;
        ui.columns(2, |c| {
            let mut v = p.density.get();
            if slider(&mut c[0], "density", &format!("{}%", v.round() as i32), &mut v, 0.0, 100.0, 1.0, true, fg) {
                p.density.set(v);
                ch = true;
            }
            let mut v = p.wander.get();
            if slider(&mut c[1], "melody wander", &format!("{}%", v.round() as i32), &mut v, 0.0, 100.0, 1.0, true, fg) {
                p.wander.set(v);
                ch = true;
            }
        });
        ui.columns(2, |c| {
            let mut v = p.register.get().round();
            if slider(&mut c[0], "register", &format!("{:+} oct", v as i32), &mut v, -1.0, 1.0, 1.0, true, fg) {
                p.register.set(v);
                ch = true;
            }
            let mut v = p.transpose.get().round();
            if slider(&mut c[1], "key shift", &format!("{:+} st", v as i32), &mut v, -6.0, 6.0, 1.0, true, fg) {
                p.transpose.set(v);
                ch = true;
            }
        });
        let drift = p.drift.load(Relaxed);
        let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        let key = names[(p.key_now.get().round() as i32).rem_euclid(12) as usize];
        ui.columns(2, |c| {
            let mut v = p.evolve.get();
            if slider(&mut c[0], "evolve", &format!("{}%", v.round() as i32), &mut v, 0.0, 100.0, 1.0, true, fg) {
                p.evolve.set(v);
                ch = true;
            }
            let label = if drift { format!("key drift on (now {key})") } else { format!("key drift off ({key})") };
            c[1].add_space(14.0);
            if link_row(&mut c[1], "drift", &[(label, drift)], fg, 13.0).is_some() {
                p.drift.store(!drift, Relaxed);
                ch = true;
            }
        });
        if link_row(ui, "surprise", &[("surprise me".to_string(), false)], fg, 13.0).is_some() {
            self.surprise();
        }
        ui.vertical_centered(|ui| ui.label(egui::RichText::new("right-click the orb to play a note").size(12.0).color(alpha(fg, 0.4))));
        if ch {
            self.dirty = true;
        }
    }

    fn rnd(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        ((x.wrapping_mul(0x2545F4914F6CDD1D) >> 40) as f32) / 16777216.0
    }

    fn surprise(&mut self) {
        let p = self.p.clone();
        let v = 12.0 + self.rnd() * 48.0;
        p.density.set(v.round());
        let v = self.rnd() * 85.0;
        p.wander.set(v.round());
        let v = 10.0 + self.rnd() * 60.0;
        p.evolve.set(v.round());
        let t = (self.rnd() * 3.0) as usize % 3;
        p.timbre.store(t, Relaxed);
        let r = self.rnd();
        let r2 = self.rnd();
        p.register.set(if r < 0.6 { 0.0 } else if r2 < 0.5 { -1.0 } else { 1.0 });
        let v = self.rnd() * 8.0 - 4.0;
        p.transpose.set(v.round());
        let d = self.rnd() < 0.5;
        p.drift.store(d, Relaxed);
        self.dirty = true;
    }

    fn controls(&mut self, ui: &mut Ui, fg: Color32) {
        let cur = self.p.world.load(Relaxed);
        let items: Vec<(String, bool)> = WORLDS.iter().enumerate().map(|(i, w)| (w.name.to_string(), i == cur)).collect();
        if let Some(i) = link_row(ui, "worlds", &items, fg, 16.0) {
            self.set_world(i);
        }
        ui.add_space(4.0);

        // tools
        let sleep_label = match self.sleep_at {
            Some(at) => format!("sleep {}", (at.saturating_duration_since(Instant::now()).as_secs_f32() / 60.0).ceil() as i32),
            None => "sleep".to_string(),
        };
        let rec_label = if self.writer.is_some() {
            let s = self.rec_len as f32 / self.sr;
            format!("stop recording {}:{:02}", (s / 60.0) as i32, (s % 60.0) as i32)
        } else {
            "record".to_string()
        };
        let theme_label = ["theme auto", "theme dark", "theme light"][self.theme as usize].to_string();
        let tools = [
            ("mix".to_string(), self.panel),
            (sleep_label, self.sleep_at.is_some()),
            (rec_label, self.writer.is_some()),
            (theme_label, false),
        ];
        match link_row(ui, "tools", &tools, fg, 16.0) {
            Some(0) => {
                self.panel = !self.panel;
                self.dirty = true;
            }
            Some(1) => {
                self.sleep_idx = (self.sleep_idx + 1) % 4;
                let m = [0u64, 15, 30, 60][self.sleep_idx];
                self.sleep_at = if m > 0 { Some(Instant::now() + Duration::from_secs(m * 60)) } else { None };
                self.p.fade.set(1.0);
            }
            Some(2) => {
                if self.writer.is_some() {
                    self.stop_rec()
                } else {
                    self.start_rec()
                }
            }
            Some(3) => {
                self.theme = (self.theme + 1) % 3;
                self.dirty = true;
            }
            _ => {}
        }

        if let Some((msg, at)) = &self.status {
            if at.elapsed().as_secs() < 8 {
                let msg = msg.clone();
                ui.vertical_centered(|ui| ui.label(egui::RichText::new(msg).size(12.0).color(alpha(fg, 0.6))));
            } else {
                self.status = None;
            }
        }

        if self.panel {
            ui.add_space(2.0);
            let tabs: Vec<(String, bool)> = ["sound", "music"].iter().enumerate().map(|(i, n)| (n.to_string(), i == self.tab)).collect();
            if let Some(i) = link_row(ui, "tabs", &tabs, fg, 14.0) {
                self.tab = i;
            }
            match self.tab {
                0 => self.page_sound(ui, fg),
                _ => self.page_music(ui, fg),
            }
        }

        // volume
        ui.add_space(4.0);
        let avail = ui.available_width();
        let sw = 180.0f32.min(avail);
        ui.horizontal(|ui| {
            ui.add_space((avail - sw) / 2.0);
            ui.allocate_ui(vec2(sw, 24.0), |ui| {
                let mut v = self.p.volume.get() * 100.0;
                if slider(ui, "", "", &mut v, 0.0, 100.0, 1.0, true, fg) {
                    self.p.volume.set(v / 100.0);
                    self.dirty = true;
                }
            });
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let t = ctx.input(|i| i.time);
        let real_dt = ctx.input(|i| i.unstable_dt);
        self.dt = real_dt.clamp(0.001, 0.1);
        self.frame_n += 1;
        if let Some(rx) = &self.audio_rx {
            if let Ok(r) = rx.try_recv() {
                match r {
                    Ok(sr) => {
                        self.sr = sr;
                        self.audio_ready = true;
                    }
                    Err(e) => {
                        eprintln!("audio: {e}");
                        self.audio_err = Some(e);
                    }
                }
                self.audio_rx = None;
            }
        }
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Ev::Pulse => self.pulse = 0.6,
                Ev::Note => self.ripples.push(t),
            }
        }

        // keyboard
        if !ctx.wants_keyboard_input() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
                self.toggle();
            }
            for (k, w) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 2)] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k)) {
                    self.set_world(w);
                }
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::M)) {
                self.panel = !self.panel;
                self.dirty = true;
            }
            for (k, d) in [(Key::ArrowUp, 0.05f32), (Key::ArrowDown, -0.05)] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k)) {
                    self.p.volume.set((self.p.volume.get() + d).clamp(0.0, 1.0));
                    self.dirty = true;
                }
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::L)) {
                self.lite = !self.lite;
                self.lite_forced = true;
                self.status = Some((format!("graphics: {}", if self.lite { "lite" } else { "full" }), Instant::now()));
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::T)) {
                let n = (self.p.timbre.load(Relaxed) + 1) % 3;
                self.p.timbre.store(n, Relaxed);
                self.dirty = true;
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::X)) {
                self.surprise();
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::R)) {
                if self.writer.is_some() {
                    self.stop_rec()
                } else {
                    self.start_rec()
                }
            }
        }

        // sleep timer with a 30 s fade
        if let Some(at) = self.sleep_at {
            let rem = at.saturating_duration_since(Instant::now()).as_secs_f32();
            if rem <= 0.0 {
                self.sleep_at = None;
                self.sleep_idx = 0;
                if self.playing() {
                    self.toggle();
                }
                self.p.fade.set(1.0);
            } else {
                self.p.fade.set(if rem < 30.0 { rem / 30.0 } else { 1.0 });
            }
        }
        self.drain_rec();
        if self.panel && self.playing() && self.tab == 0 && (!self.lite || self.frame_n % 2 == 0) {
            self.update_spectrum();
        }

        let dark = match self.theme {
            1 => true,
            2 => false,
            _ => ctx.input(|i| i.raw.system_theme).map(|th| th == egui::Theme::Dark).unwrap_or(true),
        };
        let (bg, fg, l) = if dark {
            (Color32::from_rgb(7, 9, 13), Color32::from_rgb(200, 205, 214), 70.0)
        } else {
            (Color32::from_rgb(233, 235, 238), Color32::from_rgb(43, 47, 56), 40.0)
        };
        if self.last_dark != Some(dark) {
            ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
            self.last_dark = Some(dark);
        }

        let screen = ctx.screen_rect();
        let mh = ((screen.width() - 560.0) / 2.0).max(24.0);
        egui::TopBottomPanel::bottom("controls")
            .resizable(false)
            .frame(egui::Frame::none().fill(bg).inner_margin(egui::Margin { left: mh, right: mh, top: 6.0, bottom: 20.0 }))
            .show_separator_line(false)
            .show(ctx, |ui| {
                self.controls(ui, fg);
            });
        egui::CentralPanel::default().frame(egui::Frame::none().fill(bg)).show(ctx, |ui| self.orb(ui, fg, l, t, screen));

        if self.dirty && t - self.last_save > 0.5 {
            self.last_save = t;
            self.save_now();
        }
        let busy = self.playing() || self.writer.is_some() || (self.glow - 0.35).abs() > 0.01 || !self.ripples.is_empty() || self.fps_log;
        if busy && real_dt < 0.25 {
            self.acc += real_dt;
            self.accn += 1;
            if self.accn >= 120 {
                let avg = self.acc / self.accn as f32;
                if self.fps_log {
                    eprintln!("avg frame {:.1} ms ({:.0} fps){}", avg * 1000.0, 1.0 / avg, if self.lite { " [lite]" } else { "" });
                }
                if avg > 0.028 && !self.lite && !self.lite_forced {
                    self.lite = true;
                    self.status = Some(("slow graphics detected: switched to lite mode (L to toggle)".to_string(), Instant::now()));
                }
                self.acc = 0.0;
                self.accn = 0;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(if busy { if self.lite { 33 } else { 16 } } else { 100 }));
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.writer.is_some() {
            self.stop_rec();
        }
        self.save_now();
    }
}
