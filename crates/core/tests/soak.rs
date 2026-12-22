//! A whole working day in fast-forward:
//! cargo test --release -p bp-core --test soak -- --ignored --nocapture
//! SOAK_HOURS and SOAK_MUSIC (a folder) can be set; without music it makes its own.
mod common;
use common::*;

use bp_core::commands::Command as C;
use bp_core::state::MixStyle;

fn memory_mb() -> f64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<f64>().ok())
        .map_or(0.0, |p| p * 4096.0 / 1e6)
}

#[test]
#[ignore = "takes minutes"]
fn a_long_shift_without_silence() {
    let hours: f64 = std::env::var("SOAK_HOURS").ok().and_then(|h| h.parse().ok()).unwrap_or(12.0);
    let mut r = Rig::new();
    let list: Vec<String> = match std::env::var("SOAK_MUSIC") {
        Ok(d) => bp_core::library::collect(&[d]).iter().map(|p| p.to_string_lossy().into()).collect(),
        Err(_) => (0..12).map(|i| r.file(&format!("Band - Song {i}.wav"), &song(90.0 + 7.0 * i as f64, 0.3, 200.0, &[&[57, 60, 64]]))).collect(),
    };
    r.go(C::QueueAdd { paths: list.clone(), at: None }).unwrap();
    r.go(C::AutomixSet { style: None, fade: Some(10.0), sync: Some(true), repeat: Some(true) }).unwrap();
    r.go(C::Automix { on: true }).unwrap();
    let (mut worst, mut base) = (0.0f64, 0.0);
    let styles = [MixStyle::Smooth, MixStyle::BassSwap, MixStyle::Cut, MixStyle::EchoOut];
    for q in 0..(hours * 4.0) as usize {
        r.go(C::AutomixSet { style: Some(styles[q % 4]), fade: Some(4.0 + (q % 5) as f32 * 4.0), sync: None, repeat: None }).unwrap();
        if q % 3 == 1 {
            r.go(C::MixNow).unwrap();
        }
        r.run(900.0);
        worst = worst.max(r.gap());
        r.heard.clear();
        if q == 3 {
            base = memory_mb();
        }
        assert!(r.state()["automix"]["on"].as_bool().unwrap(), "stopped after {} h", (q + 1) as f64 / 4.0);
    }
    println!("{hours} h: longest silence {worst:.2} s, memory {base:.0} MB after 1 h, {:.0} MB at the end", memory_mb());
    println!("messages: {:?}", r.notices());
    assert!(worst < 1.0);
    assert!(memory_mb() < base + 150.0, "memory grows");
}
