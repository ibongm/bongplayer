//! Finding music on the computer and studying it in the background.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex};

use bp_engine::decode;

use crate::analysis;
use crate::app::{App, Msg};
use crate::m3u;
use crate::store::{mtime, MISSING};
use crate::tags::{self, Tags};

/// Files waiting to be analysed. Loaded decks go first, then the queue, then the library.
#[derive(Default)]
pub struct Jobs {
    list: Mutex<(VecDeque<String>, HashSet<String>)>,
    wake: Condvar,
}

impl Jobs {
    pub fn first(&self, path: &str) {
        if let Ok(mut l) = self.list.lock() {
            l.0.retain(|p| p != path);
            l.0.push_front(path.to_string());
            l.1.insert(path.to_string());
        }
        self.wake.notify_one();
    }
    pub fn add(&self, paths: impl IntoIterator<Item = String>) {
        if let Ok(mut l) = self.list.lock() {
            for p in paths {
                if l.1.insert(p.clone()) {
                    l.0.push_back(p);
                }
            }
        }
        self.wake.notify_all();
    }
    pub fn waiting(&self) -> usize {
        self.list.lock().map_or(0, |l| l.0.len())
    }
    fn take(&self, app: &App) -> Option<String> {
        let mut l = self.list.lock().ok()?;
        loop {
            if app.quit.load(Relaxed) {
                return None;
            }
            if let Some(p) = l.0.pop_front() {
                l.1.remove(&p);
                return Some(p);
            }
            l = self.wake.wait_timeout(l, std::time::Duration::from_millis(500)).ok()?.0;
        }
    }
}

pub fn start_workers(app: &Arc<App>) {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    for i in 0..(cores / 2).clamp(1, 3) {
        let app = Arc::clone(app);
        let _ = std::thread::Builder::new().name(format!("analysis-{i}")).spawn(move || {
            while let Some(p) = app.jobs.take(&app) {
                // One odd file must not stop the worker.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| study(&app, &p)));
                if r.is_err() {
                    app.mark_problem(&p, "This file could not be analysed");
                }
                app.post(Msg::Analysed(p));
            }
        });
    }
}

fn study(app: &App, path: &str) {
    let Some(info) = app.store(|s| s.track(path)).ok().flatten() else { return };
    if info.analysed {
        return;
    }
    match decode::load_now(Path::new(path)) {
        Ok(t) => {
            let a = analysis::analyse(&t, info.tag_bpm);
            let _ = app.store(|s| s.set_analysis(path, &a));
        }
        Err(e) => app.mark_problem(path, &e),
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(['.', '$']));
        // Links to folders are not followed, so a loop on disk can't trap the search.
        match e.file_type() {
            Ok(t) if t.is_dir() && depth > 0 && !hidden => walk(&p, out, depth - 1),
            Ok(t) if !t.is_dir() && !hidden && decode::is_audio(&p) => out.push(p),
            _ => {}
        }
    }
}

/// Every audio file among these paths, searching folders.
pub fn collect(paths: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths.iter().map(Path::new) {
        if p.is_dir() {
            let mut inside = Vec::new();
            walk(p, &mut inside, 32);
            inside.sort();
            out.extend(inside);
        } else if decode::is_audio(p) {
            out.push(p.to_path_buf());
        }
    }
    out
}

pub fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Reads tags of files the library does not know yet, or that changed.
pub fn add_files(app: &App, files: &[PathBuf], progress: bool) {
    let known = app.store(|s| s.known()).unwrap_or_default();
    let mut batch = Vec::new();
    let mut fresh = Vec::new();
    let total = files.len();
    for (i, f) in files.iter().enumerate() {
        if app.quit.load(Relaxed) {
            return;
        }
        let path = text(f);
        let m = mtime(f);
        if m == 0 || known.get(&path).is_some_and(|(k, missing)| *k == m && !missing) {
            continue;
        }
        batch.push((path.clone(), m, tags::read(f), String::new()));
        fresh.push(path);
        if batch.len() >= 100 {
            let _ = app.store(|s| s.put(&batch));
            batch.clear();
            if progress {
                app.post(Msg::Scanning(Some((i + 1, total))));
                app.post(Msg::LibraryChanged);
            }
        }
    }
    if !batch.is_empty() {
        let _ = app.store(|s| s.put(&batch));
    }
    if !fresh.is_empty() {
        app.jobs.add(fresh);
        app.post(Msg::LibraryChanged);
    }
}

