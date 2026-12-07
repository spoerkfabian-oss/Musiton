# NOTES.md

The project's memory: owner decisions, open issues, key technical decisions and a short history. Keep it short; details belong in the code, `ARCHITECTURE.md` and the commit messages. The long phase-by-phase log up to 2026-12-01 is in git history (`git show 30b6bc6:NOTES.md`).

## Owner decisions
- Name **Musiton**, crates `musiton-*`, songs `.musiton`. Licence MIT OR Apache-2.0. Commits go straight to `main`.
- Song folder: `<name>/<name>.musiton` plus `audio/`, `peaks/`, `plugins/`, `autosave/`, `versions/`. Asset paths stay inside it (relative, no `..`).
- Documentation in English, answers to the owner in German. Every non-code folder has a README.
- Not built: ASIO (proprietary SDK), LV2 (Linux only), vocoder, freeze, sections lane.
- Video uses a shipped LGPL `ffmpeg.exe` run as a separate program (also used for MP3/OGG/FLAC export).
- Plugins (VST3, CLAP) run inside Musiton; per plugin "Run in sandbox" (separate process); plugins that failed once go to the sandbox automatically. Surge XT, Surge XT Effects and Dexed ship with Musiton.
- Ideas from LYNX SHARE (AGPL), Nota (AGPL) and OpenDaw (GPL): ideas only, never code.
- Self-update: checks at every start, every push to `main` is an update, portable and installed copies.
- Ableton Link only as the optional cargo feature `link` (GPL); default builds stay MIT OR Apache-2.0.
- GM sound set: GeneralUser GS and MuseScore General offered in the sound library (downloaded on demand); drum kits as synth kits plus CC0 sample kits.
- MusiRaw: a second program (`musiraw`) with its own simple screen; engine, synths and export are shared.
- `unsafe` only in `musiton-plugin-host` and `musiton-engine/src/parallel.rs` (multi-core, 2026-12-01).
- Agents (2026-12-01): `planner` for non-trivial tasks; always one `code-reviewer` after every change, all three reviewers only when asked; `coder-a` + `coder-b` only for very big tasks. Code agents live in `spoerkfabian-oss/ClaudeCode_Agents_Coding`, music agents in `spoerkfabian-oss/ClaudeCode_Agents_Music`; Musiton keeps copies in `.claude/agents/code/` and `music/`.
- Engine target: songs at least 2.5× bigger in every respect (tracks, clips, notes, devices, automation) on the owner's 4-core i7-3770 desktop and i5-1135G7 laptop (4 cores / 8 threads).

## Open issues
**Needs the owner's PC:**
- By ear: test tone, demo song, no crackle at 256 samples; the dropout counter (it rises in the cloud without a sound card).
- Recording 30 min / 2 tracks without dropouts; takes line up with the metronome.
- MIDI keyboard live play and recording; MIDI controller profiles (MPK mini, Launchkey, MiniLab 3) on real hardware.
- Installer on a fresh Windows PC (demo song plays, MusiRaw Start-menu entry), plugin editors, sandboxed plugins.
- Multi-core gain and count-in timing on the i7-3770.
- Laptop (i5-1135G7), 2026-12-02: playing the "Energy" song uses about 20 % of the whole CPU (≈ 1.6 threads), no complaints. Part of it is the workers' 2 ms busy-wait after each block; worth trimming for battery life.

**Known limitations:**
- WASAPI dropout detection is only the "callback too slow" heuristic; input and output on different devices drift.
- Live MIDI timing resolution is one audio block (≤ 5 ms at 256 samples).
- Recordings and imports are loaded fully into memory; the `peaks/` disk cache is not used yet.
- Automation is re-sent only when a value changes: a plugin knob turned in the plugin's own window on an automated parameter stays until the lane's value moves (before, it was reset within 32 samples).
- Worker threads run at normal priority (raising it needs Windows FFI); a preempted worker can delay a block.
- Ableton Link: no beat/phase alignment of the start. DAWproject: devices, automation, clip loops and sends are not exchanged; not yet opened in another DAW.
- Piano-roll "lasso" is a rectangle; undoing a relink keeps the audio loaded until the song is reopened.

