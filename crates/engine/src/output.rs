//! Sound cards: where master and headphones go, and what happens when a card disappears.
//!
//! One supervisor thread owns the streams. It moves the engine to the default card when the
//! chosen one is unplugged, and back when it returns. With no card at all the engine keeps
//! running silently so the show carries on when sound comes back.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::dsp::hermite;
use crate::engine::Engine;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// Master on the speakers. The headphone buttons work but are silent.
    #[default]
    Single,
    /// DJ splitter cable: master in mono on the left, headphones in mono on the right.
    Split,
    /// One card with four outputs: master on 1-2, headphones on 3-4 (DJ controllers).
    FourChannel,
    /// Master and headphones on two different sound cards.
    TwoCards,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Config {
    pub mode: Mode,
    /// Device id, or `None` for the Windows default.
    pub master: Option<String>,
    pub cue: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Status {
    pub cards: Vec<Card>,
    /// Name of the card that plays the master now; `None` = no sound.
    pub master: Option<String>,
    /// Name of the card (or part of it) that plays the headphones now.
    pub cue: Option<String>,
    pub rate: u32,
    /// Plain-language problem, if any.
    pub problem: Option<String>,
}

/// Puts one master and one headphone frame on a card's channels.
#[inline]
pub fn place(mode: Mode, m: [f32; 2], c: [f32; 2], out: &mut [f32]) {
    out.fill(0.0);
    match (mode, out.len()) {
        (_, 0) => {}
        (_, 1) => out[0] = (m[0] + m[1]) * 0.5,
        (Mode::Split, _) => {
            out[0] = (m[0] + m[1]) * 0.5;
            out[1] = (c[0] + c[1]) * 0.5;
        }
        (Mode::FourChannel, n) if n >= 4 => {
            out[..2].copy_from_slice(&m);
            out[2..4].copy_from_slice(&c);
        }
        _ => out[..2].copy_from_slice(&m),
    }
}

const SCRATCH: usize = 512;
const MAX_CH: usize = 32;

/// The engine while a stream is using it. Dropping the stream sends the engine home.
struct Slot {
    engine: Option<Engine>,
    home: mpsc::Sender<Engine>,
    mode: Mode,
    cue_tx: Option<Producer<[f32; 2]>>,
    m: Vec<[f32; 2]>,
    c: Vec<[f32; 2]>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(e) = self.engine.take() {
            let _ = self.home.send(e);
        }
    }
}

impl Slot {
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        let Some(e) = &mut self.engine else { return };
        let ch = channels.clamp(1, MAX_CH);
        let mut tmp = [0.0f32; MAX_CH];
        for part in data.chunks_mut(SCRATCH * ch) {
            let n = part.len() / ch;
            e.render(&mut self.m[..n], &mut self.c[..n]);
            for (i, f) in part.chunks_exact_mut(ch).enumerate() {
                place(self.mode, self.m[i], self.c[i], &mut tmp[..ch]);
                for (o, s) in f.iter_mut().zip(tmp) {
                    *o = T::from_sample_(s);
                }
            }
            if let Some(tx) = &mut self.cue_tx {
                for f in &self.c[..n] {
                    let _ = tx.push(*f);
                }
            }
        }
    }
}

/// Reads the headphone signal on the second card. Two cards never run at exactly the same
/// speed, so the reading speed is trimmed to keep the buffer about half full.
pub struct Follower {
    rx: Consumer<[f32; 2]>,
    ratio: f64,
    target: f64,
    fill: f64,
    win: [[f32; 2]; 4],
    frac: f64,
    running: bool,
}

impl Follower {
    pub fn new(rx: Consumer<[f32; 2]>, from_rate: u32, to_rate: u32) -> Self {
        let target = f64::from(from_rate) * 0.04;
        Self {
            rx,
            ratio: f64::from(from_rate) / f64::from(to_rate),
            target,
            fill: target,
            win: [[0.0; 2]; 4],
            frac: 0.0,
            running: false,
        }
    }
    /// Call once per block before `next`.
    pub fn begin(&mut self) {
        let slots = self.rx.slots() as f64;
        if !self.running && slots >= self.target {
            self.running = true;
            self.fill = slots;
        }
        // Way too full (the second card paused for a while): drop the excess.
        if slots > self.target * 4.0 {
            for _ in 0..(slots - self.target) as usize {
                let _ = self.rx.pop();
            }
            self.fill = self.target;
        }
        self.fill += (slots - self.fill) * 0.05;
    }
    pub fn next(&mut self) -> [f32; 2] {
        if !self.running {
            return [0.0; 2];
        }
        let trim = ((self.fill - self.target) / self.target * 0.01).clamp(-0.005, 0.005);
        self.frac += self.ratio * (1.0 + trim);
        while self.frac >= 1.0 {
            self.frac -= 1.0;
            self.win.rotate_left(1);
            self.win[3] = self.rx.pop().unwrap_or_else(|_| {
                self.running = false;
                [0.0; 2]
            });
        }
        hermite(self.win, self.frac as f32)
    }
}

