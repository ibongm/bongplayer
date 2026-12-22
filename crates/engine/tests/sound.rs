//! Checks the sound itself, by rendering without a sound card and measuring the result.

use bp_engine::deck::{Deck, BLOCK};
use bp_engine::dsp::{crossfade, Eq, Filter, Limiter};
use bp_engine::engine::{render_offline, DUCK_LEVEL};
use bp_engine::output::{place, Follower, Mode};
use bp_engine::{new_engine, Cmd, Engine, Live, Remote, Style, Track, Transition};
use std::f64::consts::PI;
use std::sync::Arc;

const SR: u32 = 48_000;

fn sine(rate: u32, hz: f64, secs: f64, amp: f64) -> Arc<Track> {
    let n = (secs * f64::from(rate)) as usize;
    let f: Vec<_> = (0..n)
        .map(|i| [(amp * (2.0 * PI * hz * i as f64 / f64::from(rate)).sin()) as f32; 2])
        .collect();
    Arc::new(Track::from_frames(rate, &f))
}
/// Silence with a single full-scale click at each given second.
fn clicks(rate: u32, secs: f64, at: &[f64]) -> Arc<Track> {
    let mut f = vec![[0.0f32; 2]; (secs * f64::from(rate)) as usize];
    for t in at {
        f[(t * f64::from(rate)).round() as usize] = [0.9; 2];
    }
    Arc::new(Track::from_frames(rate, &f))
}
fn rms(x: &[[f32; 2]]) -> f64 {
    (x.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}
fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}
/// Strength of one frequency.
fn tone(x: &[[f32; 2]], hz: f64) -> f64 {
    let (mut s, mut c) = (0.0, 0.0);
    for (i, f) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / x.len() as f64).cos();
        let p = 2.0 * PI * hz * i as f64 / f64::from(SR);
        s += w * f64::from(f[0]) * p.sin();
        c += w * f64::from(f[0]) * p.cos();
    }
    (s * s + c * c).sqrt() * 4.0 / x.len() as f64
}
fn peak_freq(x: &[[f32; 2]], around: f64) -> f64 {
    let mut best = (0.0, 0.0);
    for i in -400..=400 {
        let f = around * (1.0 + f64::from(i) / 4000.0);
        let t = tone(x, f);
        if t > best.0 {
            best = (t, f);
        }
    }
    best.1
}
fn setup(a: Option<Arc<Track>>, b: Option<Arc<Track>>) -> (Engine, Remote) {
    let (mut e, mut r) = new_engine(SR);
    for (deck, t) in [a, b].into_iter().enumerate() {
        if let Some(track) = t {
            assert!(r.send(Cmd::Load { deck, track, id: 1, start: 0.0, play: true }));
        }
    }
    r.send(Cmd::Crossfader(0.0));
    render_offline(&mut e, 0.1);
    (e, r)
}
fn run(e: &mut Engine, s: f64) -> Vec<[f32; 2]> {
    render_offline(e, s).0
}
fn max(x: &[[f32; 2]]) -> f32 {
    x.iter().flatten().fold(0.0, |a, b| a.max(b.abs()))
}
/// Largest jump between neighbouring samples: a click shows up here.
fn roughness(x: &[[f32; 2]]) -> f32 {
    x.windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0, f32::max)
}

#[test]
fn plays_a_44100_file_on_a_48000_card_at_the_right_pitch_and_level() {
    let (mut e, _r) = setup(Some(sine(44_100, 1000.0, 5.0, 0.5)), None);
    let x = run(&mut e, 1.0);
    assert!((peak_freq(&x, 1000.0) - 1000.0).abs() < 0.6);
    assert!((db(tone(&x, 1000.0)) - db(0.5)).abs() < 0.2);
    // Nothing but the tone.
    let noise = (rms(&x).powi(2) - tone(&x, 1000.0).powi(2) / 2.0).abs().sqrt();
    assert!(db(noise / rms(&x)) < -50.0, "noise {}", db(noise / rms(&x)));
}

#[test]
fn pitch_changes_tempo_and_tone_without_key_lock() {
    let (mut e, mut r) = setup(Some(sine(48_000, 1000.0, 10.0, 0.5)), None);
    r.send(Cmd::KeyLock(0, false));
    r.send(Cmd::Pitch(0, 0.08));
    run(&mut e, 0.2);
    let p0 = r.shared.deck[0].pos.get();
    let x = run(&mut e, 1.0);
    assert!((peak_freq(&x, 1080.0) - 1080.0).abs() < 0.7);
    assert!((r.shared.deck[0].pos.get() - p0 - 1.08).abs() < 0.001);
}

