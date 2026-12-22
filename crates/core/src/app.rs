//! The program's brain: takes commands from the screen, keyboard and controller, talks to the
//! sound engine, and tells the screen what changed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use bp_engine::output::Output;
use bp_engine::{decode, Cmd, Engine, Remote, Shared, Track};
use serde_json::{json, Value};

use crate::automix::Automix;
use crate::commands::Command;
use crate::library::{self, Jobs};
use crate::lyrics::{self, Lyrics};
use crate::midi;
use crate::radio;
use crate::state::*;
use crate::store::{mtime, Store, TrackInfo, MISSING};
use crate::tags;

/// Receives events for the screen: a name and JSON.
pub type Sink = Arc<dyn Fn(&str, String) + Send + Sync>;

pub struct Options {
    /// Folder for the library file; `None` keeps everything in memory.
    pub data: Option<PathBuf>,
    /// Use sound cards and the MIDI controller.
    pub hardware: bool,
    /// Address of the lyrics service (tests use a local one).
    pub lyrics_server: String,
}

pub(crate) enum Msg {
    Loaded { deck: usize, id: u64, path: String, result: Result<Box<Opened>, String> },
    Analysed(String),
    Lyrics { path: String, found: Option<Lyrics> },
    Sample { slot: usize, path: String, result: Result<Arc<Track>, String> },
    Radio(u64, radio::Event),
    Scanning(Option<(usize, usize)>),
    LibraryChanged,
    Notice(&'static str, String),
}

pub(crate) struct Opened {
    pub info: TrackInfo,
    pub audio: Arc<Track>,
    pub cues: [Option<f64>; 8],
}

/// A volume move the program makes by itself (radio takes over, Automix returns).
pub(crate) struct Fade {
    pub deck: usize,
    pub from: f32,
    pub to: f32,
    pub since: Instant,
    pub secs: f32,
    pub then_pause: bool,
}

pub(crate) struct Inner {
    pub remote: Remote,
    pub decks: [Deck; 2],
    pub saved: Saved,
    pub crossfader: f32,
    pub duck: bool,
    pub queue: Vec<QueueItem>,
    pub automix: Automix,
    pub radio: RadioState,
    player: Option<radio::Player>,
    radio_gen: u64,
    pub radio_lost: Option<Instant>,
    /// Song titles that were read ahead of the sound.
    titles: Vec<(Instant, String)>,
    pub fades: Vec<Fade>,
    pub bend_until: [Option<Instant>; 2],
    pub scanning: Option<(usize, usize)>,
    pub controller: Option<String>,
    pub desk: crate::desk::DeskState,
    pub dirty: bool,
    pub queue_dirty: bool,
    save_due: Option<Instant>,
    patch: BTreeSet<String>,
    reload: bool,
    last_out: String,
    pub now: Instant,
}

pub struct App {
    inner: Mutex<Inner>,
    store: Mutex<Store>,
    msgs: Mutex<mpsc::Receiver<Msg>>,
    tx: mpsc::Sender<Msg>,
    sink: Sink,
    pub shared: Arc<Shared>,
    pub jobs: Jobs,
    pub(crate) output: OnceLock<Output>,
    pub quit: AtomicBool,
    ids: AtomicU64,
    ticks: AtomicU32,
    opts: Options,
}

type R = Result<Value, String>;
const OK: R = Ok(Value::Null);

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn tracks(n: usize) -> String {
    format!("{n} {}", if n == 1 { "track" } else { "tracks" })
}

pub(crate) fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

impl App {
    /// Builds the program. The caller gets the engine back when no sound card is used, to
    /// render it by hand (tests).
    pub fn new(opts: Options, sink: Sink) -> Result<(Arc<Self>, Option<Engine>), String> {
        let store = match &opts.data {
            Some(d) => {
                std::fs::create_dir_all(d).map_err(|e| format!("Can't create {}: {e}", d.display()))?;
                open_store(d)?
            }
            None => Store::memory()?,
        };
        let mut saved: Saved = store.setting("app").unwrap_or_default();
        saved.sampler.resize_with(8, Slot::default);
        let (engine, remote) = bp_engine::new_engine(48_000);
        let shared = Arc::clone(&remote.shared);
        let (tx, rx) = mpsc::channel();
        let ids = AtomicU64::new(1);
        let queue = std::mem::take(&mut saved.queue)
            .into_iter()
            .map(|path| QueueItem { id: ids.fetch_add(1, Relaxed), path })
            .collect();
        let decks = [0, 1].map(|d| Deck { range: saved.range[d], key_lock: saved.key_lock[d], ..Deck::default() });
        let inner = Inner {
            remote,
            decks,
            crossfader: 0.5,
            duck: false,
            queue,
            automix: Automix::default(),
            radio: RadioState::default(),
            player: None,
            radio_gen: 0,
            radio_lost: None,
            titles: Vec::new(),
            fades: Vec::new(),
            bend_until: [None; 2],
            scanning: None,
            controller: None,
            desk: Default::default(),
            dirty: true,
            queue_dirty: true,
            save_due: None,
            patch: BTreeSet::new(),
            reload: false,
            last_out: String::new(),
            now: Instant::now(),
            saved,
        };
        let app = Arc::new(Self {
            inner: Mutex::new(inner),
            store: Mutex::new(store),
            msgs: Mutex::new(rx),
            tx,
            sink,
            shared,
            jobs: Jobs::default(),
            output: OnceLock::new(),
            quit: AtomicBool::new(false),
            ids,
            ticks: AtomicU32::new(0),
            opts,
        });
        {
            let mut s = app.lock();
            app.push_settings(&mut s);
            for i in 0..8 {
                if let Some(p) = s.saved.sampler[i].path.clone() {
                    app.open_sample(i, p);
                }
            }
        }
        library::start_workers(&app);
        Ok((app, Some(engine)))
    }

