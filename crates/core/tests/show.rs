//! Whole evenings in fast-forward: Automix, decks, sampler, crates, controller, radio.
mod common;
use common::*;

use bp_core::commands::Command as C;
use bp_core::state::MixStyle;
use serde_json::json;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn songs(r: &Rig, n: usize, secs: f64) -> Vec<String> {
    (0..n).map(|i| r.file(&format!("music/Band - Song {i}.wav"), &song(118.0 + 2.0 * i as f64, 0.2, secs, &[&[57, 60, 64]]))).collect()
}
fn automix(r: &mut Rig, list: &[String], style: MixStyle, fade: f32) {
    r.go(C::QueueAdd { paths: list.to_vec(), at: None }).unwrap();
    let p: Vec<_> = list.iter().map(String::as_str).collect();
    r.analysed(&p);
    r.go(C::AutomixSet { style: Some(style), fade: Some(fade), sync: Some(true), repeat: None }).unwrap();
    r.go(C::Automix { on: true }).unwrap();
}

#[test]
fn automix_plays_the_queue_from_deck_to_deck_without_a_gap() {
    for style in [MixStyle::Smooth, MixStyle::BassSwap, MixStyle::Cut, MixStyle::EchoOut] {
        let mut r = Rig::new();
        let list = songs(&r, 4, 25.0);
        automix(&mut r, &list, style, 5.0);
        let mut order = Vec::new();
        for _ in 0..(75.0 / 0.012) as usize {
            r.step();
            for d in 0..2 {
                let t = r.title(d);
                if r.playing(d) && order.last() != Some(&(d, t.clone())) && !order.contains(&(d, t.clone())) {
                    order.push((d, t));
                }
            }
        }
        let want: Vec<_> = (0..4).map(|i| (i % 2, format!("Song {i}"))).collect();
        assert_eq!(order, want, "{style:?}");
        assert!(r.gap() < 0.5, "{style:?}: {} s of silence", r.gap());
        assert!(r.queue().is_empty());
    }
}

#[test]
fn synced_mix_lines_up_the_beats_and_then_returns_to_normal_tempo() {
    let mut r = Rig::new();
    let list = songs(&r, 2, 60.0);
    automix(&mut r, &list, MixStyle::Smooth, 10.0);
    r.until(60.0, |r| r.playing(0) && r.playing(1));
    r.run(3.0);
    let beat = |d: usize, bpm: f64| ((r.pos(d) - 0.2) * bpm / 60.0).rem_euclid(1.0);
    let off = (beat(0, 118.0) - beat(1, 120.0) + 0.5).rem_euclid(1.0) - 0.5;
    assert!(off.abs() < 0.06, "{off} beats apart");
    let pitch = |r: &Rig| r.state()["decks"][1]["pitch"].as_f64().unwrap();
    assert!((pitch(&r) - (118.0 / 120.0 - 1.0)).abs() < 1e-3);
    r.run(20.0);
    assert_eq!(pitch(&r), 0.0);
}

#[test]
fn broken_and_missing_files_are_skipped_and_marked() {
    let mut r = Rig::new();
    let mut list = songs(&r, 2, 12.0);
    let bad = r.path("music/broken.mp3");
    std::fs::write(&bad, vec![0x55; 40_000]).unwrap();
    list.insert(1, bad.to_string_lossy().into());
    let gone = r.file("music/gone.wav", &tone(300.0, 5.0));
    list.insert(2, gone.clone());
    r.go(C::QueueAdd { paths: list, at: None }).unwrap();
    std::fs::remove_file(&gone).unwrap();
    r.go(C::AutomixSet { style: None, fade: Some(3.0), sync: None, repeat: None }).unwrap();
    r.go(C::Automix { on: true }).unwrap();
    r.until(20.0, |r| r.playing(1) && r.title(1) == "Song 1");
    r.run(1.0);
    assert!(r.gap() < 0.5);
    let lib = r.go(C::Library).unwrap();
    let t = lib["tracks"].as_array().unwrap().iter().find(|t| t["title"] == "broken").unwrap().clone();
    assert_ne!(t["problem"], "", "shown in red with the reason");
    assert!(r.notices().iter().any(|n| n.contains("skipped")));
}

