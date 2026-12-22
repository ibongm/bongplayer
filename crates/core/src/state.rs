//! What the screen shows. These structures are sent to the interface as they are.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

use bp_engine::output::{Config, Mode};
use bp_engine::{Style, Track};

use crate::lyrics::Lyrics;
use crate::store::TrackInfo;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deck {
    pub track: Option<TrackInfo>,
    /// Name of the file being opened.
    pub loading: Option<String>,
    pub error: Option<String>,
    /// Loaded and controlled by Automix.
    pub auto: bool,
    pub pitch: f64,
    pub range: f64,
    pub key_lock: bool,
    pub synced: bool,
    /// Decibels.
    pub trim: f32,
    pub volume: f32,
    /// Low, mid, high: −1…1.
    pub eq: [f32; 3],
    pub kill: [bool; 3],
    pub filter: f32,
    pub pfl: bool,
    pub cues: [Option<f64>; 8],
    #[serde(rename = "loop")]
    pub looping: Option<(f64, f64)>,
    pub loop_on: bool,
    pub loop_in: Option<f64>,
    #[serde(skip)]
    pub audio: Option<Arc<Track>>,
    #[serde(skip)]
    pub pending: Option<u64>,
    #[serde(skip)]
    pub load_id: u64,
    #[serde(skip)]
    pub lyrics: Option<Lyrics>,
    #[serde(skip)]
    pub checked: bool,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            track: None,
            loading: None,
            error: None,
            auto: false,
            pitch: 0.0,
            range: 0.08,
            key_lock: true,
            synced: false,
            trim: 0.0,
            volume: 1.0,
            eq: [0.0; 3],
            kill: [false; 3],
            filter: 0.0,
            pfl: false,
            cues: [None; 8],
            looping: None,
            loop_on: false,
            loop_in: None,
            audio: None,
            pending: None,
            load_id: 0,
            lyrics: None,
            checked: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MixStyle {
    #[default]
    Smooth,
    BassSwap,
    Cut,
    EchoOut,
}
impl From<MixStyle> for Style {
    fn from(s: MixStyle) -> Self {
        match s {
            MixStyle::Smooth => Style::Smooth,
            MixStyle::BassSwap => Style::BassSwap,
            MixStyle::Cut => Style::Cut,
            MixStyle::EchoOut => Style::EchoOut,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutomixSettings {
    pub style: MixStyle,
    /// Length of the mix in seconds.
    pub fade: f32,
    /// Match the tempo of the next track.
    pub sync: bool,
    /// Played tracks go to the end of the queue.
    pub repeat: bool,
}
impl Default for AutomixSettings {
    fn default() -> Self {
        Self { style: MixStyle::Smooth, fade: 8.0, sync: true, repeat: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutMode {
    #[default]
    Single,
    Split,
    FourChannel,
    TwoCards,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutputSettings {
    pub mode: OutMode,
    pub master: Option<String>,
    pub cue: Option<String>,
}
impl From<&OutputSettings> for Config {
    fn from(o: &OutputSettings) -> Self {
        let mode = match o.mode {
            OutMode::Single => Mode::Single,
            OutMode::Split => Mode::Split,
            OutMode::FourChannel => Mode::FourChannel,
            OutMode::TwoCards => Mode::TwoCards,
        };
        Config { mode, master: o.master.clone(), cue: o.cue.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Slot {
    pub path: Option<String>,
    pub name: String,
    /// Decibels.
    pub gain: f32,
    #[serde(skip_deserializing)]
    pub error: Option<String>,
    #[serde(skip)]
    pub audio: Option<Arc<Track>>,
}

/// Settings and working state written to the library file.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub master: f32,
    pub cue_mix: f32,
    pub cue_level: f32,
    pub sampler_volume: f32,
    pub radio_volume: f32,
    pub automix: AutomixSettings,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<String>,
    pub sampler: Vec<Slot>,
    pub stations: Vec<Station>,
    pub output: OutputSettings,
    pub shift_lock: bool,
    pub lyrics_online: bool,
    pub controller: bool,
    pub range: [f64; 2],
    pub key_lock: [bool; 2],
    /// The interface's own choices: skin, layout, columns.
    pub ui: BTreeMap<String, serde_json::Value>,
}

impl Default for Saved {
    fn default() -> Self {
        let st = |n: &str, u: &str| Station { name: n.into(), url: u.into() };
        Self {
            master: 0.9,
            cue_mix: 0.0,
            cue_level: 0.7,
            sampler_volume: 1.0,
            radio_volume: 0.9,
            automix: Default::default(),
            queue: Vec::new(),
            sampler: vec![Slot::default(); 8],
            stations: vec![
                st("Bravo!", "https://relay1.social3.hr/radio/8310/radio.mp3"),
                st("Radio Dalmacija", "http://shoutcast.pondi.hr:8000/listen.pls"),
            ],
            output: Default::default(),
            shift_lock: true,
            lyrics_online: true,
            controller: true,
            range: [0.08; 2],
            key_lock: [true; 2],
            ui: Default::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RadioState {
    pub on: bool,
    pub url: String,
    pub station: String,
    pub title: String,
    /// "connecting", "playing", "retrying" or "failed".
    pub status: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct QueueItem {
    pub id: u64,
    pub path: String,
}
