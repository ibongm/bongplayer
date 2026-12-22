//! Playlists from VirtualDJ and other players (.m3u, .m3u8).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// "Artist - Title" from the playlist, for files that cannot be found.
    pub label: String,
}

/// Text in UTF-8, UTF-16, or the Central European Windows code page older programs use.
pub fn decode(bytes: &[u8]) -> String {
    if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[skip..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1250.decode(bytes).0.into_owned(),
    }
}

fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(h)) => {
                out.push(h);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn is_absolute(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('/') || s.starts_with('\\') || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// Turns one playlist line into a path: `file://` links, both slash directions, `..` parts,
/// and paths relative to the playlist's own folder.
pub fn resolve(line: &str, dir: &Path) -> PathBuf {
    let mut s = line.trim().trim_matches('"').to_string();
    if let Some(rest) = s.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let r = percent(rest);
        // file:///C:/Music → C:/Music
        let drive = r.strip_prefix('/').filter(|x| x.as_bytes().get(1) == Some(&b':'));
        s = drive.map_or(r.clone(), str::to_string);
    }
    let abs = is_absolute(&s);
    let rooted = abs && (s.starts_with('\\') || s.starts_with('/')) && !s.starts_with("\\\\") && !s.starts_with("//");
    let s = if cfg!(windows) { s.replace('/', "\\") } else { s.replace('\\', "/") };
    let full = if abs && !(rooted && cfg!(windows)) {
        PathBuf::from(s)
    } else if rooted {
        // "\Music\x.mp3": same drive as the playlist.
        let drive: PathBuf = dir.components().take(1).collect();
        drive.join(s)
    } else {
        dir.join(s)
    };
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

pub fn parse(text: &str, dir: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut label = String::new();
    let field = |s: &str, name: &str| {
        let a = s.find(&format!("<{name}>"))? + name.len() + 2;
        let b = s[a..].find(&format!("</{name}>"))? + a;
        Some(s[a..b].replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">"))
    };
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(x) = line.strip_prefix("#EXTVDJ:") {
            // VirtualDJ: <artist>…</artist><title>…</title>
            let (a, t) = (field(x, "artist").unwrap_or_default(), field(x, "title").unwrap_or_default());
            label = if a.is_empty() { t } else { format!("{a} - {t}") };
        } else if let Some(x) = line.strip_prefix("#EXTINF:") {
            if let Some((_, name)) = x.split_once(',').filter(|_| label.is_empty()) {
                label = name.trim().to_string();
            }
        } else if line.is_empty() || line.starts_with('#') {
        } else if line.contains("://") && !line.starts_with("file://") {
            label.clear(); // internet streams belong in Radio
        } else {
            out.push(Entry { path: resolve(line, dir), label: std::mem::take(&mut label) });
        }
    }
    out
}