    /// Starts the clock, sound output and controller. Without this, call [`App::tick`] yourself.
    pub fn run(self: &Arc<Self>, engine: Engine) {
        let cfg = (&self.lock().saved.output).into();
        let _ = self.output.set(Output::start(engine, cfg, self.opts.hardware));
        let app = Arc::clone(self);
        let _ = std::thread::Builder::new().name("control".into()).spawn(move || {
            while !app.quit.load(Relaxed) {
                app.tick(Instant::now());
                std::thread::sleep(Duration::from_millis(12));
            }
        });
        if self.opts.hardware {
            midi::start(Arc::clone(self));
        }
        let app = Arc::clone(self);
        let _ = std::thread::Builder::new().name("rescan".into()).spawn(move || library::rescan(&app));
    }

    /// Saves everything; call when the window closes.
    pub fn close(&self) {
        self.quit.store(true, Relaxed);
        let saved = self.snapshot(&self.lock());
        let _ = self.store(|s| s.set_setting("app", &saved));
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub(crate) fn store<T>(&self, f: impl FnOnce(&mut Store) -> T) -> T {
        f(&mut self.store.lock().unwrap_or_else(|p| p.into_inner()))
    }
    pub(crate) fn post(&self, m: Msg) {
        let _ = self.tx.send(m);
    }
    pub(crate) fn id(&self) -> u64 {
        self.ids.fetch_add(1, Relaxed)
    }
    pub(crate) fn mark_problem(&self, path: &str, why: &str) {
        let _ = self.store(|s| s.set_problem(path, why));
    }
    pub(crate) fn emit(&self, name: &str, v: &Value) {
        (self.sink)(name, v.to_string());
    }
    pub fn notice(&self, kind: &'static str, text: impl Into<String>) {
        self.post(Msg::Notice(kind, text.into()));
    }
    /// True while a file is being opened for a deck.
    pub fn is_loading(&self) -> bool {
        self.lock().decks.iter().any(|d| d.pending.is_some())
    }
    pub fn wave(&self, path: &str) -> Vec<u8> {
        self.store(|s| s.wave(path)).ok().flatten().unwrap_or_default()
    }

    fn snapshot(&self, s: &Inner) -> Saved {
        let mut v = s.saved.clone();
        v.queue = s.queue.iter().map(|q| q.path.clone()).collect();
        v
    }

    fn push_settings(&self, s: &mut Inner) {
        let v = s.saved.clone();
        for c in [
            Cmd::Master(v.master),
            Cmd::CueMix(v.cue_mix),
            Cmd::CueLevel(v.cue_level),
            Cmd::SamplerVolume(v.sampler_volume),
            Cmd::RadioVolume(v.radio_volume),
            Cmd::Crossfader(s.crossfader),
            Cmd::KeyLock(0, v.key_lock[0]),
            Cmd::KeyLock(1, v.key_lock[1]),
        ] {
            s.remote.send(c);
        }
    }

    // ---- questions about a deck -------------------------------------------------------------

    /// True when the engine already plays what the screen says is loaded.
    pub(crate) fn current(&self, s: &Inner, d: usize) -> bool {
        s.decks[d].audio.is_some() && self.shared.deck[d].load_id.load(std::sync::atomic::Ordering::Acquire) == s.decks[d].load_id
    }
    pub(crate) fn playing(&self, s: &Inner, d: usize) -> bool {
        self.current(s, d) && self.shared.deck[d].playing.load(Relaxed)
    }
    pub(crate) fn pos(&self, d: usize) -> f64 {
        self.shared.deck[d].pos.get()
    }

    // ---- commands ---------------------------------------------------------------------------

    /// Handles JSON from the interface.
    pub fn call(self: &Arc<Self>, json: Value) -> R {
        let c: Command = serde_json::from_value(json).map_err(|e| format!("Unknown command ({e})"))?;
        self.command(c)
    }

    pub fn command(self: &Arc<Self>, c: Command) -> R {
        if c.deck().is_some_and(|d| d > 1) || c.slot().is_some_and(|i| i > 7) {
            return Err("There is no such deck or slot".into());
        }
        match c {
            // These read files or the database and must not hold up the sound controls.
            Command::Library => {
                let (t, f, c) = self.store(|s| Ok::<_, String>((s.tracks()?, s.folders()?, s.crates()?)))?;
                return Ok(json!({ "tracks": t, "folders": f, "crates": c }));
            }
            Command::Crate { id } => return self.open_crate(id),
            Command::AddFolder { path } => {
                if !Path::new(&path).is_dir() {
                    return Err("This folder can't be opened".into());
                }
                self.store(|s| s.add_folder(&path))?;
                self.post(Msg::LibraryChanged);
                self.background(library::rescan);
                return OK;
            }
            Command::RemoveFolder { path } => {
                self.store(|s| s.remove_folder(&path))?;
                self.post(Msg::LibraryChanged);
                return OK;
            }
            Command::Rescan => {
                self.background(library::rescan);
                return OK;
            }
            Command::AddFiles { paths } => {
                let files = library::collect(&paths);
                library::add_files(self, &files, false);
                let v: Vec<_> = files.iter().map(|f| library::text(f)).collect();
                return Ok(json!(v));
            }
            Command::CrateCreate { name } => {
                let id = self.store(|s| s.create_crate(&name))?;
                self.post(Msg::LibraryChanged);
                return Ok(json!(id));
            }
            Command::CrateRename { id, name } => {
                self.store(|s| s.rename_crate(id, &name))?;
                self.post(Msg::LibraryChanged);
                return OK;
            }
            Command::CrateDelete { id, force } => {
                if self.lock().saved.shift_lock && !force {
                    return Err("Shift Lock is on. Hold Shift to delete a crate.".into());
                }
                self.store(|s| s.delete_crate(id))?;
                self.post(Msg::LibraryChanged);
                return OK;
            }
            Command::CrateAdd { id, paths } => {
                let files = library::collect(&paths);
                library::add_files(self, &files, false);
                let mut all: Vec<String> = files.iter().map(|f| library::text(f)).collect();
                // Missing tracks can be moved between crates too.
                all.extend(paths.into_iter().filter(|p| !Path::new(p).exists()));
                let n = self.store(|s| s.crate_add(id, &all))?;
                self.post(Msg::LibraryChanged);
                return Ok(json!(n));
            }
            Command::CrateRemove { id, paths } => {
                self.store(|s| s.crate_remove(id, &paths))?;
                self.post(Msg::LibraryChanged);
                return OK;
            }
            Command::ImportPlaylist { path } => {
                let app = Arc::clone(self);
                let _ = std::thread::Builder::new().name("import".into()).spawn(move || {
                    match library::import_playlist(&app, Path::new(&path)) {
                        Ok((id, found, 0)) => app.imported(id, "good", format!("Playlist imported: {}", tracks(found))),
                        Ok((id, found, lost)) => app.imported(id, "warn", format!("Playlist imported: {}, {lost} not found (shown in red)", tracks(found))),
                        Err(e) => app.notice("bad", e),
                    }
                });
                return OK;
            }
            Command::QueueAdd { paths, at } => {
                let known: std::collections::HashSet<String> = paths.iter().filter(|p| self.store(|s| s.track(p)).ok().flatten().is_some()).cloned().collect();
                let new: Vec<String> = paths.iter().filter(|p| !known.contains(*p)).cloned().collect();
                let files = library::collect(&new);
                library::add_files(self, &files, false);
                let mut all: Vec<String> = Vec::new();
                for p in &paths {
                    if known.contains(p) {
                        all.push(p.clone());
                    } else {
                        all.extend(library::collect(std::slice::from_ref(p)).iter().map(|f| library::text(f)));
                    }
                }
                let mut s = self.lock();
                let at = at.unwrap_or(usize::MAX).min(s.queue.len());
                let items: Vec<_> = all.into_iter().map(|path| QueueItem { id: self.id(), path }).collect();
                let n = items.len();
                s.queue.splice(at..at, items);
                self.queue_changed(&mut s);
                return Ok(json!(n));
            }
            _ => {}
        }
        let mut guard = self.lock();
        let s = &mut *guard;
        s.dirty = true;
        self.live_command(s, c)
    }

    fn background(self: &Arc<Self>, f: fn(&App)) {
        let app = Arc::clone(self);
        let _ = std::thread::Builder::new().name("library".into()).spawn(move || f(&app));
    }

    fn imported(&self, id: i64, kind: &'static str, text: String) {
        self.post(Msg::LibraryChanged);
        self.emit("ui", &json!({ "type": "openCrate", "id": id }));
        self.notice(kind, text);
    }

    fn open_crate(&self, id: i64) -> R {
        let paths = self.store(|s| s.crate_paths(id))?;
        // Files that were missing and are back again become normal tracks.
        let back: Vec<PathBuf> = paths
            .iter()
            .filter(|p| self.store(|s| s.track(p)).ok().flatten().is_some_and(|t| t.problem == MISSING))
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();
        if !back.is_empty() {
            library::add_files(self, &back, false);
        }
        Ok(json!(paths))
    }

    pub(crate) fn queue_changed(&self, s: &mut Inner) {
        s.queue_dirty = true;
        self.save(s);
    }
    pub(crate) fn save(&self, s: &mut Inner) {
        s.dirty = true;
        s.save_due.get_or_insert(s.now + Duration::from_secs(1));
    }

    fn live_command(self: &Arc<Self>, s: &mut Inner, c: Command) -> R {
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        match c {
            Command::Play { deck } => {
                if s.decks[deck].audio.is_none() {
                    return if s.decks[deck].pending.is_some() { OK } else { Err("Load a track first".into()) };
                }
                s.automix.resumed();
                self.audible(s, deck);
                s.remote.send(Cmd::Play(deck));
            }
            Command::Pause { deck } => {
                s.automix.paused_by_hand(deck, s.decks[deck].auto);
                s.remote.send(Cmd::Pause(deck));
            }
            Command::Toggle { deck } => {
                let c = if self.playing(s, deck) { Command::Pause { deck } } else { Command::Play { deck } };
                return self.live_command(s, c);
            }
            Command::CueDown { deck } => {
                if self.playing(s, deck) {
                    s.automix.paused_by_hand(deck, s.decks[deck].auto);
                }
                s.remote.send(Cmd::CueDown(deck));
            }
            Command::CueUp { deck } => {
                s.remote.send(Cmd::CueUp(deck));
            }
            Command::Seek { deck, to } if to.is_finite() => {
                s.remote.send(Cmd::Seek(deck, to));
            }
            Command::Seek { .. } => {}
            Command::Pitch { deck, value } if value.is_finite() => {
                let r = s.decks[deck].range;
                s.decks[deck].synced = false;
                s.automix.glide = None;
                self.set_pitch(s, deck, value.clamp(-r, r));
            }
            Command::Pitch { .. } => {}
            Command::Range { deck, value } => {
                let r = [0.08, 0.16, 0.5].into_iter().min_by(|a: &f64, b| (a - value).abs().total_cmp(&(b - value).abs())).unwrap_or(0.08);
                s.decks[deck].range = r;
                s.saved.range[deck] = r;
                let p = s.decks[deck].pitch.clamp(-r, r);
                self.set_pitch(s, deck, p);
                self.save(s);
            }
            Command::Bend { deck, value } => {
                s.bend_until[deck] = None;
                s.remote.send(Cmd::Bend(deck, if value.is_finite() { value } else { 0.0 }));
            }
            Command::KeyLock { deck, on } => {
                s.decks[deck].key_lock = on;
                s.saved.key_lock[deck] = on;
                s.remote.send(Cmd::KeyLock(deck, on));
                self.save(s);
            }
            Command::Sync { deck } => self.sync(s, deck)?,
            Command::LoopBeats { deck, beats } => self.loop_beats(s, deck, beats)?,
            Command::LoopIn { deck } => {
                self.need_track(s, deck)?;
                s.decks[deck].loop_in = Some(self.pos(deck));
            }
            Command::LoopOut { deck } => {
                self.need_track(s, deck)?;
                let (a, b) = (s.decks[deck].loop_in.ok_or("Press IN first, where the loop should start")?, self.pos(deck));
                if b - a < 0.02 {
                    return Err("The loop must end after it starts".into());
                }
                self.set_loop(s, deck, a, b);
            }
            Command::LoopExit { deck } => {
                let on = !s.decks[deck].loop_on;
                if s.decks[deck].looping.is_some() {
                    s.decks[deck].loop_on = on;
                    s.remote.send(Cmd::LoopOn(deck, on));
                }
            }
            Command::LoopScale { deck, by } => {
                if let Some((a, b)) = s.decks[deck].looping {
                    let len = (b - a) * by;
                    let max = s.decks[deck].audio.as_ref().map_or(0.0, |t| t.seconds());
                    if (0.02..=64.0).contains(&len) && a + len <= max {
                        self.set_loop(s, deck, a, a + len);
                    }
                }
            }
            Command::Touch { deck, on } => {
                s.remote.send(Cmd::Touch(deck, on));
            }
            Command::Turn { deck, secs } if secs.is_finite() => {
                s.remote.send(Cmd::Turn(deck, secs.clamp(-5.0, 5.0)));
            }
            Command::Turn { .. } => {}
            Command::HotCue { deck, slot } => {
                self.need_track(s, deck)?;
                match s.decks[deck].cues[slot] {
                    Some(t) => {
                        s.remote.send(Cmd::Seek(deck, t));
                        s.automix.resumed();
                        self.audible(s, deck);
                        s.remote.send(Cmd::Play(deck));
                    }
                    None => self.write_cue(s, deck, slot, Some(self.pos(deck)))?,
                }
            }
            Command::ClearCue { deck, slot } => self.write_cue(s, deck, slot, None)?,
            Command::Trim { deck, value } => {
                let v = fin(value).clamp(-24.0, 12.0);
                s.decks[deck].trim = v;
                s.remote.send(Cmd::Trim(deck, db(v)));
            }
            Command::Volume { deck, value } => {
                let v = fin(value).clamp(0.0, 1.0);
                s.decks[deck].volume = v;
                s.fades.retain(|f| f.deck != deck || f.then_pause);
                s.remote.send(Cmd::Volume(deck, v));
            }
            Command::Eq { deck, band, value } => {
                let v = fin(value).clamp(-1.0, 1.0);
                s.decks[deck].eq[band] = v;
                s.remote.send(Cmd::Eq(deck, band, v));
            }
            Command::Kill { deck, band, on } => {
                s.decks[deck].kill[band] = on;
                s.remote.send(Cmd::Kill(deck, band, on));
            }
            Command::Filter { deck, value } => {
                let v = fin(value).clamp(-1.0, 1.0);
                s.decks[deck].filter = v;
                s.remote.send(Cmd::Filter(deck, v));
            }
            Command::Pfl { deck, on } => {
                s.decks[deck].pfl = on;
                s.remote.send(Cmd::Pfl(deck, on));
            }
            Command::Crossfader { value } => {
                s.crossfader = fin(value).clamp(0.0, 1.0);
                s.remote.send(Cmd::Crossfader(s.crossfader));
            }
            Command::Master { value } => {
                s.saved.master = fin(value).clamp(0.0, 1.0);
                s.remote.send(Cmd::Master(s.saved.master));
                self.save(s);
            }
            Command::CueMix { value } => {
                s.saved.cue_mix = fin(value).clamp(0.0, 1.0);
                s.remote.send(Cmd::CueMix(s.saved.cue_mix));
                self.save(s);
            }
            Command::CueLevel { value } => {
                s.saved.cue_level = fin(value).clamp(0.0, 1.0);
                s.remote.send(Cmd::CueLevel(s.saved.cue_level));
                self.save(s);
            }
            Command::Duck { on } => {
                s.duck = on;
                s.remote.send(Cmd::Duck(on));
            }
            Command::Load { deck, path, force } => {
                self.guard_live(s, deck, force)?;
                s.automix.deck_taken(deck);
                s.remote.send(Cmd::CancelTransition);
                self.load(s, deck, path, false);
            }
            Command::Unload { deck, force } => {
                self.guard_live(s, deck, force)?;
                s.automix.deck_taken(deck);
                s.remote.send(Cmd::CancelTransition);
                self.unload(s, deck);
            }
            Command::Automix { on } => self.automix_switch(s, on)?,
            Command::AutomixSet { style, fade, sync, repeat } => {
                let a = &mut s.saved.automix;
                a.style = style.unwrap_or(a.style);
                a.fade = fade.map_or(a.fade, |f| fin(f).clamp(1.0, 30.0));
                a.sync = sync.unwrap_or(a.sync);
                a.repeat = repeat.unwrap_or(a.repeat);
                self.save(s);
            }
            Command::MixNow => self.mix_now(s)?,
            Command::QueueRemove { ids } => {
                s.queue.retain(|q| !ids.contains(&q.id));
                self.queue_changed(s);
            }
            Command::QueueMove { id, to } => {
                if let Some(i) = s.queue.iter().position(|q| q.id == id) {
                    let q = s.queue.remove(i);
                    let to = to.min(s.queue.len());
                    s.queue.insert(to, q);
                    self.queue_changed(s);
                }
            }
            Command::QueueClear => {
                s.queue.clear();
                self.queue_changed(s);
            }
            Command::QueueShuffle => {
                let mut x = now_secs() as u64 ^ (s.now.elapsed().as_nanos() as u64) ^ self.id() << 32 | 1;
                for i in (1..s.queue.len()).rev() {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    s.queue.swap(i, (x % (i as u64 + 1)) as usize);
                }
                self.queue_changed(s);
            }
            Command::SampleSet { slot, path } => {
                let name = tags::read(Path::new(&path)).title;
                let gain = s.saved.sampler[slot].gain;
                s.saved.sampler[slot] = Slot { path: Some(path.clone()), name, gain, error: None, audio: None };
                self.open_sample(slot, path);
                self.save(s);
            }
            Command::SampleClear { slot } => {
                s.remote.send(Cmd::SampleStop(slot));
                s.saved.sampler[slot] = Slot::default();
                self.save(s);
            }
            Command::SamplePlay { slot } => {
                let g = &s.saved.sampler[slot];
                match &g.audio {
                    Some(t) => {
                        let c = Cmd::SamplePlay { slot, track: Arc::clone(t), gain: db(g.gain) };
                        s.remote.send(c);
                    }
                    None if g.path.is_none() => return Err("This sampler slot is empty. Drop a sound on it.".into()),
                    None => return Err(g.error.clone().unwrap_or("The sound is still being opened".into())),
                }
            }
            Command::SampleStop { slot } => {
                s.remote.send(Cmd::SampleStop(slot));
            }
            Command::SampleGain { slot, value } => {
                s.saved.sampler[slot].gain = fin(value).clamp(-24.0, 6.0);
                self.save(s);
            }
            Command::SamplerVolume { value } => {
                s.saved.sampler_volume = fin(value).clamp(0.0, 1.0);
                s.remote.send(Cmd::SamplerVolume(s.saved.sampler_volume));
                self.save(s);
            }
            Command::RadioPlay { url, name } => self.radio_play(s, url, name),
            Command::RadioStop => self.radio_stop(s),
            Command::RadioVolume { value } => {
                s.saved.radio_volume = fin(value).clamp(0.0, 1.0);
                s.remote.send(Cmd::RadioVolume(s.saved.radio_volume));
                self.save(s);
            }
            Command::StationSave { name, url, old } => {
                let (name, url) = (name.trim().to_string(), url.trim().to_string());
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err("The address must start with http:// or https://".into());
                }
                let st = Station { name: if name.is_empty() { url.clone() } else { name }, url };
                let list = &mut s.saved.stations;
                let key = old.as_ref().unwrap_or(&st.url);
                match list.iter().position(|x| &x.url == key) {
                    Some(i) => list[i] = st,
                    None => list.push(st),
                }
                self.save(s);
            }
            Command::StationDelete { url } => {
                s.saved.stations.retain(|x| x.url != url);
                self.save(s);
            }
            Command::Output { value } => {
                if value.mode == OutMode::TwoCards && value.cue.is_none() {
                    return Err("Choose the sound card for the headphones".into());
                }
                if let Some(o) = self.output.get() {
                    o.configure((&value).into());
                }
                s.saved.output = value;
                self.save(s);
            }
            Command::ShiftLock { on } => {
                s.saved.shift_lock = on;
                self.save(s);
            }
            Command::LyricsOnline { on } => {
                s.saved.lyrics_online = on;
                self.save(s);
                if on {
                    for d in 0..2 {
                        if s.decks[d].lyrics.is_none() {
                            self.find_lyrics(s, d, false);
                        }
                    }
                }
            }
            Command::LyricsAgain { deck } => self.find_lyrics(s, deck, true),
            Command::Controller { on } => {
                s.saved.controller = on;
                self.save(s);
            }
            Command::Ui { key, value } => {
                s.saved.ui.insert(key, value);
                self.save(s);
            }
            Command::Lyrics { deck } => return Ok(json!(s.decks[deck].lyrics)),
            Command::State => {
                return Ok(json!({ "state": self.state_json(s), "queue": s.queue }));
            }
            // Handled above, without the lock.
            _ => {}
        }
        OK
    }