fn card_id(d: &cpal::Device) -> String {
    d.id().map(|i| i.to_string()).unwrap_or_default()
}
fn card_name(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "Unknown sound card".into())
}

fn list() -> Vec<(cpal::Device, Card)> {
    let host = cpal::default_host();
    let default = host.default_output_device().map(|d| card_id(&d));
    let Ok(all) = host.output_devices() else { return Vec::new() };
    all.map(|d| {
        let id = card_id(&d);
        let card = Card { is_default: default.as_ref() == Some(&id), name: card_name(&d), id };
        (d, card)
    })
    .filter(|(_, c)| !c.id.is_empty())
    .collect()
}

type Lost = Arc<AtomicBool>;

fn build<T, F>(dev: &cpal::Device, cfg: cpal::StreamConfig, lost: Lost, mut fill: F) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
    F: FnMut(&mut [T], usize) + Send + 'static,
{
    let ch = usize::from(cfg.channels);
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |data: &mut [T], _| fill(data, ch),
        move |e| {
            use cpal::ErrorKind::{DeviceNotAvailable, StreamInvalidated};
            if matches!(e.kind(), DeviceNotAvailable | StreamInvalidated) {
                lost.store(true, Relaxed);
            }
        },
        None,
    )
}

struct Open {
    _master: cpal::Stream,
    _cue: Option<cpal::Stream>,
    lost: Lost,
    /// The default card and whether the chosen card was present when this was opened. Only a
    /// change of these is a reason to switch; a card that refuses to open is not retried
    /// every few seconds, because each try interrupts the music.
    default_id: Option<String>,
    chosen_present: bool,
}

struct Supervisor {
    cfg: Config,
    engine: Option<Engine>,
    home_tx: mpsc::Sender<Engine>,
    home_rx: mpsc::Receiver<Engine>,
    open: Option<Open>,
    status: Arc<Mutex<Status>>,
}

impl Supervisor {
    fn close(&mut self) {
        self.open = None;
        if self.engine.is_none() {
            self.engine = self.home_rx.recv_timeout(Duration::from_secs(3)).ok();
        }
    }

    fn try_open(&mut self) {
        self.close();
        let cards = list();
        let find = |want: &Option<String>| want.as_ref().and_then(|w| cards.iter().find(|(_, c)| &c.id == w));
        let default = || cards.iter().find(|(_, c)| c.is_default).or(cards.first());
        let wanted = find(&self.cfg.master);
        let mut problem = None;
        if self.cfg.master.is_some() && wanted.is_none() {
            problem = Some("The chosen sound card is not connected. Using the Windows default.".to_string());
        }
        // The chosen card first, then the default, then anything that opens.
        let mut order: Vec<&(cpal::Device, Card)> = Vec::new();
        for c in wanted.into_iter().chain(default()).chain(cards.iter()) {
            if !order.iter().any(|o| o.1.id == c.1.id) {
                order.push(c);
            }
        }
        let cue_card = if self.cfg.mode == Mode::TwoCards { find(&self.cfg.cue) } else { None };
        for (dev, card) in order {
            // Four outputs if the card has them; if that does not work, sound comes first.
            let four = self.cfg.mode == Mode::FourChannel;
            let mut opened = self.open_card(dev, card, cue_card, four);
            if four && opened.is_err() {
                opened = self.open_card(dev, card, cue_card, false);
            }
            match opened {
                Ok((o, rate, channels)) => {
                    let mut o = o;
                    o.chosen_present = wanted.is_some();
                    o.default_id = cards.iter().find(|c| c.1.is_default).map(|c| c.1.id.clone());
                    let cue = match self.cfg.mode {
                        Mode::Single => None,
                        Mode::Split => Some(format!("{} (right channel)", card.name)),
                        Mode::FourChannel if channels >= 4 => Some(format!("{} (outputs 3-4)", card.name)),
                        Mode::FourChannel => {
                            problem = Some(format!("Windows offers only {channels} outputs on {}, so there is no headphone sound. Try the maker's driver, or another headphone mode.", card.name));
                            None
                        }
                        Mode::TwoCards => {
                            if o._cue.is_none() {
                                problem = Some("The headphone sound card can't be opened. Choose another one.".into());
                            }
                            o._cue.as_ref().and(cue_card).map(|c| c.1.name.clone())
                        }
                    };
                    self.open = Some(o);
                    self.report(&cards, Some(card.name.clone()), cue, rate, problem);
                    return;
                }
                Err(e) => problem = Some(format!("{} can't be opened ({e})", card.name)),
            }
        }
        let p = problem.unwrap_or_else(|| "No sound card found".into());
        self.report(&cards, None, None, 0, Some(p));
    }

