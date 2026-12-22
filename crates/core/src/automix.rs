//! Automix: plays the queue by itself, from deck to deck, and never lets the room go quiet.
//!
//! It only touches decks it loaded itself. A track the DJ loaded and is playing is left alone;
//! Automix joins in when that track ends.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bp_engine::{Cmd, Transition};

use crate::app::{App, Fade, Inner};
use crate::state::{MixStyle, QueueItem};
use crate::store::TrackInfo;

struct Next {
    deck: usize,
    item: u64,
    since: Instant,
}

struct Mix {
    from: usize,
    to: usize,
    since: Instant,
    started: bool,
}

#[derive(Default)]
pub(crate) struct Automix {
    pub on: bool,
    pub status: String,
    next: Option<Next>,
    mix: Option<Mix>,
    /// Finished transitions seen so far.
    seen: u32,
    /// Deck whose tempo drifts back to normal after a synced mix.
    pub glide: Option<usize>,
    glided: Option<Instant>,
    /// The DJ paused Automix's deck on purpose.
    held: Option<usize>,
    radio: bool,
    radio_deck: Option<usize>,
    /// Go to the next track now.
    skip: bool,
    /// Same, but because something is wrong: no long mix.
    rescue: bool,
    moving: Option<(usize, f64, Instant)>,
    heard: Option<Instant>,
    last: Option<usize>,
}

/// A track that stops moving, or a silent one, is replaced after this long.
const STUCK: Duration = Duration::from_secs(3);
const SILENT: Duration = Duration::from_secs(5);
const LOAD_LIMIT: Duration = Duration::from_secs(15);
/// The DJ's stopped deck is left alone until the current track is this close to its end.
const BORROW: f64 = 20.0;
const RADIO_LIMIT: Duration = Duration::from_secs(8);

/// Where a track starts: on the last beat before the first sound.
pub(crate) fn entry_point(t: &TrackInfo) -> f64 {
    if !t.analysed {
        return 0.0;
    }
    if t.bpm <= 0.0 {
        return t.start;
    }
    let beat = 60.0 / t.bpm;
    let at = t.first_beat + ((t.start + 0.03 - t.first_beat) / beat).floor() * beat;
    if at < 0.0 { at + beat } else { at }
}

impl Automix {
    pub fn is_next(&self, d: usize) -> bool {
        self.next.as_ref().is_some_and(|n| n.deck == d)
    }
    pub fn next_deck(&self) -> Option<usize> {
        self.next.as_ref().map(|n| n.deck)
    }
    /// The DJ loads something on this deck.
    pub fn deck_taken(&mut self, d: usize) {
        if self.is_next(d) {
            self.next = None;
        }
        self.mix = None;
        if self.held == Some(d) {
            self.held = None;
        }
        if self.last == Some(d) {
            self.last = None;
        }
        if self.glide == Some(d) {
            self.glide = None;
        }
    }
    pub fn paused_by_hand(&mut self, d: usize, auto: bool) {
        if self.on && auto && !self.is_next(d) {
            self.held = Some(d);
        }
    }
    pub fn resumed(&mut self) {
        self.held = None;
    }
    /// True if the failed load was Automix's own.
    pub fn load_failed(&mut self, d: usize) -> bool {
        let mine = self.is_next(d);
        if mine {
            self.next = None;
        }
        mine
    }
}

impl App {
    pub(crate) fn drop_first(&self, s: &mut Inner) {
        if !s.queue.is_empty() {
            s.queue.remove(0);
            self.queue_changed(s);
        }
    }

    pub(crate) fn automix_switch(&self, s: &mut Inner, on: bool) -> Result<(), String> {
        if on == s.automix.on {
            return Ok(());
        }
        if on && s.queue.is_empty() {
            return Err("The Automix queue is empty. Add tracks to it first.".into());
        }
        let seen = self.shared.transitions.load(Relaxed);
        if !on {
            if s.automix.mix.as_ref().is_some_and(|m| !m.started) {
                s.remote.send(Cmd::CancelTransition);
            }
            for d in &mut s.decks {
                d.auto = false;
            }
        }
        s.automix = Automix { on, seen, last: s.automix.last, ..Default::default() };
        s.automix.radio = on && s.radio.on;
        Ok(())
    }

    pub(crate) fn mix_now(&self, s: &mut Inner) -> Result<(), String> {
        if !s.automix.on {
            return Err("Automix is off".into());
        }
        if s.queue.is_empty() && s.automix.next.is_none() {
            return Err("There is no next track in the queue".into());
        }
        if !s.automix.mix.as_ref().is_some_and(|m| m.started) {
            s.automix.mix = None;
            s.remote.send(Cmd::CancelTransition);
            s.automix.skip = true;
        }
        s.automix.held = None;
        Ok(())
    }

