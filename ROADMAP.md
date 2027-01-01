# ROADMAP.md

Each phase ends with something the owner can **run and test**. "Done when" = acceptance criteria; all must hold before the next phase. A short history is in [NOTES.md](NOTES.md); the detailed per-phase log is in git history (`git show 30b6bc6:NOTES.md`).

## Status

| Phase | State |
|---|---|
| 0–11 | done |
| 12 — VST3 hosting | built (VST3, CLAP, sandbox, PDC). Its acceptance test needs the owner's Windows PC (Vital, Surge XT, Dexed, Valhalla Supermassive). |
| 13 — Export | done |
| 14 — Polish & release | done. Still needs the owner's test on a fresh Windows PC with the installer. |
| Later list | done except the plugin items, which come with phase 12. |
| 15 — Remote control | done |
| 16 — Quick wins | done |
| 17 — More instruments | done (bundled plugins to be confirmed on Windows) |
| 18 — More effects | done |
| 18b — Realistic sound | done except a free choir and an ear check of drift on FM / e-piano / organ / pluck |
| 18c — Genre kits | done except the choir and CC0 sample packs per genre |
| 19 — Bigger features | modulators done; the rest planned |
| 20 — Ideas from LYNX, Nota, OpenDaw | done (2026-12-22) |
| 21 — MusiRaw | first version built (2026-11-30) |
| 22 — Features from other DAWs (2026) | done (2026-12-30) |
| 23 — Features from Ableton Live 12 and FL Studio 2025 | in progress (owner decisions 2026-12-27) |

Work order from here (owner, 2026-11-30, 2026-12-16): phase 20 in the order of its list, then phase 22, then MusiRaw; the owner's test of phase 12 (Vital, Valhalla, real sound) and phase 14's fresh-install check whenever the owner has time, with fixes from those tests first.

## Phase 0 — Foundation
- [x] Cargo workspace with all crates from ARCHITECTURE.md (empty stubs), `rust-toolchain.toml`, `.gitignore`, README; licence: ask owner (suggest MIT OR Apache-2.0)
- [x] GitHub Actions: windows-latest + ubuntu-latest → fmt, clippy -D warnings, test
- [x] `tracing` setup, `assert_no_alloc` wired as debug feature
**Done when:** CI green on both OSes; `cargo run` opens an empty eframe window titled with the app name.

## Phase 1 — Audio out
- [x] cpal backend: list devices, pick output, sample rate, buffer size; settings dialog; persist to settings.json
- [x] Test tone (sine) through the callback; xrun counter; CPU-load meter
- [x] Offline render path (no device) used by tests
**Done when:** you can choose your output device and hear a clean 440 Hz tone with no crackle at 256 samples.

## Phase 2 — Engine core
- [x] `AudioNode` trait, `CompiledGraph`, buffer pool, command/event rings, GC thread
- [x] Transport: play/stop/locate/loop; TempoMap tick↔sample; metronome (click node, accent on beat 1)
- [x] Graph hot-swap without clicks
**Done when:** metronome plays at any BPM, loop works, changing tempo while playing doesn't glitch; golden test for 4 bars at 120 BPM passes.

## Phase 3 — Project model
- [x] `Project` structs, RON save/load, version field + migration hook, undo/redo stack
- [x] New/Open/Save/Save As, recent files, autosave every 2 min
**Done when:** save → close → open restores everything; 100 random edits + undo all = original (proptest).

## Phase 4 — UI shell
- [x] Layout: transport bar (play/stop/rec/loop/BPM/time sig/position), track headers, timeline, bottom panel (editor/mixer tabs), browser side panel
- [x] Timeline: zoom (Ctrl+wheel), scroll, bar/beat ruler, snap grid (1/1 … 1/32, triplets), playhead follow
- [x] Add/delete/rename/reorder/color tracks; keyboard shortcuts table
**Done when:** UI holds 60 fps with 50 empty tracks; all transport controls drive the engine.