#[test]
fn a_silent_track_does_not_mean_a_silent_room() {
    let mut r = Rig::new();
    let mut x = tone(300.0, 4.0);
    x.extend(vec![0.0; SR * 60]);
    x.extend(tone(300.0, 4.0)); // so the silence is inside, not at the end
    let list = vec![r.file("a.wav", &x), r.file("b.wav", &tone(500.0, 30.0))];
    automix(&mut r, &list, MixStyle::Smooth, 3.0);
    r.until(15.0, |r| r.playing(1));
    r.run(2.0);
    assert!(r.gap() < 7.5, "{}", r.gap());
    assert!(r.notices().iter().any(|n| n.contains("silent")));
}

#[test]
fn a_deck_the_dj_plays_is_left_alone() {
    let mut r = Rig::new();
    let mine = r.file("mine.wav", &song(125.0, 0.0, 40.0, &[]));
    r.load(0, &mine);
    r.analysed(&[&mine]);
    r.go(C::Play { deck: 0 }).unwrap();
    r.go(C::Pitch { deck: 0, value: 0.03 }).unwrap();
    r.go(C::Crossfader { value: 0.0 }).unwrap();
    let list = songs(&r, 2, 30.0);
    automix(&mut r, &list, MixStyle::Smooth, 4.0);
    r.run(25.0);
    assert!(r.playing(0) && !r.playing(1) && r.title(0) == "mine");
    assert!((r.state()["decks"][0]["pitch"].as_f64().unwrap() - 0.03).abs() < 1e-9);
    r.until(20.0, |r| r.playing(1));
    r.run(8.0);
    assert!(r.gap() < 0.5 && r.title(1) == "Song 0");
}

#[test]
fn a_track_the_dj_prepared_is_not_thrown_out() {
    let mut r = Rig::new();
    let list = songs(&r, 3, 50.0);
    automix(&mut r, &list, MixStyle::Smooth, 4.0);
    r.run(2.0);
    assert!(r.playing(0));
    let mine = r.file("mine.wav", &tone(200.0, 40.0));
    r.load(1, &mine);
    r.run(10.0);
    assert_eq!(r.title(1), "mine");
    assert_eq!(r.queue().len(), 2);
    // But the music does not stop because of it.
    r.run(45.0);
    assert!(r.gap() < 0.5);
}

#[test]
fn repeat_and_reorder_and_mix_now() {
    let mut r = Rig::new();
    let list = songs(&r, 3, 20.0);
    automix(&mut r, &list, MixStyle::Cut, 2.0);
    r.go(C::AutomixSet { style: None, fade: None, sync: None, repeat: Some(true) }).unwrap();
    r.run(1.0);
    assert_eq!(r.queue(), [list[1].clone(), list[2].clone(), list[0].clone()]);
    // Put the last one first: the prepared deck changes with it.
    let q = r.go(C::State).unwrap()["queue"][1]["id"].as_u64().unwrap();
    r.go(C::QueueMove { id: q, to: 0 }).unwrap();
    r.run(1.0);
    assert_eq!(r.title(1), "Song 2");
    r.go(C::MixNow).unwrap();
    r.run(1.0);
    assert!(r.playing(1) && !r.playing(0));
    assert_eq!(r.queue(), [list[1].clone(), list[0].clone(), list[2].clone()]);
}

#[test]
fn pausing_automix_is_respected() {
    let mut r = Rig::new();
    let list = songs(&r, 2, 30.0);
    automix(&mut r, &list, MixStyle::Smooth, 4.0);
    r.run(3.0);
    r.go(C::Pause { deck: 0 }).unwrap();
    r.run(5.0);
    assert!(!r.playing(0) && !r.playing(1));
    r.go(C::Toggle { deck: 0 }).unwrap();
    r.run(1.0);
    assert!(r.playing(0) && !r.playing(1));
}

#[test]
fn shift_lock_protects_live_decks_and_crates() {
    let mut r = Rig::new();
    let a = r.file("a.wav", &tone(200.0, 30.0));
    let b = r.file("b.wav", &tone(300.0, 30.0));
    r.load(0, &a);
    r.go(C::Play { deck: 0 }).unwrap();
    r.run(0.1);
    let load = |force| C::Load { deck: 0, path: b.clone(), force };
    assert!(r.go(load(false)).unwrap_err().contains("Shift"));
    assert!(r.go(C::Unload { deck: 0, force: false }).is_err());
    let id = r.go(C::CrateCreate { name: "Friday".into() }).unwrap().as_i64().unwrap();
    assert!(r.go(C::CrateDelete { id, force: false }).is_err());
    r.go(load(true)).unwrap();
    r.run(0.1);
    assert_eq!(r.title(0), "b");
    r.go(C::ShiftLock { on: false }).unwrap();
    r.go(C::Play { deck: 0 }).unwrap();
    r.run(0.1);
    r.go(C::Unload { deck: 0, force: false }).unwrap();
    r.go(C::CrateDelete { id, force: false }).unwrap();
}

