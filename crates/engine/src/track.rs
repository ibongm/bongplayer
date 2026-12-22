//! Decoded audio kept in memory. A background thread fills it while the deck already plays it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

pub const CHUNK: usize = 1 << 16;
const MAX_CHUNKS: usize = 1 << 14;
/// Longest file that is loaded, in seconds (memory guard).
pub const MAX_SECONDS: u64 = 3 * 3600;

type Chunk = Box<[[i16; 2]]>;

pub struct Track {
    pub rate: u32,
    chunks: Box<[OnceLock<Chunk>]>,
    ready: AtomicU64,
    done: AtomicBool,
    expected: AtomicU64,
    error: Mutex<Option<String>>,
}

impl Track {
    pub fn new(rate: u32, expected_frames: u64) -> Self {
        Self {
            rate: rate.max(1),
            chunks: (0..MAX_CHUNKS).map(|_| OnceLock::new()).collect(),
            ready: AtomicU64::new(0),
            done: AtomicBool::new(false),
            expected: AtomicU64::new(expected_frames),
            error: Mutex::new(None),
        }
    }

    /// Builds a finished track from samples (tests, short sounds).
    pub fn from_frames(rate: u32, frames: &[[f32; 2]]) -> Self {
        let t = Self::new(rate, frames.len() as u64);
        let mut w = Writer::new(&t);
        for f in frames {
            w.push(*f);
        }
        w.finish(None);
        t
    }

    /// Frames that can be played right now.
    pub fn ready(&self) -> u64 {
        self.ready.load(Ordering::Acquire)
    }
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
    /// Length in frames: exact once decoding is done, the file's own claim before that.
    pub fn len(&self) -> u64 {
        if self.is_done() {
            self.ready()
        } else {
            self.expected.load(Ordering::Relaxed).max(self.ready())
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn seconds(&self) -> f64 {
        self.len() as f64 / f64::from(self.rate)
    }
    pub fn error(&self) -> Option<String> {
        self.error.lock().map(|e| e.clone()).unwrap_or_default()
    }

    #[inline]
    pub fn frame(&self, i: i64) -> [f32; 2] {
        if i < 0 {
            return [0.0; 2];
        }
        let i = i as usize;
        match self.chunks.get(i / CHUNK).and_then(|c| c.get()) {
            Some(c) => {
                let [l, r] = c[i % CHUNK];
                [f32::from(l) / 32768.0, f32::from(r) / 32768.0]
            }
            None => [0.0; 2],
        }
    }
}

/// Fills a [`Track`]. A chunk becomes audible once it is complete.
pub struct Writer<'a> {
    track: &'a Track,
    buf: Vec<[i16; 2]>,
    index: usize,
}

impl<'a> Writer<'a> {
    pub fn new(track: &'a Track) -> Self {
        Self {
            track,
            buf: Vec::with_capacity(CHUNK),
            index: 0,
        }
    }
    pub fn frames(&self) -> u64 {
        (self.index * CHUNK + self.buf.len()) as u64
    }
    pub fn push(&mut self, f: [f32; 2]) {
        self.buf.push(f.map(|s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16));
        if self.buf.len() == CHUNK {
            self.flush();
        }
    }
    fn flush(&mut self) {
        let frames = self.frames();
        if self.buf.is_empty() || self.index >= MAX_CHUNKS {
            return;
        }
        let mut chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
        chunk.resize(CHUNK, [0; 2]);
        let _ = self.track.chunks[self.index].set(chunk.into_boxed_slice());
        self.index += 1;
        self.track.ready.store(frames, Ordering::Release);
    }
    pub fn finish(mut self, error: Option<String>) {
        self.flush();
        if let Ok(mut e) = self.track.error.lock() {
            *e = error;
        }
        self.track.done.store(true, Ordering::Release);
    }
}