    /// Ends a volume move of the program's own, so a deck started by hand is heard.
    fn audible(&self, s: &mut Inner, d: usize) {
        s.fades.retain(|f| f.deck != d);
        s.remote.send(Cmd::Volume(d, s.decks[d].volume));
    }

    fn need_track(&self, s: &Inner, d: usize) -> Result<(), String> {
        if self.current(s, d) { Ok(()) } else { Err("Load a track first".into()) }
    }

    /// Shift Lock: a playing deck is not replaced by accident.
    fn guard_live(&self, s: &Inner, d: usize, force: bool) -> Result<(), String> {
        if s.saved.shift_lock && !force && self.playing(s, d) {
            let name = ["A", "B"][d];
            return Err(format!("Deck {name} is playing. Hold Shift to replace the track anyway."));
        }
        Ok(())
    }

    pub(crate) fn set_pitch(&self, s: &mut Inner, d: usize, v: f64) {
        s.decks[d].pitch = v;
        s.remote.send(Cmd::Pitch(d, v));
    }

    fn write_cue(&self, s: &mut Inner, d: usize, slot: usize, at: Option<f64>) -> Result<(), String> {
        if let Some(t) = &s.decks[d].track {
            self.store(|db| db.set_cue(&t.path, t.mtime, slot, at))?;
        }
        s.decks[d].cues[slot] = at;
        Ok(())
    }