**Whole-codebase review (2026-12-01), still to fix** — fixed so far: Retry deleting takes, crash-safe takes, Save As audio, sample-rate offsets, delay echoes, smoothing denormals, asset paths, MIDI split / trim controllers, plugin sandbox request numbers and non-blocking refresh, frozen old-format song test (`crates/musiton-project/tests/fixtures/`), insert time near a clip start, trim-start panic, undo keeping failed steps (batches roll back, reverts check before they change anything), same-sample event order, acid pedal-up, SF2 sizes, SFZ `#define` growth, atomic + synced writes (songs, plugin states, `.musiraw` with a version), Save As refused while takes are written, lost take end markers, stems (unique names, solo-safe sources), DAWproject warp across tempo changes, remote save / screenshot paths, update checksum and copy errors, VST3 shutdown waits for its nodes, automation / values / targets rebuilt only on change, CC chase by binary search, one `db_to_gain` and `ParamInfo::clamp`, automation sent with a new graph in the same frame, ARCHITECTURE brought up to date, tests for all MCP tools / a foreign DAWproject file / MIDI at PPQ 480 (controller-only tracks kept), block-size independence of every effect and instrument (found and fixed: drum and string filters updated by the block index; now bit-exact with knobs turned mid-render), automation splits the graph only where a value changes (was: every 32 samples), one `arrange::new_track` for the six places that built new tracks, sampler steals fade in a pool (a voice stolen twice no longer cuts its first fade), SFZ regions indexed by key, a default `DelayLine` is silent instead of panicking, sandbox shared-memory file created new and private (0600), one `key_name` / note-name table (`musiton_project`).
- Low, still open (bigger refactors, no bug): long functions, `App` god-object, misplaced doc comments, `anyhow` in library code, pure edit modules in the UI crate. Not a problem: `Workers` drop frees its Vec only after the audio stream stopped (outside the callback).

