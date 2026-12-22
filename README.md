# BongPlayer

A DJ console and bar music player for Windows 10 and 11: Automix through the day, two decks at night.

**Install:** open the newest successful run under *Actions → Build*, download **BongPlayer-Windows**,
and run the `.exe` (for one person) or the `.msi` (for all users of a PC). Windows may warn that the
publisher is unknown, because the program is not signed: *More info → Run anyway*.

## What it does

| | |
|---|---|
| **Decks** | Two decks with platters, tempo ±8/16/50 %, key lock, 8 colour-coded hot cues (A–H), beat loops from ¼ to 32, 3-band EQ with kills, one-knob filter, beat sync |
| **Mixer** | Equal-power crossfader, stereo meters, −0.5 dB limiter, one-press duck to 20 % |
| **Headphones** | Splitter cable, two sound cards, a four-output controller, or silent buttons on a laptop |
| **Sampler** | 8 slots; music goes down 9 dB while a sample plays |
| **Library** | Folders, crates, M3U/M3U8 import (VirtualDJ paths, moved files, missing files in red), BPM and Camelot key, waveforms, broken files marked with the reason |
| **Automix** | Deck to deck with smooth, bass swap, cut or echo out; tempo matching; skips broken, stuck and silent tracks; leaves the DJ's own decks alone |
| **Karaoke** | Large lyrics for the room, click a line to jump there, lyrics painted on the waveform. From `.lrc` files, the song's tags, or LRCLIB; kept for offline use |
| **Radio** | Icecast/Shoutcast with song titles, saved stations, reconnects; Automix waits for it and takes over if it dies |
| **DDJ-400** | Platters, faders, EQ, filter, pads, loops, browse/load, and lights |
| **Looks** | Midnight Slate, Pioneer Stealth, Technics Silver, Day Shift; layouts Standard, Decks, Library |

## Keyboard

`Space` play/pause active deck · `F1`/`F2` cue A/B · `Shift+F1`/`F2` headphones A/B · `F5` duck ·
`F9` Automix · `Alt+1…8` samples · `Ctrl+F` search · `Ctrl+1`/`2` load selection · `Ctrl+Q` add to Automix ·
hold `Shift` to get past Shift Lock

## Good to know

- BPM and key are estimates. A BPM tag in the file is used to settle half/double tempo.
- Hot cues belong to the file's path and date: editing a song's tags gives it a new date, and so an
  empty set of cues.
- Your data is in `%LOCALAPPDATA%\hr.bong.bongplayer\library.db`. Your music files are never changed.
- Files up to 3 hours; mp3, flac, wav, aiff, m4a/aac, ogg.

## Not checked on real hardware yet

Automatic tests measure the sound and use the real Windows window, but nobody has listened yet:
the speakers, the DDJ-400 (feel of the platter, direction of the tempo fader, lights, and whether
Windows offers its headphone outputs 3-4), and switching when a sound card is unplugged.

## For developers

```
crates/engine   sound: decoding, decks, mixer, limiter, sound cards. No window, no database.
crates/core     everything else without a window: library, analysis, Automix, radio, lyrics, MIDI
src-tauri       the thin Windows shell
ui              the screen (React). Only sends commands and draws; never plays sound.
```

```powershell
npm ci
npx tauri dev                 # run it
npm run check                 # interface tests
cargo test --workspace        # sound, library, Automix, radio
npx tauri build               # installers
```

Without Windows: `npm run build`, then `cargo run -p bp-core --example serve -- <data folder>` and open
<http://127.0.0.1:5180>. `tools/ui_check.py` uses that page with a real mouse; `tests/soak.rs` plays a
12-hour shift in fast-forward.

Third-party parts: Signalsmith Stretch and Linear (MIT, `crates/engine/cpp/vendor`), Sofia Sans (OFL),
Tauri, React, Symphonia (MPL-2.0), cpal, SQLite. The version from October 2026 is on the `m2-m11` branch.
