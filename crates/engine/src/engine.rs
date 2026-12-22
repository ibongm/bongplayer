//! The mixing desk: two decks, sampler, radio, crossfader, headphone bus, duck and limiter.
//!
//! `Engine::render` runs on the sound-card thread: no locks, no allocation, no file access.
//! Commands arrive through a queue; what happened is published in [`Shared`].

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::deck::{Deck, BLOCK};
use crate::dsp::{crossfade, eq_gain, hermite, sinc_read, Echo, Eq, Filter, Limiter, Ramp, Smooth};
use crate::track::Track;

pub const SAMPLER_SLOTS: usize = 8;
pub const CEILING_DB: f32 = -0.5;
pub const SAMPLER_DUCK_DB: f32 = -9.0;
/// What the master is turned down to by the quick duck (−80 %).
pub const DUCK_LEVEL: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Smooth,
    BassSwap,
    Cut,
    EchoOut,
}

/// Automix's mix from one deck to the other, run by the engine so its timing is exact.
#[derive(Clone, Copy, Debug)]
pub struct Transition {
    pub from: usize,
    pub to: usize,
    pub style: Style,
    pub secs: f32,
    /// Starts when the outgoing deck reaches this second. `None` = at once.
    pub at: Option<f64>,
    /// Length of one beat of the outgoing track, for the echo.
    pub beat: f32,
}

pub enum Cmd {
    Load { deck: usize, track: Arc<Track>, id: u64, start: f64, play: bool },
    Unload(usize),
    Play(usize),
    Pause(usize),
    CueDown(usize),
    CueUp(usize),
    SetCue(usize, f64),
    Seek(usize, f64),
    Nudge(usize, f64),
    Pitch(usize, f64),
    Bend(usize, f64),
    KeyLock(usize, bool),
    Loop(usize, f64, f64),
    LoopOn(usize, bool),
    LoopClear(usize),
    Touch(usize, bool),
    Turn(usize, f64),
    Trim(usize, f32),
    Eq(usize, usize, f32),
    Kill(usize, usize, bool),
    Filter(usize, f32),
    Volume(usize, f32),
    Pfl(usize, bool),
    Crossfader(f32),
    Master(f32),
    CueMix(f32),
    CueLevel(f32),
    Duck(bool),
    Transition(Transition),
    CancelTransition,
    SamplePlay { slot: usize, track: Arc<Track>, gain: f32 },
    SampleStop(usize),
    SamplerVolume(f32),
    RadioOn(Box<Live>),
    RadioOff,
    RadioVolume(f32),
}

