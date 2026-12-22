//! Small signal-processing building blocks. All stereo, all allocation-free while running.

use std::f32::consts::PI;
use std::sync::OnceLock;

/// A value that glides to its target, so knobs never click.
#[derive(Clone, Copy, Debug)]
pub struct Smooth {
    pub cur: f32,
    pub target: f32,
    k: f32,
}

impl Smooth {
    pub fn new(v: f32, ms: f32, rate: u32) -> Self {
        Self { cur: v, target: v, k: Self::coef(ms, rate) }
    }
    fn coef(ms: f32, rate: u32) -> f32 {
        1.0 - (-1000.0 / (ms * rate as f32)).exp()
    }
    pub fn set_time(&mut self, ms: f32, rate: u32) {
        self.k = Self::coef(ms, rate);
    }
    #[inline]
    pub fn step(&mut self) -> f32 {
        self.cur += (self.target - self.cur) * self.k;
        if (self.cur - self.target).abs() < 1e-5 {
            self.cur = self.target;
        }
        self.cur
    }
}

/// A gain that moves in a straight line and lands exactly (ducking, start/stop).
#[derive(Clone, Copy, Debug)]
pub struct Ramp {
    pub cur: f32,
    pub target: f32,
    step: f32,
}

impl Ramp {
    pub fn new(v: f32) -> Self {
        Self { cur: v, target: v, step: 0.0 }
    }
    pub fn to(&mut self, target: f32, ms: f32, rate: u32) {
        if target != self.target {
            self.target = target;
            self.step = (target - self.cur).abs() / (ms * 0.001 * rate as f32).max(1.0);
        }
    }
    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.cur < self.target {
            self.cur = (self.cur + self.step).min(self.target);
        } else if self.cur > self.target {
            self.cur = (self.cur - self.step).max(self.target);
        }
        self.cur
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

#[derive(Clone, Copy)]
pub enum Shape {
    Low,
    High,
    All,
}

impl Biquad {
    pub fn new(shape: Shape, freq: f32, q: f32, rate: u32) -> Self {
        let w = 2.0 * PI * (freq / rate as f32).min(0.49);
        let (s, c) = w.sin_cos();
        let al = s / (2.0 * q);
        let (b0, b1, b2) = match shape {
            Shape::Low => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0),
            Shape::High => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0),
            Shape::All => (1.0 - al, -2.0 * c, 1.0 + al),
        };
        let a0 = 1.0 + al;
        Self {
            b: [b0 / a0, b1 / a0, b2 / a0],
            a: [-2.0 * c / a0, (1.0 - al) / a0],
            z: [[0.0; 2]; 2],
        }
    }
    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut y = [0.0; 2];
        for c in 0..2 {
            let z = &mut self.z[c];
            y[c] = self.b[0] * x[c] + z[0];
            z[0] = self.b[1] * x[c] - self.a[0] * y[c] + z[1];
            z[1] = self.b[2] * x[c] - self.a[1] * y[c];
        }
        y
    }
}

/// Three-band isolator (Linkwitz-Riley 24 dB/oct at 250 Hz and 2.5 kHz). Flat at centre, and a
/// band turned fully down is really gone.
#[derive(Clone, Debug)]
pub struct Eq {
    low: [Biquad; 2],
    low_fix: Biquad,
    rest: [Biquad; 2],
    mid: [Biquad; 2],
    high: [Biquad; 2],
    pub gain: [Smooth; 3],
}

pub const EQ_LOW_HZ: f32 = 250.0;
pub const EQ_HIGH_HZ: f32 = 2500.0;

impl Eq {
    pub fn new(rate: u32) -> Self {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let f = |s, hz| Biquad::new(s, hz, q, rate);
        Self {
            low: [f(Shape::Low, EQ_LOW_HZ); 2],
            low_fix: f(Shape::All, EQ_HIGH_HZ),
            rest: [f(Shape::High, EQ_LOW_HZ); 2],
            mid: [f(Shape::Low, EQ_HIGH_HZ); 2],
            high: [f(Shape::High, EQ_HIGH_HZ); 2],
            gain: [Smooth::new(1.0, 6.0, rate); 3],
        }
    }
    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let l = self.low[0].run(x);
        let l = self.low[1].run(l);
        let l = self.low_fix.run(l);
        let r = self.rest[0].run(x);
        let r = self.rest[1].run(r);
        let m = self.mid[0].run(r);
        let m = self.mid[1].run(m);
        let h = self.high[0].run(r);
        let h = self.high[1].run(h);
        let g = [self.gain[0].step(), self.gain[1].step(), self.gain[2].step()];
        [0, 1].map(|c| l[c] * g[0] + m[c] * g[1] + h[c] * g[2])
    }
}

