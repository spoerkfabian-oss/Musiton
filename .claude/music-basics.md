# Musiton basics for the music agents

Read this before working on a song, template or sound. Owner decisions are in `NOTES.md`; the song and sound notes (recipes, owner feedback; approved: "Raw sound", "Raw song") are in git history: `git show 30b6bc6:NOTES.md`. **Owner-approved songs and sounds change only when the owner asks.** Answers to the owner are in German, plain words, no jargon without a short explanation.

## Reading and writing songs
- Print a song: `cargo run -q -p musiton-app -- --print-song "<template name>"` (or `demo`, or a `.musiton` file). Lines: `bar.beat.sixteenth  notes  length  vel  ×repeats  [chord]`.
- Templates (short starting points): `crates/musiton-app/src/templates.rs` + `templates/*.rs`. Helpers: `hits(bars, key, vel, steps, len)` (sixteenth steps 0–15 per bar, `STEP` = 240 ticks), `automate`, `automate_volume`, `master_bus`.
- Full songs are not shipped (owner decision): builders in `crates/musiton-app/examples/songs/` (e.g. `energy_song.rs`, `phonk_song.rs`), written by `cargo run --example make_songs`; their tests render the song and check levels.
- Running Musiton can be edited live over MCP (`mcp__musiton__*`: get_song, get_catalog, add_track, set_notes, generate_notes, add_effect, set_param, set_mix, play …); every edit is one undo step.
- Time: PPQ 960, a 4/4 bar = 3840 ticks. Tempo map with ramps, time-signature changes, chord lane (`ChordMark`).

## Sound sources (built in)
- Instruments: `polysynth` (subtractive, unison up to 9, presets like "Supersaw"), `wavetable`, `fm` (4 operators, 8 algorithms), `acid` (303-style mono with slide/accent), `organ` (drawbars, rotary), `epiano`, `pluck` (Karplus-Strong), `strings` (ensemble), `mallets`, `drums` (drum synth on GM keys), `sampler`, `sfz` (SFZ player), GM sound set (SF2, downloaded on demand).
- Drum keys (GM): 36 kick, 37 rim, 38 snare, 39 clap, 41/45/48 toms, 42 closed hat, 46 open hat, 49 crash, 56 cowbell.
- Effects: `eq`, `compressor` (sidechain-capable), `ducker`, `gate`, `transient`, `saturation` (2× oversampled), `delay`, `reverb`, `chorus`, `flanger`, `phaser`, `autofilter`, `limiter`, `utility`.
- Device code: `crates/musiton-devices/src/{instruments,effects}/`, factory presets in each device's `PRESETS`, genre environments in `crates/musiton-devices/src/genres.rs`. Adding or changing a device: follow the `musiton-device` skill (golden renders, knob test, docs).

## Working with the other agents
- Theory reviewers: `harmony-coach`, `melody-coach`, `groove-coach`, `arrangement-coach` (skill `musiton-song-review` runs all four).
- Genre experts: `edm-expert`, `hardstyle-expert`, `techno-expert`, `phonk-expert`, `tekk-expert`, `hiphop-expert`, `pop-expert`, `rock-expert`, `powermetal-expert`, `film-classical-expert`.
- Sound makers: `preset-designer`, `instrument-builder`, `effect-chain-designer`, `drumkit-designer`.

## Checking a result
Render and measure (the song tests do this: peak ≤ −0.3 dBFS, RMS per section). Listen-relevant numbers to report: tempo, key, section lengths, peak/RMS, which tracks are loudest. Never claim "it sounds good" without having rendered it; say what you measured.