/// Things to free outside the audio thread.
pub enum Garbage {
    Track(#[allow(dead_code)] Arc<Track>),
    Live(#[allow(dead_code)] Box<Live>),
}

/// Reading end of a live stream.
pub struct Live {
    pub rx: Consumer<[f32; 2]>,
    pub rate: u32,
    win: [[f32; 2]; 4],
    frac: f64,
    filled: bool,
}

impl Live {
    pub fn new(rx: Consumer<[f32; 2]>, rate: u32) -> Self {
        Self { rx, rate, win: [[0.0; 2]; 4], frac: 0.0, filled: false }
    }
}

/// Seconds of radio collected before it is heard.
pub const RADIO_PREBUFFER: f64 = 1.5;

#[derive(Default)]
pub struct F64(AtomicU64);
impl F64 {
    pub fn set(&self, v: f64) {
        self.0.store(v.to_bits(), Relaxed)
    }
    pub fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Relaxed))
    }
}
#[derive(Default)]
pub struct F32(AtomicU32);
impl F32 {
    pub fn set(&self, v: f32) {
        self.0.store(v.to_bits(), Relaxed)
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
}

#[derive(Default)]
pub struct DeckShared {
    pub load_id: AtomicU64,
    pub pos: F64,
    pub speed: F64,
    pub playing: AtomicBool,
    pub preview: AtomicBool,
    pub cue: F64,
    pub loop_on: AtomicBool,
    pub ended: AtomicU32,
    pub stalled: AtomicBool,
    pub level: F32,
}

/// What the engine reports, readable at any time from any thread.
#[derive(Default)]
pub struct Shared {
    pub deck: [DeckShared; 2],
    pub level: [F32; 2],
    /// Slower level of the whole master, for the silence watchdog.
    pub loudness: F32,
    pub limiting: AtomicBool,
    pub crossfader: F32,
    pub transition: AtomicBool,
    /// Counts finished transitions.
    pub transitions: AtomicU32,
    pub samples: AtomicU32,
    pub radio_live: AtomicBool,
    pub rate: AtomicU32,
    /// Grows with every rendered block; if it stops, the sound card is gone.
    pub heartbeat: AtomicU64,
}

struct Strip {
    deck: Deck,
    trim: Smooth,
    eq: Eq,
    knobs: [f32; 3],
    kills: [bool; 3],
    /// Bass gain owned by a bass-swap transition.
    auto_bass: f32,
    filter: Filter,
    volume: Smooth,
    pfl: Ramp,
    level: f32,
}

impl Strip {
    fn new(rate: u32) -> Self {
        Self {
            deck: Deck::new(rate),
            trim: Smooth::new(1.0, 10.0, rate),
            eq: Eq::new(rate),
            knobs: [0.0; 3],
            kills: [false; 3],
            auto_bass: 1.0,
            filter: Filter::new(rate),
            volume: Smooth::new(1.0, 8.0, rate),
            pfl: Ramp::new(0.0),
            level: 0.0,
        }
    }
    fn apply_eq(&mut self) {
        for b in 0..3 {
            let g = if self.kills[b] { 0.0 } else { eq_gain(self.knobs[b]) };
            self.eq.gain[b].target = if b == 0 { g * self.auto_bass } else { g };
        }
    }
}

#[derive(Clone)]
struct Voice {
    track: Option<Arc<Track>>,
    pos: f64,
    on: bool,
    level: Ramp,
    gain: f32,
}

struct Running {
    t: Transition,
    /// Seconds since it started; negative while waiting for `at`.
    time: f32,
    started: bool,
    incoming_started: bool,
    /// A hand on the crossfader takes it away from Automix.
    fader_free: bool,
    x0: f32,
}

pub struct Engine {
    rate: u32,
    rx: Consumer<Cmd>,
    trash: Producer<Garbage>,
    pub shared: Arc<Shared>,
    strips: [Strip; 2],
    xf: Smooth,
    xf_target: f32,
    master: Smooth,
    cue_mix: Smooth,
    cue_level: Smooth,
    duck: Ramp,
    ducked: bool,
    sampler_duck: Ramp,
    voices: [Voice; SAMPLER_SLOTS],
    sampler_volume: Smooth,
    echo: Echo,
    echo_send: Ramp,
    echo_from: usize,
    radio: Option<Box<Live>>,
    radio_gain: Ramp,
    radio_volume: f32,
    radio_leaving: bool,
    limiter: Limiter,
    running: Option<Running>,
    buf: [[[f32; 2]; BLOCK]; 2],
    level: [f32; 2],
    loud: f32,
    limit_hold: u32,
}

/// The control side's handle: send commands, read [`Shared`], empty the trash.
pub struct Remote {
    tx: Producer<Cmd>,
    trash: Consumer<Garbage>,
    pub shared: Arc<Shared>,
}

impl Remote {
    /// Returns false when the queue is full (the sound thread is not running).
    pub fn send(&mut self, c: Cmd) -> bool {
        self.tx.push(c).is_ok()
    }
    pub fn collect(&mut self) {
        while self.trash.pop().is_ok() {}
    }
}

pub fn new_engine(rate: u32) -> (Engine, Remote) {
    crate::dsp::warm_up();
    let (tx, rx) = RingBuffer::new(1024);
    let (trash_tx, trash_rx) = RingBuffer::new(1024);
    let shared = Arc::new(Shared::default());
    let mut e = Engine {
        rate,
        rx,
        trash: trash_tx,
        shared: Arc::clone(&shared),
        strips: [Strip::new(rate), Strip::new(rate)],
        xf: Smooth::new(0.5, 6.0, rate),
        xf_target: 0.5,
        master: Smooth::new(1.0, 15.0, rate),
        cue_mix: Smooth::new(0.0, 10.0, rate),
        cue_level: Smooth::new(0.8, 10.0, rate),
        duck: Ramp::new(1.0),
        ducked: false,
        sampler_duck: Ramp::new(1.0),
        voices: std::array::from_fn(|_| Voice { track: None, pos: 0.0, on: false, level: Ramp::new(0.0), gain: 1.0 }),
        sampler_volume: Smooth::new(1.0, 10.0, rate),
        echo: Echo::new(rate),
        echo_send: Ramp::new(0.0),
        echo_from: 0,
        radio: None,
        radio_gain: Ramp::new(0.0),
        radio_volume: 1.0,
        radio_leaving: false,
        limiter: Limiter::new(CEILING_DB, rate),
        running: None,
        buf: [[[0.0; 2]; BLOCK]; 2],
        level: [0.0; 2],
        loud: 0.0,
        limit_hold: 0,
    };
    e.publish(0);
    (e, Remote { tx, trash: trash_rx, shared })
}

impl Engine {
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Adapts to another sound card. Allocates: call it before the stream starts.
    pub fn set_rate(&mut self, rate: u32) {
        if rate == self.rate {
            return;
        }
        self.rate = rate;
        for s in &mut self.strips {
            let old = std::mem::replace(s, Strip::new(rate));
            s.deck = old.deck.with_rate(rate);
            s.trim = Smooth::new(old.trim.target, 10.0, rate);
            s.volume = Smooth::new(old.volume.target, 8.0, rate);
            s.filter.knob = Smooth::new(old.filter.knob.target, 15.0, rate);
            s.knobs = old.knobs;
            s.kills = old.kills;
            s.auto_bass = old.auto_bass;
            s.pfl = old.pfl;
            s.apply_eq();
        }
        self.xf.set_time(6.0, rate);
        self.master.set_time(15.0, rate);
        self.cue_mix.set_time(10.0, rate);
        self.cue_level.set_time(10.0, rate);
        self.sampler_volume.set_time(10.0, rate);
        self.echo = Echo::new(rate);
        self.limiter = Limiter::new(CEILING_DB, rate);
    }