/// Knob position −1…1 to gain: −1 is silence, 0 is unchanged, +1 is +6 dB.
pub fn eq_gain(knob: f32) -> f32 {
    let k = knob.clamp(-1.0, 1.0);
    if k >= 0.0 {
        10f32.powf(k * 6.0 / 20.0)
    } else {
        let v = 1.0 + k;
        v * v
    }
}

/// One knob: left of centre removes highs, right of centre removes lows.
#[derive(Clone, Debug)]
pub struct Filter {
    pub knob: Smooth,
    rate: f32,
    count: u32,
    g: f32,
    z: [[f32; 2]; 2],
}

const FILTER_K: f32 = 1.0; // 1/Q, a gentle resonance
const FILTER_DEAD: f32 = 0.02;

impl Filter {
    pub fn new(rate: u32) -> Self {
        Self { knob: Smooth::new(0.0, 15.0, rate), rate: rate as f32, count: 0, g: 0.0, z: [[0.0; 2]; 2] }
    }
    pub fn cutoff(knob: f32) -> f32 {
        let a = ((knob.abs() - FILTER_DEAD) / (1.0 - FILTER_DEAD)).clamp(0.0, 1.0);
        if knob < 0.0 {
            20_000.0 * (80.0f32 / 20_000.0).powf(a)
        } else {
            20.0 * (8_000.0f32 / 20.0).powf(a)
        }
    }
    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let k = self.knob.step();
        if self.count == 0 {
            self.g = (PI * (Self::cutoff(k) / self.rate).min(0.45)).tan();
            self.count = 16;
        }
        self.count -= 1;
        let g = self.g;
        let a1 = 1.0 / (1.0 + g * (g + FILTER_K));
        let wet = ((k.abs() - FILTER_DEAD) / 0.03).clamp(0.0, 1.0);
        let mut y = [0.0; 2];
        for c in 0..2 {
            let z = &mut self.z[c];
            let v3 = x[c] - z[1];
            let v1 = a1 * (z[0] + g * v3);
            let v2 = z[1] + g * v1;
            z[0] = 2.0 * v1 - z[0];
            z[1] = 2.0 * v2 - z[1];
            let f = if k < 0.0 { v2 } else { x[c] - FILTER_K * v1 - v2 };
            y[c] = x[c] + (f - x[c]) * wet;
        }
        y
    }
}

/// Look-ahead peak limiter. The output never passes the ceiling.
pub struct Limiter {
    ceiling: f32,
    delay: Box<[[f32; 2]]>,
    need: Box<[f32]>,
    hist: Box<[f32]>,
    sum: f64,
    pos: usize,
    env: f32,
    release: f32,
    /// Lowest gain since last asked, for the "limiting" light.
    pub reduction: f32,
}

impl Limiter {
    pub fn new(ceiling_db: f32, rate: u32) -> Self {
        let n = (rate as usize * 2 / 1000).max(16);
        Self {
            ceiling: 10f32.powf(ceiling_db / 20.0),
            delay: vec![[0.0; 2]; n].into(),
            need: vec![1.0; n].into(),
            hist: vec![1.0; n].into(),
            sum: n as f64,
            pos: 0,
            env: 1.0,
            release: 1.0 - (-1.0 / (0.12 * rate as f32)).exp(),
            reduction: 1.0,
        }
    }
    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let x = x.map(|v| if v.is_finite() { v } else { 0.0 });
        let n = self.delay.len();
        let peak = x[0].abs().max(x[1].abs());
        self.need[self.pos] = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
        // Only scan while something is actually over the ceiling.
        let floor = if self.env < 1.0 || self.need[self.pos] < 1.0 {
            self.need.iter().copied().fold(1.0, f32::min)
        } else {
            1.0
        };
        self.env = floor.min(self.env + (1.0 - self.env) * self.release);
        if self.env > 0.999_99 {
            self.env = floor;
        }
        self.sum += f64::from(self.env) - f64::from(self.hist[self.pos]);
        self.hist[self.pos] = self.env;
        let gain = (self.sum / n as f64) as f32;
        self.reduction = self.reduction.min(gain);
        self.delay[self.pos] = x;
        self.pos = (self.pos + 1) % n;
        // The oldest sample whose peak is still inside both windows.
        let out = self.delay[self.pos];
        out.map(|v| (v * gain).clamp(-self.ceiling, self.ceiling))
    }
}