/// Looks through all library folders for new, changed and vanished files.
pub fn rescan(app: &App) {
    let folders = app.store(|s| s.folders()).unwrap_or_default();
    app.post(Msg::Scanning(Some((0, 0))));
    let mut found = Vec::new();
    for f in &folders {
        // A folder on an unplugged drive is left as it is.
        if Path::new(f).is_dir() {
            walk(Path::new(f), &mut found, 32);
        }
    }
    let present: HashSet<String> = found.iter().map(|p| text(p)).collect();
    add_files(app, &found, true);
    let mut gone = false;
    for t in app.store(|s| s.tracks()).unwrap_or_default() {
        let root_there = folders.iter().any(|f| Path::new(&t.path).starts_with(f) && Path::new(f).is_dir());
        if root_there && !present.contains(&t.path) && t.problem != MISSING && !Path::new(&t.path).exists() {
            let _ = app.store(|s| s.set_problem(&t.path, MISSING));
            gone = true;
        } else if !t.analysed && t.problem.is_empty() {
            app.jobs.add([t.path]);
        }
    }
    if gone {
        app.post(Msg::LibraryChanged);
    }
    app.post(Msg::Scanning(None));
}

/// Reads a playlist into a new crate. Files that moved are looked for; files that can't be
/// found stay visible as missing. Returns (crate id, found, missing).
pub fn import_playlist(app: &App, file: &Path) -> Result<(i64, usize, usize), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("The playlist can't be read ({e})"))?;
    let dir = file.parent().unwrap_or(Path::new(""));
    let entries = m3u::parse(&m3u::decode(&bytes), dir);
    if entries.is_empty() {
        return Err("There are no tracks in this playlist".into());
    }
    let mut by_name: HashMap<String, String> = HashMap::new();
    let known = app.store(|s| s.known())?;
    for (p, (_, missing)) in known.clone() {
        if let (false, Some(n)) = (missing, Path::new(&p).file_name()) {
            by_name.insert(n.to_string_lossy().to_lowercase(), p);
        }
    }
    let mut roots: Vec<PathBuf> = app.store(|s| s.folders())?.into_iter().map(PathBuf::from).collect();
    roots.push(dir.to_path_buf());
    let mut paths = Vec::new();
    let (mut found, mut lost) = (Vec::new(), Vec::new());
    let mut unplugged = 0;
    for en in &entries {
        let hit = if en.path.is_file() {
            Some(en.path.clone())
        } else {
            let name = en.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            by_name.get(&name).filter(|p| Path::new(p).is_file()).map(PathBuf::from).or_else(|| moved(&en.path, &roots))
        };
        match hit {
            Some(p) => {
                paths.push(text(&p));
                found.push(p);
            }
            None => {
                let p = text(&en.path);
                let (artist, title) = match en.label.split_once(" - ") {
                    Some((a, t)) => (a.to_string(), t.to_string()),
                    None if !en.label.is_empty() => (String::new(), en.label.clone()),
                    None => tags::from_file_name(&en.path),
                };
                if known.contains_key(&p) {
                    // Keep what is known about it (cues, tempo) for when the drive is back.
                    app.store(|s| s.set_problem(&p, MISSING))?;
                    unplugged += 1;
                    paths.push(p);
                    continue;
                }
                lost.push((p.clone(), 0, Tags { title, artist, ..Default::default() }, MISSING.to_string()));
                paths.push(p);
            }
        }
    }
    add_files(app, &found, true);
    app.store(|s| s.put(&lost))?;
    let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or("Playlist".into());
    let id = app.store(|s| s.create_crate(&name))?;
    app.store(|s| s.crate_add(id, &paths))?;
    Ok((id, found.len(), lost.len() + unplugged))
}

/// The same end of the path below one of the known folders ("…/80s/x.mp3" on another drive).
fn moved(p: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let parts: Vec<_> = p.components().filter(|c| matches!(c, std::path::Component::Normal(_))).collect();
    for keep in (1..=parts.len().min(5)).rev() {
        let tail: PathBuf = parts[parts.len() - keep..].iter().collect();
        if let Some(hit) = roots.iter().map(|r| r.join(&tail)).find(|c| c.is_file()) {
            return Some(hit);
        }
    }
    None
}
