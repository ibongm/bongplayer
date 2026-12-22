//! Pioneer DDJ-400: what each control sends, and which lights it understands.
//! The numbers are from Pioneer's published MIDI message list for the DDJ-400.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Knob {
    Tempo,
    Trim,
    High,
    Mid,
    Low,
    Volume,
    Filter,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pad {
    HotCue,
    BeatLoop,
    Sampler,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Play(usize),
    Cue(usize, bool),
    Sync(usize),
    Shift(usize, bool),
    Touch(usize, bool),
    /// Platter surface, in ticks (720 per turn).
    Scratch(usize, i32),
    /// Outer ring: speeds up or slows down for a moment.
    Bend(usize, i32),
    /// Shift + platter: fast search.
    Search(usize, i32),
    Headphones(usize),
    LoopIn(usize),
    LoopOut(usize),
    LoopExit(usize),
    Pad { deck: usize, mode: Pad, index: usize, shift: bool, down: bool },
    /// Position 0…1.
    Knob(usize, Knob, f32),
    Crossfader(f32),
    Load(usize),
    Browse(i32),
}

/// Knobs and faders send two messages (coarse, then fine); this joins them.
#[derive(Default)]
pub struct Reader {
    coarse: HashMap<(u8, u8), u8>,
}

impl Reader {
    pub fn read(&mut self, m: &[u8]) -> Option<Input> {
        let &[status, n, v] = m.get(..3)? else { return None };
        let ch = status & 0x0F;
        let deck = usize::from(ch.min(1));
        match status & 0xF0 {
            0x90 | 0x80 => {
                let down = status & 0xF0 == 0x90 && v > 0;
                match (ch, n) {
                    (0 | 1, 0x0B) => down.then_some(Input::Play(deck)),
                    (0 | 1, 0x0C) => Some(Input::Cue(deck, down)),
                    (0 | 1, 0x58) => down.then_some(Input::Sync(deck)),
                    (0 | 1, 0x3F) => Some(Input::Shift(deck, down)),
                    (0 | 1, 0x36) => Some(Input::Touch(deck, down)),
                    (0 | 1, 0x54) => down.then_some(Input::Headphones(deck)),
                    (0 | 1, 0x10) => down.then_some(Input::LoopIn(deck)),
                    (0 | 1, 0x11) => down.then_some(Input::LoopOut(deck)),
                    (0 | 1, 0x4D) => down.then_some(Input::LoopExit(deck)),
                    (6, 0x46) => down.then_some(Input::Load(0)),
                    (6, 0x47) => down.then_some(Input::Load(1)),
                    // Pads: channels 8/9 left, 10/11 right; the second of each is with SHIFT.
                    (7..=10, _) => {
                        let (mode, base) = match n {
                            0x00..=0x07 => (Pad::HotCue, 0),
                            0x30..=0x37 => (Pad::Sampler, 0x30),
                            0x60..=0x67 => (Pad::BeatLoop, 0x60),
                            _ => return None,
                        };
                        Some(Input::Pad { deck: usize::from(ch >= 9), mode, index: usize::from(n - base), shift: ch == 8 || ch == 10, down })
                    }
                    _ => None,
                }
            }
            0xB0 => {
                let ticks = i32::from(v) - 64;
                match (ch, n) {
                    (0 | 1, 0x22) => return Some(Input::Scratch(deck, ticks)),
                    (0 | 1, 0x21 | 0x23) => return Some(Input::Bend(deck, ticks)),
                    (0 | 1, 0x29) => return Some(Input::Search(deck, ticks)),
                    (6, 0x40) => return Some(Input::Browse(if v > 64 { i32::from(v) - 128 } else { i32::from(v) })),
                    _ => {}
                }
                if n < 0x20 {
                    self.coarse.insert((ch, n), v);
                    return None;
                }
                let base = n - 0x20;
                let hi = self.coarse.get(&(ch, base)).copied()?;
                let x = f32::from(u16::from(hi) << 7 | u16::from(v)) / 16_383.0;
                let k = |k| Some(Input::Knob(deck, k, x));
                match (ch, base) {
                    (0 | 1, 0x00) => k(Knob::Tempo),
                    (0 | 1, 0x04) => k(Knob::Trim),
                    (0 | 1, 0x07) => k(Knob::High),
                    (0 | 1, 0x0B) => k(Knob::Mid),
                    (0 | 1, 0x0F) => k(Knob::Low),
                    (0 | 1, 0x13) => k(Knob::Volume),
                    (6, 0x17) => Some(Input::Knob(0, Knob::Filter, x)),
                    (6, 0x18) => Some(Input::Knob(1, Knob::Filter, x)),
                    (6, 0x1F) => Some(Input::Crossfader(x)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lights {
    pub playing: [bool; 2],
    pub loaded: [bool; 2],
    pub headphones: [bool; 2],
    pub looping: [bool; 2],
    pub synced: [bool; 2],
    pub cues: [[bool; 8]; 2],
    pub samples: [bool; 8],
    /// 0…127
    pub level: [u8; 2],
}

pub fn light_messages(l: &Lights) -> Vec<[u8; 3]> {
    let on = |b: bool| if b { 0x7F } else { 0 };
    let mut out = Vec::with_capacity(60);
    for d in 0..2 {
        let ch = d as u8;
        let b = 0x90 | ch;
        out.extend([
            [b, 0x0B, on(l.playing[d])],
            [b, 0x0C, on(l.loaded[d] && !l.playing[d])],
            [b, 0x54, on(l.headphones[d])],
            [b, 0x58, on(l.synced[d])],
            [b, 0x10, on(l.looping[d])],
            [b, 0x11, on(l.looping[d])],
            [b, 0x4D, on(l.looping[d])],
            [0xB0 | ch, 0x02, l.level[d]],
        ]);
        for i in 0..8u8 {
            let pad = if d == 0 { 0x97 } else { 0x99 };
            out.push([pad, i, on(l.cues[d][usize::from(i)])]);
            out.push([pad, 0x30 + i, on(l.samples[usize::from(i)])]);
        }
    }
    out
}

/// Remembers what each light shows and passes on only changes.
#[derive(Default)]
pub struct LightCache(HashMap<(u8, u8), u8>);
impl LightCache {
    pub fn changes(&mut self, all: Vec<[u8; 3]>) -> Vec<[u8; 3]> {
        all.into_iter().filter(|m| self.0.insert((m[0], m[1]), m[2]) != Some(m[2])).collect()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// After the mouse or Automix moved a control, the real knob is somewhere else. It takes over
/// only once it passes the value on screen, so nothing jumps.
#[derive(Default)]
pub struct Pickup(HashMap<(usize, u8), (f32, bool)>);
impl Pickup {
    /// `key` identifies the control; `screen` is its value now. True = use the knob's value.
    pub fn take(&mut self, key: (usize, u8), knob: f32, screen: f32) -> bool {
        const NEAR: f32 = 0.03;
        let last = self.0.get(&key).copied();
        let holding = match last {
            // It was in charge and the screen still shows what it said.
            Some((prev, true)) if (prev - screen).abs() < NEAR => true,
            Some((prev, _)) => (knob - screen).abs() < NEAR || (prev - screen) * (knob - screen) <= 0.0,
            None => (knob - screen).abs() < NEAR,
        };
        self.0.insert(key, (knob, holding));
        holding
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub trait Desk: Send + Sync + 'static {
    fn midi_in(self: &Arc<Self>, m: &[u8]);
    fn midi_status(&self, name: Option<String>);
    fn lights(&self) -> Option<Lights>;
    fn wanted(&self) -> bool;
    fn finished(&self) -> bool;
}

pub const NAME: &str = "DDJ-400";

/// Watches for the controller and keeps its lights up to date.
pub fn start(desk: Arc<impl Desk>) {
    let _ = std::thread::Builder::new().name("ddj-400".into()).spawn(move || {
        let mut conn: Option<(midir::MidiInputConnection<()>, Option<midir::MidiOutputConnection>)> = None;
        let mut cache = LightCache::default();
        let mut turn = 0u32;
        while !desk.finished() {
            std::thread::sleep(Duration::from_millis(40));
            turn = turn.wrapping_add(1);
            if turn % 50 == 1 {
                let present = desk.wanted() && find_in().is_some();
                if conn.is_some() && !present {
                    conn = None;
                    desk.midi_status(None);
                } else if conn.is_none() && present {
                    let d = Arc::clone(&desk);
                    if let Some((input, port, name)) = find_in() {
                        let opened = input.connect(&port, "bongplayer", move |_, m, ()| d.midi_in(m), ());
                        if let Ok(i) = opened {
                            conn = Some((i, find_out()));
                            cache.clear();
                            desk.midi_status(Some(name));
                        }
                    }
                }
            }
            if let (Some((_, Some(out))), Some(l)) = (&mut conn, desk.lights()) {
                for m in cache.changes(light_messages(&l)) {
                    if out.send(&m).is_err() {
                        cache.clear();
                        break;
                    }
                }
            }
        }
    });
}

fn find_in() -> Option<(midir::MidiInput, midir::MidiInputPort, String)> {
    let i = midir::MidiInput::new("BongPlayer").ok()?;
    let p = i.ports().into_iter().find(|p| i.port_name(p).is_ok_and(|n| n.contains(NAME)))?;
    let n = i.port_name(&p).ok()?;
    Some((i, p, n))
}
fn find_out() -> Option<midir::MidiOutputConnection> {
    let o = midir::MidiOutput::new("BongPlayer").ok()?;
    let p = o.ports().into_iter().find(|p| o.port_name(p).is_ok_and(|n| n.contains(NAME)))?;
    o.connect(&p, "bongplayer").ok()
}
