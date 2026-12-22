//! One deck: plays a track with pitch, key lock, loops, cue preview and scratching.

use std::sync::Arc;

use crate::dsp::{sinc_read, Ramp};
use crate::stretch::Stretch;
use crate::track::Track;

/// Largest block a deck renders at once.
pub const BLOCK: usize = 128;
const MAX_SPEED: f64 = 2.0;
const START_MS: f32 = 3.0;
const STOP_MS: f32 = 8.0;
const DECLICK_SECS: f32 = 0.004;

pub struct Deck {
    pub track: Option<Arc<Track>>,
    /// Which load request this track came from.
    pub load_id: u64,
    rate: u32,
    /// Audible position, in frames of the track.
    pub pos: f64,
    pub playing: bool,
    /// Holding CUE while stopped.
    pub preview: bool,
    pub cue: f64,
    pub pitch: f64,
    pub bend: f64,
    pub key_lock: bool,
    pub looping: Option<(f64, f64)>,
    pub loop_on: bool,
    /// Counts how many times the deck ran to the end of a track.
    pub ended: u32,
    /// Decoding cannot keep up, or the file is stuck.
    pub stalled: bool,
    gain: Ramp,
    scratch: Option<Scratch>,
    stretch: Stretch,
    stretching: bool,
    /// Next frame the stretcher reads (ahead of `pos`).
    feed: f64,
    feed_debt: f64,
    scratch_in: Vec<[f32; 2]>,
    scratch_out: Vec<[f32; 2]>,
    last: [f32; 2],
    click: [f32; 2],
    jumped: bool,
    click_k: f32,
}

#[derive(Clone, Copy, Debug)]
struct Scratch {
    target: f64,
    speed: f64,
}

impl Deck {
    pub fn new(rate: u32) -> Self {
        let stretch = Stretch::new(rate);
        let n = (stretch.history() * 2).max(stretch.in_latency() + stretch.out_latency() * 3)
            + BLOCK * 4;
        Self {
            track: None,
            load_id: 0,
            rate,
            pos: 0.0,
            playing: false,
            preview: false,
            cue: 0.0,
            pitch: 0.0,
            bend: 0.0,
            key_lock: true,
            looping: None,
            loop_on: false,
            ended: 0,
            stalled: false,
            gain: Ramp::new(0.0),
            scratch: None,
            stretch,
            stretching: false,
            feed: 0.0,
            feed_debt: 0.0,
            scratch_in: vec![[0.0; 2]; n],
            scratch_out: vec![[0.0; 2]; n],
            last: [0.0; 2],
            click: [0.0; 2],
            jumped: false,
            click_k: (-1.0 / (DECLICK_SECS * rate as f32)).exp(),
        }
    }

    /// Moves everything to a new sound-card rate; the track keeps its place.
    pub fn with_rate(self, rate: u32) -> Self {
        let mut d = Self::new(rate);
        d.track = self.track;
        d.load_id = self.load_id;
        d.pos = self.pos;
        d.playing = self.playing;
        d.preview = self.preview;
        d.cue = self.cue;
        d.pitch = self.pitch;
        d.key_lock = self.key_lock;
        d.looping = self.looping;
        d.loop_on = self.loop_on;
        d.ended = self.ended;
        d
    }

    /// Swaps the track in and returns the old one, so it can be freed off the audio thread.
    pub fn load(&mut self, track: Option<Arc<Track>>, id: u64, start: f64) -> Option<Arc<Track>> {
        let rate = track.as_ref().map_or(1.0, |t| f64::from(t.rate));
        self.playing = false;
        self.preview = false;
        self.scratch = None;
        self.looping = None;
        self.loop_on = false;
        self.bend = 0.0;
        self.stalled = false;
        self.pos = (start * rate).max(0.0);
        self.cue = self.pos;
        self.load_id = id;
        self.gain = Ramp::new(0.0);
        self.jump();
        std::mem::replace(&mut self.track, track)
    }

    fn jump(&mut self) {
        self.jumped = true;
        self.stretching = false;
    }

    fn frames(&self, secs: f64) -> f64 {
        secs * self.track.as_ref().map_or(1.0, |t| f64::from(t.rate))
    }
    pub fn seconds(&self) -> f64 {
        self.track.as_ref().map_or(0.0, |t| self.pos / f64::from(t.rate))
    }
    /// Playing speed, 1.0 = original.
    pub fn speed(&self) -> f64 {
        (1.0 + self.pitch + self.bend).clamp(0.0, MAX_SPEED)
    }
    pub fn is_live(&self) -> bool {
        self.playing || self.preview
    }