#[test]
fn key_lock_changes_tempo_but_not_tone() {
    for pitch in [-0.16, -0.05, 0.03, 0.08, 0.16] {
        let (mut e, mut r) = setup(Some(sine(44_100, 440.0, 20.0, 0.5)), None);
        r.send(Cmd::Pitch(0, pitch));
        run(&mut e, 0.5);
        let p0 = r.shared.deck[0].pos.get();
        let x = run(&mut e, 2.0);
        let f = peak_freq(&x, 440.0);
        let cents = 1200.0 * (f / 440.0).log2();
        assert!(cents.abs() < 4.0, "pitch {pitch}: {cents} cents off");
        assert!((r.shared.deck[0].pos.get() - p0 - 2.0 * (1.0 + pitch)).abs() < 0.002);
        assert!((db(rms(&x)) - db(0.5 / 2f64.sqrt())).abs() < 1.0);
    }
}

#[test]
fn key_lock_stays_in_time() {
    // A click at 3.0 s must be heard when the deck says 3.0 s, also with key lock running.
    let (mut e, mut r) = setup(Some(clicks(48_000, 8.0, &[3.0])), None);
    r.send(Cmd::Pitch(0, 0.06));
    let mut heard = (0.0f32, 0.0);
    for _ in 0..4000 {
        let before = r.shared.deck[0].pos.get();
        let x = run(&mut e, 0.001);
        if max(&x) > heard.0 {
            heard = (max(&x), before);
        }
    }
    // The limiter adds 2 ms.
    assert!((heard.1 - 3.0).abs() < 0.012, "heard at {}", heard.1);
}

#[test]
fn seek_is_exact() {
    let (mut e, mut r) = setup(Some(clicks(48_000, 8.0, &[5.0])), None);
    r.send(Cmd::Seek(0, 4.99));
    let x = run(&mut e, 0.1);
    let at = x.iter().position(|f| f[0].abs() > 0.4).unwrap();
    // 10 ms after the seek, plus 2 ms limiter.
    assert!((at as i64 - 480 - 95).abs() <= 2, "{at}");
}

#[test]
fn loops_are_sample_accurate() {
    // A click right at the loop start must come back every loop length, to the sample.
    for lock in [false, true] {
        let (mut e, mut r) = setup(Some(clicks(48_000, 10.0, &[2.0])), None);
        r.send(Cmd::KeyLock(0, lock));
        r.send(Cmd::Seek(0, 1.9));
        r.send(Cmd::Loop(0, 2.0, 2.5));
        let x = run(&mut e, 3.0);
        // The highest sample of each click (the EQ's crossovers spread a click a little).
        let mut hits: Vec<usize> = Vec::new();
        for (i, f) in x.iter().enumerate().filter(|(_, f)| f[0].abs() > 0.3) {
            match hits.last_mut() {
                Some(h) if i - *h < 100 => {
                    if f[0].abs() > x[*h][0].abs() + 1e-3 {
                        *h = i;
                    }
                }
                _ => hits.push(i),
            }
        }
        assert!(hits.len() >= 5, "{hits:?}");
        for w in hits.windows(2) {
            assert_eq!(w[1] - w[0], 24_000);
        }
    }
}

#[test]
fn loop_with_key_lock_keeps_its_length() {
    let (mut e, mut r) = setup(Some(sine(48_000, 300.0, 10.0, 0.5)), None);
    r.send(Cmd::Pitch(0, 0.05));
    r.send(Cmd::Seek(0, 1.0));
    r.send(Cmd::Loop(0, 1.0, 1.5));
    let x = run(&mut e, 5.0);
    let p = r.shared.deck[0].pos.get();
    assert!((1.0..1.5).contains(&p));
    assert!((p - (1.0 + (5.0f64 * 1.05) % 0.5)).abs() < 0.001, "{p}");
    assert!(max(&x) < 0.75);
}

#[test]
fn jumps_and_stops_do_not_click() {
    let (mut e, mut r) = setup(Some(sine(48_000, 200.0, 20.0, 0.8)), None);
    let normal = roughness(&run(&mut e, 0.5));
    let mut worst = 0.0f32;
    for i in 0..20 {
        r.send(Cmd::Seek(0, 1.0 + f64::from(i) * 0.317));
        worst = worst.max(roughness(&run(&mut e, 0.1)));
        r.send(Cmd::Pitch(0, if i % 2 == 0 { 0.04 } else { 0.0 }));
        worst = worst.max(roughness(&run(&mut e, 0.1)));
    }
    r.send(Cmd::Pause(0));
    worst = worst.max(roughness(&run(&mut e, 0.1)));
    r.send(Cmd::Play(0));
    worst = worst.max(roughness(&run(&mut e, 0.1)));
    assert!(worst < normal * 2.5, "worst {worst}, normal {normal}");
}