    fn set_loop(&self, s: &mut Inner, d: usize, a: f64, b: f64) {
        s.decks[d].looping = Some((a, b));
        s.decks[d].loop_in = Some(a);
        s.decks[d].loop_on = true;
        s.remote.send(Cmd::Loop(d, a, b));
    }

    fn loop_beats(&self, s: &mut Inner, d: usize, beats: f64) -> Result<(), String> {
        self.need_track(s, d)?;
        let k = &s.decks[d];
        let (bpm, first) = k.track.as_ref().map_or((0.0, 0.0), |t| (t.bpm, t.first_beat));
        let beat = if bpm > 0.0 { 60.0 / bpm } else { 0.5 };
        let len = beat * beats.clamp(1.0 / 32.0, 64.0);
        if k.loop_on && k.looping.is_some_and(|(a, b)| ((b - a) - len).abs() < 1e-3) {
            // The same button again leaves the loop.
            s.decks[d].loop_on = false;
            s.remote.send(Cmd::LoopOn(d, false));
            return Ok(());
        }
        let pos = self.pos(d);
        let start = match k.looping.filter(|_| k.loop_on) {
            Some((a, _)) => a,
            None if bpm > 0.0 => {
                let grid = beat * beats.min(1.0);
                (first + ((pos - first) / grid).round() * grid).max(0.0)
            }
            None => pos,
        };
        self.set_loop(s, d, start, start + len);
        Ok(())
    }