    pub fn play(&mut self) {
        if let Some(t) = &self.track {
            if t.is_done() && self.pos >= t.len() as f64 {
                self.pos = self.cue.min(t.len() as f64 - 1.0).max(0.0);
                self.jump();
            }
            self.playing = true;
            self.preview = false;
        }
    }
    pub fn pause(&mut self) {
        self.playing = false;
        self.preview = false;
    }
    pub fn seek(&mut self, secs: f64) {
        let mut to = self.frames(secs).round().max(0.0);
        if let Some(t) = &self.track {
            to = to.min(t.len() as f64);
        }
        self.pos = to;
        self.jump();
    }
    pub fn nudge(&mut self, secs: f64) {
        self.pos = (self.pos + self.frames(secs)).max(0.0);
        self.jump();
    }
    /// The CUE button goes down: playing → back to the cue point and stop; stopped away from
    /// the cue point → set it here; stopped on it → preview while held.
    pub fn cue_down(&mut self) {
        if self.track.is_none() {
            return;
        }
        if self.playing {
            self.playing = false;
            self.pos = self.cue;
            self.jump();
        } else if (self.pos - self.cue).abs() > self.frames(0.02) {
            self.cue = self.pos;
        } else {
            self.preview = true;
        }
    }
    pub fn cue_up(&mut self) {
        if self.preview {
            self.preview = false;
            self.pos = self.cue;
            self.jump();
        }
    }
    pub fn set_loop(&mut self, start: f64, end: f64) {
        // Whole frames, so every pass has exactly the same length.
        let (s, e) = (self.frames(start).round(), self.frames(end).round());
        if e - s < 32.0 {
            return;
        }
        self.looping = Some((s, e));
        self.loop_on = true;
        if self.pos >= e {
            self.pos = s + (self.pos - s) % (e - s);
            self.jumped = true;
        }
        // The stretcher may already have read past the loop end.
        self.stretching = false;
    }
    pub fn loop_enable(&mut self, on: bool) {
        self.loop_on = on && self.looping.is_some();
        self.stretching = false;
        if let (true, Some((s, e))) = (self.loop_on, self.looping) {
            if self.pos >= e {
                self.pos = s;
                self.jumped = true;
            }
        }
    }
    pub fn clear_loop(&mut self) {
        self.looping = None;
        self.loop_on = false;
        self.stretching = false;
    }
    pub fn touch(&mut self, on: bool) {
        if on && self.track.is_some() {
            if self.scratch.is_none() {
                let speed = if self.is_live() { self.step() } else { 0.0 };
                self.scratch = Some(Scratch { target: self.pos, speed });
            }
        } else if self.scratch.take().is_some() {
            self.jump();
        }
    }
    /// Turns the platter by this many seconds of music.
    pub fn turn(&mut self, secs: f64) {
        let d = self.frames(secs);
        if let Some(s) = &mut self.scratch {
            s.target = (s.target + d).max(0.0);
        }
    }

    /// Track frames per output frame.
    fn step(&self) -> f64 {
        let r = self.track.as_ref().map_or(1.0, |t| f64::from(t.rate));
        r / f64::from(self.rate) * self.speed()
    }

    fn advance(pos: f64, by: f64, region: Option<(f64, f64)>) -> f64 {
        let next = pos + by;
        match region {
            Some((s, e)) if pos < e && next >= e => s + (next - e) % (e - s),
            _ => next,
        }
    }

    fn region(&self) -> Option<(f64, f64)> {
        self.looping.filter(|_| self.loop_on)
    }

    /// Fills the stretcher so that the next output frame is exactly `pos`.
    fn prime(&mut self, track: &Track, speed: f64) {
        let base = f64::from(track.rate) / f64::from(self.rate);
        let hist = self.stretch.history();
        let inl = self.stretch.in_latency();
        let outl = self.stretch.out_latency();
        let region = self.region();
        // Input the stretcher has "already heard" at this point: up to pos + input latency.
        let behind = hist.saturating_sub(inl);
        let mut p = self.pos - behind as f64 * base;
        for (i, f) in self.scratch_in[..hist].iter_mut().enumerate() {
            *f = sinc_read(p, |i| track.frame(i));
            // Loop wrapping only matters from the audible position onwards.
            p = if i < behind { p + base } else { Self::advance(p, base, region) };
        }
        self.stretch.seek(&mut self.scratch_in[..hist], speed);
        let n = ((outl as f64 * speed).round() as usize).min(self.scratch_in.len());
        for f in &mut self.scratch_in[..n] {
            *f = sinc_read(p, |i| track.frame(i));
            p = Self::advance(p, base, region);
        }
        self.stretch
            .process(&mut self.scratch_in[..n], &mut self.scratch_out[..outl]);
        self.feed = p;
        self.feed_debt = 0.0;
        self.stretching = true;
        self.jumped = true;
    }

