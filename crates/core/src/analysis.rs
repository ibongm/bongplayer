//! Looks at a whole file once: tempo, beat grid, key, silence at the ends, and the picture for
//! the waveform. Runs on background threads.

use bp_engine::Track;
use realfft::RealFftPlanner;

/// Waveform columns per second.
pub const COLUMNS: u32 = 150;
/// Envelope rate for tempo detection.
const ENV_RATE: f64 = 200.0;
/// Raise this when results would change, so old results are computed again.
pub const VERSION: i64 = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Analysis {
    pub seconds: f64,
    /// 0 = no steady beat found.
    pub bpm: f64,
    /// Time of a beat near the start.
    pub first_beat: f64,
    /// Camelot code such as "8A"; empty if unclear.
    pub key: String,
    /// Where sound starts and ends.
    pub start: f64,
    pub end: f64,
    /// Per column: low, mid, high, each 0–255.
    pub wave: Vec<u8>,
}

pub fn analyse(track: &Track, tag_bpm: Option<f64>) -> Analysis {
    let rate = f64::from(track.rate);
    let frames = track.len() as usize;
    let seconds = frames as f64 / rate;

    // One pass over the samples: band envelopes for picture and beat, and a low-rate copy for
    // the key.
    let cols = (seconds * f64::from(COLUMNS)).ceil() as usize;
    let envs = (seconds * ENV_RATE).ceil() as usize + 1;
    let mut wave = vec![0f32; cols * 3];
    let mut energy = vec![[0f32; 3]; envs];
    let decim = (rate / 11_025.0).floor().max(1.0) as usize;
    let mut small = Vec::with_capacity(frames / decim + 1);
    let k_low = 1.0 - (-2.0 * std::f64::consts::PI * 180.0 / rate).exp() as f32;
    let k_high = 1.0 - (-2.0 * std::f64::consts::PI * 2200.0 / rate).exp() as f32;
    let k_dec = 1.0 - (-2.0 * std::f64::consts::PI * 2500.0 / rate).exp() as f32;
    let (mut l1, mut l2, mut h1, mut h2, mut d1, mut d2) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
    for i in 0..frames {
        let [a, b] = track.frame(i as i64);
        let x = (a + b) * 0.5;
        l1 += (x - l1) * k_low;
        l2 += (l1 - l2) * k_low;
        h1 += (x - h1) * k_high;
        h2 += (h1 - h2) * k_high;
        let bands = [l2.abs(), (h2 - l2).abs(), (x - h2).abs()];
        let c = (i as f64 / rate * f64::from(COLUMNS)) as usize;
        let e = (i as f64 / rate * ENV_RATE) as usize;
        for k in 0..3 {
            let w = &mut wave[(c * 3 + k).min(cols * 3 - 3 + k)];
            *w = w.max(bands[k]);
            energy[e.min(envs - 1)][k] += bands[k] * bands[k];
        }
        d1 += (x - d1) * k_dec;
        d2 += (d1 - d2) * k_dec;
        if i % decim == 0 {
            small.push(d2);
        }
    }

    let loud = |c: &[f32]| c.iter().sum::<f32>() > 0.004;
    let first = wave.chunks(3).position(loud).unwrap_or(0);
    let last = wave.chunks(3).rposition(loud).map_or(cols, |c| c + 1);
    let gain = [1.35f32, 1.5, 2.6];
    let wave = wave
        .chunks(3)
        .flat_map(|c| [0, 1, 2].map(|k| ((c[k] * gain[k]).min(1.0).powf(0.8) * 255.0) as u8))
        .collect();

    let (bpm, first_beat) = tempo(&energy, tag_bpm).unwrap_or((0.0, 0.0));
    Analysis {
        seconds,
        bpm,
        first_beat,
        key: key(&small, rate / decim as f64),
        start: first as f64 / f64::from(COLUMNS),
        end: (last as f64 / f64::from(COLUMNS)).min(seconds),
        wave,
    }
}

fn smooth_diff(energy: &[[f32; 3]]) -> Vec<f32> {
    let n = energy.len();
    let logs: Vec<[f32; 3]> = energy.iter().map(|e| e.map(|v| (1.0 + v * 50.0).ln())).collect();
    let mut on: Vec<f32> = (0..n)
        .map(|i| {
            let p = logs[i.saturating_sub(2)];
            let w = [1.6, 1.0, 0.8];
            (0..3).map(|k| (logs[i][k] - p[k]).max(0.0) * w[k]).sum()
        })
        .collect();
    // Remove the slow trend, so loud and quiet parts count alike.
    let win = (ENV_RATE * 0.4) as usize;
    let mut sum = 0f32;
    let raw = on.clone();
    for i in 0..n + win {
        if i < n {
            sum += raw[i];
        }
        if i > 2 * win {
            sum -= raw[i - 2 * win - 1];
        }
        if i >= win {
            on[i - win] = (raw[i - win] - sum / (2 * win + 1) as f32).max(0.0);
        }
    }
    on
}

