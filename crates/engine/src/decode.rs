//! Reading audio files: mp3, flac, wav, aiff, m4a/aac, ogg.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

use crate::track::{Track, Writer, MAX_SECONDS};

pub const EXTENSIONS: [&str; 9] = [
    "mp3", "flac", "wav", "m4a", "aac", "ogg", "oga", "aif", "aiff",
];

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Give up on a file after this many damaged packets in a row.
const MAX_BAD: u32 = 200;

pub struct Decoder {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    pub rate: u32,
    pub expected_frames: u64,
    interleaved: Vec<f32>,
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "The file is missing".to_string(),
            _ => format!("The file can't be read ({e})"),
        })?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        Self::from_source(Box::new(file), ext)
    }

    pub fn from_source(source: Box<dyn MediaSource>, ext: &str) -> Result<Self, String> {
        let mut hint = Hint::new();
        hint.with_extension(ext);
        let bad = |e: SymError| match e {
            SymError::IoError(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => format!("The file can't be read ({e})"),
            _ => "The file is damaged or not a supported kind of audio".to_string(),
        };
        let reader = symphonia::default::get_probe()
            .probe(
                &hint,
                MediaSourceStream::new(source, Default::default()),
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(bad)?;
        let track = reader
            .default_track(TrackType::Audio)
            .ok_or("There is no audio in this file")?;
        let Some(CodecParameters::Audio(params)) = &track.codec_params else {
            return Err("There is no audio in this file".into());
        };
        let rate = params.sample_rate.filter(|r| *r > 0).ok_or("Unknown sample rate")?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(bad)?;
        Ok(Self {
            track_id: track.id,
            expected_frames: track.num_frames.unwrap_or(0),
            decoder,
            rate,
            interleaved: Vec::new(),
            reader,
        })
    }

    /// Hands every stereo frame to `sink` until the end, an error, or `sink` returns false.
    pub fn run(&mut self, mut sink: impl FnMut([f32; 2]) -> bool) -> Result<(), String> {
        let mut bad = 0;
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(()),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return Ok(())
                }
                Err(SymError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(format!("Damaged audio ({e})")),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                    bad += 1;
                    if bad > MAX_BAD {
                        return Err("Too much of this file is damaged".into());
                    }
                    continue;
                }
                Err(e) => return Err(format!("Damaged audio ({e})")),
            };
            bad = 0;
            let ch = decoded.spec().channels().count().max(1);
            decoded.copy_to_vec_interleaved(&mut self.interleaved);
            for f in self.interleaved.chunks_exact(ch) {
                let frame = if ch == 1 { [f[0], f[0]] } else { [f[0], f[1]] };
                if !sink(frame) {
                    return Ok(());
                }
            }
        }
    }
}

/// Opens a file and decodes it in the background. Playback can start at once.
pub fn load(path: &Path) -> Result<Arc<Track>, String> {
    let mut d = Decoder::open(path)?;
    let limit = MAX_SECONDS * u64::from(d.rate);
    if d.expected_frames > limit {
        return Err("The file is longer than 3 hours".into());
    }
    let track = Arc::new(Track::new(d.rate, d.expected_frames));
    let out = Arc::clone(&track);
    std::thread::Builder::new()
        .name("decode".into())
        .spawn(move || {
            let mut w = Writer::new(&out);
            let r = d.run(|f| {
                w.push(f);
                // Nobody else holds the track any more: it was unloaded, stop working.
                w.frames() < limit && (w.frames() % 65_536 != 0 || Arc::strong_count(&out) > 1)
            });
            let error = match r {
                Ok(()) if w.frames() == 0 => Some("There is no audio in this file".into()),
                Ok(()) => None,
                Err(e) => Some(e),
            };
            w.finish(error);
        })
        .map_err(|e| e.to_string())?;
    Ok(track)
}

/// Decodes a whole file before returning.
pub fn load_now(path: &Path) -> Result<Arc<Track>, String> {
    let mut d = Decoder::open(path)?;
    let track = Track::new(d.rate, d.expected_frames);
    let mut w = Writer::new(&track);
    let limit = MAX_SECONDS * u64::from(d.rate);
    let r = d.run(|f| {
        w.push(f);
        w.frames() < limit
    });
    if w.frames() == 0 {
        return Err(r.err().unwrap_or("There is no audio in this file".into()));
    }
    w.finish(r.err());
    Ok(Arc::new(track))
}