## Phase 5 — Audio clips
- [x] Import WAV/FLAC/MP3/OGG (drag & drop + browser), resample to project rate on import, copy into project folder
- [x] Peak cache (multi-resolution) + waveform drawing
- [x] Clip move, trim both edges, split, duplicate, delete, fades in/out, clip gain; multi-select
**Done when:** you can build a loop-based arrangement from samples and it plays back sample-accurately (golden test).

## Phase 6 — Mixer
- [x] Channel strips: fader (dB), pan (−3 dB law), mute, solo (incl. solo-safe for buses), peak + RMS meters, clip indicator
- [x] Bus tracks, sends (pre/post), output routing, master strip; cycle detection in routing
**Done when:** a drum bus with reverb send works; meters match offline-computed levels.

## Phase 7 — Audio recording
- [x] Input device/channel selection per track, arm, input monitoring (off/auto/on)
- [x] Record to WAV via disk thread (no RT allocations), punch in/out, loop recording creates takes
- [x] Recording latency compensation (measured/manual offset)
**Done when:** 30 min recording of 2 tracks has zero dropouts; recorded clip lines up with the metronome.

## Phase 8 — MIDI + piano roll
- [x] midir input, device selection, MIDI-learn groundwork; live play to armed instrument track
- [x] MIDI clips; piano roll: draw/erase, select (box/lasso), move, resize, duplicate, velocity lane, quantize (+ strength), transpose, keyboard preview
- [x] MIDI recording (replace/overdub), .mid import/export (midly)
**Done when:** you can play a keyboard into a track, edit it in the piano roll and hear it back identically.

## Phase 9 — Built-in instruments
- [x] Polysynth: 2 osc (saw/square/tri/sine, PolyBLEP), noise, SVF filter (LP/HP/BP) with env, amp ADSR, LFO, 16 voices, voice stealing, glide
- [x] Sampler: load sample, root key, ADSR, loop points, velocity → volume; simple drum mode (pad per note)
- [x] Generic parameter UI (knobs) + preset save/load
**Done when:** both instruments are playable from the keyboard without clicks/aliasing artifacts at high notes.

## Phase 10 — Built-in effects
- [x] Utility (gain/pan/phase), 8-band parametric EQ with spectrum view, compressor (sidechain-ready), delay (tempo-sync), reverb (FDN), limiter, saturation
- [x] Device rack: add/remove/reorder/bypass, drag between tracks
- [x] Parameter smoothing everywhere (no zipper noise)
**Done when:** each effect has a golden test and a CPU bench; dragging any knob while playing is click-free.

## Phase 11 — Automation
- [x] Lanes per track for any parameter (built-in + later VST3), draw/edit points, curves
- [x] Modes: read / write / touch / latch; record knob moves
- [x] Applied at 32-sample sub-blocks
**Done when:** a filter sweep drawn as automation renders identically every time.

## Phase 12 — VST3 hosting
- [x] Decide: own host layer on `vst3` bindings vs `vst3-host` crate (spike + write decision to NOTES.md)
- [x] Out-of-process scanner (`musiton --scan`) with timeout + blacklist; plugin cache JSON; plugin list by vendor/category (Options → Plugins…)
- [x] Load instrument + effect plugins, audio + MIDI events, parameters (incl. automation), state save/restore in project
- [x] Plugin editor in its own native window (HWND), resizable if supported
- [x] Plugin delay compensation (PDC)
**Done when:** Vital, Surge XT, Dexed and Valhalla Supermassive load, play, automate, save and reload correctly; a crashing plugin during scan doesn't affect the DAW.

## Phase 13 — Export
- [x] Offline bounce of full song / loop / selection → WAV (16/24/32f) / FLAC; dither for 16-bit; normalize option
- [x] Stem export (per track/bus); faster than realtime with progress bar
**Done when:** a 32-bit float export (no dither, no normalize) is bit-identical to the offline golden render of the same project.