fn autocorrelation(x: &[f32], max_lag: usize) -> Vec<f32> {
    let n = (x.len() + max_lag).next_power_of_two();
    let mut plan = RealFftPlanner::<f32>::new();
    let (f, g) = (plan.plan_fft_forward(n), plan.plan_fft_inverse(n));
    let mut a = vec![0f32; n];
    a[..x.len()].copy_from_slice(x);
    let mut s = f.make_output_vec();
    if f.process(&mut a, &mut s).is_err() {
        return vec![0.0; max_lag];
    }
    for v in &mut s {
        *v = (*v * v.conj()).re.into();
    }
    let _ = g.process(&mut s, &mut a);
    a.truncate(max_lag);
    a
}

/// Finds beats per minute and the time of the first beat.
fn tempo(energy: &[[f32; 3]], tag: Option<f64>) -> Option<(f64, f64)> {
    if energy.len() < (ENV_RATE * 6.0) as usize {
        return None;
    }
    let on = smooth_diff(energy);
    let total: f32 = on.iter().sum();
    if total < 1.0 {
        return None;
    }
    let max_lag = (ENV_RATE * 60.0 / 55.0 * 8.5) as usize;
    let ac = autocorrelation(&on, max_lag);
    let zero = ac[0].max(1e-9);
    let at = |lag: f64| {
        let i = lag as usize;
        if i + 1 >= ac.len() {
            return 0.0;
        }
        // Nearest neighbourhood maximum: live drummers are not metronomes.
        let r = 1 + (lag * 0.01) as usize;
        ac[i.saturating_sub(r)..(i + r + 1).min(ac.len())].iter().copied().fold(0.0, f32::max) / zero
    };
    let score = |bpm: f64| {
        let lag = ENV_RATE * 60.0 / bpm;
        let comb: f32 = [(1.0, 1.0), (2.0, 0.8), (3.0, 0.4), (4.0, 0.9), (8.0, 0.6)]
            .iter()
            .map(|(m, w)| at(lag * m) * w)
            .sum();
        // Faster pulses that fall between the beats speak against a slower reading.
        let prior = (-0.5 * ((bpm / 122.0).log2() / 0.75).powi(2)).exp() as f32;
        comb * prior
    };
    let mut best = (0.0f32, 0.0f64);
    let mut bpm = 60.0;
    while bpm <= 200.0 {
        let s = score(bpm);
        if s > best.0 {
            best = (s, bpm);
        }
        bpm *= 1.002;
    }
    if best.0 < 0.12 {
        return None;
    }
    let mut bpm = best.1;
    // A tag only decides between half, normal and double speed.
    if let Some(t) = tag.filter(|t| (40.0..=250.0).contains(t)) {
        for m in [0.5, 1.0, 2.0] {
            if ((bpm * m) / t - 1.0).abs() < 0.03 {
                bpm *= m;
                break;
            }
        }
    }

    // Fine tuning: how well do evenly spaced beats fit the whole song?
    // The rough search is only good to about 2 %, and the true peak is very narrow in a long
    // song, so the steps must be small enough not to step over it.
    let part = &on[..on.len().min((ENV_RATE * 360.0) as usize)];
    let hits: Vec<(f64, f64)> =
        part.iter().enumerate().filter(|(_, v)| **v > 0.0).map(|(i, v)| (i as f64 / ENV_RATE, f64::from(*v))).collect();
    let strength = |bpm: f64| {
        let w = 2.0 * std::f64::consts::PI * bpm / 60.0;
        let mut sum = [0f64; 4];
        for (t, v) in &hits {
            let (s, c) = (w * t).sin_cos();
            sum[0] += v * c;
            sum[1] += v * s;
            sum[2] += v * (c * c - s * s);
            sum[3] += v * 2.0 * s * c;
        }
        sum[0].hypot(sum[1]) + 0.6 * sum[2].hypot(sum[3])
    };
    let mut step = 60.0 / (part.len() as f64 / ENV_RATE) * 0.2;
    let reach = (bpm * 0.025 / step).ceil() as i32;
    let mut centre = bpm;
    let mut top = 0.0;
    let mut look = |centre: &mut f64, reach: i32, step: f64| {
        let from = *centre;
        for k in -reach..=reach {
            let b = from + step * f64::from(k);
            let s = strength(b);
            if s > top {
                top = s;
                *centre = b;
            }
        }
    };
    look(&mut centre, reach, step);
    for _ in 0..5 {
        step *= 0.3;
        look(&mut centre, 4, step);
    }
    bpm = centre;
    // Electronic music is made at whole tempos.
    let secs = on.len() as f64 / ENV_RATE;
    if (bpm - bpm.round()).abs() < 4.0 / secs.max(60.0) {
        bpm = bpm.round();
    }

    // Phase: the offset where the pulses collect the most onset energy, bass first.
    let period = ENV_RATE * 60.0 / bpm;
    let bins = 96usize;
    let mut hist = vec![0f64; bins];
    for (i, v) in on.iter().enumerate() {
        let low = (energy[i][0] - energy[i.saturating_sub(2)][0]).max(0.0) / (energy[i][0] + 1e-3);
        let p = (i as f64 / period).fract();
        hist[(p * bins as f64) as usize % bins] += f64::from(*v * (1.0 + low));
    }
    let smooth: Vec<f64> = (0..bins)
        .map(|i| (0..7).map(|k| hist[(i + bins + k - 3) % bins] * [1., 2., 3., 4., 3., 2., 1.][k]).sum())
        .collect();
    let (i, _) = smooth.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    // The rise is measured over two envelope steps, so the hit itself is slightly earlier.
    let beat = 60.0 / bpm;
    let phase = ((i as f64 + 0.5) / bins as f64 * beat - 0.5 / ENV_RATE).rem_euclid(beat);
    Some(((bpm * 100.0).round() / 100.0, phase))
}