    /// Radio starts: Automix fades its own music out and waits.
    pub(crate) fn hold_for_radio(&self, s: &mut Inner) {
        if !s.automix.on || s.automix.radio {
            return;
        }
        s.automix.radio = true;
        let running = s.automix.mix.take();
        s.remote.send(Cmd::CancelTransition);
        let keep = running.filter(|m| m.started).map(|m| m.to);
        for d in 0..2 {
            if s.decks[d].auto && self.playing(s, d) {
                s.fades.push(Fade { deck: d, from: 1.0, to: 0.0, since: s.now, secs: 1.5, then_pause: true });
                if keep.is_none_or(|k| k == d) {
                    s.automix.radio_deck = Some(d);
                }
            }
        }
    }

    /// Radio stopped: Automix goes on where it was.
    pub(crate) fn radio_over(&self, s: &mut Inner) {
        if !s.automix.radio {
            return;
        }
        s.automix.radio = false;
        s.automix.heard = None;
        s.fades.clear();
        for d in 0..2 {
            s.remote.send(Cmd::Volume(d, s.decks[d].volume));
        }
        if let Some(d) = s.automix.radio_deck.take() {
            if s.decks[d].auto && s.decks[d].audio.is_some() {
                self.aim_crossfader(s, d);
                s.remote.send(Cmd::Volume(d, 0.0));
                s.fades.push(Fade { deck: d, from: 0.0, to: 1.0, since: s.now, secs: 1.5, then_pause: false });
                s.remote.send(Cmd::Play(d));
            }
        }
    }

    fn aim_crossfader(&self, s: &mut Inner, d: usize) {
        s.crossfader = d as f32;
        s.remote.send(Cmd::Crossfader(s.crossfader));
    }

    fn say(&self, s: &mut Inner, text: &str) {
        if s.automix.status != text {
            s.automix.status = text.into();
            s.dirty = true;
        }
    }

    /// End of the music in a track, in seconds.
    fn end_of(&self, s: &Inner, d: usize) -> f64 {
        let k = &s.decks[d];
        let len = k.audio.as_ref().map_or(0.0, |a| a.seconds());
        match &k.track {
            Some(t) if t.analysed && t.end > t.start => t.end.min(len),
            Some(t) if len <= 0.0 => t.seconds,
            _ => len,
        }
    }

    /// The queue's first item leaves the queue: it is playing now.
    fn begin(&self, s: &mut Inner, d: usize) {
        if let Some(n) = s.automix.next.take() {
            if let Some(i) = s.queue.iter().position(|q| q.id == n.item) {
                let q = s.queue.remove(i);
                if s.saved.automix.repeat {
                    let id = self.id();
                    s.queue.push(QueueItem { id, path: q.path });
                }
                self.queue_changed(s);
            }
        }
        s.automix.last = Some(d);
        s.automix.moving = None;
        s.automix.heard = None;
        s.automix.skip = false;
        s.automix.rescue = false;
        s.dirty = true;
    }

    pub(crate) fn automix_tick(self: &Arc<Self>, s: &mut Inner) {
        self.glide(s);
        let seen = self.shared.transitions.load(Relaxed);
        if seen != s.automix.seen {
            s.automix.seen = seen;
            if let Some(m) = s.automix.mix.take() {
                if !m.started {
                    self.begin(s, m.to);
                }
                if self.playing(s, m.from) && s.decks[m.from].auto {
                    // The DJ holds the crossfader and kept this deck: it is the DJ's now.
                    s.decks[m.from].auto = false;
                }
                if s.decks[m.to].pitch != 0.0 {
                    s.automix.glide = Some(m.to);
                }
                s.dirty = true;
            }
        }
        if !s.automix.on {
            self.say(s, "");
            return;
        }
        if s.automix.radio {
            // A station that stays silent hands over to Automix instead of dead air.
            let dead = s.radio_lost.is_some_and(|t| s.now.saturating_duration_since(t) > RADIO_LIMIT);
            if dead {
                self.notice("warn", "The radio station went silent, so Automix took over.");
                self.radio_stop(s);
            } else {
                self.say(s, "Waiting while the radio plays");
            }
            return;
        }
        if let Some(d) = s.automix.held {
            if !self.playing(s, d) {
                self.say(s, &format!("Paused on deck {}. Press play to go on.", ["A", "B"][d]));
                self.preload(s, d);
                return;
            }
            s.automix.held = None;
        }

        // A mix that is waiting for its moment, or running.
        if let Some(m) = &mut s.automix.mix {
            let to = m.to;
            let age = s.now.saturating_duration_since(m.since);
            if !m.started && self.shared.transition.load(Relaxed) && self.shared.deck[to].playing.load(Relaxed) {
                m.started = true;
                self.begin(s, to);
                return;
            }
            if age < Duration::from_secs(45) {
                self.say(s, &format!("Mixing into deck {}", ["A", "B"][to]));
                return;
            }
            s.automix.mix = None;
            s.remote.send(Cmd::CancelTransition);
        }

        if let Some(d) = s.automix.next_deck().filter(|d| self.playing(s, *d)) {
            self.begin(s, d);
        }
        let on = [self.playing(s, 0), self.playing(s, 1)];
        match on {
            [false, false] => self.start_next(s),
            [true, true] => self.say(s, "Both decks are in use. Automix waits."),
            _ => {
                let cur = usize::from(on[1]);
                self.watch(s, cur);
                self.follow(s, cur);
            }
        }
    }