## Phase 14 — Polish & release
- [x] Settings page, themes, full shortcut list, tooltips
- [x] Crash recovery from autosave; error dialogs instead of panics
- [x] Performance pass (profile with 32 tracks + plugins on the test PC); optional: parallel graph processing
  *(measured with 36 built-in synth tracks + effects in the cloud: ~39 % of one core; the run with plugins on the test PC follows phase 12)*
- [x] Windows installer via `cargo-packager`, `.musiton` file association, app icon
**Done when:** fresh Windows install → installer → open demo project → plays without dropouts.

## Later (after v1 features, before or with phase 12)
Order decided by the owner. Tick when done.

- [x] Tempo ramps (linear tempo changes between tempo points) and a tempo lane to edit them
- [x] MIDI CC lanes in the piano roll
- [x] Step sequencer
- [x] Sidechain routing UI (the compressor already has sidechain inputs)
- [x] Comping (choose the best parts of several takes)
- [x] Time-stretch / warp for audio clips
- [x] Video track (FFmpeg, shipped as an LGPL `ffmpeg.exe`)
- [x] With phase 12: CLAP hosting (`clack-host`), out-of-process plugin sandbox (per plugin, optional)

Dropped by owner decision: ASIO (proprietary SDK), LV2 (almost only on Linux). WASAPI stays the Windows backend.

## Phase 15 — Remote control (for testing on the owner's PC)
Owner decision (2026-11-25): first of the new phases, so Claude can test Musiton on the owner's Windows PC.
- [x] `musiton --remote-control`: local control port (127.0.0.1 only, off by default, token in the data folder)
- [x] `musiton --remote <command>`: client that sends one command and prints the answer
- [x] Commands: state (tracks, devices, transport, levels, dropouts, status, plugin failures), open/save/new, play/stop/locate, mouse clicks/drags, keys and text into the window, screenshot of the window, log tail, quit
- [x] Plugin self-test (`--check-plugins`, built) reachable the same way
**Done when:** from a shell on the owner's PC Claude can open a song, play it, read the levels, click through the UI and see screenshots.

## Phase 16 — Quick wins
Ideas taken from LYNX SHARE (ideas only, no code: it is AGPL).
- [x] Missing plugins keep a placeholder with their saved settings; they sound again once installed
- [x] Command search: a shortcut opens a search field for every command and setting
- [x] Capture automation: turn the knob moves made while playing (without recording) into automation afterwards
- [x] Export MP3 and OGG
- [x] Polysynth: unison voices with detune and stereo spread

## Phase 17 — More built-in instruments
Owner decision (2026-11-25): also plucked strings, a string/pad ensemble, an acid bass synth and more synth sounds; ship Surge XT and Dexed with Musiton.
- [x] Ship Surge XT, Surge XT Effects and Dexed (GPL-3.0) in a `plugins/` folder next to Musiton; found without a scan setting (all 6 files pass the Windows plugin check)
- [x] Also ship (owner decision: "alle"), where a free Windows 64-bit build exists: Cardinal Synth/FX, Dragonfly Reverb. sfizz, Odin 2, OB-Xd, Firefly Synth, Airwindows Consolidated and Vitalium have none (see NOTES)
- [x] Wavetable synth
- [x] FM synth
- [x] Drum synth (kick, snare, hi-hat … without samples)
- [x] Electric piano / organ
- [x] Plucked strings (physical model: guitar, harp, pizzicato)
- [x] String / pad ensemble
- [x] Acid bass (monophonic, slide and accent)
- [x] Presets for every new instrument (a range of synth sounds)

## Phase 18 — More built-in effects
- [x] Chorus, flanger, phaser
- [x] Filter with LFO (auto-filter, wah)
- [x] Noise gate and transient shaper