#[test]
fn cue_button_behaves_like_a_cdj() {
    let (mut e, mut r) = setup(Some(sine(48_000, 200.0, 20.0, 0.5)), None);
    let pos = |r: &Remote| r.shared.deck[0].pos.get();
    r.send(Cmd::Pause(0));
    r.send(Cmd::Seek(0, 4.0));
    r.send(Cmd::CueDown(0)); // stopped elsewhere: sets the point
    r.send(Cmd::CueUp(0));
    run(&mut e, 0.1);
    assert!((r.shared.deck[0].cue.get() - 4.0).abs() < 1e-6);
    r.send(Cmd::CueDown(0)); // on the point: plays while held
    assert!(max(&run(&mut e, 0.5)) > 0.4);
    assert!(pos(&r) > 4.4);
    r.send(Cmd::CueUp(0));
    run(&mut e, 0.1);
    assert!((pos(&r) - 4.0).abs() < 1e-6);
    r.send(Cmd::Play(0));
    run(&mut e, 1.0);
    r.send(Cmd::CueDown(0)); // playing: back and stop
    run(&mut e, 0.1);
    assert!((pos(&r) - 4.0).abs() < 1e-6 && !r.shared.deck[0].playing.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn scratching_follows_the_hand_both_ways_and_holding_is_silent() {
    let (mut e, mut r) = setup(Some(sine(48_000, 500.0, 20.0, 0.5)), None);
    r.send(Cmd::Seek(0, 5.0));
    r.send(Cmd::Touch(0, true));
    for _ in 0..100 {
        r.send(Cmd::Turn(0, 0.005));
        run(&mut e, 0.005);
    }
    run(&mut e, 0.2);
    assert!((r.shared.deck[0].pos.get() - 5.5).abs() < 0.01, "{}", r.shared.deck[0].pos.get());
    assert!(max(&run(&mut e, 0.2)) < 0.01, "a held platter must be silent");
    let mut heard = 0.0f32;
    for _ in 0..200 {
        r.send(Cmd::Turn(0, -0.005));
        heard = heard.max(max(&run(&mut e, 0.005)));
    }
    run(&mut e, 0.2);
    assert!((r.shared.deck[0].pos.get() - 4.5).abs() < 0.01);
    assert!(heard > 0.4);
    r.send(Cmd::Touch(0, false));
    let x = run(&mut e, 1.0);
    assert!(max(&x) > 0.45 && (r.shared.deck[0].pos.get() - 5.5).abs() < 0.02);
}

#[test]
fn eq_is_flat_at_centre_and_kills_are_complete() {
    let through = |gains: [f32; 3], hz: f64| {
        let mut eq = Eq::new(SR);
        for (g, v) in eq.gain.iter_mut().zip(gains) {
            g.target = v;
        }
        let y: Vec<_> = (0..SR as usize)
            .map(|i| eq.run([(2.0 * PI * hz * i as f64 / f64::from(SR)).sin() as f32; 2]))
            .collect();
        db(rms(&y[SR as usize / 2..]) * 2f64.sqrt())
    };
    for hz in [30.0, 100.0, 250.0, 700.0, 2500.0, 6000.0, 15000.0] {
        assert!(through([1.0; 3], hz).abs() < 0.1, "{hz} Hz: {} dB", through([1.0; 3], hz));
    }
    assert!(through([0.0, 1.0, 1.0], 50.0) < -50.0);
    assert!(through([1.0, 0.0, 1.0], 800.0) < -25.0);
    assert!(through([1.0, 1.0, 0.0], 12_000.0) < -50.0);
    assert!(through([0.0, 1.0, 1.0], 2000.0).abs() < 1.0);
    assert!(through([0.0; 3], 440.0) < -100.0);
}

#[test]
fn filter_knob_is_bipolar_and_neutral_in_the_middle() {
    let through = |knob: f32, hz: f64| {
        let mut f = Filter::new(SR);
        f.knob.target = knob;
        let y: Vec<_> = (0..SR as usize)
            .map(|i| f.run([(2.0 * PI * hz * i as f64 / f64::from(SR)).sin() as f32; 2]))
            .collect();
        db(rms(&y[SR as usize / 2..]) * 2f64.sqrt())
    };
    assert!(through(0.0, 60.0).abs() < 0.01 && through(0.0, 9000.0).abs() < 0.01);
    assert!(through(-0.7, 8000.0) < -25.0 && through(-0.7, 80.0).abs() < 1.0);
    assert!(through(0.7, 80.0) < -25.0 && through(0.7, 10_000.0).abs() < 1.0);
}

#[test]
fn crossfader_is_equal_power() {
    for i in 0..=100 {
        let [a, b] = crossfade(i as f32 / 100.0);
        assert!((a * a + b * b - 1.0).abs() < 1e-5);
    }
    assert_eq!(crossfade(0.0), [1.0, 0.0]);
    assert_eq!(crossfade(1.0), [0.0, 1.0]);
}

#[test]
fn limiter_never_passes_minus_half_db_and_leaves_quiet_music_alone() {
    let ceiling = 10f32.powf(-0.5 / 20.0);
    let mut l = Limiter::new(-0.5, SR);
    let mut seed = 1u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 8_388_608.0 - 1.0
    };
    for i in 0..SR * 3 {
        let g = if (i / 5000) % 2 == 0 { 0.3 } else { 6.0 };
        let y = l.run([noise() * g, noise() * g]);
        assert!(y[0].abs() <= ceiling && y[1].abs() <= ceiling);
    }
    let mut l = Limiter::new(-0.5, SR);
    let n = 96;
    let x: Vec<f32> = (0..2000).map(|i| 0.9 * (i as f32 * 0.05).sin()).collect();
    let y: Vec<f32> = x.iter().map(|v| l.run([*v; 2])[0]).collect();
    for i in n..2000 {
        assert!((y[i] - x[i + 1 - n]).abs() < 1e-4);
    }
}

#[test]
fn quick_duck_takes_the_master_to_20_percent_and_back() {
    let (mut e, mut r) = setup(Some(sine(48_000, 500.0, 20.0, 0.5)), None);
    let full = rms(&run(&mut e, 0.5));
    r.send(Cmd::Duck(true));
    run(&mut e, 0.3);
    let low = rms(&run(&mut e, 0.5));
    assert!((low / full - f64::from(DUCK_LEVEL)).abs() < 0.005);
    r.send(Cmd::Duck(false));
    run(&mut e, 0.6);
    assert!((rms(&run(&mut e, 0.5)) / full - 1.0).abs() < 0.01);
}

#[test]
fn a_sample_ducks_the_music_by_9_db_and_music_returns() {
    let (mut e, mut r) = setup(Some(sine(48_000, 500.0, 20.0, 0.5)), None);
    let full = tone(&run(&mut e, 0.5), 500.0);
    r.send(Cmd::SamplePlay { slot: 3, track: sine(44_100, 2000.0, 1.0, 0.3), gain: 1.0 });
    run(&mut e, 0.1);
    assert_eq!(r.shared.samples.load(std::sync::atomic::Ordering::Relaxed), 1 << 3);
    let x = run(&mut e, 0.5);
    assert!((db(tone(&x, 500.0) / full) + 9.0).abs() < 0.2, "{}", db(tone(&x, 500.0) / full));
    assert!((db(tone(&x, 2000.0)) - db(0.3)).abs() < 0.2, "the sample itself is not ducked");
    run(&mut e, 0.8);
    assert_eq!(r.shared.samples.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert!((tone(&run(&mut e, 0.5), 500.0) / full - 1.0).abs() < 0.02);
}

#[test]
fn headphones_hear_the_cued_deck_even_with_its_fader_down() {
    let (mut e, mut r) = setup(Some(sine(48_000, 400.0, 20.0, 0.4)), Some(sine(48_000, 3000.0, 20.0, 0.4)));
    r.send(Cmd::Volume(1, 0.0));
    r.send(Cmd::Pfl(1, true));
    r.send(Cmd::CueLevel(1.0));
    run(&mut e, 0.2);
    let (m, c) = render_offline(&mut e, 0.5);
    assert!(tone(&m, 3000.0) < 1e-4 && tone(&m, 400.0) > 0.35);
    assert!(tone(&c, 3000.0) > 0.35 && tone(&c, 400.0) < 1e-3);
}

#[test]
fn routing_puts_each_signal_on_the_right_output() {
    let (m, c) = ([0.4, 0.2], [0.1, 0.3]);
    let go = |mode, n: usize| {
        let mut o = vec![9.0; n];
        place(mode, m, c, &mut o);
        o
    };
    let near = |a: Vec<f32>, b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6) && a.len() == b.len();
    assert!(near(go(Mode::Single, 2), &[0.4, 0.2]), "headphone sound must not leak into the speakers");
    assert!(near(go(Mode::Split, 2), &[0.3, 0.2]));
    assert!(near(go(Mode::FourChannel, 4), &[0.4, 0.2, 0.1, 0.3]));
    assert!(near(go(Mode::FourChannel, 2), &[0.4, 0.2]));
    assert!(near(go(Mode::TwoCards, 6), &[0.4, 0.2, 0.0, 0.0, 0.0, 0.0]));
    assert!(near(go(Mode::Single, 1), &[0.3]));
}

#[test]
fn second_card_stays_in_step_when_its_clock_is_off() {
    // The headphone card runs 0.1 % fast for ten minutes: no dropouts allowed.
    for skew in [0.999, 1.001] {
        let (mut tx, rx) = rtrb::RingBuffer::new(48_000);
        let mut f = Follower::new(rx, 48_000, 44_100);
        let (mut made, mut phase, mut silent, mut heard) = (0.0f64, 0.0f64, 0, 0);
        for block in 0..60_000 {
            made += 480.0 * skew;
            while made >= 1.0 {
                made -= 1.0;
                phase += 0.05;
                let _ = tx.push([(phase.sin() * 0.3 + 0.5) as f32; 2]);
            }
            f.begin();
            for _ in 0..441 {
                let x = f.next()[0];
                if block > 100 {
                    if x < 0.1 { silent += 1 } else { heard += 1 }
                }
            }
        }
        assert_eq!(silent, 0, "skew {skew}, heard {heard}");
    }
}

// The beat is chosen so that the echo of the 100 Hz test tone lines up with the tone itself.
fn mix(style: Style, secs: f32) -> (Vec<[f32; 2]>, Remote, Engine) {
    let (mut e, mut r) = setup(Some(sine(48_000, 100.0, 30.0, 0.4)), None);
    r.send(Cmd::Load { deck: 1, track: sine(48_000, 1000.0, 30.0, 0.4), id: 2, start: 0.0, play: false });
    r.send(Cmd::Transition(Transition { from: 0, to: 1, style, secs, at: Some(2.0), beat: 0.48 }));
    let x = run(&mut e, 14.0);
    (x, r, e)
}

#[test]
fn every_transition_ends_on_the_new_track_with_no_gap() {
    use std::sync::atomic::Ordering::Relaxed;
    for style in [Style::Smooth, Style::BassSwap, Style::Cut, Style::EchoOut] {
        let secs = if style == Style::Cut { 0.1 } else { 6.0 };
        let (x, r, _e) = mix(style, secs);
        for (i, w) in x.chunks(4800).enumerate() {
            assert!(rms(w) > 0.1, "{style:?}: quiet at {} ms", i * 100);
        }
        let before = &x[..SR as usize];
        let after = &x[12 * SR as usize..];
        assert!(tone(before, 100.0) > 0.35 && tone(before, 1000.0) < 1e-3, "{style:?}");
        assert!(tone(after, 1000.0) > 0.35, "{style:?}");
        assert!(tone(after, 100.0) < 0.02, "{style:?}");
        assert!(!r.shared.deck[0].playing.load(Relaxed) && r.shared.deck[1].playing.load(Relaxed));
        assert_eq!(r.shared.crossfader.get(), 1.0);
        assert_eq!(r.shared.transitions.load(Relaxed), 1);
    }
}

#[test]
fn transition_starts_exactly_at_its_mark() {
    let (x, r, _) = mix(Style::Cut, 0.1);
    let _ = r;
    // The deck was at 0.1 s when rendering started, so 2.0 s is 1.9 s in.
    let at = x.windows(48).position(|w| {
        let s: f32 = w.iter().zip(w.iter().skip(1)).map(|(a, b)| (a[0] - b[0]).abs()).sum();
        s > 1.5
    });
    let at = at.unwrap() as f64 / f64::from(SR);
    assert!((at - 1.9).abs() < 0.012, "{at}");
}

#[test]
fn bass_swap_never_plays_two_basses() {
    let (mut e, mut r) = setup(Some(sine(48_000, 60.0, 30.0, 0.4)), None);
    r.send(Cmd::Load { deck: 1, track: sine(48_000, 90.0, 30.0, 0.4), id: 2, start: 0.0, play: false });
    r.send(Cmd::Transition(Transition { from: 0, to: 1, style: Style::BassSwap, secs: 8.0, at: None, beat: 0.5 }));
    run(&mut e, 2.9);
    let x = run(&mut e, 1.0);
    assert!(tone(&x, 60.0) > 0.2 && tone(&x, 90.0) < 0.01);
    run(&mut e, 0.3);
    let x = run(&mut e, 1.0);
    assert!(tone(&x, 90.0) > 0.2 && tone(&x, 60.0) < 0.01);
}

#[test]
fn a_hand_on_the_crossfader_wins_over_automix() {
    let (mut e, mut r) = setup(Some(sine(48_000, 100.0, 30.0, 0.4)), None);
    r.send(Cmd::Load { deck: 1, track: sine(48_000, 1000.0, 30.0, 0.4), id: 2, start: 0.0, play: false });
    r.send(Cmd::Transition(Transition { from: 0, to: 1, style: Style::Smooth, secs: 4.0, at: None, beat: 0.5 }));
    run(&mut e, 1.0);
    r.send(Cmd::Crossfader(0.25));
    run(&mut e, 5.0);
    assert_eq!(r.shared.crossfader.get(), 0.25);
    assert!(r.shared.deck[0].playing.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn track_end_stops_the_deck_and_is_counted() {
    use std::sync::atomic::Ordering::Relaxed;
    let (mut e, mut r) = setup(Some(sine(48_000, 100.0, 1.0, 0.4)), None);
    run(&mut e, 1.5);
    assert!(!r.shared.deck[0].playing.load(Relaxed));
    assert_eq!(r.shared.deck[0].ended.load(Relaxed), 1);
    r.send(Cmd::Play(0));
    run(&mut e, 0.1);
    assert!(r.shared.deck[0].playing.load(Relaxed), "PLAY after the end starts again");
}

#[test]
fn radio_is_heard_beside_the_decks_and_survives_running_dry() {
    use std::sync::atomic::Ordering::Relaxed;
    let (mut e, mut r) = new_engine(SR);
    let (mut tx, rx) = rtrb::RingBuffer::new(44_100 * 10);
    let mut k = 0usize;
    let mut feed = |tx: &mut rtrb::Producer<[f32; 2]>, n: usize| {
        for _ in 0..n {
            let _ = tx.push([(0.4 * (2.0 * PI * 700.0 * k as f64 / 44_100.0).sin()) as f32; 2]);
            k += 1;
        }
    };
    r.send(Cmd::RadioOn(Box::new(Live::new(rx, 44_100))));
    feed(&mut tx, 44_100);
    assert_eq!(max(&run(&mut e, 0.5)), 0.0, "waits for a reserve");
    feed(&mut tx, 44_100 * 3);
    run(&mut e, 1.0);
    let x = run(&mut e, 1.0);
    assert!((tone(&x, 700.0) - 0.4).abs() < 0.01);
    run(&mut e, 4.0);
    assert!(!r.shared.radio_live.load(Relaxed));
    feed(&mut tx, 44_100 * 4);
    run(&mut e, 0.2);
    assert!(max(&run(&mut e, 0.5)) > 0.3, "comes back by itself");
    r.send(Cmd::RadioOff);
    run(&mut e, 1.0);
    assert_eq!(max(&run(&mut e, 0.2)), 0.0);
}

#[test]
fn changing_the_sound_card_keeps_the_music_in_place() {
    let (mut e, mut r) = setup(Some(sine(44_100, 1000.0, 20.0, 0.4)), None);
    r.send(Cmd::Pitch(0, 0.04));
    run(&mut e, 2.0);
    let p = r.shared.deck[0].pos.get();
    e.set_rate(44_100);
    run(&mut e, 1.0);
    assert!((r.shared.deck[0].pos.get() - p - 1.04).abs() < 0.002);
}

#[test]
fn a_track_still_being_decoded_waits_instead_of_skipping() {
    let t = Arc::new(Track::new(48_000, 480_000));
    let mut d = Deck::new(48_000);
    d.load(Some(Arc::clone(&t)), 1, 0.0);
    d.play();
    let mut b = [[0.0; 2]; BLOCK];
    for _ in 0..100 {
        d.render(&mut b);
    }
    assert!(d.stalled && d.pos == 0.0 && d.playing);
    bp_engine::track::Writer::new(&t).finish(Some("broken".into()));
    d.render(&mut b);
    d.render(&mut b);
    assert!(!d.playing && d.ended == 1);
}