/// Echo with feedback, used when Automix leaves a track with "echo out".
pub struct Echo {
    buf: Box<[[f32; 2]]>,
    pos: usize,
    pub delay: usize,
    pub feedback: f32,
    tail: u32,
}

impl Echo {
    pub fn new(rate: u32) -> Self {
        Self { buf: vec![[0.0; 2]; rate as usize * 2].into(), pos: 0, delay: rate as usize / 2, feedback: 0.6, tail: 0 }
    }
    pub fn set_delay(&mut self, frames: usize) {
        self.delay = frames.clamp(1, self.buf.len() - 1);
    }
    #[inline]
    pub fn run(&mut self, input: [f32; 2]) -> [f32; 2] {
        let n = self.buf.len();
        if input[0] != 0.0 || input[1] != 0.0 {
            self.tail = (n * 8) as u32;
        } else if self.tail == 0 {
            return [0.0; 2];
        } else {
            self.tail -= 1;
        }
        let d = self.buf[(self.pos + n - self.delay) % n];
        // Ping-pong: the repeats swap sides.
        self.buf[self.pos] = [
            input[0] + d[1] * self.feedback,
            input[1] + d[0] * self.feedback,
        ];
        self.pos = (self.pos + 1) % n;
        if self.tail == 0 {
            self.buf.fill([0.0; 2]);
        }
        d
    }
}

pub const TAPS: usize = 32;
const PHASES: usize = 256;

fn sinc_table() -> &'static [[f32; TAPS]] {
    static T: OnceLock<Vec<[f32; TAPS]>> = OnceLock::new();
    T.get_or_init(|| {
        (0..=PHASES)
            .map(|p| {
                let frac = p as f64 / PHASES as f64;
                let mut row = [0f64; TAPS];
                for (i, r) in row.iter_mut().enumerate() {
                    let x = i as f64 - (TAPS as f64 / 2.0 - 1.0) - frac;
                    let c = 0.97; // just under half the sample rate
                    let s = if x.abs() < 1e-9 { c } else { (std::f64::consts::PI * x * c).sin() / (std::f64::consts::PI * x) };
                    let w = (x / (TAPS as f64 / 2.0)).clamp(-1.0, 1.0);
                    let w = 0.42 + 0.5 * (std::f64::consts::PI * w).cos() + 0.08 * (2.0 * std::f64::consts::PI * w).cos();
                    *r = s * w;
                }
                let sum: f64 = row.iter().sum();
                row.map(|v| (v / sum) as f32)
            })
            .collect()
    })
}

/// Builds the interpolation table ahead of time, off the audio thread.
pub fn warm_up() {
    sinc_table();
}

/// Reads between samples: `get(i)` returns frame `i`.
#[inline]
pub fn sinc_read(pos: f64, get: impl Fn(i64) -> [f32; 2]) -> [f32; 2] {
    let base = pos.floor();
    let frac = pos - base;
    let base = base as i64;
    if frac < 1e-9 {
        return get(base);
    }
    let table = sinc_table();
    let p = frac * PHASES as f64;
    let pi = p as usize;
    let pf = (p - pi as f64) as f32;
    let (a, b) = (&table[pi], &table[pi + 1]);
    let mut out = [0.0f32; 2];
    for i in 0..TAPS {
        let k = a[i] + (b[i] - a[i]) * pf;
        let s = get(base + i as i64 - (TAPS as i64 / 2 - 1));
        out[0] += s[0] * k;
        out[1] += s[1] * k;
    }
    out
}

#[inline]
pub fn hermite(y: [[f32; 2]; 4], t: f32) -> [f32; 2] {
    [0, 1].map(|c| {
        let [a, b, d, e] = [y[0][c], y[1][c], y[2][c], y[3][c]];
        let c1 = 0.5 * (d - a);
        let c2 = a - 2.5 * b + 2.0 * d - 0.5 * e;
        let c3 = 0.5 * (e - a) + 1.5 * (b - d);
        ((c3 * t + c2) * t + c1) * t + b
    })
}

/// Equal-power crossfade: position 0 = all A, 1 = all B.
#[inline]
pub fn crossfade(x: f32) -> [f32; 2] {
    let a = x.clamp(0.0, 1.0) * PI / 2.0;
    // cos(π/2) is not exactly zero in floating point; make the ends truly silent.
    [if x >= 1.0 { 0.0 } else { a.cos() }, a.sin()]
}