## Phase 18b — Realistic sound (owner decision 2026-11-26)
The owner finds the built-in instruments too alike and not real; unison/detune never sounds great. Both ways:
- [x] Owner decision: full quality, as big as needed. The NSIS installer cannot exceed ~2 GB, so the samples are not in the installer: Options → Sound library downloads each library from its original source (progress, resume, per-file CRC check) into the data folder
- [x] A built-in sample instrument plays SFZ instruments (regions by key and velocity, round robin, random, loops, envelopes, release samples, groups/off_by): what the free libraries use
- [x] Library list (licences checked): Salamander Grand Piano (CC BY 3.0), VSCO-2 Community Edition orchestra (CC0), VCSL (CC0)
- [x] More libraries: real drum kits (Virtuosity, Big Rusty), basses (Black and Blue, Meatbass), guitars (Black and Green), all CC0; the sample instrument reads their controller modulation, crossfades, velocity curves, hold and release decay
- [ ] Still missing: a free choir (none with a clean licence found yet), Sonatina (licence to check)
- [x] Polysynth sounds more alive: analog-style drift, random start phases, uneven unison spread, mono bass, drive (anti-aliased), just intonation
- [x] Polysynth for the owner's EDM songs: 9-voice unison, osc 3, sine sub, 24 dB slope, pitch envelope, per-voice chord glide; Ducker effect; presets Big room riff, Euphoric supersaw, Rolling bass, Gliding pad, Sine sub
- [x] Aloboi sound re-measured and rebuilt (clean just-intonation saws); Alobend-like root detection, retune threshold, overtone tuning, single-note pitch bend, high-band width; pitch bend through the whole app
- [x] The same for the wavetable synth and the string ensemble: "Analog drift" knob (pitch wander, uneven unison/detune, random start phases), shared `Drift` in `voices.rs`
- [ ] FM, electric piano, organ, pluck: check by ear whether drift helps (they model instruments that stay in tune)
- [x] Owner sends reference audio (Google Drive, also videos): measure spectrum, envelope, stereo width and detune and match the presets to it ("Raw stab")