    /// Nothing plays: start the next track at once.
    fn start_next(self: &Arc<Self>, s: &mut Inner) {
        let ready = s.automix.next_deck().filter(|d| s.decks[*d].auto && self.current(s, *d));
        if let Some(d) = ready {
            self.aim_crossfader(s, d);
            s.remote.send(Cmd::Volume(d, s.decks[d].volume));
            s.remote.send(Cmd::Play(d));
            return;
        }
        if s.queue.is_empty() && s.automix.next.is_none() {
            s.automix.on = false;
            for d in &mut s.decks {
                d.auto = false;
            }
            s.dirty = true;
            self.say(s, "");
            self.notice("warn", "The Automix queue is finished.");
            return;
        }
        self.say(s, "Loading the next track");
        // Ping-pong: the other deck than last time.
        let avoid = s.automix.last.unwrap_or(1);
        self.preload(s, avoid);
    }

    /// Loads the first queued track on the deck opposite to `busy`.
    fn preload(self: &Arc<Self>, s: &mut Inner, busy: usize) {
        let first = s.queue.first().cloned();
        if let Some(n) = &s.automix.next {
            let (d, late) = (n.deck, s.now.saturating_duration_since(n.since) > LOAD_LIMIT);
            let same = first.as_ref().is_some_and(|q| q.id == n.item);
            let loading = s.decks[d].pending.is_some();
            if same && !(loading && late) {
                return;
            }
            if same {
                // The disk does not answer. Try the next one.
                s.automix.next = None;
                s.decks[d].pending = None;
                s.decks[d].loading = None;
                self.notice("warn", "Automix skipped a track that would not open.");
                self.drop_first(s);
                return;
            }
        }
        let Some(q) = first else {
            if let Some(n) = s.automix.next.take() {
                s.decks[n.deck].auto = false;
            }
            return;
        };
        let deck = 1 - busy;
        if s.decks[deck].pending.is_some() && !s.automix.is_next(deck) {
            return; // the DJ is loading something there
        }
        let bad = self.store(|db| db.track(&q.path)).ok().flatten().is_some_and(|t| !t.problem.is_empty());
        if bad && !std::path::Path::new(&q.path).exists() {
            self.notice("warn", format!("Automix skipped “{}”: the file is missing", crate::tags::from_file_name(std::path::Path::new(&q.path)).1));
            self.drop_first(s);
            return;
        }
        s.automix.next = Some(Next { deck, item: q.id, since: s.now });
        self.load(s, deck, q.path, true);
    }