## Technical decisions
- **Format:** RON text, version field with migration hook; new fields use `serde(default)` and are skipped when empty, so older files load unchanged. Saves go through a temp file and rename.
- **Engine:** compiled graph built on the UI thread, swapped with a 10 ms cross-fade; parameter changes as `SetParam`, note edits as `NodeData` (instruments keep sounding). Automation evaluated at 32-sample steps aligned to the song position (render independent of buffer size); the graph is only split where a value changes. Debug builds abort on audio-thread allocation; release catches panics and outputs silence.
- **Command queue:** two lanes (urgent: transport, tempo, meter, recording, live notes; bulk: graphs, parameters, data, automation). Nothing is dropped while the engine runs: a waiting room on the UI side, flushed every frame, replaces waiting values for the same target; graph numbers fence Play / count-in / record-on until their graph runs.
- **Multi-core:** the graph is sorted into levels of independent nodes; up to 3 worker threads take nodes by compare-exchange, the audio thread joins in and never waits for a sleeping worker. Same samples as one core. Measured here: 84 stress tracks 58 % → 17 % of one core.
- **Scaling:** MIDI tracks and clip players skip what ended before the block (running maximum of ends + binary search).
- **Effects sleep** after 0.5 s of silence in and out (opt-in; a delay waits for its echo tail).
- **Export:** offline render of the same engine; WAV / FLAC (FFmpeg, flacenc as fallback) / MP3 / OGG, stems, loudness report.
- **Plugins:** VST3 via `vst3`, CLAP via `clack`; the sandbox runs `musiton --plugin-host` with shared memory and one block of latency; the scanner is `musiton --scan`.
- **Remote / AI control:** token-protected localhost port, `musiton-mcp` console binary as MCP server; every edit is one undo step. Requests are served in `App::logic` (runs while minimized; before 2026-12-02 they hung when the window was minimized and blocked the then serial port), one thread per connection, MCP timeout 5 s with a JSON-RPC error. Shipped as a Claude plugin zip (`packaging/claude-plugin/`, `plugin\` in the portable folder) because only plugin MCP servers reach Claude Desktop's Cowork sessions. Since 2026-12-02 the MCP also has `add_bus`, `set_output`, `add_send` and `set_sidechain` (same `Edit`s as the mixer and device panel, checked against feedback loops with `valid_bus_targets` / `sidechain_ok`); `get_song` / `get_state` show each track's output and sends and each device's sidechain source.
- **Update:** `update.rs` downloads the release and replaces the program through a PowerShell / robocopy script after exit.
- **CI:** Linux checks (fmt, clippy, tests, Link build), Windows build, installer (NSIS via cargo-packager) and a Windows test run with real plugins.

## History
- Phases 0–14: foundation, audio out, engine, project model with undo, UI shell, audio clips, mixer, recording, MIDI and piano roll, built-in instruments and effects, automation, export, polish and release (installer, demo song, file association).
- Later list: tempo ramps, MIDI CC lanes, step sequencer, sidechain, comping, time-stretch / warp, video track; debug pass and Windows build.
- Phase 12: VST3 and CLAP hosting, plugin editors, sandbox, scanner.
- Phases 15–21: remote control, quick wins, more instruments and effects, SFZ instrument, sound library downloads, self-update, quality of life, modulators, live device pictures, looper pads, GM sound set, MusiRaw, MCP server.
- 2026-12-01: time-signature changes, chord lane, MIDI controllers and MIDI learn, DAWproject import/export, Ableton Link (optional), song versions, count-in / pause / retry, FLAC via FFmpeg, clip tools (consolidate, reverse, insert / duplicate time, clip envelope), engine scaling (command queue rework, multi-core), whole-codebase review.
- 2026-12-03: 24 new factory presets (22 polysynth, 1 wavetable "PWM pad", 1 fm "Digital bell lead"): EDM / big room, hardstyle, trance and general synth sounds; added to the EDM, Hardstyle, House and Techno genre environments. No existing preset changed.
- 2026-12-03 (branch `effect-presets`): effect presets and effect-chain presets. Every built-in effect has 4–10 factory presets (`crates/musiton-devices/src/effects/presets.rs`, `EffectType::presets`; a preset lists only the parameters it changes, the rest are defaults); 13 chains in `crates/musiton-devices/src/chains.rs` (ordered effect + preset or parameter values, with the genres they fit, e.g. "Festival saw lead chain" = the chain that goes with the polysynth preset of the same name). UI: ‹ preset › on each effect header, "+ Add effect" → "Effect chains" (filtered by the song's genre). MCP: `add_effect` `preset`, new `add_chain`, `get_catalog` lists both. Tests: all presets and chains load with valid ids and values in range. No existing preset, genre or song changed.
- 2026-12-03: 2 more polysynth factory presets, "Festival saw lead" and "Festival saw lead dark" (gritty 7-voice detuned saw lead; dark = cutoff 5 kHz, less drive), in the EDM and Hardstyle environments. The effect chain that goes with it (EQ, hard saturation, compressor, light chorus, short reverb) is not stored: presets hold synth settings only. No existing preset changed.
- 2026-12-03: 7 more MCP tools (33 in all): `set_instrument` takes `sfz` (+ `bank`, `program` for .sf2), `get_params`, `rename_track`, `move_clip`, `duplicate_clip`, `set_automation`, `open_song`, `render`; `set_mix` has `solo`, `save` has `overwrite`. Each edit is one undo step. `render` uses the export engine (WAV 32-bit float, own engine, playback untouched) and reports peak, RMS, LUFS. `get_song` / `get_state` show each sample instrument's file, load state and problem. `set_samples` (next entry) now covers the plain Sampler.
- 2026-12-03: `set_samples` (35 tools): `SampleZone` has optional `root_key`, `lo_key`, `hi_key`, `lo_vel`, `hi_vel` and `tune` (cents), all `serde(default)` and skipped when empty, so old songs load and save unchanged; the Sampler picks the first mapped zone covering key and velocity and pitches from its root key (unmapped zones act as before: root key = the Root key knob, zone 0 / pad key). Files go through the GUI's `import_audio`; refused for an unsaved song. Zones show in `get_song` / `get_state` / `get_params` (`samples`). Slow `render` was no DSP problem (8 bars, 14 tracks: 2 s, 6x real time in release; 35x for the synth-only test song): the export result was only collected in `ui`, which eframe skips while the window is minimized or hidden, so the MCP waited until its 110 s timeout; now `finish_export` runs in `logic`. A `render` during an export is queued (max 8) instead of refused; the MCP timeout is 60 s + 15 s per bar of the range (600 s without `to_bar`), the control port accepts waits up to 30 min. Test `a_render_is_much_faster_than_real_time` (release only, at least 5x).