## Phase 18c — Genre kits (owner request 2026-11-26)
Per genre a project template (File → New from template: tracks, instruments, effects, tempo and a short example of beat and melody) and a sound pack (presets plus one-shot sounds in the browser). Owner decisions: both templates and sound packs; sounds synthesized by Musiton itself, plus free (CC0) samples where the licence is clean; every template has an example.
- [x] Templates infrastructure (shared with the demo song), File → New from template, command search
- [x] Raw (just-intonation distorted saws, the owner's reference)
- [x] Phonk (2022/23 drift phonk: melodic 808 cowbell, distorted 808, Memphis triplet hats) and Tekk (hardtekk: distorted 4/4 kick, offbeat bass, high lead)
- [x] Trap / hip-hop, house, techno, hyperpop, hardstyle
- [x] Genre environments (owner: "own Musiton sections"): per song, chosen in the transport bar; instrument menu and preset lists show only the genre's sounds, "Show all" lists everything
- [x] Sound packs: genre one-shots rendered by Musiton's own synths into the data folder (browser → Sounds), genre presets on the instruments
- [x] Epic orchestral: strings, horns, timpani, harp from VSCO-2 when installed (built-in sounds otherwise)
- [ ] Choir: waits for a free choir library with a clean licence
- [x] EDM (owner's 11 reference songs): genre environment, presets (EDM bass, Big room lead, Melodic pluck, Hard lead, Riser, Big room kit), two arranged full-song templates, sound pack
- [x] EDM: reach the references' loudness (drops now −9.0 / −8.5 dBFS RMS, crest ≈ 8.5 dB) and a brighter, wider top end
- [x] SFZ instruments load in the background (no freeze while a big library decodes)
- [ ] Free CC0 sample packs per genre through the sound library downloader (licence checked per pack)

## Phase 19 — Bigger features
- [x] Chord lane under the ruler; the piano roll can follow it
- [x] Project versions (named snapshots of a song)
- [x] DAWproject (`.dawproject`) import and export
- [x] Modulators (LFO, envelope, macro) for any knob of the built-in devices
- [ ] Modulators on plugin parameters
- [x] MIDI controllers: profiles for common controllers and "Link to controller" on any knob
- [x] Ableton Link (tempo sync with other apps) — optional GPL build (`--features link`)

## Phase 20 — Ideas from LYNX SHARE, Nota and OpenDaw (owner decisions 2026-11-30)
Ideas only: these projects are AGPL / GPL, no code is taken.
- [x] Quality of life: clip and note copy/paste, Alt-drag repeat, track duplicate, loop / zoom to selection, tap tempo, arrow keys, start window with recent songs, browser with categories, tree, search, preview and drag and drop
- [x] Undo history, ghost notes, smooth follow, notice cards, open song folder, scale highlight and chords, arpeggiate / strum, export chime and loudness report
- [x] Mallets instrument; more realistic e-piano, organ, strings, pluck; about 40 new presets
- [x] Modulators; song as text (`--print-song`); music-theory review agents; developer skills; numbered architecture rules; device registry and folders; silent effects sleep; AI control over MCP (`--mcp`)
- [x] Live pictures in devices (each device draws what it does)
- [x] Looper pads (16 pads and more as needed, live loops that become clips)
- [x] Soundify: one-click download with checksum and updates, presets by genre, plugin parameters for the assistant
- [x] Linux plugins: plugin windows, and one-click downloads for Linux (to be tried by the owner on a real Linux computer)
- [x] Big songs: silent instruments, effects and strips cost next to nothing; the mixer draws only what is on screen; tested with 200 tracks
- [x] GM sound set from a free SoundFont (SF2 loader, downloaded on demand)
- [x] Count-in, pause, discard-and-retry take
- [x] Clip tools: consolidate, reverse audio, insert / duplicate time, ADSR per audio clip
- [x] MIDI effects (arpeggiator, chord, scale, velocity, random, note length)
- [x] Drum rack with choke groups and factory kits
- [x] A/B morph synth
- [x] Note generators (Rhythm, Euclid, Seed, Stacks, Shape in the piano roll and over MCP)
- [x] Effects: bit crusher, vintage (tape / vinyl), beat repeat, analyzer, tremolo / auto pan, multiband dynamics (vocoder dropped, owner decision)
- [x] MIDI learn (right-click a knob → Link to MIDI controller); [x] version history (File → Versions…)
- [x] Preset ‹ › stepping and A/B compare for effects
- [x] Smart samples (tempo / key detection, similar sounds)

## Phase 22 — Features from other DAWs (owner decisions 2026-12-16)
Picked by the owner from the 2026 releases of Ableton Live 12.4, FL Studio 2026, Bitwig 6, Logic 12, Cubase 16 and the open DAWs Nota and LYNX SHARE (ideas only, no code). In this order:
- [x] Project key: one key for the song, key changes as markers; piano roll scale, chord tools and devices follow it (Bitwig 6, LYNX key markers)
- [x] Piano roll tools: paint, line, chord stamp, chopper (split notes into a rhythm), stretch a selection to a new length (Nota, LYNX, Cubase 16)
- [x] Linked clips: copies of a clip stay linked, editing one changes all; "Unlink" makes a copy its own (Bitwig clip aliases, Nota)
- [x] Lyrics under the notes and a notes window in the song (Cubase 16, LYNX)
- [x] Shortcut sets: Musiton, FL Studio, Ableton Live or Reaper style key map, single keys can be changed (LYNX)
- [x] Import: M4A / AAC samples; LMMS projects (.mmp, .mmpz) like the DAWproject import (LYNX)
- [x] Freeze / bounce: render a track with its instrument and effects to audio (CPU saving), unfreeze returns it (Ableton, Nota)
- [x] Sampler slicing: cut a loop at its hits into pads / keys (Nota, Bitwig 6.1)
- [x] Warp markers: move single hits of an audio clip in time (Bitwig 6.1)
- [x] Per-note pitch curves and vibrato drawn in the piano roll (Nota)
- [x] Accompaniment players: bass, chords and arpeggio parts generated from the chord lane in the song's style, editable afterwards (Logic Session Players, Cubase pattern generator)
- [x] Granular instrument: pads and textures from any sample (Logic Alchemy, Bitwig)
- [x] Melody to notes: a sung or played melody (audio clip) becomes notes, with its slides and vibrato as pitch curves
- [x] Score: an instrument track shown as sheet music, to print or export (PDF and MusicXML)
- [x] Learning book in the app (owner, 2026-12-26): well-structured pages, like a small book, with everything important about Musiton; look first at what is there (help, tooltips, README)
- [x] More, finer and more versatile settings (owner, 2026-12-26): look through the options and devices first, then list what is missing
**Done when:** each item works from the UI and over MCP where it edits the song, with tests; the owner has tried them.

## Phase 23 — Features from Ableton Live 12 and FL Studio 2025 (owner decisions 2026-12-27)
Picked by the owner from a list of 36 questions; ideas only, no code. The open items of phase 22 come first: granular instrument, then the learning book and the settings. The order inside this phase is free ("egal"); planned from the smaller, daily things to the big ones.

Notes and rhythm:
- [x] Capture notes: what was played on the keyboard without recording becomes a clip afterwards
- [x] Grooves: ready ones, and the timing and velocity of a clip as a groove for others
- [x] Notes with a probability
- [x] Pan and filter per note
- [x] Drums as a fourth accompaniment part

Mixing and effects:
- [x] Stutter / tape stop / scratch effect on drawn patterns (Gross Beat)
- [x] Convolution reverb (rooms from impulse responses)
- [ ] Vocoder (dropped earlier, wanted again)
- [x] Multiband distortion (Roar)
- [x] One-knob loudness effect (Soundgoodizer)
- [x] Parallel effect chains
- [x] Load window: what every track and effect costs, history, cores, graphics (owner, 2027-01-01)
- [ ] The level of a track moves any knob (peak controller)
- [ ] Formulas that move knobs
- [ ] Macro snapshots: store the state of the macros and switch between them

Voice and audio:
- [ ] Live pitch correction, then a note editor for sung notes (NewTone)
- [ ] Harmony voices from one voice
- [ ] Stem separation into six parts (vocals, drums, bass, guitar, piano, other), the model downloaded only on a click. The free model needs an owner decision on its licence before building
- [ ] Drum audio to notes
- [ ] Audio editor with a spectral eraser (Edison)

Instruments:
- [ ] Additive synth
- [ ] Layered instruments, split by keys and velocity
- [ ] Own samples on key and velocity zones in the window

Live:
- [ ] Session view: a clip matrix with scenes, beside the arrangement (replaces or takes in the looper pads; to be planned first)

Later: tunings from .scl files, removing room reverb, guitar amp and pedals, phone as a remote control, help chat (after the learning book). Only if the owner gets such a keyboard: MPE.
Not wanted: images to sound, free patching (Patcher), music video pictures.
**Done when:** each item works from the UI and over MCP where it edits the song, with tests; the owner has tried them.

## Phase 21 — MusiRaw (owner decision 2026-11-30)
A second program (`musiraw`) in the same workspace with its own simple screen for the Raw style; engine, synths and export shared.
- [x] A few big controls for the Raw synth instead of many knobs (bright, body, glide, room, sub; three chord sounds, three subs, two kits)
- [x] Click a chord: just intonation and the measured Raw voicing follow (chords of the key with numerals, all chords on request)
- [x] Sections (intro / part / chorus …) and song order, the five Raw styles, Raw template drums, play / record / export WAV, open in Musiton
- [x] Windows Start-menu shortcut for MusiRaw (the installer ships the program next to Musiton)
- [x] "Loud" switch: a limiter on the whole song