#[test]
fn everything_survives_a_restart() {
    let mut r = Rig::new();
    let a = r.file("Azra - Balkan.wav", &song(120.0, 0.0, 20.0, &[]));
    let s = r.file("horn.wav", &tone(900.0, 0.5));
    r.load(0, &a);
    r.go(C::Seek { deck: 0, to: 7.25 }).unwrap();
    r.run(0.05);
    r.go(C::HotCue { deck: 0, slot: 2 }).unwrap();
    r.analysed(&[&a]);
    r.go(C::QueueAdd { paths: vec![a.clone(), a.clone()], at: None }).unwrap();
    r.go(C::SampleSet { slot: 4, path: s }).unwrap();
    r.go(C::Master { value: 0.42 }).unwrap();
    r.go(C::Ui { key: "skin".into(), value: json!("silver") }).unwrap();
    let id = r.go(C::CrateCreate { name: "Ljeto".into() }).unwrap().as_i64().unwrap();
    r.go(C::CrateAdd { id, paths: vec![a.clone()] }).unwrap();
    let wave = r.app.wave(&a);
    assert!(!wave.is_empty());
    r.app.close();
    let dir = Arc::clone(&r.dir);
    drop(r);
    let mut r = Rig::with(dir, "http://127.0.0.1:9");
    r.load(1, &a);
    let st = r.state();
    assert!((st["decks"][1]["cues"][2].as_f64().unwrap() - 7.25).abs() < 0.001);
    assert_eq!(st["decks"][1]["track"]["bpm"], 120.0);
    assert_eq!(st["decks"][1]["track"]["artist"], "Azra");
    assert_eq!(st["ui"]["skin"], "silver");
    assert_eq!((st["sampler"][4]["name"].as_str(), r.queue().len()), (Some("horn"), 2));
    assert!((st["master"].as_f64().unwrap() - 0.42).abs() < 1e-6);
    assert_eq!(r.app.wave(&a), wave);
    assert_eq!(r.go(C::Crate { id }).unwrap(), json!([a]));
    std::thread::sleep(Duration::from_millis(100));
    r.run(0.1);
    r.go(C::SamplePlay { slot: 4 }).unwrap();
    r.run(0.1);
    assert!(r.heard.iter().any(|v| *v > 0.1));
}

#[test]
fn a_damaged_library_file_does_not_stop_the_music() {
    let dir = Arc::new(tempfile::tempdir().unwrap());
    std::fs::create_dir_all(dir.path().join("data")).unwrap();
    std::fs::write(dir.path().join("data/library.db"), vec![0xAB; 5000]).unwrap();
    let mut r = Rig::with(dir, "http://127.0.0.1:9");
    let a = r.file("a.wav", &tone(200.0, 5.0));
    r.load(0, &a);
    assert_eq!(r.title(0), "a");
}

#[test]
fn beat_loop_and_sync_on_the_grid() {
    let mut r = Rig::new();
    let a = r.file("a.wav", &song(120.0, 0.25, 40.0, &[]));
    let b = r.file("b.wav", &song(126.0, 0.40, 40.0, &[]));
    r.load(0, &a);
    r.load(1, &b);
    r.analysed(&[&a, &b]);
    for deck in 0..2 {
        r.go(C::Play { deck }).unwrap();
        r.run(0.37);
    }
    r.go(C::Sync { deck: 1 }).unwrap();
    r.run(4.0);
    let beat = |d: usize, bpm: f64, f: f64| ((r.pos(d) - f) * bpm / 60.0).rem_euclid(1.0);
    let off = (beat(0, 120.0, 0.25) - beat(1, 126.0, 0.40) + 0.5).rem_euclid(1.0) - 0.5;
    assert!(off.abs() < 0.04, "{off}");
    r.go(C::LoopBeats { deck: 0, beats: 4.0 }).unwrap();
    let l = r.state()["decks"][0]["loop"].clone();
    let (s, e) = (l[0].as_f64().unwrap(), l[1].as_f64().unwrap());
    assert!((e - s - 2.0).abs() < 1e-6);
    let on = ((s - 0.25) / 0.5).rem_euclid(1.0);
    assert!(on.min(1.0 - on) < 0.05, "starts on a beat");
    r.run(9.0);
    assert!(r.pos(0) >= s - 0.01 && r.pos(0) < e);
    r.go(C::LoopScale { deck: 0, by: 0.5 }).unwrap();
    r.run(3.0);
    assert!(r.pos(0) < s + 1.0);
    r.go(C::LoopExit { deck: 0 }).unwrap();
    r.run(3.0);
    assert!(r.pos(0) > e);
}