const MAJOR: [f32; 12] = [5.0, 2.0, 3.5, 2.0, 4.5, 4.0, 2.0, 4.5, 2.0, 3.5, 1.5, 4.0];
const MINOR: [f32; 12] = [5.0, 2.0, 3.5, 4.5, 2.0, 4.0, 2.0, 4.5, 3.5, 2.0, 1.5, 4.0];

/// Camelot code of a key: `pitch` 0 = C.
pub fn camelot(pitch: usize, minor: bool) -> String {
    let major_of = if minor { (pitch + 3) % 12 } else { pitch % 12 };
    // C major is 8B, and each fifth up adds one.
    let n = (major_of * 7 + 7) % 12 + 1;
    format!("{n}{}", if minor { 'A' } else { 'B' })
}

fn key(x: &[f32], rate: f64) -> String {
    const N: usize = 8192;
    if x.len() < N * 4 {
        return String::new();
    }
    let mut plan = RealFftPlanner::<f32>::new();
    let fft = plan.plan_fft_forward(N);
    let window: Vec<f32> = (0..N)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos())
        .collect();
    let mut buf = vec![0f32; N];
    let mut spec = fft.make_output_vec();
    let mut chroma = [0f32; 12];
    let hop = (x.len() / 400).max(N / 2);
    let mut at = 0;
    while at + N <= x.len() {
        for i in 0..N {
            buf[i] = x[at + i] * window[i];
        }
        at += hop;
        if fft.process(&mut buf, &mut spec).is_err() {
            return String::new();
        }
        let mag: Vec<f32> = spec.iter().map(|c| c.norm()).collect();
        let mut local = [0f32; 12];
        for b in 2..mag.len() - 1 {
            let hz = b as f64 * rate / N as f64;
            if !(60.0..=1800.0).contains(&hz) || mag[b] < mag[b - 1] || mag[b] < mag[b + 1] {
                continue;
            }
            // Peak between the bins, for the exact note.
            let (l, c, r) = (mag[b - 1], mag[b], mag[b + 1]);
            let off = 0.5 * (l - r) / (l - 2.0 * c + r).min(-1e-9);
            let hz = (b as f64 + f64::from(off)) * rate / N as f64;
            let note = 69.0 + 12.0 * (hz / 440.0).log2();
            let near = (note - note.round()).abs() as f32;
            if near < 0.4 {
                local[(note.round() as i64).rem_euclid(12) as usize] += c * (1.0 - near);
            }
        }
        let m = local.iter().copied().fold(0.0, f32::max);
        if m > 0.5 {
            for k in 0..12 {
                chroma[k] += (local[k] / m).sqrt();
            }
        }
    }
    let mean = chroma.iter().sum::<f32>() / 12.0;
    let spread = chroma.iter().map(|c| (c - mean).powi(2)).sum::<f32>().sqrt();
    if spread < 1e-3 || spread / (mean * 12f32.sqrt()) < 0.08 {
        return String::new();
    }
    let mut best = (f32::MIN, 0, false);
    for (profile, minor) in [(MAJOR, false), (MINOR, true)] {
        let pm = profile.iter().sum::<f32>() / 12.0;
        let ps = profile.iter().map(|p| (p - pm).powi(2)).sum::<f32>().sqrt();
        for root in 0..12 {
            let r = (0..12).map(|k| (chroma[(root + k) % 12] - mean) * (profile[k] - pm)).sum::<f32>()
                / (spread * ps);
            if r > best.0 {
                best = (r, root, minor);
            }
        }
    }
    camelot(best.1, best.2)
}