    /// Pitch that makes deck `d` run at `target` beats per minute, allowing half and double time.
    pub(crate) fn matching_pitch(bpm: f64, target: f64) -> Option<f64> {
        if bpm <= 0.0 || target <= 0.0 {
            return None;
        }
        [1.0, 0.5, 2.0].into_iter().map(|m| target * m / bpm - 1.0).min_by(|a, b| a.abs().total_cmp(&b.abs()))
    }

    fn sync(&self, s: &mut Inner, d: usize) -> Result<(), String> {
        self.need_track(s, d)?;
        let o = 1 - d;
        self.need_track(s, o).map_err(|_| "The other deck is empty, so there is nothing to match")?;
        let info = |k: usize| s.decks[k].track.as_ref().map_or((0.0, 0.0), |t| (t.bpm, t.first_beat));
        let ((bpm, first), (obpm, ofirst)) = (info(d), info(o));
        let pitch = Self::matching_pitch(bpm, obpm * (1.0 + s.decks[o].pitch)).ok_or("The tempo of one of the tracks is not known yet")?;
        if pitch.abs() > 0.5 {
            return Err("These tempos are too far apart".into());
        }
        let need = [0.08, 0.16, 0.5].into_iter().find(|r| pitch.abs() <= *r + 1e-9).unwrap_or(0.5);
        s.decks[d].range = s.decks[d].range.max(need);
        s.automix.glide = None;
        self.set_pitch(s, d, pitch);
        if self.playing(s, d) && self.playing(s, o) {
            let phase = |k: usize, bpm: f64, first: f64| ((self.pos(k) - first) * bpm / 60.0).rem_euclid(1.0);
            let mut diff = phase(o, obpm, ofirst) - phase(d, bpm, first);
            if diff > 0.5 {
                diff -= 1.0;
            } else if diff < -0.5 {
                diff += 1.0;
            }
            s.remote.send(Cmd::Nudge(d, diff * 60.0 / bpm));
        }
        s.decks[d].synced = true;
        Ok(())
    }