#[test]
fn playlist_import_finds_moved_files_and_shows_missing_ones() {
    let mut r = Rig::new();
    r.file("disk/80s/Falco - Jeanny.wav", &tone(200.0, 2.0));
    r.file("disk/90s/moved.wav", &tone(200.0, 2.0));
    r.go(C::AddFolder { path: r.path("disk").to_string_lossy().into() }).unwrap();
    r.until_real(10.0, |r| r.go(C::Library).unwrap()["tracks"].as_array().unwrap().len() == 2);
    let list = r.path("lists/Petak.m3u");
    std::fs::create_dir_all(list.parent().unwrap()).unwrap();
    std::fs::write(&list, "#EXTM3U\n..\\disk\\80s\\Falco - Jeanny.wav\nE:\\Stara muzika\\moved.wav\n#EXTINF:10,Azra - Nestalo\nE:\\Stara muzika\\nema.mp3\n").unwrap();
    r.go(C::ImportPlaylist { path: list.to_string_lossy().into() }).unwrap();
    r.until_real(10.0, |r| r.notices().iter().any(|n| n.contains("2 tracks, 1 not found")));
    let lib = r.go(C::Library).unwrap();
    assert_eq!(lib["crates"][0]["name"], "Petak");
    assert_eq!(lib["crates"][0]["count"], 3);
    let lost = lib["tracks"].as_array().unwrap().iter().find(|t| t["title"] == "Nestalo").unwrap();
    assert_eq!((lost["artist"].as_str(), lost["problem"].as_str()), (Some("Azra"), Some("The file is missing")));
}

#[test]
fn folders_notice_new_changed_and_deleted_files() {
    let mut r = Rig::new();
    let a = r.file("disk/a.wav", &tone(200.0, 1.0));
    let dir: String = r.path("disk").to_string_lossy().into();
    r.go(C::AddFolder { path: dir.clone() }).unwrap();
    let get = |r: &Rig, t: &str| r.go(C::Library).unwrap()["tracks"].as_array().unwrap().iter().find(|x| x["title"] == t).cloned();
    r.until_real(10.0, |r| get(r, "a").is_some_and(|t| t["analysed"] == true));
    r.file("disk/b.wav", &tone(200.0, 1.0));
    std::fs::remove_file(&a).unwrap();
    r.go(C::Rescan).unwrap();
    r.until_real(10.0, |r| get(r, "b").is_some() && get(r, "a").is_some_and(|t| t["problem"] != ""));
    r.file("disk/a.wav", &tone(200.0, 1.0));
    r.go(C::Rescan).unwrap();
    r.until_real(10.0, |r| get(r, "a").is_some_and(|t| t["problem"] == ""));
    r.go(C::RemoveFolder { path: dir }).unwrap();
    assert!(get(&r, "a").is_none());
}

