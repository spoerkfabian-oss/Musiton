---
name: musiton-device
description: How to add or rework a Musiton built-in instrument or audio effect end to end — DSP node, registry entry, presets, genre environments, tests and golden renders, sound packs, docs. Use whenever a new synth/effect is built or an existing one changes its sound or parameters.
---

# Adding or changing a built-in device

## 1. The DSP node (`crates/musiton-devices`)
- Instruments: `src/instruments/<name>.rs` (or a folder `<name>/` with `mod.rs`, `params.rs`, `presets.rs` once it passes about 800 lines); effects: `src/effects/<name>.rs`. Implement `musiton_engine::node::AudioNode`.
- Real-time rules (CLAUDE.md, ARCHITECTURE.md § Rules): allocate only in `new`/`prepare`, no locks, no I/O, no panics, `get()` instead of indexing in `process`. Debug builds abort on allocation inside the callback.
- Parameters: a `pub const PARAMS: [ParamInfo; N]` with ids equal to their index (`registry_ids_match_param_indices` checks it); ids ≥ 100 are reserved. **Never renumber or remove** a parameter of a shipped device: songs store `(id, value)`. Append new ones; choose defaults that keep old songs sounding as before, or record the change in NOTES.md.
- Smooth every parameter that is audible when it moves (one-pole or linear ramp) so automation and modulators do not zipper.
- Voices: reuse `voices.rs` (allocation, stealing, sustain pedal, drift).

## 2. Register it (`crates/musiton-devices/src/lib.rs`)
- Add an `InstrumentType`/`EffectType` entry with its `create` function (the type id is stored in songs: lowercase, never renamed). `create_instrument`/`create_effect` look it up; there is no second list.
- Presets: `pub const PRESETS: &[(&str, &[(u64, f32)])]` in the device file, "Init" first. Balance preset levels (measure peak/RMS; within about ±2 dB of the others).
- Genre environments: add the type and the fitting preset names to `src/genres.rs` (not to "Raw" unless the owner asks).

## 3. Tests
- Offline unit test: render N blocks, check level, silence after release, no NaN, parameter extremes (`tests/instruments.rs`, `tests/effects*.rs`, `tests/knobs.rs`).
- Golden renders in `tests/golden/<type>-<preset>.wav` via the `common` helper; create or regenerate them only for intended sound changes with `MUSITON_BLESS=1 cargo test -p musiton-devices` and check that **only** the intended files changed (`git status`).
- If presets or sounds used by sound packs changed, bump `PACK_VERSION` in `crates/musiton-app/src/sound_packs.rs`.

## 4. Docs
- `docs/GUIDE.md` "Instruments and effects" list, NOTES.md entry (what, decisions, sound changes), ARCHITECTURE.md crate description if the list there names devices.

## 5. Before committing
Run the `musiton-check` skill.