    // ---- loading ----------------------------------------------------------------------------

    pub(crate) fn load(self: &Arc<Self>, s: &mut Inner, deck: usize, path: String, auto: bool) {
        let id = self.id();
        let k = &mut s.decks[deck];
        k.pending = Some(id);
        k.loading = Some(tags::from_file_name(Path::new(&path)).1);
        k.error = None;
        if !auto {
            k.auto = false;
        }
        s.dirty = true;
        let app = Arc::clone(self);
        let _ = std::thread::Builder::new().name("load".into()).spawn(move || {
            let result = app.open_track(&path).map(Box::new);
            app.post(Msg::Loaded { deck, id, path, result });
        });
    }

    fn open_track(&self, path: &str) -> Result<Opened, String> {
        let p = Path::new(path);
        let m = mtime(p);
        if m == 0 {
            return Err(MISSING.into());
        }
        let audio = decode::load(p)?;
        let fresh = |s: &mut Store| s.track(path).ok().flatten().filter(|t| t.mtime == m && t.problem != MISSING);
        let info = match self.store(fresh) {
            Some(t) => t,
            None => {
                let t = tags::read(p);
                self.store(|s| s.put(&[(path.to_string(), m, t, String::new())]))?;
                self.post(Msg::LibraryChanged);
                self.store(fresh).ok_or("The library can't store this track")?
            }
        };
        let cues = self.store(|s| s.cues(path, m))?;
        Ok(Opened { info, audio, cues })
    }

    fn unload(&self, s: &mut Inner, d: usize) {
        s.remote.send(Cmd::Unload(d));
        s.remote.send(Cmd::Bend(d, 0.0));
        let old = std::mem::take(&mut s.decks[d]);
        // The mixer stays as it is; only what belongs to the track goes.
        s.decks[d] = Deck {
            range: old.range,
            key_lock: old.key_lock,
            pitch: old.pitch,
            trim: old.trim,
            volume: old.volume,
            eq: old.eq,
            kill: old.kill,
            filter: old.filter,
            pfl: old.pfl,
            ..Deck::default()
        };
        self.emit("lyrics", &json!({ "deck": d, "lyrics": null }));
    }

    fn loaded(self: &Arc<Self>, s: &mut Inner, d: usize, id: u64, path: String, r: Result<Box<Opened>, String>) {
        if s.decks[d].pending != Some(id) {
            return; // something else was loaded meanwhile
        }
        s.decks[d].pending = None;
        s.decks[d].loading = None;
        s.dirty = true;
        match r {
            Err(why) => {
                self.mark_problem(&path, &why);
                s.patch.insert(path.clone());
                let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path);
                if s.automix.load_failed(d) {
                    self.notice("warn", format!("Automix skipped “{name}”: {why}"));
                    self.drop_first(s);
                } else {
                    s.decks[d].error = Some(format!("{name}: {why}"));
                    self.notice("bad", format!("“{name}” can't be played: {why}"));
                }
            }
            Ok(o) => {
                let auto = s.automix.is_next(d);
                self.unload(s, d);
                let start = if auto { crate::automix::entry_point(&o.info) } else { 0.0 };
                if auto {
                    self.neutral_strip(s, d);
                }
                s.remote.send(Cmd::Load { deck: d, track: Arc::clone(&o.audio), id, start, play: false });
                if !o.info.analysed {
                    self.jobs.first(&o.info.path);
                }
                if !o.info.problem.is_empty() {
                    self.mark_problem(&o.info.path, "");
                    s.patch.insert(o.info.path.clone());
                }
                let k = &mut s.decks[d];
                k.track = Some(TrackInfo { problem: String::new(), ..o.info });
                k.audio = Some(o.audio);
                k.cues = o.cues;
                k.load_id = id;
                k.auto = auto;
                self.emit("wave", &json!({ "deck": d }));
                self.find_lyrics(s, d, false);
            }
        }
    }

    /// Fader up, EQ flat: a knob left turned down must not make Automix play silence.
    fn neutral_strip(&self, s: &mut Inner, d: usize) {
        let k = &mut s.decks[d];
        (k.trim, k.volume, k.eq, k.kill, k.filter) = (0.0, 1.0, [0.0; 3], [false; 3], 0.0);
        s.fades.retain(|f| f.deck != d);
        for c in [Cmd::Trim(d, 1.0), Cmd::Volume(d, 1.0), Cmd::Filter(d, 0.0)] {
            s.remote.send(c);
        }
        for b in 0..3 {
            s.remote.send(Cmd::Eq(d, b, 0.0));
            s.remote.send(Cmd::Kill(d, b, false));
        }
        self.set_pitch(s, d, 0.0);
    }

