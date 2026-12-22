# Changes

## 1.0.0 – 2026-12-22

Rebuilt from scratch from the owner's feature list. Nothing was carried over from the October version
except the vendored key-lock library (Signalsmith Stretch, MIT), the DDJ-400 message numbers and the two
station addresses.

Decided along the way:

- Sound is made in Rust, not in the browser part. The original list described the browser way; this one
  allows scratching, loops that are accurate to the sample, and sound that does not depend on the screen.
- Radio therefore needs no local proxy.
- "Cue deck A/B" on F1/F2 is the CUE button. Headphones are on Shift+F1/F2.
- When a track the DJ played by hand ends while Automix is on, Automix mixes into the queue.
- Lyrics lookup online is on by default and can be switched off in Settings.
- Added because the listed features need them: a queue with repeat and shuffle, search, a third headphone
  mode for controllers with four outputs, `.lrc` files beside a song.