    fn report(&self, cards: &[(cpal::Device, Card)], master: Option<String>, cue: Option<String>, rate: u32, problem: Option<String>) {
        if let Ok(mut s) = self.status.lock() {
            *s = Status { cards: cards.iter().map(|c| c.1.clone()).collect(), master, cue, rate, problem };
        }
    }

    fn open_card(&mut self, dev: &cpal::Device, card: &Card, cue: Option<&(cpal::Device, Card)>, four: bool) -> Result<(Open, u32, u16), String> {
        let mut sup = dev.default_output_config().map_err(|e| e.to_string())?;
        if four && sup.channels() < 4 {
            if let Ok(all) = dev.supported_output_configs() {
                let usable = |f| [SampleFormat::F32, SampleFormat::I32, SampleFormat::I16].iter().position(|x| *x == f);
                let best = all
                    .filter(|c| c.channels() >= 4 && usable(c.sample_format()).is_some())
                    .min_by_key(|c| (c.channels(), usable(c.sample_format())));
                if let Some(c) = best {
                    let rate = sup.sample_rate().clamp(c.min_sample_rate(), c.max_sample_rate());
                    sup = c.with_sample_rate(rate);
                }
            }
        }
        let cfg = sup.config();
        let rate = cfg.sample_rate;
        let channels = cfg.channels;
        let lost = Lost::default();

        let mut cue_tx = None;
        let mut cue_stream = None;
        if let Some((cdev, _)) = cue.filter(|c| c.1.id != card.id) {
            let (tx, rx) = RingBuffer::new(rate as usize);
            if let Ok(s) = open_cue(cdev, rx, rate, Arc::clone(&lost)) {
                cue_tx = Some(tx);
                cue_stream = Some(s);
            }
        }

        let mut engine = self.engine.take().ok_or("the engine is busy")?;
        engine.set_rate(rate);
        let mut slot = Slot {
            engine: Some(engine),
            home: self.home_tx.clone(),
            mode: self.cfg.mode,
            cue_tx,
            m: vec![[0.0; 2]; SCRATCH],
            c: vec![[0.0; 2]; SCRATCH],
        };
        let l = Arc::clone(&lost);
        let built = match sup.sample_format() {
            SampleFormat::F32 => build::<f32, _>(dev, cfg, l, move |d, c| slot.fill(d, c)),
            SampleFormat::I16 => build::<i16, _>(dev, cfg, l, move |d, c| slot.fill(d, c)),
            SampleFormat::I32 => build::<i32, _>(dev, cfg, l, move |d, c| slot.fill(d, c)),
            SampleFormat::U8 => build::<u8, _>(dev, cfg, l, move |d, c| slot.fill(d, c)),
            f => {
                drop(slot);
                self.engine = self.home_rx.recv_timeout(Duration::from_secs(3)).ok();
                return Err(format!("unknown sample format {f}"));
            }
        };
        let started = built.map_err(|e| e.to_string()).and_then(|s| s.play().map(|()| s).map_err(|e| e.to_string()));
        match started {
            Ok(s) => Ok((
                Open { _master: s, _cue: cue_stream, lost, default_id: None, chosen_present: false },
                rate,
                channels,
            )),
            Err(e) => {
                self.engine = self.home_rx.recv_timeout(Duration::from_secs(3)).ok();
                Err(e)
            }
        }
    }
}