    fn bin(&mut self, t: Option<Arc<Track>>) {
        if let Some(t) = t {
            // If the bin is full the track is leaked rather than freed here.
            if let Err(rtrb::PushError::Full(g)) = self.trash.push(Garbage::Track(t)) {
                std::mem::forget(g);
            }
        }
    }

    fn handle(&mut self, c: Cmd) {
        let r = self.rate;
        match c {
            Cmd::Load { deck, track, id, start, play } => {
                let old = self.strips[deck].deck.load(Some(track), id, start);
                self.bin(old);
                if play {
                    self.strips[deck].deck.play();
                }
            }
            Cmd::Unload(d) => {
                let old = self.strips[d].deck.load(None, 0, 0.0);
                self.bin(old);
            }
            Cmd::Play(d) => self.strips[d].deck.play(),
            Cmd::Pause(d) => self.strips[d].deck.pause(),
            Cmd::CueDown(d) => self.strips[d].deck.cue_down(),
            Cmd::CueUp(d) => self.strips[d].deck.cue_up(),
            Cmd::SetCue(d, s) => {
                let k = &mut self.strips[d].deck;
                k.cue = s * k.track.as_ref().map_or(1.0, |t| f64::from(t.rate));
            }
            Cmd::Seek(d, s) => self.strips[d].deck.seek(s),
            Cmd::Nudge(d, s) => self.strips[d].deck.nudge(s),
            Cmd::Pitch(d, p) => self.strips[d].deck.pitch = p.clamp(-0.5, 1.0),
            Cmd::Bend(d, b) => self.strips[d].deck.bend = b.clamp(-0.5, 0.5),
            Cmd::KeyLock(d, on) => self.strips[d].deck.key_lock = on,
            Cmd::Loop(d, a, b) => self.strips[d].deck.set_loop(a, b),
            Cmd::LoopOn(d, on) => self.strips[d].deck.loop_enable(on),
            Cmd::LoopClear(d) => self.strips[d].deck.clear_loop(),
            Cmd::Touch(d, on) => self.strips[d].deck.touch(on),
            Cmd::Turn(d, s) => self.strips[d].deck.turn(s),
            Cmd::Trim(d, g) => self.strips[d].trim.target = g,
            Cmd::Eq(d, b, k) => {
                self.strips[d].knobs[b] = k;
                self.strips[d].apply_eq();
            }
            Cmd::Kill(d, b, on) => {
                self.strips[d].kills[b] = on;
                self.strips[d].apply_eq();
            }
            Cmd::Filter(d, k) => self.strips[d].filter.knob.target = k.clamp(-1.0, 1.0),
            Cmd::Volume(d, v) => self.strips[d].volume.target = v.clamp(0.0, 1.0),
            Cmd::Pfl(d, on) => self.strips[d].pfl.to(if on { 1.0 } else { 0.0 }, 8.0, r),
            Cmd::Crossfader(x) => {
                self.xf_target = x.clamp(0.0, 1.0);
                self.xf.target = self.xf_target;
                if let Some(run) = &mut self.running {
                    run.fader_free = true;
                }
            }
            Cmd::Master(v) => self.master.target = v.clamp(0.0, 1.0),
            Cmd::CueMix(v) => self.cue_mix.target = v.clamp(0.0, 1.0),
            Cmd::CueLevel(v) => self.cue_level.target = v.clamp(0.0, 1.0),
            Cmd::Duck(on) => {
                self.ducked = on;
                let (to, ms) = if on { (DUCK_LEVEL, 80.0) } else { (1.0, 400.0) };
                self.duck.to(to, ms, r);
            }
            Cmd::Transition(t) => {
                self.finish_transition(false);
                self.running = Some(Running {
                    t,
                    time: 0.0,
                    started: false,
                    incoming_started: false,
                    fader_free: false,
                    x0: self.xf_target,
                });
            }
            Cmd::CancelTransition => self.finish_transition(false),
            Cmd::SamplePlay { slot, track, gain } => {
                let v = &mut self.voices[slot];
                let old = v.track.replace(track);
                v.pos = 0.0;
                v.on = true;
                v.gain = gain;
                v.level = Ramp::new(1.0);
                self.bin(old);
            }
            Cmd::SampleStop(slot) => {
                self.voices[slot].on = false;
                self.voices[slot].level.to(0.0, 15.0, r);
            }
            Cmd::SamplerVolume(v) => self.sampler_volume.target = v.clamp(0.0, 1.5),
            Cmd::RadioOn(live) => {
                if let Some(old) = self.radio.replace(live) {
                    self.bin_live(old);
                }
                self.radio_leaving = false;
                self.radio_gain = Ramp::new(0.0);
                self.radio_gain.to(self.radio_volume, 600.0, r);
            }
            Cmd::RadioOff => {
                self.radio_leaving = true;
                self.radio_gain.to(0.0, 600.0, r);
            }
            Cmd::RadioVolume(v) => {
                self.radio_volume = v.clamp(0.0, 1.0);
                if !self.radio_leaving {
                    self.radio_gain.to(self.radio_volume, 30.0, r);
                }
            }
        }
    }

