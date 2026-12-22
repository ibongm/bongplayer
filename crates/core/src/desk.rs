//! What the DDJ-400's controls do in BongPlayer.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::app::{App, Inner};
use crate::commands::Command;
use crate::midi::{Desk, Input, Knob, Lights, Pad, Pickup, Reader};
use bp_engine::Cmd;

#[derive(Default)]
pub(crate) struct DeskState {
    reader: Reader,
    pickup: Pickup,
    shift: [bool; 2],
}

/// One turn of the platter is 1.8 seconds of music (33⅓ rpm) in 720 steps.
const TICK: f64 = 1.8 / 720.0;
const LOOPS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

impl App {
    pub fn midi_message(self: &Arc<Self>, m: &[u8]) {
        let Some(i) = self.lock().desk.reader.read(m) else { return };
        if let Err(e) = self.input(i) {
            self.notice("warn", e);
        }
    }

    /// True if the hardware position may be used for a control that shows `screen` (0…1).
    fn takes(&self, key: (usize, u8), x: f32, screen: impl Fn(&Inner) -> f32) -> bool {
        let mut s = self.lock();
        let v = screen(&s);
        s.desk.pickup.take(key, x, v)
    }

    fn input(self: &Arc<Self>, i: Input) -> Result<(), String> {
        let go = |c: Command| self.command(c).map(|_| ());
        match i {
            Input::Play(deck) => go(Command::Toggle { deck }),
            Input::Cue(deck, true) => go(Command::CueDown { deck }),
            Input::Cue(deck, false) => go(Command::CueUp { deck }),
            Input::Sync(deck) => go(Command::Sync { deck }),
            Input::Shift(d, on) => {
                self.lock().desk.shift[d] = on;
                Ok(())
            }
            Input::Touch(deck, on) => {
                go(Command::Touch { deck, on })
            }
            Input::Scratch(deck, t) => go(Command::Turn { deck, secs: f64::from(t) * TICK }),
            Input::Bend(deck, t) => {
                let mut s = self.lock();
                if self.playing(&s, deck) {
                    s.remote.send(Cmd::Bend(deck, (f64::from(t) * 0.006).clamp(-0.15, 0.15)));
                    s.bend_until[deck] = Some(s.now + Duration::from_millis(110));
                } else {
                    s.remote.send(Cmd::Nudge(deck, f64::from(t) * 0.004));
                }
                Ok(())
            }
            Input::Search(deck, t) => {
                self.lock().remote.send(Cmd::Nudge(deck, f64::from(t) * 0.15));
                Ok(())
            }
            Input::Headphones(deck) => {
                let on = !self.lock().decks[deck].pfl;
                go(Command::Pfl { deck, on })
            }
            Input::LoopIn(deck) => {
                // With a loop running, IN and OUT halve and double it.
                if self.lock().decks[deck].loop_on { go(Command::LoopScale { deck, by: 0.5 }) } else { go(Command::LoopIn { deck }) }
            }
            Input::LoopOut(deck) => {
                if self.lock().decks[deck].loop_on { go(Command::LoopScale { deck, by: 2.0 }) } else { go(Command::LoopOut { deck }) }
            }
            Input::LoopExit(deck) => {
                let has = self.lock().decks[deck].looping.is_some();
                go(if has { Command::LoopExit { deck } } else { Command::LoopBeats { deck, beats: 4.0 } })
            }
            Input::Pad { down: false, .. } => Ok(()),
            Input::Pad { deck, mode: Pad::HotCue, index, shift, .. } => {
                go(if shift { Command::ClearCue { deck, slot: index } } else { Command::HotCue { deck, slot: index } })
            }
            Input::Pad { deck, mode: Pad::BeatLoop, index, .. } => go(Command::LoopBeats { deck, beats: LOOPS[index] }),
            Input::Pad { mode: Pad::Sampler, index, shift, .. } => {
                go(if shift { Command::SampleStop { slot: index } } else { Command::SamplePlay { slot: index } })
            }
            Input::Load(deck) => {
                let force = self.lock().desk.shift.contains(&true);
                self.emit("ui", &json!({ "type": "loadSelected", "deck": deck, "force": force }));
                Ok(())
            }
            Input::Browse(steps) => {
                self.emit("ui", &json!({ "type": "browse", "steps": steps }));
                Ok(())
            }
            Input::Crossfader(x) => {
                if self.takes((2, 0), x, |s| s.crossfader) { go(Command::Crossfader { value: x }) } else { Ok(()) }
            }
            Input::Knob(deck, k, x) => {
                let key = (deck, k as u8);
                let mid = |v: f32| (v + 1.0) / 2.0;
                // A small dead zone, so the notch in the middle is exactly neutral.
                let two = |x: f32| {
                    let v = x * 2.0 - 1.0;
                    if v.abs() < 0.015 { 0.0 } else { v }
                };
                let band = match k {
                    Knob::Low => Some(0),
                    Knob::Mid => Some(1),
                    Knob::High => Some(2),
                    _ => None,
                };
                if let Some(band) = band {
                    return if self.takes(key, x, |s| mid(s.decks[deck].eq[band])) {
                        go(Command::Eq { deck, band, value: two(x) })
                    } else {
                        Ok(())
                    };
                }
                match k {
                    Knob::Volume if self.takes(key, x, |s| s.decks[deck].volume) => go(Command::Volume { deck, value: x }),
                    Knob::Filter if self.takes(key, x, |s| mid(s.decks[deck].filter)) => go(Command::Filter { deck, value: two(x) }),
                    Knob::Trim if self.takes(key, x, |s| mid(s.decks[deck].trim / 12.0)) => go(Command::Trim { deck, value: two(x) * 12.0 }),
                    // The tempo slider sends low numbers at its fast end.
                    Knob::Tempo if self.takes(key, x, |s| mid(-(s.decks[deck].pitch / s.decks[deck].range) as f32)) => {
                        let value = -f64::from(two(x)) * self.lock().decks[deck].range;
                        go(Command::Pitch { deck, value })
                    }
                    _ => Ok(()),
                }
            }
        }
    }

    pub fn desk_lights(&self) -> Lights {
        let s = self.lock();
        let each = |f: &dyn Fn(usize) -> bool| [f(0), f(1)];
        let mask = self.shared.samples.load(Relaxed);
        Lights {
            playing: each(&|d| self.playing(&s, d)),
            loaded: each(&|d| s.decks[d].track.is_some()),
            headphones: each(&|d| s.decks[d].pfl),
            looping: each(&|d| s.decks[d].loop_on),
            synced: each(&|d| s.decks[d].synced),
            cues: [0, 1].map(|d| s.decks[d].cues.map(|c| c.is_some())),
            samples: std::array::from_fn(|i| s.saved.sampler[i].path.is_some() && mask & (1 << i) == 0),
            level: [0, 1].map(|d| {
                let db = 20.0 * self.shared.deck[d].level.get().max(1e-6).log10();
                (((db + 48.0) / 48.0).clamp(0.0, 1.0) * 127.0) as u8
            }),
        }
    }
}

impl Desk for App {
    fn midi_in(self: &Arc<Self>, m: &[u8]) {
        self.midi_message(m);
    }
    fn midi_status(&self, name: Option<String>) {
        let mut s = self.lock();
        s.controller = name;
        s.desk = DeskState::default();
        s.dirty = true;
    }
    fn lights(&self) -> Option<Lights> {
        Some(self.desk_lights())
    }
    fn wanted(&self) -> bool {
        self.lock().saved.controller
    }
    fn finished(&self) -> bool {
        self.quit.load(Relaxed)
    }
}