fn open_cue(dev: &cpal::Device, rx: Consumer<[f32; 2]>, from: u32, lost: Lost) -> Result<cpal::Stream, String> {
    let sup = dev.default_output_config().map_err(|e| e.to_string())?;
    let cfg = sup.config();
    let mut f = Follower::new(rx, from, cfg.sample_rate);
    fn fill<T: SizedSample + FromSample<f32>>(f: &mut Follower, data: &mut [T], ch: usize) {
        f.begin();
        let ch = ch.clamp(1, MAX_CH);
        let mut tmp = [0.0f32; MAX_CH];
        for out in data.chunks_exact_mut(ch) {
            place(Mode::Single, f.next(), [0.0; 2], &mut tmp[..ch]);
            for (o, s) in out.iter_mut().zip(tmp) {
                *o = T::from_sample_(s);
            }
        }
    }
    let s = match sup.sample_format() {
        SampleFormat::F32 => build::<f32, _>(dev, cfg, lost, move |d, c| fill(&mut f, d, c)),
        SampleFormat::I16 => build::<i16, _>(dev, cfg, lost, move |d, c| fill(&mut f, d, c)),
        SampleFormat::I32 => build::<i32, _>(dev, cfg, lost, move |d, c| fill(&mut f, d, c)),
        x => return Err(format!("unknown sample format {x}")),
    }
    .map_err(|e| e.to_string())?;
    s.play().map_err(|e| e.to_string())?;
    Ok(s)
}

/// Talks to the supervisor thread.
pub struct Output {
    tx: mpsc::Sender<Config>,
    status: Arc<Mutex<Status>>,
}

impl Output {
    pub fn configure(&self, c: Config) {
        let _ = self.tx.send(c);
    }
    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Starts sound output. `real` = false never touches a sound card (tests, demos).
    pub fn start(engine: Engine, cfg: Config, real: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let st = Arc::clone(&status);
        let shared = Arc::clone(&engine.shared);
        let _ = std::thread::Builder::new().name("sound-output".into()).spawn(move || {
            let (home_tx, home_rx) = mpsc::channel();
            let mut s = Supervisor { cfg, engine: Some(engine), home_tx, home_rx, open: None, status: st };
            if real {
                s.try_open();
            } else {
                s.report(&[], Some("Silent test output".into()), None, 48_000, None);
            }
            let mut beat = (shared.heartbeat.load(Relaxed), Instant::now());
            let mut checked = Instant::now();
            let mut clock = Instant::now();
            loop {
                let wait = if s.open.is_some() { 200 } else { 10 };
                match rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(c) => {
                        s.cfg = c;
                        if real {
                            s.try_open();
                        }
                        beat = (shared.heartbeat.load(Relaxed), Instant::now());
                        clock = Instant::now();
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                if s.open.is_none() {
                    // No card: keep time silently.
                    if let Some(e) = &mut s.engine {
                        let due = (clock.elapsed().as_secs_f64() * f64::from(e.rate())) as usize;
                        let due = due.min(e.rate() as usize / 4);
                        clock = Instant::now();
                        let (mut m, mut c) = ([[0.0; 2]; SCRATCH], [[0.0; 2]; SCRATCH]);
                        let mut left = due;
                        while left > 0 {
                            let n = left.min(SCRATCH);
                            e.render(&mut m[..n], &mut c[..n]);
                            left -= n;
                        }
                    }
                }
                if !real {
                    continue;
                }
                let now = shared.heartbeat.load(Relaxed);
                if now != beat.0 {
                    beat = (now, Instant::now());
                }
                let lost = s.open.as_ref().is_some_and(|o| o.lost.load(Relaxed));
                let stuck = s.open.is_some() && beat.1.elapsed() > Duration::from_millis(1500);
                let mut reopen = lost || stuck;
                if !reopen && checked.elapsed() > Duration::from_secs(3) {
                    checked = Instant::now();
                    let cards: Vec<Card> = list().into_iter().map(|c| c.1).collect();
                    reopen = match &s.open {
                        None => !cards.is_empty(),
                        Some(o) => {
                            let back = !o.chosen_present && cards.iter().any(|c| Some(&c.id) == s.cfg.master.as_ref());
                            let default = cards.iter().find(|c| c.is_default).map(|c| &c.id);
                            let moved = s.cfg.master.is_none() && default.is_some() && default != o.default_id.as_ref();
                            back || moved
                        }
                    };
                    if let Ok(mut st) = s.status.lock() {
                        st.cards = cards;
                    }
                }
                if reopen {
                    s.try_open();
                    beat = (shared.heartbeat.load(Relaxed), Instant::now());
                    clock = Instant::now();
                }
            }
        });
        Self { tx, status }
    }
}
