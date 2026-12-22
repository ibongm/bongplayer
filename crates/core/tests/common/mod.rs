#![allow(dead_code)]
//! A bar in a box: the whole program without window or sound card, with a clock that tests
//! can wind forward.

use std::f64::consts::PI;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bp_core::commands::Command;
use bp_core::{App, Options};
use bp_engine::Engine;
use serde_json::{json, Value};

pub const SR: usize = 22_050;

pub fn wav(path: &Path, x: &[f32]) {
    let mut b = Vec::with_capacity(44 + x.len() * 2);
    let n = (x.len() * 2) as u32;
    b.extend(b"RIFF");
    b.extend((36 + n).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend((SR as u32).to_le_bytes());
    b.extend((SR as u32 * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(n.to_le_bytes());
    for s in x {
        b.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// A simple song: kick on every beat, hi-hat between, and one chord per bar.
/// Chords are lists of MIDI notes.
pub fn song(bpm: f64, first: f64, secs: f64, chords: &[&[i32]]) -> Vec<f32> {
    let n = (secs * SR as f64) as usize;
    let mut x = vec![0f32; n];
    let beat = 60.0 / bpm;
    let mut seed = 7u32;
    let mut k = 0;
    loop {
        let t0 = first + f64::from(k) * beat / 2.0;
        if t0 >= secs {
            break;
        }
        let i0 = (t0 * SR as f64) as usize;
        for i in 0..SR / 5 {
            let Some(o) = x.get_mut(i0 + i) else { break };
            let t = i as f64 / SR as f64;
            if k % 2 == 0 {
                *o += (0.6 * (2.0 * PI * (50.0 + 60.0 * (-t * 40.0).exp()) * t).sin() * (-t * 18.0).exp()) as f32;
            } else {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *o += (0.12 * (f64::from(seed >> 8) / 8_388_608.0 - 1.0) * (-t * 60.0).exp()) as f32;
            }
        }
        k += 1;
    }
    if !chords.is_empty() {
        for (i, o) in x.iter_mut().enumerate() {
            let t = i as f64 / SR as f64;
            let bar = ((t - first).max(0.0) / (beat * 4.0)) as usize;
            for note in chords[bar % chords.len()] {
                let hz = 440.0 * 2f64.powf(f64::from(note - 69) / 12.0);
                *o += (0.05 * (2.0 * PI * hz * t).sin() + 0.02 * (4.0 * PI * hz * t).sin()) as f32;
            }
        }
    }
    x
}

pub fn tone(hz: f64, secs: f64) -> Vec<f32> {
    (0..(secs * SR as f64) as usize).map(|i| (0.4 * (2.0 * PI * hz * i as f64 / SR as f64).sin()) as f32).collect()
}

pub struct Rig {
    pub app: Arc<App>,
    pub engine: Engine,
    pub dir: Arc<tempfile::TempDir>,
    pub events: Arc<Mutex<Vec<(String, Value)>>>,
    pub now: Instant,
    /// Everything the speakers played: loudest sample per 12 ms.
    pub heard: Vec<f32>,
    pub audio: Vec<[f32; 2]>,
    pub record: bool,
}

impl Rig {
    pub fn new() -> Self {
        Self::with(Arc::new(tempfile::tempdir().unwrap()), "http://127.0.0.1:9")
    }
    pub fn with(dir: Arc<tempfile::TempDir>, lyrics: &str) -> Self {
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev = Arc::clone(&events);
        let (app, engine) = App::new(
            Options { data: Some(dir.path().join("data")), hardware: false, lyrics_server: lyrics.into() },
            Arc::new(move |n, j| {
                // Only what tests look at; a long shift sends a million state updates.
                if matches!(n, "notice" | "ui") {
                    ev.lock().unwrap().push((n.to_string(), serde_json::from_str(&j).unwrap()));
                }
            }),
        )
        .unwrap();
        Self { app, engine: engine.unwrap(), dir, events, now: Instant::now(), heard: vec![], audio: vec![], record: false }
    }
    pub fn file(&self, name: &str, x: &[f32]) -> String {
        let p = self.dir.path().join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        wav(&p, x);
        p.to_string_lossy().into_owned()
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    pub fn go(&self, c: Command) -> Result<Value, String> {
        self.app.command(c)
    }
    pub fn state(&self) -> Value {
        self.go(Command::State).unwrap()["state"].clone()
    }
    pub fn queue(&self) -> Vec<String> {
        self.go(Command::State).unwrap()["queue"].as_array().unwrap().iter().map(|q| q["path"].as_str().unwrap().to_string()).collect()
    }
    fn busy(&self) -> bool {
        self.app.is_loading()
    }
    pub fn step(&mut self) {
        // Loading takes real time; the test clock waits for it.
        let t = Instant::now();
        while self.busy() && t.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
            self.app.tick(self.now);
        }
        let mut m = [[0.0; 2]; 576];
        let mut c = [[0.0; 2]; 576];
        self.engine.render(&mut m, &mut c);
        self.heard.push(m.iter().flatten().fold(0.0, |a: f32, b| a.max(b.abs())));
        if self.record {
            self.audio.extend(m);
        }
        self.now += Duration::from_millis(12);
        self.app.tick(self.now);
    }
    pub fn run(&mut self, secs: f64) {
        for _ in 0..(secs / 0.012).ceil() as usize {
            self.step();
        }
    }
    pub fn load(&mut self, deck: usize, path: &str) {
        self.go(Command::Load { deck, path: path.into(), force: false }).unwrap();
        self.run(0.05);
    }
    /// Waits until background analysis is finished.
    pub fn analysed(&mut self, paths: &[&str]) {
        let t = Instant::now();
        loop {
            let lib = self.go(Command::Library).unwrap();
            let done = paths.iter().all(|p| lib["tracks"].as_array().unwrap().iter().any(|t| t["path"] == *p && (t["analysed"] == true || t["problem"] != "")));
            if done {
                self.app.tick(self.now);
                self.app.tick(self.now);
                return;
            }
            assert!(t.elapsed() < Duration::from_secs(60), "analysis takes too long");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    pub fn playing(&self, d: usize) -> bool {
        self.app.shared.deck[d].playing.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn pos(&self, d: usize) -> f64 {
        self.app.shared.deck[d].pos.get()
    }
    pub fn title(&self, d: usize) -> String {
        self.state()["decks"][d]["track"]["title"].as_str().unwrap_or("").to_string()
    }
    pub fn notices(&self) -> Vec<String> {
        self.events.lock().unwrap().iter().filter(|e| e.0 == "notice").map(|e| e.1["text"].as_str().unwrap().to_string()).collect()
    }
    /// Longest silence heard, in seconds, ignoring the start.
    pub fn gap(&self) -> f64 {
        let first = self.heard.iter().position(|v| *v > 0.01).unwrap_or(0);
        let (mut run, mut worst) = (0, 0);
        for v in &self.heard[first..] {
            run = if *v < 0.01 { run + 1 } else { 0 };
            worst = worst.max(run);
        }
        f64::from(worst) * 0.012
    }
    pub fn until(&mut self, secs: f64, mut ok: impl FnMut(&Self) -> bool) {
        for _ in 0..(secs / 0.012) as usize {
            if ok(self) {
                return;
            }
            self.step();
        }
        panic!("did not happen within {secs} s; state: {}", self.state());
    }
    /// Lets real time pass too (network tests).
    pub fn until_real(&mut self, secs: f64, mut ok: impl FnMut(&Self) -> bool) {
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < secs {
            if ok(self) {
                return;
            }
            self.step();
            std::thread::sleep(Duration::from_millis(6));
        }
        panic!("did not happen within {secs} s; radio: {}, notices: {:?}", self.state()["radio"], self.notices());
    }
}

/// A web server for tests. The handler gets the request path and writes the whole answer.
pub fn serve(f: impl Fn(&str, &mut dyn Write) + Send + Sync + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let f = Arc::new(f);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let f = Arc::clone(&f);
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut h = String::new();
                while r.read_line(&mut h).unwrap_or(0) > 2 {
                    h.clear();
                }
                let mut s = s;
                f(first.split_whitespace().nth(1).unwrap_or("/"), &mut s);
            });
        }
    });
    url
}

pub fn ok_json(w: &mut dyn Write, v: Value) {
    let b = v.to_string();
    let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{b}", b.len());
}
pub fn not_found(w: &mut dyn Write) {
    let _ = write!(w, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
}
pub fn j() -> Value {
    json!(null)
}
