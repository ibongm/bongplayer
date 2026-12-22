//! Title, artist and lyrics from a file's tags, with the file name as a fallback.

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{Accessor, ItemKey};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: f64,
    pub bpm: Option<f64>,
}

/// "Artist - Title.mp3" → (artist, title). A leading track number is dropped.
pub fn from_file_name(path: &Path) -> (String, String) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().replace('_', " ")).unwrap_or_default();
    let stem = stem.trim();
    let digits = stem.chars().take_while(char::is_ascii_digit).count();
    let rest = stem[digits..].trim_start();
    let numbered = (1..=3).contains(&digits) && rest.starts_with(['.', '-', ')']);
    let stem = if numbered { rest[1..].trim_start() } else { stem };
    match stem.split_once(" - ").or_else(|| stem.split_once(" – ")) {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (a.trim().into(), t.trim().into()),
        _ => (String::new(), stem.into()),
    }
}

fn open(path: &Path) -> Option<lofty::file::TaggedFile> {
    // A strange tag must never take the program down.
    std::panic::catch_unwind(|| lofty::read_from_path(path).ok()).ok().flatten()
}

pub fn read(path: &Path) -> Tags {
    let mut t = Tags::default();
    if let Some(f) = open(path) {
        t.seconds = f.properties().duration().as_secs_f64();
        if let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) {
            let clean = |s: Option<std::borrow::Cow<'_, str>>| s.map(|s| s.replace('\0', " / ").trim().to_string()).unwrap_or_default();
            t.title = clean(tag.title());
            t.artist = clean(tag.artist());
            t.album = clean(tag.album());
            t.bpm = [ItemKey::Bpm, ItemKey::IntegerBpm]
                .iter()
                .find_map(|k| tag.get_string(*k))
                .and_then(|s| s.trim().replace(',', ".").parse::<f64>().ok())
                .filter(|b| *b > 30.0);
        }
    }
    let (artist, title) = from_file_name(path);
    if t.title.is_empty() {
        t.title = title;
        if t.artist.is_empty() {
            t.artist = artist;
        }
    }
    t
}

/// Lyrics text stored inside the file.
pub fn lyrics(path: &Path) -> Option<String> {
    let f = open(path)?;
    let text = f
        .tags()
        .iter()
        .flat_map(|t| [t.get_string(ItemKey::Lyrics), t.get_string(ItemKey::UnsyncLyrics)])
        .flatten()
        .map(str::to_string)
        .find(|s| !s.trim().is_empty());
    text
}