    fn bin_live(&mut self, l: Box<Live>) {
        if let Err(rtrb::PushError::Full(g)) = self.trash.push(Garbage::Live(l)) {
            std::mem::forget(g);
        }
    }

    fn finish_transition(&mut self, completed: bool) {
        if self.running.take().is_some() {
            for s in &mut self.strips {
                s.auto_bass = 1.0;
                s.apply_eq();
            }
            self.echo_send.to(0.0, 10.0, self.rate);
            if completed {
                self.shared.transitions.fetch_add(1, Relaxed);
            }
        }
    }

    /// Moves the automated controls for the next block.
    fn run_transition(&mut self, frames: usize) {
        let Some(mut run) = self.running.take() else { return };
        let t = run.t;
        if !run.started {
            let from = &self.strips[t.from].deck;
            let due = t.at.is_none_or(|at| from.seconds() >= at) || !from.playing;
            if !due {
                self.running = Some(run);
                return;
            }
            run.started = true;
            run.x0 = self.xf_target;
        }
        let secs = t.secs.max(0.02);
        let p = (run.time / secs).clamp(0.0, 1.0);
        run.time += frames as f32 / self.rate as f32;
        let side = |d: usize| if d == 0 { 0.0f32 } else { 1.0 };
        let (x0, x1) = (run.x0, side(t.to));
        let mix = |k: f32| x0 + (x1 - x0) * k.clamp(0.0, 1.0);
        let (x, start_in) = match t.style {
            Style::Smooth => (mix(p), true),
            Style::Cut => (x1, true),
            Style::BassSwap => {
                let swapped = p >= 0.5;
                for (d, on) in [(t.from, !swapped), (t.to, swapped)] {
                    self.strips[d].auto_bass = if on { 1.0 } else { 0.0 };
                    self.strips[d].apply_eq();
                }
                let centre = 0.5;
                let x = if p < 0.35 {
                    x0 + (centre - x0) * p / 0.35
                } else if p < 0.65 {
                    centre
                } else {
                    centre + (x1 - centre) * (p - 0.65) / 0.35
                };
                (x, true)
            }
            Style::EchoOut => {
                self.echo_from = t.from;
                let beat = if t.beat > 0.2 && t.beat < 2.0 { t.beat } else { 0.5 };
                self.echo.set_delay((beat * 0.75 * self.rate as f32) as usize);
                let cut = p >= 0.5;
                self.echo_send.to(if cut { 0.0 } else { 0.8 }, 30.0, self.rate);
                (if cut { x1 } else { x0 }, cut)
            }
        };
        if start_in && !run.incoming_started {
            run.incoming_started = true;
            self.strips[t.to].deck.play();
        }
        if !run.fader_free {
            self.xf_target = x;
            self.xf.target = x;
        }
        if p >= 1.0 {
            // The outgoing deck stops unless a hand on the crossfader still wants it.
            if !run.fader_free {
                self.strips[t.from].deck.pause();
            }
            self.running = Some(run);
            self.finish_transition(true);
        } else {
            self.running = Some(run);
        }
    }

