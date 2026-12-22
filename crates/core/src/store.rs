//! Everything that survives a restart, in one SQLite file: tags, analysis, hot cues, crates,
//! lyrics and settings.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

use crate::analysis::{self, Analysis};
use crate::lyrics::Lyrics;
use crate::tags::Tags;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackInfo {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: f64,
    pub bpm: f64,
    pub key: String,
    pub first_beat: f64,
    pub start: f64,
    pub end: f64,
    pub analysed: bool,
    /// Empty when the file is fine, otherwise the reason it can't be played.
    pub problem: String,
    #[serde(skip)]
    pub mtime: i64,
    #[serde(skip)]
    pub tag_bpm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CrateInfo {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

pub struct Store {
    db: Connection,
}

type R<T> = Result<T, String>;
fn e(x: rusqlite::Error) -> String {
    format!("The library file has a problem: {x}")
}

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS tracks(
  path TEXT PRIMARY KEY, mtime INTEGER NOT NULL, title TEXT NOT NULL, artist TEXT NOT NULL,
  album TEXT NOT NULL, seconds REAL NOT NULL, tag_bpm REAL, problem TEXT NOT NULL DEFAULT '',
  analysis INTEGER NOT NULL DEFAULT 0, bpm REAL NOT NULL DEFAULT 0, first_beat REAL NOT NULL DEFAULT 0,
  key TEXT NOT NULL DEFAULT '', start REAL NOT NULL DEFAULT 0, end REAL NOT NULL DEFAULT 0) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS waves(path TEXT PRIMARY KEY, data BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS cues(path TEXT NOT NULL, mtime INTEGER NOT NULL, slot INTEGER NOT NULL,
  at REAL NOT NULL, PRIMARY KEY(path, mtime, slot)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS crates(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS crate_items(crate INTEGER NOT NULL REFERENCES crates(id) ON DELETE CASCADE,
  path TEXT NOT NULL, pos INTEGER NOT NULL, PRIMARY KEY(crate, path)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS folders(path TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS lyrics(path TEXT PRIMARY KEY, mtime INTEGER NOT NULL, data TEXT NOT NULL,
  asked INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS settings(k TEXT PRIMARY KEY, v TEXT NOT NULL) WITHOUT ROWID;
";

const COLS: &str = "path,mtime,title,artist,album,seconds,tag_bpm,problem,analysis,bpm,first_beat,key,start,end";

fn row(r: &rusqlite::Row) -> rusqlite::Result<TrackInfo> {
    Ok(TrackInfo {
        path: r.get(0)?,
        mtime: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album: r.get(4)?,
        seconds: r.get(5)?,
        tag_bpm: r.get(6)?,
        problem: r.get(7)?,
        analysed: r.get::<_, i64>(8)? == analysis::VERSION,
        bpm: r.get(9)?,
        first_beat: r.get(10)?,
        key: r.get(11)?,
        start: r.get(12)?,
        end: r.get(13)?,
    })
}

/// Modification time in milliseconds; 0 if the file is not there.
pub fn mtime(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

pub const MISSING: &str = "The file is missing";

impl Store {
    pub fn open(file: &Path) -> R<Self> {
        let db = Connection::open(file).map_err(e)?;
        Self::init(db)
    }
    pub fn memory() -> R<Self> {
        Self::init(Connection::open_in_memory().map_err(e)?)
    }
    fn init(db: Connection) -> R<Self> {
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=3000;")
            .map_err(e)?;
        db.execute_batch(SCHEMA).map_err(e)?;
        Ok(Self { db })
    }

    pub fn tracks(&self) -> R<Vec<TrackInfo>> {
        let mut q = self.db.prepare(&format!("SELECT {COLS} FROM tracks")).map_err(e)?;
        let r = q.query_map([], row).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }
    pub fn track(&self, path: &str) -> R<Option<TrackInfo>> {
        self.db
            .prepare_cached(&format!("SELECT {COLS} FROM tracks WHERE path=?1"))
            .map_err(e)?
            .query_row([path], row)
            .optional()
            .map_err(e)
    }
    pub fn known(&self) -> R<HashMap<String, (i64, bool)>> {
        let mut q = self.db.prepare("SELECT path,mtime,problem FROM tracks").map_err(e)?;
        let r = q
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get::<_, String>(2)? == MISSING))))
            .map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }

    /// Adds or refreshes files. If a file changed, its old analysis is dropped.
    pub fn put(&mut self, items: &[(String, i64, Tags, String)]) -> R<()> {
        let tx = self.db.transaction().map_err(e)?;
        {
            let mut q = tx
                .prepare_cached(
                    "INSERT INTO tracks(path,mtime,title,artist,album,seconds,tag_bpm,problem) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                     ON CONFLICT(path) DO UPDATE SET
                       analysis=CASE WHEN mtime=excluded.mtime THEN analysis ELSE 0 END,
                       mtime=excluded.mtime, title=excluded.title, artist=excluded.artist, album=excluded.album,
                       seconds=CASE WHEN excluded.seconds>0 THEN excluded.seconds ELSE seconds END,
                       tag_bpm=excluded.tag_bpm, problem=excluded.problem",
                )
                .map_err(e)?;
            for (p, m, t, problem) in items {
                q.execute(params![p, m, t.title, t.artist, t.album, t.seconds, t.bpm, problem]).map_err(e)?;
            }
        }
        tx.commit().map_err(e)
    }

    pub fn set_analysis(&mut self, path: &str, a: &Analysis) -> R<()> {
        let tx = self.db.transaction().map_err(e)?;
        tx.execute(
            "UPDATE tracks SET analysis=?2,seconds=?3,bpm=?4,first_beat=?5,key=?6,start=?7,end=?8,problem='' WHERE path=?1",
            params![path, analysis::VERSION, a.seconds, a.bpm, a.first_beat, a.key, a.start, a.end],
        )
        .map_err(e)?;
        tx.execute("INSERT OR REPLACE INTO waves(path,data) VALUES(?1,?2)", params![path, a.wave]).map_err(e)?;
        tx.commit().map_err(e)
    }
    pub fn wave(&self, path: &str) -> R<Option<Vec<u8>>> {
        self.db.query_row("SELECT data FROM waves WHERE path=?1", [path], |r| r.get(0)).optional().map_err(e)
    }
    pub fn set_problem(&self, path: &str, why: &str) -> R<()> {
        self.db.execute("UPDATE tracks SET problem=?2 WHERE path=?1", params![path, why]).map(|_| ()).map_err(e)
    }

    pub fn folders(&self) -> R<Vec<String>> {
        let mut q = self.db.prepare("SELECT path FROM folders ORDER BY path").map_err(e)?;
        let r = q.query_map([], |r| r.get(0)).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }
    pub fn add_folder(&self, p: &str) -> R<()> {
        self.db.execute("INSERT OR IGNORE INTO folders VALUES(?1)", [p]).map(|_| ()).map_err(e)
    }
    /// Forgets a folder. Its tracks leave the library unless a crate or another folder has them.
    pub fn remove_folder(&mut self, p: &str) -> R<()> {
        self.db.execute("DELETE FROM folders WHERE path=?1", [p]).map_err(e)?;
        let rest = self.folders()?;
        let inside = |path: &str, dir: &str| Path::new(path).starts_with(dir);
        let mut in_crate: std::collections::HashSet<String> = Default::default();
        {
            let mut q = self.db.prepare("SELECT DISTINCT path FROM crate_items").map_err(e)?;
            for x in q.query_map([], |r| r.get(0)).map_err(e)? {
                in_crate.insert(x.map_err(e)?);
            }
        }
        let gone: Vec<String> = self
            .known()?
            .into_keys()
            .filter(|t| inside(t, p) && !rest.iter().any(|d| inside(t, d)) && !in_crate.contains(t))
            .collect();
        let tx = self.db.transaction().map_err(e)?;
        for g in gone {
            tx.execute("DELETE FROM tracks WHERE path=?1", [&g]).map_err(e)?;
            tx.execute("DELETE FROM waves WHERE path=?1", [&g]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn crates(&self) -> R<Vec<CrateInfo>> {
        let mut q = self
            .db
            .prepare("SELECT id,name,(SELECT count(*) FROM crate_items WHERE crate=id) FROM crates ORDER BY name COLLATE NOCASE")
            .map_err(e)?;
        let r = q.query_map([], |r| Ok(CrateInfo { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? })).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }
    pub fn create_crate(&self, name: &str) -> R<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Give the crate a name".into());
        }
        self.db.execute("INSERT INTO crates(name) VALUES(?1)", [name]).map_err(e)?;
        Ok(self.db.last_insert_rowid())
    }
    pub fn rename_crate(&self, id: i64, name: &str) -> R<()> {
        if name.trim().is_empty() {
            return Err("Give the crate a name".into());
        }
        self.db.execute("UPDATE crates SET name=?2 WHERE id=?1", params![id, name.trim()]).map(|_| ()).map_err(e)
    }
    pub fn delete_crate(&self, id: i64) -> R<()> {
        self.db.execute("DELETE FROM crates WHERE id=?1", [id]).map(|_| ()).map_err(e)
    }
    pub fn crate_paths(&self, id: i64) -> R<Vec<String>> {
        let mut q = self.db.prepare("SELECT path FROM crate_items WHERE crate=?1 ORDER BY pos").map_err(e)?;
        let r = q.query_map([id], |r| r.get(0)).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }
    /// Returns how many were new.
    pub fn crate_add(&mut self, id: i64, paths: &[String]) -> R<usize> {
        let tx = self.db.transaction().map_err(e)?;
        let mut pos: i64 = tx
            .query_row("SELECT coalesce(max(pos),0) FROM crate_items WHERE crate=?1", [id], |r| r.get(0))
            .map_err(e)?;
        let mut n = 0;
        for p in paths {
            pos += 1;
            n += tx.execute("INSERT OR IGNORE INTO crate_items VALUES(?1,?2,?3)", params![id, p, pos]).map_err(e)?;
        }
        tx.commit().map_err(e)?;
        Ok(n)
    }
    pub fn crate_remove(&mut self, id: i64, paths: &[String]) -> R<()> {
        let tx = self.db.transaction().map_err(e)?;
        for p in paths {
            tx.execute("DELETE FROM crate_items WHERE crate=?1 AND path=?2", params![id, p]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    /// Hot cues belong to a path and its modification time.
    pub fn cues(&self, path: &str, mtime: i64) -> R<[Option<f64>; 8]> {
        let mut out = [None; 8];
        let mut q = self.db.prepare_cached("SELECT slot,at FROM cues WHERE path=?1 AND mtime=?2").map_err(e)?;
        let r = q.query_map(params![path, mtime], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?))).map_err(e)?;
        for x in r {
            let (s, at) = x.map_err(e)?;
            if let Some(o) = out.get_mut(s as usize) {
                *o = Some(at);
            }
        }
        Ok(out)
    }
    pub fn set_cue(&self, path: &str, mtime: i64, slot: usize, at: Option<f64>) -> R<()> {
        match at {
            Some(t) => self.db.execute("INSERT OR REPLACE INTO cues VALUES(?1,?2,?3,?4)", params![path, mtime, slot as i64, t]),
            None => self.db.execute("DELETE FROM cues WHERE path=?1 AND mtime=?2 AND slot=?3", params![path, mtime, slot as i64]),
        }
        .map(|_| ())
        .map_err(e)
    }

    /// `Some(None)` = already asked, nothing found.
    pub fn lyrics(&self, path: &str, mtime: i64, now: i64) -> R<Option<Option<Lyrics>>> {
        let r: Option<(String, i64)> = self
            .db
            .query_row("SELECT data,asked FROM lyrics WHERE path=?1 AND mtime=?2", params![path, mtime], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(e)?;
        const TWO_WEEKS: i64 = 14 * 86_400;
        Ok(match r {
            Some((d, _)) if !d.is_empty() => Some(serde_json::from_str(&d).ok()),
            Some((_, asked)) if now - asked < TWO_WEEKS => Some(None),
            _ => None,
        })
    }
    pub fn set_lyrics(&self, path: &str, mtime: i64, l: Option<&Lyrics>, now: i64) -> R<()> {
        let d = l.and_then(|l| serde_json::to_string(l).ok()).unwrap_or_default();
        self.db.execute("INSERT OR REPLACE INTO lyrics VALUES(?1,?2,?3,?4)", params![path, mtime, d, now]).map(|_| ()).map_err(e)
    }

    pub fn setting<T: DeserializeOwned>(&self, k: &str) -> Option<T> {
        let s: String = self.db.query_row("SELECT v FROM settings WHERE k=?1", [k], |r| r.get(0)).ok()?;
        serde_json::from_str(&s).ok()
    }
    pub fn set_setting<T: Serialize>(&self, k: &str, v: &T) -> R<()> {
        let s = serde_json::to_string(v).map_err(|x| x.to_string())?;
        self.db.execute("INSERT OR REPLACE INTO settings VALUES(?1,?2)", params![k, s]).map(|_| ()).map_err(e)
    }
}
