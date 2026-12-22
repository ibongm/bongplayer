//! Real servers. Run by hand or by the "Live internet check":
//! cargo test -p bp-core --test internet -- --ignored --nocapture
mod common;
use common::*;

use bp_core::commands::Command as C;
use bp_core::lyrics;
use bp_core::state::Saved;

#[test]
#[ignore = "needs the internet"]
fn built_in_stations_play() {
    let mut failed = vec![];
    for st in Saved::default().stations {
        let mut r = Rig::new();
        r.go(C::RadioPlay { url: st.url.clone(), name: st.name.clone() }).unwrap();
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 25 && !r.heard.iter().any(|v| *v > 0.02) {
            r.step();
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        let ok = r.heard.iter().any(|v| *v > 0.02);
        println!("{}: {} {}", st.name, if ok { "plays" } else { "SILENT" }, r.state()["radio"]);
        if !ok {
            failed.push(st.name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "needs the internet"]
fn lrclib_answers() {
    let l = lyrics::online(lyrics::LRCLIB, "Queen", "Bohemian Rhapsody", 354.0).unwrap();
    let l = l.expect("a very well known song");
    println!("LRCLIB: synced {}, {} lines", l.synced, l.lines.len());
    assert!(l.synced && l.lines.len() > 20);
}