    /// Renders up to [`BLOCK`] frames.
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        debug_assert!(out.len() <= BLOCK);
        let Some(track) = self.track.clone() else {
            for f in out.iter_mut() {
                *f = self.declick([0.0; 2]);
            }
            return;
        };
        let live = self.is_live();
        self.gain.to(
            if live || self.scratch.is_some() { 1.0 } else { 0.0 },
            if live { START_MS } else { STOP_MS },
            self.rate,
        );
        let end = track.len() as f64;
        let ready = track.ready() as f64;
        let done = track.is_done();
        let get = |i: i64| track.frame(i);

        if self.scratch.is_some() {
            self.stretching = false;
            for f in out.iter_mut() {
                *f = self.scratch_frame(&track, end);
            }
            self.stalled = false;
            return;
        }
        if !live && self.gain.cur == 0.0 {
            self.stretching = false;
            self.stalled = false;
            for f in out.iter_mut() {
                *f = self.declick([0.0; 2]);
            }
            return;
        }

        let speed = self.speed();
        let base = f64::from(track.rate) / f64::from(self.rate);
        let step = base * speed;
        let margin = if done { 0.0 } else { f64::from(track.rate) * 0.3 };
        self.stalled = live && !done && self.pos + margin >= ready;
        if self.stalled {
            // Wait for the decoder instead of skipping ahead in silence.
            for f in out.iter_mut() {
                *f = self.declick([0.0; 2]);
            }
            self.stretching = false;
            return;
        }

        let region = self.region();
        let stretch = self.key_lock && live && (speed - 1.0).abs() > 1e-4 && speed > 0.25;
        if stretch {
            if !self.stretching {
                self.prime(&track, speed);
            }
            self.feed_debt += out.len() as f64 * speed;
            let n = self.feed_debt.floor() as usize;
            self.feed_debt -= n as f64;
            for f in &mut self.scratch_in[..n] {
                *f = sinc_read(self.feed, get);
                self.feed = Self::advance(self.feed, base, region);
            }
            self.stretch
                .process(&mut self.scratch_in[..n], &mut self.scratch_out[..out.len()]);
        } else if self.stretching {
            self.jump();
        }

        for (i, f) in out.iter_mut().enumerate() {
            let x = if stretch { self.scratch_out[i] } else { sinc_read(self.pos, get) };
            let g = self.gain.next();
            *f = self.declick(x.map(|v| v * g));
            if live {
                self.pos = Self::advance(self.pos, step, region);
                if done && self.pos >= end {
                    self.pos = end;
                    self.playing = false;
                    self.preview = false;
                    self.stretching = false;
                    self.ended = self.ended.wrapping_add(1);
                    self.gain = Ramp::new(0.0);
                    for f in &mut out[i + 1..] {
                        *f = self.declick([0.0; 2]);
                    }
                    return;
                }
            }
        }
    }

    fn scratch_frame(&mut self, track: &Track, end: f64) -> [f32; 2] {
        let step = f64::from(track.rate) / f64::from(self.rate);
        let Some(s) = &mut self.scratch else { return [0.0; 2] };
        s.target = s.target.min(end);
        // Follow the hand: a critically damped chase with a ~10 ms time constant.
        let tc = 0.010 * f64::from(self.rate);
        let want = ((s.target - self.pos) / tc).clamp(-20.0 * step, 20.0 * step);
        s.speed += (want - s.speed) * (4.0 / tc);
        self.pos = (self.pos + s.speed).clamp(0.0, end);
        // A platter that stands still is silent.
        let g = ((s.speed.abs() / step) * 25.0).min(1.0) as f32;
        let g = g * self.gain.next();
        let x = sinc_read(self.pos, |i| track.frame(i)).map(|v| v * g);
        self.declick(x)
    }

    /// Hides the step in the waveform after a jump by fading out the difference.
    #[inline]
    fn declick(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.jumped {
            self.jumped = false;
            self.click = [self.last[0] - x[0], self.last[1] - x[1]];
        }
        let y = [x[0] + self.click[0], x[1] + self.click[1]];
        self.click = self.click.map(|c| {
            let c = c * self.click_k;
            if c.abs() < 1e-6 { 0.0 } else { c }
        });
        self.last = y;
        y
    }
}
