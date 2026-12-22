//! Everything the interface can ask for.

use serde::Deserialize;

use crate::state::{MixStyle, OutputSettings};

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Command {
    Play { deck: usize },
    Pause { deck: usize },
    Toggle { deck: usize },
    CueDown { deck: usize },
    CueUp { deck: usize },
    Seek { deck: usize, to: f64 },
    Pitch { deck: usize, value: f64 },
    Range { deck: usize, value: f64 },
    Bend { deck: usize, value: f64 },
    KeyLock { deck: usize, on: bool },
    Sync { deck: usize },
    LoopBeats { deck: usize, beats: f64 },
    LoopIn { deck: usize },
    LoopOut { deck: usize },
    /// Leaves the loop, or goes back into it.
    LoopExit { deck: usize },
    LoopScale { deck: usize, by: f64 },
    Touch { deck: usize, on: bool },
    Turn { deck: usize, secs: f64 },
    HotCue { deck: usize, slot: usize },
    ClearCue { deck: usize, slot: usize },
    Trim { deck: usize, value: f32 },
    Volume { deck: usize, value: f32 },
    Eq { deck: usize, band: usize, value: f32 },
    Kill { deck: usize, band: usize, on: bool },
    Filter { deck: usize, value: f32 },
    Pfl { deck: usize, on: bool },
    Crossfader { value: f32 },
    Master { value: f32 },
    CueMix { value: f32 },
    CueLevel { value: f32 },
    Duck { on: bool },
    Load {
        deck: usize,
        path: String,
        #[serde(default)]
        force: bool,
    },
    Unload {
        deck: usize,
        #[serde(default)]
        force: bool,
    },
    Automix { on: bool },
    AutomixSet {
        style: Option<MixStyle>,
        fade: Option<f32>,
        sync: Option<bool>,
        repeat: Option<bool>,
    },
    MixNow,
    QueueAdd { paths: Vec<String>, at: Option<usize> },
    QueueRemove { ids: Vec<u64> },
    QueueMove { id: u64, to: usize },
    QueueClear,
    QueueShuffle,
    SampleSet { slot: usize, path: String },
    SampleClear { slot: usize },
    SamplePlay { slot: usize },
    SampleStop { slot: usize },
    SampleGain { slot: usize, value: f32 },
    SamplerVolume { value: f32 },
    RadioPlay { url: String, name: String },
    RadioStop,
    RadioVolume { value: f32 },
    StationSave { name: String, url: String, old: Option<String> },
    StationDelete { url: String },
    AddFolder { path: String },
    RemoveFolder { path: String },
    Rescan,
    /// Files dropped on the window: folders are searched too.
    AddFiles { paths: Vec<String> },
    CrateCreate { name: String },
    CrateRename { id: i64, name: String },
    CrateDelete {
        id: i64,
        #[serde(default)]
        force: bool,
    },
    CrateAdd { id: i64, paths: Vec<String> },
    CrateRemove { id: i64, paths: Vec<String> },
    ImportPlaylist { path: String },
    Output { value: OutputSettings },
    ShiftLock { on: bool },
    LyricsOnline { on: bool },
    LyricsAgain { deck: usize },
    Controller { on: bool },
    Ui { key: String, value: serde_json::Value },
    /// Questions
    State,
    Library,
    Crate { id: i64 },
    Lyrics { deck: usize },
}

impl Command {
    /// The deck a command is about, to check it once in one place.
    pub fn deck(&self) -> Option<usize> {
        use Command::*;
        match self {
            Play { deck } | Pause { deck } | Toggle { deck } | CueDown { deck } | CueUp { deck } | Seek { deck, .. }
            | Pitch { deck, .. } | Range { deck, .. } | Bend { deck, .. } | KeyLock { deck, .. } | Sync { deck }
            | LoopBeats { deck, .. } | LoopIn { deck } | LoopOut { deck } | LoopExit { deck } | LoopScale { deck, .. }
            | Touch { deck, .. } | Turn { deck, .. } | HotCue { deck, .. } | ClearCue { deck, .. } | Trim { deck, .. }
            | Volume { deck, .. } | Eq { deck, .. } | Kill { deck, .. } | Filter { deck, .. } | Pfl { deck, .. }
            | Load { deck, .. } | Unload { deck, .. } | LyricsAgain { deck } | Lyrics { deck } => Some(*deck),
            _ => None,
        }
    }
    pub fn slot(&self) -> Option<usize> {
        use Command::*;
        match self {
            HotCue { slot, .. } | ClearCue { slot, .. } | SampleSet { slot, .. } | SampleClear { slot }
            | SamplePlay { slot } | SampleStop { slot } | SampleGain { slot, .. } => Some(*slot),
            Eq { band, .. } | Kill { band, .. } => Some(if *band < 3 { 0 } else { usize::MAX }),
            _ => None,
        }
    }
}