    /// Renders master and headphone sound. Both slices have the same length.
    pub fn render(&mut self, master: &mut [[f32; 2]], cue: &mut [[f32; 2]]) {
        while let Ok(c) = self.rx.pop() {
            self.handle(c);
        }
        for (m, c) in master.chunks_mut(BLOCK).zip(cue.chunks_mut(BLOCK)) {
            self.block(m, c);
        }
    }

    fn block(&mut self, master: &mut [[f32; 2]], cue: &mut [[f32; 2]]) {
        let n = master.len();
        self.run_transition(n);
        for (d, s) in self.strips.iter_mut().enumerate() {
            s.deck.render(&mut self.buf[d][..n]);
        }
        let sampling = self.voices.iter().any(|v| v.on);
        let db = |x: f32| 10f32.powf(x / 20.0);
        if sampling {
            self.sampler_duck.to(db(SAMPLER_DUCK_DB), 50.0, self.rate);
        } else {
            self.sampler_duck.to(1.0, 250.0, self.rate);
        }
        let fall = (-1.0 / (0.3 * self.rate as f32)).exp();
        let slow = 1.0 - (-1.0 / (0.4 * self.rate as f32)).exp();
        for i in 0..n {
            let g = crossfade(self.xf.step());
            let mut music = [0.0f32; 2];
            let mut head = [0.0f32; 2];
            let send = self.echo_send.next();
            let mut to_echo = [0.0f32; 2];
            for (d, s) in self.strips.iter_mut().enumerate() {
                let t = s.trim.step();
                let x = self.buf[d][i].map(|v| v * t);
                let x = s.eq.run(x);
                let x = s.filter.run(x);
                let p = s.pfl.next();
                s.level = (s.level * fall).max(x[0].abs()).max(x[1].abs());
                let v = s.volume.step() * g[d];
                for c in 0..2 {
                    head[c] += x[c] * p;
                    music[c] += x[c] * v;
                    if d == self.echo_from {
                        to_echo[c] = x[c] * v * send;
                    }
                }
            }
            let e = self.echo.run(to_echo);
            let r = radio_frame(&mut self.radio, &mut self.radio_gain, self.rate);
            let sd = self.sampler_duck.next();
            for c in 0..2 {
                music[c] = (music[c] + e[c] + r[c]) * sd;
            }
            let sv = self.sampler_volume.step();
            for v in &mut self.voices {
                let Some(t) = &v.track else { continue };
                if !v.on && v.level.cur == 0.0 {
                    continue;
                }
                let g = v.level.next() * v.gain * sv;
                let x = sinc_read(v.pos, |i| t.frame(i));
                v.pos += f64::from(t.rate) / f64::from(self.rate);
                if t.is_done() && v.pos >= t.len() as f64 {
                    v.on = false;
                    v.level = Ramp::new(0.0);
                }
                music[0] += x[0] * g;
                music[1] += x[1] * g;
            }
            let g = self.duck.next() * self.master.step();
            let out = self.limiter.run(music.map(|v| v * g));
            for c in 0..2 {
                self.level[c] = (self.level[c] * fall).max(out[c].abs());
            }
            self.loud += (out[0].abs().max(out[1].abs()) - self.loud) * slow;
            master[i] = out;
            let (m, l) = (self.cue_mix.step(), self.cue_level.step());
            cue[i] = [0, 1].map(|c| ((head[c] * (1.0 - m) + out[c] * m) * l).clamp(-1.0, 1.0));
        }
        if self.radio_leaving && self.radio_gain.cur == 0.0 {
            self.radio_leaving = false;
            if let Some(l) = self.radio.take() {
                self.bin_live(l);
            }
        }
        for v in 0..SAMPLER_SLOTS {
            if !self.voices[v].on && self.voices[v].level.cur == 0.0 {
                let t = self.voices[v].track.take();
                self.bin(t);
            }
        }
        self.publish(n);
    }

