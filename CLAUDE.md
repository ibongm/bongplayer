# Working on BongPlayer

The owner, Bong, runs this in a bar and may not read code. Report in plain words: what changed, what
was tested, what still needs a human ear or the real DDJ-400.

## Rules that keep the music playing

- All sound is made in `crates/engine`. The interface never decodes or plays audio.
- `Engine::render` runs on the sound-card thread: no locks, allocation, file access or logging. Tracks
  are freed through the garbage queue.
- `crates/engine` and `crates/core` must run without a window and without a sound card.
- Anything slow (opening files, tags, network) happens on its own thread and comes back as a `Msg`.
  Never hold the `Inner` lock while doing it. Lock order: `Inner`, then `Store`.
- Automix only touches decks it loaded (`Deck::auto`). Never leave the room silent: skip and go on.
- Every command returns a plain-language error, shown as a message.

## Interface

- Positions and meters go through `live.ts` and canvases, never through React state.
- Drag and drop uses pointer events (`drag.tsx`). HTML5 drag and drop does not work in the window.
- Colours are CSS variables at the top of `style.css`; a skin is one block of them.
- Text must handle č ć š ž đ. Smallest text 11 px. Must fit 1100 × 640.

## Before saying it works

`npm run check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
For interface changes also `tools/ui_check.py` and look at a screenshot. Raise `analysis::VERSION` when
analysis results change. Never weaken a test to make it pass. Add a line to `CHANGELOG.md`.