    fn open_sample(&self, slot: usize, path: String) {
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("sample".into()).spawn(move || {
            let result = decode::load(Path::new(&path));
            let _ = tx.send(Msg::Sample { slot, path, result });
        });
    }

    fn find_lyrics(self: &Arc<Self>, s: &mut Inner, d: usize, again: bool) {
        let Some(t) = s.decks[d].track.clone() else { return };
        let online = s.saved.lyrics_online;
        let app = Arc::clone(self);
        let _ = std::thread::Builder::new().name("lyrics".into()).spawn(move || {
            let found = app.lyrics_for(&t, online, again);
            app.post(Msg::Lyrics { path: t.path, found });
        });
    }

    fn lyrics_for(&self, t: &TrackInfo, online: bool, again: bool) -> Option<Lyrics> {
        let own = lyrics::local(Path::new(&t.path));
        if own.as_ref().is_some_and(|l| l.synced) {
            return own;
        }
        let now = now_secs();
        let cached = self.store(|s| s.lyrics(&t.path, t.mtime, now)).ok().flatten();
        let net = match cached {
            Some(l) if !again || l.is_some() => l,
            _ if online => {
                // Tags first, otherwise "Artist - Title" from the file name.
                let name = tags::from_file_name(Path::new(&t.path));
                let (a, ti) = if t.artist.is_empty() { name } else { (t.artist.clone(), t.title.clone()) };
                match lyrics::online(&self.opts.lyrics_server, &a, &ti, t.seconds) {
                    Ok(l) => {
                        let _ = self.store(|s| s.set_lyrics(&t.path, t.mtime, l.as_ref(), now));
                        l
                    }
                    Err(_) => None, // no internet: ask again next time
                }
            }
            _ => None,
        };
        match (net, own) {
            (Some(n), _) if n.synced => Some(n),
            (n, o) => o.or(n),
        }
    }

    // ---- radio ------------------------------------------------------------------------------

    fn radio_play(self: &Arc<Self>, s: &mut Inner, url: String, name: String) {
        s.radio_gen += 1;
        s.titles.clear();
        let gen = s.radio_gen;
        s.radio = RadioState { on: true, url: url.clone(), station: name, status: "connecting".into(), ..Default::default() };
        s.radio_lost = Some(s.now);
        let tx = Mutex::new(self.tx.clone());
        s.player = Some(radio::Player::start(
            &url,
            Arc::new(move |e| {
                if let Ok(t) = tx.lock() {
                    let _ = t.send(Msg::Radio(gen, e));
                }
            }),
        ));
        self.hold_for_radio(s);
    }

    pub(crate) fn radio_stop(&self, s: &mut Inner) {
        s.radio_gen += 1;
        s.titles.clear();
        s.player = None;
        s.radio = RadioState::default();
        s.radio_lost = None;
        s.remote.send(Cmd::RadioOff);
        self.radio_over(s);
    }

    fn radio_event(&self, s: &mut Inner, e: radio::Event) {
        s.dirty = true;
        match e {
            radio::Event::Live(l) => {
                s.remote.send(Cmd::RadioOn(l));
            }
            radio::Event::Connected => {
                s.radio.status = "playing".into();
                s.radio.message.clear();
            }
            radio::Event::Station(n) => {
                if s.radio.station.is_empty() {
                    s.radio.station = n;
                }
            }
            radio::Event::Title(t, wait) => s.titles.push((s.now + wait, t)),
            radio::Event::Retry(m) => {
                s.radio.status = "retrying".into();
                s.radio.message = m;
            }
            radio::Event::Failed(m) => {
                s.radio.status = "failed".into();
                s.radio.message = m.clone();
                self.notice("bad", format!("Radio: {m}"));
                s.radio_lost = Some(s.now - Duration::from_secs(60));
            }
        }
    }

    // ---- the clock --------------------------------------------------------------------------

    /// One step of the program's clock, about 80 times a second.
    pub fn tick(self: &Arc<Self>, now: Instant) {
        let msgs: Vec<Msg> = self.msgs.lock().map(|r| r.try_iter().take(64).collect()).unwrap_or_default();
        let mut guard = self.lock();
        let s = &mut *guard;
        s.now = now;
        s.remote.collect();
        for m in msgs {
            self.message(s, m);
        }
        for d in 0..2 {
            if s.bend_until[d].is_some_and(|t| now >= t) {
                s.bend_until[d] = None;
                s.remote.send(Cmd::Bend(d, 0.0));
            }
            self.check_deck(s, d);
        }
        self.run_fades(s);
        // The crossfader also moves by itself while Automix mixes.
        let xf = self.shared.crossfader.get();
        if self.shared.transition.load(Relaxed) && xf != s.crossfader {
            s.crossfader = xf;
        }
        let live = self.shared.radio_live.load(Relaxed);
        while s.titles.first().is_some_and(|t| now >= t.0) {
            s.radio.title = s.titles.remove(0).1;
            s.dirty = true;
        }
        if s.radio.on {
            if live {
                s.radio_lost = None;
            } else {
                s.radio_lost.get_or_insert(now);
            }
        }
        self.automix_tick(s);

        let n = self.ticks.fetch_add(1, Relaxed);
        if n % 2 == 0 {
            self.emit("fast", &self.fast_json(s));
        }
        if n % 40 == 0 {
            let o = format!("{:?}{}", self.output.get().map(|o| o.status()), self.jobs.waiting());
            if o != s.last_out {
                s.last_out = o;
                s.dirty = true;
            }
        }
        if s.queue_dirty {
            s.queue_dirty = false;
            self.emit("queue", &json!(s.queue));
        }
        if s.dirty && n % 4 == 0 {
            s.dirty = false;
            self.emit("state", &self.state_json(s));
        }
        let patch = if n % 25 == 0 { std::mem::take(&mut s.patch) } else { Default::default() };
        let reload = n % 25 == 0 && std::mem::take(&mut s.reload);
        let save = if s.save_due.is_some_and(|t| now >= t) {
            s.save_due = None;
            Some(self.snapshot(s))
        } else {
            None
        };
        drop(guard);
        if let Some(v) = save {
            if let Err(e) = self.store(|db| db.set_setting("app", &v)) {
                self.notice("bad", e);
            }
        }
        if reload {
            self.emit("library", &Value::Null);
        } else if !patch.is_empty() {
            let t: Vec<_> = patch.iter().filter_map(|p| self.store(|s| s.track(p)).ok().flatten()).collect();
            self.emit("tracks", &json!(t));
        }
    }