#[test]
fn lyrics_come_from_lrclib_once_and_then_from_the_cache() {
    let hits = Arc::new(AtomicU32::new(0));
    let h = Arc::clone(&hits);
    let url = serve(move |path, w| {
        h.fetch_add(1, Ordering::SeqCst);
        if path.starts_with("/api/get?artist_name=Azra&track_name=Balkan&duration=10") {
            ok_json(w, json!({ "syncedLyrics": "[00:01.00] one\n[00:03.00] two", "plainLyrics": "one\ntwo", "duration": 10.0 }));
        } else {
            not_found(w);
        }
    });
    let mut r = Rig::with(Arc::new(tempfile::tempdir().unwrap()), &url);
    let a = r.file("Azra - Balkan.wav", &tone(200.0, 10.0));
    r.load(0, &a);
    let has = |r: &Rig| r.go(C::Lyrics { deck: 0 }).unwrap()["lines"][1]["text"] == "two";
    r.until_real(10.0, has);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    r.go(C::Unload { deck: 0, force: true }).unwrap();
    r.load(0, &a);
    r.until_real(10.0, has);
    assert_eq!(hits.load(Ordering::SeqCst), 1, "not asked twice");
    // A .lrc file beside the song wins, and no setting means no internet.
    r.go(C::LyricsOnline { on: false }).unwrap();
    let b = r.file("X - Y.wav", &tone(200.0, 5.0));
    std::fs::write(r.path("X - Y.lrc"), "[00:00.50]mine\n[00:01.00]two").unwrap();
    r.load(0, &b);
    r.until_real(10.0, |r| r.go(C::Lyrics { deck: 0 }).unwrap()["source"] == "file");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

const MP3: &[u8] = include_bytes!("files/tone.mp3");
const AAC: &[u8] = include_bytes!("files/tone.aac");

/// Sends a looped file the way Icecast does, with titles in between.
fn station(w: &mut dyn Write, data: &[u8], kind: &str, icy: bool, bytes: usize) {
    let head = if icy { "ICY 200 OK" } else { "HTTP/1.0 200 OK" };
    let _ = write!(w, "{head}\r\ncontent-type: {kind}\r\nicy-name: Test FM\r\nicy-metaint: 4000\r\n\r\n");
    let mut sent = 0;
    let mut all = data.iter().cycle();
    while sent < bytes {
        let part: Vec<u8> = all.by_ref().take(4000).copied().collect();
        let title = format!("StreamTitle='Pjesma {} - it's on';", 1 + sent / 100_000);
        let blocks = title.len().div_ceil(16);
        let mut meta = vec![blocks as u8];
        meta.extend(title.as_bytes());
        meta.resize(1 + blocks * 16, 0);
        if w.write_all(&part).is_err() || w.write_all(&meta).is_err() {
            return;
        }
        sent += 4000;
    }
}

#[test]
fn radio_finds_the_stream_shows_titles_and_plays() {
    let url = serve(|path, w| match path {
        "/listen.pls" => {
            let _ = write!(w, "HTTP/1.1 302 Found\r\nLocation: /real.pls\r\n\r\n");
        }
        "/real.pls" => {
            let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: audio/x-scpls\r\n\r\n[playlist]\nFile1=http://127.0.0.1:1/dead\n");
        }
        "/mp3" => station(w, MP3, "audio/mpeg", true, 10_000_000),
        "/aac" => station(w, AAC, "audio/aac", false, 10_000_000),
        "/page" => {
            let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html>");
        }
        "/hls.m3u8" => {
            let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\n\r\n#EXTM3U\n#EXT-X-VERSION:3\n");
        }
        _ => not_found(w),
    });
    let mut r = Rig::new();
    for p in ["/mp3", "/aac"] {
        r.heard.clear();
        r.go(C::RadioPlay { url: format!("{url}{p}"), name: String::new() }).unwrap();
        r.until_real(15.0, |r| r.heard.iter().rev().take(20).any(|v| *v > 0.03));
        r.run(0.2);
        let s = r.state()["radio"].clone();
        assert_eq!((s["station"].as_str(), s["status"].as_str()), (Some("Test FM"), Some("playing")));
        assert_eq!(s["title"], "Pjesma 1 - it's on");
        r.go(C::RadioStop).unwrap();
        r.run(1.0);
    }
    for (p, word) in [("/page", "web page"), ("/hls.m3u8", "HLS"), ("/nothing", "404")] {
        r.go(C::RadioPlay { url: format!("{url}{p}"), name: "x".into() }).unwrap();
        r.until_real(10.0, |r| r.state()["radio"]["message"].as_str().unwrap().contains(word));
    }
    r.go(C::RadioPlay { url: format!("{url}/listen.pls"), name: "x".into() }).unwrap();
    r.until_real(10.0, |r| r.state()["radio"]["status"] == "retrying");
}

#[test]
fn radio_reconnects_and_automix_waits_for_it() {
    let n = Arc::new(AtomicU32::new(0));
    let k = Arc::clone(&n);
    let url = serve(move |_, w| {
        // Three short connections, then nothing more.
        if k.fetch_add(1, Ordering::SeqCst) < 3 {
            station(w, MP3, "audio/mpeg", true, 60_000);
        } else {
            not_found(w);
        }
    });
    let mut r = Rig::new();
    let list = songs(&r, 3, 60.0);
    automix(&mut r, &list, MixStyle::Smooth, 4.0);
    r.run(5.0);
    assert!(r.playing(0));
    r.go(C::RadioPlay { url, name: "Test".into() }).unwrap();
    r.run(2.5);
    assert!(!r.playing(0), "Automix makes room");
    let at = r.pos(0);
    r.until_real(20.0, |r| r.heard.iter().rev().take(20).any(|v| *v > 0.03));
    assert!(!r.playing(0) && !r.playing(1), "and does not mix over the radio");
    r.until_real(30.0, |_| n.load(Ordering::SeqCst) >= 4);
    // The station is gone for good: Automix takes over by itself.
    r.until(20.0, |r| r.playing(0));
    r.run(3.0);
    assert!(r.pos(0) > at + 1.0 && *r.heard.last().unwrap() > 0.01);
    assert!(r.notices().iter().any(|n| n.contains("took over")));
}

#[test]
fn ddj_400_controls_and_lights() {
    let mut r = Rig::new();
    let a = r.file("a.wav", &tone(200.0, 60.0));
    r.load(0, &a);
    let app = Arc::clone(&r.app);
    let send = |m: &[u8]| app.midi_message(m);
    let deck = |r: &Rig, k: &str| r.state()["decks"][0][k].clone();
    send(&[0x90, 0x0B, 0x7F]);
    r.run(0.2);
    assert!(r.playing(0));
    // Fader: silent until it meets the value on screen, then it follows.
    let fader = |v: u16| {
        send(&[0xB0, 0x13, (v >> 7) as u8]);
        send(&[0xB0, 0x33, (v & 127) as u8]);
    };
    fader(4000);
    assert_eq!(deck(&r, "volume"), 1.0);
    fader(16383);
    fader(8192);
    assert!((deck(&r, "volume").as_f64().unwrap() - 0.5).abs() < 0.001);
    // EQ low, from the centre.
    for v in [8192u16, 4096] {
        send(&[0xB0, 0x0F, (v >> 7) as u8]);
        send(&[0xB0, 0x2F, 0]);
    }
    assert!((deck(&r, "eq")[0].as_f64().unwrap() + 0.5).abs() < 0.01);
    // Pads: set, jump, clear with SHIFT.
    r.go(C::Seek { deck: 0, to: 10.0 }).unwrap();
    r.run(0.1);
    send(&[0x97, 0x02, 0x7F]);
    send(&[0x97, 0x02, 0x00]);
    assert!(deck(&r, "cues")[2].as_f64().unwrap() > 9.9);
    assert!(app.desk_lights().cues[0][2] && app.desk_lights().playing[0]);
    send(&[0x98, 0x02, 0x7F]);
    assert!(deck(&r, "cues")[2].is_null());
    // Platter.
    let p = r.pos(0);
    send(&[0x90, 0x36, 0x7F]);
    for _ in 0..40 {
        send(&[0xB0, 0x22, 64 + 18]);
        r.step();
    }
    r.run(0.1);
    assert!((r.pos(0) - p - 1.8).abs() < 0.05, "40 x 18 ticks is one turn");
    send(&[0x90, 0x36, 0x00]);
    // Outer ring bends the tempo and lets go.
    send(&[0xB0, 0x21, 64 + 10]);
    r.run(0.05);
    assert!(app.shared.deck[0].speed.get() > 1.03);
    r.run(0.2);
    assert_eq!(app.shared.deck[0].speed.get(), 1.0);
    send(&[0x90, 0x54, 0x7F]);
    assert_eq!(deck(&r, "pfl"), true);
    send(&[0x96, 0x47, 0x7F]);
    let ev = r.events.lock().unwrap();
    assert!(ev.iter().any(|e| e.0 == "ui" && e.1 == json!({ "type": "loadSelected", "deck": 1, "force": false })));
}

#[test]
fn wrong_requests_are_refused_politely() {
    let r = Rig::new();
    assert!(r.app.call(json!({ "type": "play", "deck": 7 })).is_err());
    assert!(r.app.call(json!({ "type": "eq", "deck": 0, "band": 3, "value": 0 })).is_err());
    assert!(r.app.call(json!({ "type": "nonsense" })).is_err());
    assert!(r.app.call(json!({ "type": "play", "deck": 0 })).unwrap_err().contains("Load a track"));
    assert!(r.app.call(json!({ "type": "automix", "on": true })).unwrap_err().contains("queue"));
}
