//! Timed lyrics: the LRC format, and looking lyrics up on LRCLIB.

use crate::net;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub t: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    /// False: words only, without times.
    pub synced: bool,
    /// "file", "tags" or "lrclib".
    pub source: String,
}

fn stamp(s: &str) -> Option<f64> {
    let (m, rest) = s.split_once(':')?;
    let m: f64 = m.trim().parse().ok()?;
    // Both [mm:ss.xx] and the older [mm:ss:xx].
    let rest = rest.replacen(':', ".", 1);
    let sec: f64 = rest.trim().parse().ok()?;
    (m >= 0.0 && sec >= 0.0).then_some(m * 60.0 + sec)
}

/// Reads LRC text. Text without any time stamps comes back as unsynced lines.
pub fn parse(text: &str, source: &str) -> Option<Lyrics> {
    let mut offset = 0.0;
    let mut lines = Vec::new();
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some(inner) = rest.strip_prefix('[') {
            let Some((tag, after)) = inner.split_once(']') else { break };
            if let Some(t) = stamp(tag) {
                times.push(t);
            } else if let Some(o) = tag.to_ascii_lowercase().strip_prefix("offset:") {
                offset = o.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
            } else if !tag.contains(':') {
                break; // "[Chorus]" is text
            }
            rest = after.trim_start();
        }
        // Word-by-word stamps <mm:ss.xx> are dropped.
        let mut clean = String::new();
        let mut r = rest;
        while let Some(i) = r.find('<') {
            clean.push_str(&r[..i]);
            match r[i..].find('>') {
                Some(j) if stamp(&r[i + 1..i + j]).is_some() => r = &r[i + j + 1..],
                _ => {
                    clean.push('<');
                    r = &r[i + 1..];
                }
            }
        }
        clean.push_str(r);
        let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        lines.extend(times.into_iter().map(|t| Line { t, text: clean.clone() }));
    }
    if !lines.is_empty() {
        for l in &mut lines {
            // A positive offset shows the words earlier.
            l.t = (l.t - offset).max(0.0);
        }
        lines.sort_by(|a, b| a.t.total_cmp(&b.t));
        return Some(Lyrics { lines, synced: true, source: source.into() });
    }
    let lines: Vec<_> = text.lines().map(|l| Line { t: 0.0, text: l.trim().into() }).collect();
    lines
        .iter()
        .any(|l| !l.text.is_empty())
        .then(|| Lyrics { lines, synced: false, source: source.into() })
}

/// Lyrics that need no internet: a .lrc file beside the song, then the song's own tags.
pub fn local(path: &Path) -> Option<Lyrics> {
    let beside = ["lrc", "LRC"].iter().find_map(|e| std::fs::read(path.with_extension(e)).ok());
    if let Some(l) = beside.and_then(|b| parse(&crate::m3u::decode(&b), "file")) {
        return Some(l);
    }
    crate::tags::lyrics(path).and_then(|t| parse(&t, "tags"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    #[serde(default)]
    synced_lyrics: Option<String>,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
}

pub const LRCLIB: &str = "https://lrclib.net";

/// Asks LRCLIB. `Ok(None)` = it does not know the song.
pub fn online(base: &str, artist: &str, title: &str, seconds: f64) -> Result<Option<Lyrics>, String> {
    if title.is_empty() || artist.is_empty() {
        return Ok(None);
    }
    let e = net::encode;
    let pick = |f: &Found| {
        f.synced_lyrics.as_deref().filter(|s| !s.trim().is_empty()).and_then(|s| parse(s, "lrclib"))
    };
    let mut plain = None;
    let url = format!("{base}/api/get?artist_name={}&track_name={}&duration={}", e(artist), e(title), seconds.round());
    let r = net::get(&url)?;
    if r.status == 200 {
        if let Ok(f) = serde_json::from_slice::<Found>(&r.body) {
            if let Some(l) = pick(&f) {
                return Ok(Some(l));
            }
            plain = f.plain_lyrics.and_then(|p| parse(&p, "lrclib"));
        }
    }
    // Remixes and edits: search, and accept only versions of about the same length.
    let url = format!("{base}/api/search?artist_name={}&track_name={}", e(artist), e(title));
    let r = net::get(&url)?;
    if r.status == 200 {
        if let Ok(all) = serde_json::from_slice::<Vec<Found>>(&r.body) {
            let near = |f: &&Found| seconds <= 0.0 || f.duration.is_some_and(|d| (d - seconds).abs() < 4.0);
            if let Some(l) = all.iter().filter(near).find_map(pick) {
                return Ok(Some(l));
            }
        }
    }
    Ok(plain)
}