    fn message(self: &Arc<Self>, s: &mut Inner, m: Msg) {
        match m {
            Msg::Loaded { deck, id, path, result } => self.loaded(s, deck, id, path, result),
            Msg::Analysed(path) => {
                for d in 0..2 {
                    if s.decks[d].track.as_ref().is_some_and(|t| t.path == path) {
                        if let Some(t) = self.store(|db| db.track(&path)).ok().flatten() {
                            // Not started yet: skip the silence at the beginning after all.
                            if s.decks[d].auto && self.current(s, d) && !self.playing(s, d) && self.pos(d) == 0.0 {
                                s.remote.send(Cmd::Seek(d, crate::automix::entry_point(&t)));
                            }
                            s.decks[d].track = Some(t);
                            s.dirty = true;
                        }
                        self.emit("wave", &json!({ "deck": d }));
                    }
                }
                s.patch.insert(path);
            }
            Msg::Lyrics { path, found } => {
                for d in 0..2 {
                    if s.decks[d].track.as_ref().is_some_and(|t| t.path == path) {
                        s.decks[d].lyrics = found.clone();
                        self.emit("lyrics", &json!({ "deck": d, "lyrics": found }));
                    }
                }
            }
            Msg::Sample { slot, path, result } => {
                let g = &mut s.saved.sampler[slot];
                if g.path.as_ref() == Some(&path) {
                    match result {
                        Ok(t) => g.audio = Some(t),
                        Err(e) => g.error = Some(e),
                    }
                    s.dirty = true;
                }
            }
            Msg::Radio(gen, e) if gen == s.radio_gen => self.radio_event(s, e),
            Msg::Radio(..) => {}
            Msg::Scanning(p) => {
                s.scanning = p;
                s.dirty = true;
            }
            Msg::LibraryChanged => s.reload = true,
            Msg::Notice(kind, text) => self.emit("notice", &json!({ "kind": kind, "text": text })),
        }
    }

    /// Notices files that turn out to be damaged while they are being read.
    fn check_deck(&self, s: &mut Inner, d: usize) {
        let k = &mut s.decks[d];
        if k.checked {
            return;
        }
        if let (Some(a), Some(t)) = (&k.audio, &k.track) {
            if a.is_done() {
                k.checked = true;
                if let Some(e) = a.error() {
                    let path = t.path.clone();
                    self.mark_problem(&path, &e);
                    k.error = Some(e.clone());
                    s.patch.insert(path);
                    s.dirty = true;
                }
            }
        }
    }

    fn run_fades(&self, s: &mut Inner) {
        let now = s.now;
        let mut fades = std::mem::take(&mut s.fades);
        fades.retain(|f| {
            let p = (now.saturating_duration_since(f.since).as_secs_f32() / f.secs).min(1.0);
            let v = s.decks[f.deck].volume;
            s.remote.send(Cmd::Volume(f.deck, v * (f.from + (f.to - f.from) * p)));
            if p >= 1.0 && f.then_pause {
                s.remote.send(Cmd::Pause(f.deck));
            }
            p < 1.0
        });
        s.fades.append(&mut fades);
    }

    fn fast_json(&self, s: &Inner) -> Value {
        let h = &self.shared;
        let deck = |d: usize| {
            let k = &h.deck[d];
            let ok = self.current(s, d);
            json!([
                if ok { k.pos.get() } else { 0.0 },
                k.speed.get(),
                (ok && (k.playing.load(Relaxed) || k.preview.load(Relaxed))) as u8,
                (k.level.get() * 1000.0).round() / 1000.0,
                k.stalled.load(Relaxed) as u8,
                if ok { k.cue.get() } else { 0.0 },
            ])
        };
        json!({
            "d": [deck(0), deck(1)],
            "m": [h.level[0].get(), h.level[1].get()],
            "lim": h.limiting.load(Relaxed) as u8,
            "xf": s.crossfader,
            "smp": h.samples.load(Relaxed),
            "mix": h.transition.load(Relaxed) as u8,
        })
    }

    fn state_json(&self, s: &Inner) -> Value {
        let out = self.output.get().map(|o| o.status()).unwrap_or_default();
        let v = &s.saved;
        json!({
            "decks": s.decks,
            "master": v.master, "cueMix": v.cue_mix, "cueLevel": v.cue_level,
            "samplerVolume": v.sampler_volume, "radioVolume": v.radio_volume,
            "duck": s.duck,
            "sampler": v.sampler,
            "automix": {
                "on": s.automix.on, "status": s.automix.status, "next": s.automix.next_deck(),
                "style": v.automix.style, "fade": v.automix.fade, "sync": v.automix.sync, "repeat": v.automix.repeat,
            },
            "radio": s.radio, "stations": v.stations,
            "output": {
                "settings": v.output,
                "cards": out.cards.iter().map(|c| json!({ "id": c.id, "name": c.name, "isDefault": c.is_default })).collect::<Vec<_>>(),
                "master": out.master, "cue": out.cue, "rate": out.rate, "problem": out.problem,
            },
            "shiftLock": v.shift_lock, "lyricsOnline": v.lyrics_online,
            "controller": { "on": v.controller, "name": s.controller },
            "scanning": s.scanning, "analysing": self.jobs.waiting(),
            "ui": v.ui,
        })
    }
}

/// Opens the library file. A damaged one is put aside, so the bar can always play music.
fn open_store(dir: &Path) -> Result<Store, String> {
    let file = dir.join("library.db");
    let first = Store::open(&file).and_then(|s| s.tracks().map(|_| s));
    if let Ok(s) = first {
        return Ok(s);
    }
    let aside = dir.join(format!("library-damaged-{}.db", now_secs()));
    let _ = std::fs::rename(&file, aside);
    for ext in ["db-wal", "db-shm"] {
        let _ = std::fs::remove_file(dir.join(format!("library.{ext}")));
    }
    Store::open(&file)
}
