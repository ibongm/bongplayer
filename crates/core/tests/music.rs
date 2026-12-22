//! Tempo, key, playlists, lyrics files and hot-cue storage.
mod common;
use common::*;

use bp_core::analysis::{analyse, camelot, COLUMNS};
use bp_core::{lyrics, m3u, store::Store, tags};
use bp_engine::Track;
use std::path::{Path, PathBuf};

fn track(x: &[f32]) -> Track {
    Track::from_frames(SR as u32, &x.iter().map(|v| [*v; 2]).collect::<Vec<_>>())
}

const AM: &[&[i32]] = &[&[57, 60, 64], &[62, 65, 69], &[64, 68, 71], &[57, 60, 64]]; // Am Dm E Am
const G: &[&[i32]] = &[&[55, 59, 62], &[60, 64, 67], &[62, 66, 69], &[55, 59, 62]]; // G C D G
const FSM: &[&[i32]] = &[&[54, 57, 61], &[59, 62, 66], &[61, 65, 68], &[54, 57, 61]]; // F#m Bm C# F#m

#[test]
fn tempo_and_beat_grid() {
    for (bpm, first) in [(82.0, 0.3), (95.5, 0.1), (100.0, 0.5), (117.3, 0.2), (124.0, 0.05), (128.0, 0.33), (140.0, 0.4), (174.0, 0.21)] {
        let a = analyse(&track(&song(bpm, first, 60.0, AM)), None);
        assert!((a.bpm - bpm).abs() < 0.06, "{bpm}: found {}", a.bpm);
        // The grid must still sit on the kick at the end of the song.
        let beat = 60.0 / a.bpm;
        for t in [first, first + (50.0 / (60.0 / bpm)).floor() * 60.0 / bpm] {
            let off = (t - a.first_beat).rem_euclid(beat);
            let off = off.min(beat - off);
            assert!(off < 0.02, "{bpm}: grid is {off:.3} s off at {t:.1} s");
        }
    }
}

#[test]
fn tempo_of_full_length_songs_is_exact() {
    for bpm in [96.0, 118.4, 124.0, 126.0, 128.0, 130.0, 174.0] {
        let a = analyse(&track(&song(bpm, 0.15, 230.0, AM)), None);
        assert!((a.bpm - bpm).abs() < 0.03, "{bpm}: found {}", a.bpm);
    }
}

#[test]
fn a_tag_settles_half_or_double_tempo() {
    let x = track(&song(87.0, 0.2, 40.0, AM));
    assert!((analyse(&x, Some(174.0)).bpm - 174.0).abs() < 0.2);
    assert!((analyse(&x, Some(87.0)).bpm - 87.0).abs() < 0.1);
    // A nonsense tag changes nothing.
    assert!((analyse(&x, Some(133.0)).bpm - analyse(&x, None).bpm).abs() < 0.01);
}

#[test]
fn keys_in_camelot() {
    assert_eq!((camelot(9, true), camelot(0, false)), ("8A".into(), "8B".into()));
    assert_eq!((camelot(4, true), camelot(7, false), camelot(5, false), camelot(11, false)), ("9A".into(), "9B".into(), "7B".into(), "1B".into()));
    for (chords, want) in [(AM, "8A"), (G, "9B"), (FSM, "11A")] {
        assert_eq!(analyse(&track(&song(120.0, 0.0, 40.0, chords)), None).key, want);
    }
}

#[test]
fn silence_at_the_ends_is_found_and_the_picture_has_the_right_size() {
    let mut x = vec![0.0; SR * 2];
    x.extend(song(120.0, 0.0, 20.0, AM));
    x.extend(vec![0.0; SR * 3]);
    let a = analyse(&track(&x), None);
    assert!((a.start - 2.0).abs() < 0.05 && (a.end - 22.0).abs() < 0.3, "{} {}", a.start, a.end);
    assert_eq!(a.wave.len(), 25 * COLUMNS as usize * 3);
    assert!(a.wave[..300].iter().all(|v| *v == 0) && a.wave.iter().max() > Some(&100));
}

#[test]
fn odd_material_gives_no_answer_instead_of_a_wrong_one() {
    let a = analyse(&track(&vec![0.0; SR * 20]), None);
    assert_eq!((a.bpm, a.key.as_str()), (0.0, ""));
    assert_eq!(analyse(&track(&tone(440.0, 1.0)), None).bpm, 0.0);
    analyse(&track(&[]), None);
}

#[test]
fn file_names_are_understood() {
    let f = |s: &str| tags::from_file_name(Path::new(s));
    assert_eq!(f("Prljavo Kazalište - Marina.mp3"), ("Prljavo Kazalište".into(), "Marina".into()));
    assert_eq!(f("03 - Azra - Balkan.mp3"), ("Azra".into(), "Balkan".into()));
    assert_eq!(f("07. Sultans_of_Swing.mp3"), ("".into(), "Sultans of Swing".into()));
    assert_eq!(f("99 Luftballons.mp3"), ("".into(), "99 Luftballons".into()));
}

