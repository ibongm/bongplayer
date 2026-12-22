//! Internet radio: finds the real stream behind an address, reads song titles, decodes, and
//! reconnects by itself.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

use bp_engine::decode::Decoder;
use bp_engine::Live;
use rtrb::{Producer, RingBuffer};
use symphonia::core::io::MediaSource;

use crate::net::{self, Response};

pub enum Event {
    /// Connected: hand this to the engine.
    Live(Box<Live>),
    /// The station told its own name.
    Station(String),
    /// A song title, and how long until it is heard (the stream is read ahead).
    Title(String, Duration),
    /// Connection lost, trying again.
    Retry(String),
    Connected,
    /// Trying again would not help.
    Failed(String),
}

type Report = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Player {
    stop: Arc<AtomicBool>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

const BUFFER_SECS: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(10);

enum Problem {
    Temporary(String),
    Permanent(String),
}

impl Player {
    pub fn start(url: &str, report: Report) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (s, url) = (Arc::clone(&stop), url.to_string());
        let _ = std::thread::Builder::new().name("radio".into()).spawn(move || run(&url, &s, &report));
        Self { stop }
    }
}

fn run(url: &str, stop: &AtomicBool, report: &Report) {
    let mut out: Option<(Producer<[f32; 2]>, u32)> = None;
    let mut wait = 1;
    while !stop.load(Relaxed) {
        let started = std::time::Instant::now();
        let r = play(url, stop, report, &mut out);
        if stop.load(Relaxed) {
            return;
        }
        match r {
            Err(Problem::Permanent(p)) => {
                report(Event::Failed(p));
                return;
            }
            Err(Problem::Temporary(p)) => report(Event::Retry(p)),
            Ok(()) => report(Event::Retry("The station ended the connection".into())),
        }
        if started.elapsed() > Duration::from_secs(30) {
            wait = 1;
        }
        for _ in 0..wait * 10 {
            if stop.load(Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        wait = (wait * 2).min(20);
    }
}

/// Stream addresses inside a .pls or .m3u playlist.
pub fn playlist(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter_map(|l| {
            let l = match l.split_once('=') {
                Some((k, v)) if k.trim().to_ascii_lowercase().starts_with("file") => v.trim(),
                _ => l,
            };
            (l.starts_with("http://") || l.starts_with("https://")).then(|| l.to_string())
        })
        .collect()
}

fn find_stream(url: &str) -> Result<(Response, &'static str), Problem> {
    use Problem::{Permanent, Temporary};
    let mut url = url.to_string();
    for _ in 0..4 {
        let r = net::open(&url, &[("Icy-MetaData", "1")], TIMEOUT).map_err(Temporary)?;
        match r.status {
            200..=299 => {}
            404 | 410 => return Err(Permanent("There is no station at this address (404)".into())),
            401 | 403 => return Err(Permanent("The station refuses this connection".into())),
            s => return Err(Temporary(format!("The station answered with error {s}"))),
        }
        let kind = r.header("content-type").unwrap_or("").to_ascii_lowercase();
        let path = r.url.split('?').next().unwrap_or("").to_ascii_lowercase();
        let list = kind.contains("scpls") || kind.contains("mpegurl") || path.ends_with(".pls") || path.ends_with(".m3u") || path.ends_with(".m3u8");
        if list {
            let mut text = Vec::new();
            let base = r.url.clone();
            r.body.take(64 * 1024).read_to_end(&mut text).map_err(|e| Temporary(e.to_string()))?;
            let text = String::from_utf8_lossy(&text);
            if text.contains("#EXT-X-") {
                return Err(Permanent("This is an HLS stream (.m3u8), which BongPlayer can't play. Look for an MP3 or AAC address.".into()));
            }
            url = playlist(&text).into_iter().find(|u| *u != base).ok_or_else(|| Permanent("The playlist holds no stream address".into()))?;
            continue;
        }
        if kind.starts_with("text/") || kind.contains("html") || kind.contains("json") {
            return Err(Permanent("This is a web page, not a radio stream. Look for the address that ends in .mp3, .aac or .pls.".into()));
        }
        let ext = if kind.contains("aac") || kind.contains("mp4a") {
            "aac"
        } else if kind.contains("ogg") {
            "ogg"
        } else if kind.contains("flac") {
            "flac"
        } else {
            "mp3"
        };
        return Ok((r, ext));
    }
    Err(Permanent("The playlists only point at other playlists".into()))
}

/// The audio bytes of a stream, with the song titles taken out on the way.
struct Icy {
    body: std::sync::Mutex<net::Body>,
    every: usize,
    until: usize,
    report: Report,
    stop: Arc<AtomicBool>,
    /// Milliseconds of sound waiting in the buffer.
    ahead: Arc<AtomicU32>,
}

impl Icy {
    fn title(&self, meta: &[u8]) {
        let text = crate::m3u::decode(meta);
        if let Some(a) = text.find("StreamTitle='") {
            let rest = &text[a + 13..];
            let end = rest.find("';").unwrap_or(rest.len());
            (self.report)(Event::Title(rest[..end].trim().to_string(), Duration::from_millis(self.ahead.load(Relaxed).into())));
        }
    }
}

impl Read for Icy {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Relaxed) || buf.is_empty() {
            return Ok(0);
        }
        if self.every > 0 && self.until == 0 {
            let body = self.body.get_mut().map_err(|_| std::io::Error::other("radio"))?;
            let mut len = [0u8];
            body.read_exact(&mut len)?;
            let mut meta = vec![0; usize::from(len[0]) * 16];
            body.read_exact(&mut meta)?;
            self.until = self.every;
            while meta.last() == Some(&0) {
                meta.pop();
            }
            if !meta.is_empty() {
                self.title(&meta);
            }
        }
        let max = if self.every > 0 { buf.len().min(self.until) } else { buf.len() };
        let n = self.body.get_mut().map_err(|_| std::io::Error::other("radio"))?.read(&mut buf[..max])?;
        self.until = self.until.saturating_sub(n);
        Ok(n)
    }
}
impl std::io::Seek for Icy {
    fn seek(&mut self, _: std::io::SeekFrom) -> std::io::Result<u64> {
        Err(std::io::Error::other("a live stream can't be rewound"))
    }
}
impl MediaSource for Icy {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

fn play(url: &str, stop: &AtomicBool, report: &Report, out: &mut Option<(Producer<[f32; 2]>, u32)>) -> Result<(), Problem> {
    let (r, ext) = find_stream(url)?;
    if let Some(n) = r.header("icy-name").filter(|n| !n.is_empty()) {
        report(Event::Station(n.to_string()));
    }
    let every = r.header("icy-metaint").and_then(|v| v.parse().ok()).unwrap_or(0);
    // The reader outlives this borrow of `stop`, so it gets a flag of its own.
    let ended = Arc::new(AtomicBool::new(false));
    let waiting = |tx: &Producer<[f32; 2]>, rate: u32| ((tx.buffer().capacity() - tx.slots()) as u64 * 1000 / u64::from(rate)) as u32;
    let ahead = Arc::new(AtomicU32::new(out.as_ref().map_or(0, |(tx, r)| waiting(tx, *r))));
    let src = Icy { ahead: Arc::clone(&ahead), body: std::sync::Mutex::new(r.body), every, until: every, report: Arc::clone(report), stop: Arc::clone(&ended) };
    let mut d = Decoder::from_source(Box::new(src), ext).map_err(Problem::Temporary)?;
    let reuse = out.as_ref().is_some_and(|(tx, rate)| *rate == d.rate && !tx.is_abandoned());
    if !reuse {
        let (tx, rx) = RingBuffer::new(d.rate as usize * BUFFER_SECS);
        *out = Some((tx, d.rate));
        report(Event::Live(Box::new(Live::new(rx, d.rate))));
    }
    report(Event::Connected);
    let Some((tx, rate)) = out else { return Ok(()) };
    let mut n = 0u32;
    let r = d.run(|f| {
        n = n.wrapping_add(1);
        if n % 2048 == 0 {
            ahead.store(waiting(tx, *rate), Relaxed);
        }
        while tx.push(f).is_err() {
            if stop.load(Relaxed) || tx.is_abandoned() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        !stop.load(Relaxed)
    });
    ended.store(true, Relaxed);
    r.map_err(Problem::Temporary)
}