    fn publish(&mut self, n: usize) {
        let s = &self.shared;
        for (d, st) in self.strips.iter().enumerate() {
            let o = &s.deck[d];
            o.pos.set(st.deck.seconds());
            o.speed.set(st.deck.speed());
            o.playing.store(st.deck.playing, Relaxed);
            o.preview.store(st.deck.preview, Relaxed);
            let rate = st.deck.track.as_ref().map_or(1.0, |t| f64::from(t.rate));
            o.cue.set(st.deck.cue / rate);
            o.loop_on.store(st.deck.loop_on, Relaxed);
            o.ended.store(st.deck.ended, Relaxed);
            o.stalled.store(st.deck.stalled, Relaxed);
            o.level.set(st.level);
            o.load_id.store(st.deck.load_id, std::sync::atomic::Ordering::Release);
        }
        s.level[0].set(self.level[0]);
        s.level[1].set(self.level[1]);
        s.loudness.set(self.loud);
        if self.limiter.reduction < 0.97 {
            self.limit_hold = self.rate / 5;
        }
        self.limiter.reduction = 1.0;
        self.limit_hold = self.limit_hold.saturating_sub(n as u32);
        s.limiting.store(self.limit_hold > 0, Relaxed);
        s.crossfader.set(self.xf_target);
        s.transition.store(self.running.as_ref().is_some_and(|r| r.started), Relaxed);
        let mut mask = 0;
        for (i, v) in self.voices.iter().enumerate() {
            mask |= u32::from(v.on) << i;
        }
        s.samples.store(mask, Relaxed);
        s.radio_live.store(self.radio.as_ref().is_some_and(|r| r.filled), Relaxed);
        s.rate.store(self.rate, Relaxed);
        s.heartbeat.fetch_add(1, Relaxed);
    }
}

#[inline]
fn radio_frame(radio: &mut Option<Box<Live>>, gain: &mut Ramp, rate: u32) -> [f32; 2] {
    let Some(l) = radio else { return [0.0; 2] };
    if !l.filled {
        if (l.rx.slots() as f64) < RADIO_PREBUFFER * f64::from(l.rate) {
            return [0.0; 2];
        }
        l.filled = true;
    }
    l.frac += f64::from(l.rate) / f64::from(rate);
    while l.frac >= 1.0 {
        l.frac -= 1.0;
        l.win.rotate_left(1);
        l.win[3] = match l.rx.pop() {
            Ok(f) => f,
            Err(_) => {
                // Ran dry: collect a new reserve before going on.
                l.filled = false;
                [0.0; 2]
            }
        };
    }
    let g = gain.next();
    hermite(l.win, l.frac as f32).map(|v| v * g)
}

/// Renders without a sound card. Returns (master, headphones).
pub fn render_offline(e: &mut Engine, secs: f64) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let n = (secs * f64::from(e.rate())).round() as usize;
    let (mut m, mut c) = (vec![[0.0; 2]; n], vec![[0.0; 2]; n]);
    for (a, b) in m.chunks_mut(480).zip(c.chunks_mut(480)) {
        e.render(a, b);
    }
    (m, c)
}