    /// One deck plays: get the next track ready and mix into it in time.
    fn follow(self: &Arc<Self>, s: &mut Inner, cur: usize) {
        let to = 1 - cur;
        let speed = self.shared.deck[cur].speed.get().max(0.1);
        let pos = self.pos(cur);
        let end = self.end_of(s, cur);
        let left = (end - pos) / speed;
        let urgent = s.automix.skip || s.automix.rescue;
        let mine = s.automix.is_next(to);
        let dj_track = s.decks[to].audio.is_some() && !s.decks[to].auto && !mine;
        // A stopped deck the DJ prepared stays as it is until the last moment.
        if dj_track && s.automix.last != Some(to) && left > BORROW && !urgent {
            self.say(s, &format!("Deck {} is yours. Automix waits.", ["A", "B"][to]));
            return;
        }
        self.preload(s, cur);
        let Some(n) = &s.automix.next else {
            self.say(s, if s.queue.is_empty() { "Last track. The queue is empty." } else { "Playing" });
            return;
        };
        if n.deck != to || !s.decks[to].auto || !self.current(s, to) || s.decks[to].pending.is_some() {
            self.say(s, "Playing");
            return;
        }
        if s.decks[cur].loop_on && !urgent {
            self.say(s, "A loop is on. Automix waits.");
            return;
        }
        self.say(s, "Playing");

        let set = s.saved.automix.clone();
        let mut secs = if set.style == MixStyle::Cut { 0.05 } else { f64::from(set.fade) };
        let next_len = self.end_of(s, to) - self.pos(to);
        secs = secs.min(((end - pos).max(0.0) / speed).max(0.05)).min((next_len / 3.0).max(0.05));
        if !urgent {
            let whole = s.decks[cur].track.as_ref().map_or(end, |t| end - t.start);
            secs = secs.min((whole / 3.0).max(0.05));
        }
        let mut style = set.style;
        let at = if s.automix.rescue {
            style = MixStyle::Cut;
            secs = 0.05;
            None
        } else if s.automix.skip {
            secs = secs.min(4.0);
            None
        } else {
            if left > secs + 1.5 {
                return;
            }
            let mut at = end - secs * speed;
            // Start on a beat of the outgoing track.
            if let Some(t) = s.decks[cur].track.as_ref().filter(|t| t.bpm > 0.0) {
                let beat = 60.0 / t.bpm;
                at = t.first_beat + ((at - t.first_beat) / beat).floor() * beat;
            }
            (at > pos).then_some(at)
        };
        let (cb, nb) = (
            s.decks[cur].track.as_ref().map_or(0.0, |t| t.bpm) * (1.0 + s.decks[cur].pitch),
            s.decks[to].track.as_ref().map_or(0.0, |t| t.bpm),
        );
        if set.sync && !s.automix.rescue && matches!(style, MixStyle::Smooth | MixStyle::BassSwap) {
            if let Some(p) = Self::matching_pitch(nb, cb).filter(|p| p.abs() <= 0.08) {
                s.decks[to].key_lock = true;
                s.remote.send(Cmd::KeyLock(to, true));
                self.set_pitch(s, to, p);
                s.decks[to].synced = true;
            }
        }
        s.remote.send(Cmd::Transition(Transition {
            from: cur,
            to,
            style: style.into(),
            secs: secs as f32,
            at,
            beat: if cb > 0.0 { (60.0 / cb) as f32 } else { 0.5 },
        }));
        s.automix.mix = Some(Mix { from: cur, to, since: s.now, started: false });
        s.dirty = true;
    }

    /// The dead-air watchdog.
    fn watch(&self, s: &mut Inner, cur: usize) {
        if !s.decks[cur].auto {
            s.automix.moving = None;
            s.automix.heard = None;
            return;
        }
        let pos = self.pos(cur);
        match s.automix.moving {
            Some((d, p, t)) if d == cur && p == pos => {
                if s.now.saturating_duration_since(t) > STUCK && !s.automix.rescue {
                    s.automix.rescue = true;
                    self.notice("warn", "The track got stuck. Automix goes on with the next one.");
                }
            }
            _ => s.automix.moving = Some((cur, pos, s.now)),
        }
        // Before the fader, so turning the volume down is not mistaken for a silent track.
        if self.shared.deck[cur].level.get() > 0.001 {
            s.automix.heard = Some(s.now);
        } else {
            let since = *s.automix.heard.get_or_insert(s.now);
            if s.now.saturating_duration_since(since) > SILENT && !s.automix.rescue {
                s.automix.rescue = true;
                self.notice("warn", "The track went silent. Automix goes on with the next one.");
            }
        }
    }

    /// After a tempo-matched mix the new track slowly returns to its own tempo.
    fn glide(&self, s: &mut Inner) {
        let Some(d) = s.automix.glide else {
            s.automix.glided = None;
            return;
        };
        let last = s.automix.glided.replace(s.now).unwrap_or(s.now);
        let by = s.now.saturating_duration_since(last).as_secs_f64().min(0.5) * 0.003;
        let p = s.decks[d].pitch;
        let q = if p > 0.0 { (p - by).max(0.0) } else { (p + by).min(0.0) };
        self.set_pitch(s, d, q);
        s.dirty = true;
        if q == 0.0 {
            s.automix.glide = None;
            s.decks[d].synced = false;
        }
    }
}