#[test]
fn virtualdj_playlist() {
    let text = "\u{feff}#EXTM3U\r\n#EXTVDJ:<time>21:04</time><artist>Daft Punk</artist><title>One More &amp; Time</title>\r\n..\\Music\\a.mp3\r\n#EXTINF:200,Azra - Balkan\r\nsub/b.mp3\r\nhttp://radio.example/x\r\n\r\n#EXTINF:1,x\r\nc.mp3\r\n";
    let e = m3u::parse(text, Path::new("/home/dj/lists"));
    let p = |s: &str| PathBuf::from(s);
    assert_eq!(e.iter().map(|e| e.path.clone()).collect::<Vec<_>>(), [p("/home/dj/Music/a.mp3"), p("/home/dj/lists/sub/b.mp3"), p("/home/dj/lists/c.mp3")]);
    assert_eq!(e[0].label, "Daft Punk - One More & Time");
    assert_eq!(e[1].label, "Azra - Balkan");
}

#[test]
fn playlist_paths_and_text_encodings() {
    assert_eq!(m3u::resolve("file:///home/x/%C5%A0est%20minuta.mp3", Path::new("/l")), PathBuf::from("/home/x/Šest minuta.mp3"));
    // Windows-1250, as older programs in this region write it.
    assert_eq!(m3u::decode(b"Pjesma za \x8Aibenik \xE8\xE6\x9E"), "Pjesma za Šibenik čćž");
    assert_eq!(m3u::decode("čćžšđ".as_bytes()), "čćžšđ");
    #[cfg(windows)]
    {
        let r = |s: &str| m3u::resolve(s, Path::new("D:\\Lists\\2026"));
        assert_eq!(r("C:/Music/a.mp3"), PathBuf::from("C:\\Music\\a.mp3"));
        assert_eq!(r("C:\\Music\\a.mp3"), PathBuf::from("C:\\Music\\a.mp3"));
        assert_eq!(r("..\\x\\a.mp3"), PathBuf::from("D:\\Lists\\x\\a.mp3"));
        assert_eq!(r("\\Music\\a.mp3"), PathBuf::from("D:\\Music\\a.mp3"));
        assert_eq!(r("file:///C:/My%20Music/a.mp3"), PathBuf::from("C:\\My Music\\a.mp3"));
        assert_eq!(r("\\\\nas\\music\\a.mp3"), PathBuf::from("\\\\nas\\music\\a.mp3"));
    }
}

#[test]
fn lrc_files() {
    let l = lyrics::parse("[ar:Someone]\n[offset:+500]\n[00:12.50]second\n[00:10.00][01:10.00]twice\n[00:14:25] <00:14.30>word <00:14.90>by word\n[00:20.00]\n", "file").unwrap();
    assert!(l.synced);
    let got: Vec<_> = l.lines.iter().map(|x| (x.t, x.text.as_str())).collect();
    assert_eq!(got, [(9.5, "twice"), (12.0, "second"), (13.75, "word by word"), (19.5, ""), (69.5, "twice")]);
    let l = lyrics::parse("[Chorus]\njust words\n", "tags").unwrap();
    assert!(!l.synced && l.lines.len() == 2 && l.lines[0].text == "[Chorus]");
    assert!(lyrics::parse(" \n\n", "tags").is_none());
}

#[test]
fn hot_cues_belong_to_path_and_file_date() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("l.db");
    {
        let s = Store::open(&f).unwrap();
        s.set_cue("/a.mp3", 5, 0, Some(1.5)).unwrap();
        s.set_cue("/a.mp3", 5, 7, Some(9.0)).unwrap();
        s.set_cue("/a.mp3", 5, 3, Some(2.0)).unwrap();
        s.set_cue("/a.mp3", 5, 3, None).unwrap();
    }
    let s = Store::open(&f).unwrap();
    let c = s.cues("/a.mp3", 5).unwrap();
    assert_eq!((c[0], c[3], c[7]), (Some(1.5), None, Some(9.0)));
    assert_eq!(s.cues("/a.mp3", 6).unwrap(), [None; 8], "a changed file starts without cues");
}

#[test]
fn every_file_format_opens_with_its_tags() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for ext in ["mp3", "aac", "flac", "ogg", "m4a", "aiff"] {
        let p = dir.join(format!("tone.{ext}"));
        let t = bp_engine::decode::load_now(&p).unwrap_or_else(|e| panic!("{ext}: {e}"));
        let want = if ["mp3", "aac"].contains(&ext) { 4.0 } else { 1.0 };
        assert!((t.seconds() - want).abs() < 0.12, "{ext}: {} s", t.seconds());
        let peak = (10_000..20_000).map(|i| t.frame(i)[0].abs()).fold(0.0, f32::max);
        assert!(peak > 0.1 && peak < 0.4, "{ext}: {peak}");
        if want == 1.0 && ext != "aiff" {
            let g = tags::read(&p);
            assert_eq!((g.title.as_str(), g.artist.as_str()), ("Naslov", "Šime"), "{ext}");
        }
    }
}
