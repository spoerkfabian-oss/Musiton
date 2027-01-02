# ARCHITECTURE.md

How Musiton is built. This describes the code as it is. Parts that are still planned are marked **(planned)**. Deviations from the original plan are explained in [NOTES.md](NOTES.md).

## 1. Goals for v1

- Audio recording and arrangement.
- MIDI with a piano roll.
- A mixer with buses and sends.
- Built-in instruments and effects.
- Automation.
- VST3 and CLAP hosting (in-process or sandboxed).
- Offline export.

Windows first; Linux must compile and pass CI.

## Rules (R-*)

Numbered so code comments and reviews can cite them. They hold for every change.

| Rule | Statement |
|---|---|
| **R-1** | The audio thread (everything reachable from `AudioNode::process` and the cpal callback) never allocates, frees, locks, blocks, does I/O or panics. Debug builds abort on allocation there. |
| **R-2** | Threads talk through `rtrb` SPSC rings (`EngineCommand` in two lanes, see §5), atomics (`EngineShared`, meters) and `mpsc` for workers. Old objects leave the audio thread through the GC ring. |
| **R-3** | The running graph is replaced, not edited: structure changes build a new `CompiledGraph` (`SwapGraph`, 10 ms cross-fade); parameters go as `SetParam`, notes as `NodeData`. |
| **R-4** | The `Project` in the UI thread is the single source of truth. Every change is an `Edit` through the undo stack; the app then diffs the project against what the engine has. |
| **R-5** | A render does not depend on the device buffer size: automation and modulation are evaluated on the 32-sample song grid (the graph is only split where a value changes), events are sample-accurate. Every effect and every synth (not the sample players; synths with tone / cutoff knobs turned mid-render) is rendered with blocks of 256 and 61 frames and must match within 1e-6 (`every_effect_…` / `every_instrument_is_independent_of_the_block_size`); the app's graph golden renders at 256, 100 and 333. Per-sample work that runs every *n* samples uses a per-device sample counter, never the index inside a block. |
| **R-6** | Time types: samples `f32`, sample positions `u64`, musical time in ticks `i64` (PPQ 960). The `TempoMap` is the only conversion between ticks and samples. |
| **R-7** | IDs are newtypes (`TrackId`, `ClipId`, `DeviceId` …) and are never reused (`next_id` is not undone). Raw indices never cross a thread boundary. |
| **R-8** | Songs stay loadable: new fields are optional (`#[serde(default)]`), device parameters are appended and never renumbered, type ids never renamed; breaking changes need a migration in `musiton-project/src/file.rs` and the owner's approval. |
| **R-9** | Crate direction as below; `musiton-engine` never depends on `musiton-ui` or `musiton-project`. `unsafe` only in `musiton-plugin-host` and in `musiton-engine`'s `parallel` module (the crate denies it everywhere else), each block with a `// SAFETY:` comment. |
| **R-10** | Errors: `thiserror` in libraries, `anyhow` only in the app; problems reach the user as notice cards or dialogs, never as a crash. Logging with `tracing`, never from the audio thread. |
| **R-11** | Every DSP node has an offline test; sound changes are intended, recorded in NOTES.md and re-blessed with `MUSITON_BLESS=1`. Owner-approved sounds stay as they are unless the owner asks. |

## 2. Crate layout (Cargo workspace)

```
musiton/
├─ crates/
│  ├─ musiton-core/         # time (ticks, samples, TempoMap, TimeSig, Meter), ID newtypes, units (dB, pan law),
│  │                        # AudioData/Peaks, ParamInfo. No dependency on other Musiton crates.
│  ├─ musiton-dsp/          # pure DSP: oscillators (PolyBLEP, noise), SVF + biquad + ladder filters, ADSR,
│  │                        # delay line, smoothing, FFT, mipmap resampling, WSOLA time-stretch, anti-aliased
│  │                        # waveshaper (ADAA), 2× oversampling, loudness (LUFS), sample analysis
│  │                        # (`analysis/`: tempo, key, note, melody, similarity). No threads, no I/O.
│  ├─ musiton-engine/       # real-time engine: AudioNode trait, compiled graph (levels), transport,
│  │                        # command queue (queue.rs: two lanes + waiting room), multi-core workers
│  │                        # (parallel.rs, the only `unsafe` here), live MIDI input (live_midi.rs), GC thread, automation, nodes (clip
│  │                        # player, MIDI track, strip, FX slot, …)
│  ├─ musiton-devices/      # built-in instruments in instruments/ (polysynth, sampler, granular, SFZ player, FM,
│  │                        #   wavetable, acid bass, organ, electric piano, plucked strings, string
│  │                        #   ensemble, drum synth, drum rack, morph synth, mallets) and effects in effects/; shared voice
│  │                        #   handling in voices.rs. One registry in lib.rs (INSTRUMENTS, EFFECTS):
│  │                        #   each entry has its parameters, presets and a `create` function;
│  │                        #   genres.rs (genre environments), controllers.rs (MIDI controllers)
│  ├─ musiton-io/           # cpal audio in/out, midir MIDI, file decode (symphonia), resample (rubato),
│  │                        # recording disk thread, WAV/FLAC export, video via an ffmpeg child process
│  ├─ musiton-project/      # project model (source of truth), RON save/load + migrations, Edit/undo;
│  │                        # pure edit helpers clip_edit, time_edit, note_edit, note_tools (strokes, chop, stretch), groove, score (a track as notation: rhythm, voices, spelling; `score/layout.rs` places it on paper as lines, signs and texts), cc_edit, comp, snap; accompany (clips that follow the chord lane: `UndoStack` calls `follow` after every edit, undo and redo), links (linked clips: `Edit::ReplaceClip` writes shared content to all copies); keys (notes follow a key change); lyrics (`Syllable` on each `Note`, text ↔ notes ↔ MIDI lyric events); note generators (generate)
│  ├─ musiton-ui/           # egui views: arrangement, piano roll, audio clip editor (`audio_view.rs`), mixer, device panel (+ device_picture:
│  │                        # live pictures), step sequencer, sheet music (`score_view.rs`), chord lane, song parts (`part_lane.rs`), key flags and popup, looper pads, GM names;
│  │                        # `keymap.rs`: commands and their keys (sets, own changes; views ask `keymap::pressed(ctx, Command)`, never for a key), `shortcuts.rs`: the window for them;
│  │                        # `look.rs`: fonts, colours, spacing, knob and fader for every view, `icons.rs`: transport icons, `window_bar.rs`: window buttons, moving and resizing (no system frame), windows beside the main one (`own_window`), `prefs.rs`: the user's wishes that widgets read (`prefs::get(ctx)`: colour, track height, knob speed, new notes)
│  ├─ musiton-plugin-host/  # VST3 + CLAP hosting (scanning, instances, sandbox); FFI `unsafe` lives here
│  ├─ musiraw/              # the `musiraw` binary: a simple Raw-style screen (song.rs model, chords.rs
│  │                        # Raw voicings, build.rs → Project via the Raw template parts, app.rs UI)
│  └─ musiton-app/          # the `musiton` binary: wires everything; settings, autosave, crash recovery,
│                           # (`lib.rs` shares engine_graph, assets, export, templates, library,
│                           # settings, warp, midi_record, dawproject, lmms, control and mcp with MusiRaw
│                           # and the `musiton-mcp` binary)
│                           # (`book/`: the pages of the learning book, shown by `learning_book.rs`)
│                           # (`main.rs` holds `App` and the frame; its methods are split by theme into
│                           # `app_audio.rs`, `app_engine.rs`, `app_export.rs`, `app_load.rs`, `app_media.rs`, `app_freeze.rs`,
│                           # `app_menu.rs`, `app_midi.rs`, `app_pads.rs`, `app_plugin_remote.rs`, `app_plugins.rs`, `app_profile.rs`,
│                           # `app_remote.rs`, each also holding its part of `App`'s state as a
│                           # sub-struct (`AudioIo`, `Recording`, `Exports`, `MediaJobs`, `Windows`,
│                           # `MidiState`, `PluginState`, `RemoteState`); clip tools in
│                           # `clip_tools.rs`, slicing loops in `slicing.rs`, melody to notes in `melody.rs`, what was played without recording in `capture.rs`, sheet music in `app_score.rs` (files: `score_pdf.rs`, `musicxml.rs`), song versions in `versions.rs`, Ableton Link in
│                           # `link.rs`, MIDI controllers in `controller.rs`, thread
│                           # priority and full power on Linux in `power.rs`),
│                           # project → engine graph translation, export, demo song and genre templates
│                           # (`templates.rs`, one builder for both), genre sound packs, sound library
│                           # downloads (`library.rs`: ureq + zip), SFZ instruments read on worker
│                           # threads (`assets.rs`: `SfzLoader`), self-update from GitHub
│                           # releases (`update.rs`), browser with categories, folder tree, search,
│                           # preview and device drag and drop (`browser.rs`), index of what was heard
│                           # in sample files (`sample_index.rs`), start window (`start.rs`),
│                           # installer config;
│                           # `musiton --scan <file>` is the out-of-process plugin scanner
├─ packaging/claude-plugin/ # Claude plugin (plugin.json + .mcp.json) that starts musiton-mcp.exe
└─ scripts/                 # musiton-mcp.sh (Claude Code here), test-mcp.ps1, make-claude-plugin.ps1
```

Dependency direction (arrows point to dependencies):

```
dsp (none)          engine → core, dsp        devices → core, dsp, engine
io → core, engine   project → core            ui → core, project
plugin-host → core, engine
app → core, dsp, engine, io, project, ui, devices, plugin-host
musiraw → app (library part), core, engine, io, project, devices
```

- `musiton-engine` never depends on `musiton-ui` or `musiton-project`. The app translates the project into engine graphs (`musiton-app/src/engine_graph.rs`).
- `musiton-devices` depends on the engine because devices implement its `AudioNode` trait.
- Integration and golden tests live in each crate's own `tests/` folder. There is no top-level `tests/` folder.

## 3. Libraries

| Purpose | Crate | Note |
|---|---|---|
| Audio I/O | `cpal` | WASAPI on Windows, ALSA on Linux. ASIO will not be supported (owner decision). |
| MIDI I/O | `midir` | |
| MIDI files | `midly` | .mid import/export |
| GUI | `egui` + `eframe` (wgpu backend) | immediate mode; custom painters for timeline, piano roll, meters |
| File dialogs | `rfd` | |
| Decoding | `symphonia` | WAV, FLAC, MP3, OGG, AIFF, AAC / ALAC (`mp4.rs` reads where the sound begins: encoders put silence in front) |
| Writing | `hound` (WAV), `flacenc` (FLAC) | |
| Resampling | `rubato` + `audioadapter-buffers` | import at project rate; background conversion to the device rate |
| RT messaging | `rtrb` | SPSC rings (commands, live MIDI, recording chunks, GC) |
| Deferred drop | own GC thread | replaced graphs and data are freed off the audio thread; if the system refuses the thread, `EngineHandle` frees them on the UI thread |
| RT checks | `assert_no_alloc` | debug builds only |
| Serialization | `serde` + `ron` (project), `serde_json` (settings, session locks) | |
| Paths | `directories` | config and data folders per OS |
| Errors/logs | `thiserror` (libraries), `anyhow` (app), `tracing` | |
| Tests | `proptest`, `criterion`, `approx` | UI tests drive `egui::Context::run_ui` directly |
| Packaging | `cargo-packager` (NSIS), `winresource` (exe icon) | |
| Timesaver (feature `profiling`, on by default) | `trace-client` (Timesaver, git dependency pinned to one commit) | the repository must stay reachable for every build; only `musiton-core` uses it |
| VST3 | `vst3` (raw bindings generated from the MIT-licensed SDK headers) with our own host layer | phase 12 |
| CLAP | `clack-host` | phase 12 |
| Plugin windows on Linux | `x11rb`, `libc` | `window_x11.rs`: an X11 window the plugin embeds into (XEmbed). Linux plugins have no event loop of their own: `run_loop.rs` (VST3 `IRunLoop`) and `clap_callbacks.rs` (CLAP timers, file descriptors) call them back from the UI thread, in `App::logic` so it also works while Musiton is minimized; `xlib_errors.rs` keeps a plugin's X error from ending Musiton |
| Video | FFmpeg (LGPL build of `ffmpeg.exe`, shipped next to `Musiton.exe`, run as a child process) | video track: preview frames as raw RGBA over a pipe, sound extracted to WAV |

## 4. Threads

| Thread | Does | Talks via |
|---|---|---|
| UI (main) | egui, owns the `Project` and its undo stack, builds engine graphs | `EngineCommand` ring → audio; reads `EngineShared` atomics |
| Audio output (cpal callback) | runs the engine block by block; catches panics (release) and outputs silence | rings + atomics only |
| DSP workers (`musiton-dsp-N`, live `musiton-live-N`, up to 3) | help the audio thread run one graph level at a time (`parallel::Workers`): the graph is sorted into levels of nodes that do not depend on each other (all track chains, then buses, …); the audio thread publishes a level, every thread claims nodes by compare-exchange, the audio thread spins until all are done. Same samples as one core. In live playback they only help while a song would take more than half of one core's time (`Demand`), because the audio thread must wait for a helper the system interrupts; renders use them always. They stay awake during a block and 0.25 ms after it, then sleep until 0.2 ms before the next one is due (`Beat`); a panicking node is contained on a worker and ends the job cleanly on the audio thread (the audio thread never waits for a sleeping worker: it does the work itself). `MUSITON_THREADS` = total threads (1 = off) | atomics only |
| Audio input (cpal callback) | copies input frames into a ring read by the output callback | ring |
| Disk (recording) | writes recorded chunks into WAV takes | ring from the audio thread, channel to the UI |
| GC | drops objects the audio thread retired (old graphs, tempo maps, node data) | ring from the audio thread |
| Workers (short-lived) | import + decode, rate conversion to the device rate, time-stretching warped clips, listening for the hits of an audio file, extracting a video's sound, export | `std::sync::mpsc` channels |
| Received sounds (`musiton-received`) | looks once a second into the folder the other apps send to and moves complete WAV files into the data folder's `Received` (`received.rs`) | `mpsc` channel to the UI |
| MIDI input (midir callback) | pushes raw MIDI bytes | ring to the audio thread |
| Video | follows the playhead: keeps one `ffmpeg` process streaming frames while playing, decodes single frames while stopped | `mpsc` channels to/from the UI; pipe from `ffmpeg` |
| Plugin sandbox (subprocess, optional per plugin) | `musiton --plugin-host …` runs one plugin; its audio thread serves blocks from shared memory, its main thread handles control messages and the editor | shared memory file (audio, events; one block pipelined) + length-prefixed JSON on stdin/stdout |
| Sample analysis (`musiton-samples`) | one thread listens to the files the browser shows (newest first) and those of a similarity search; waits while recording, works at most half of the time during playback (`sample_index.rs`) | channel to the UI; results by path, size and time in `analysis/samples.json` in the data folder (at most 50,000, at most one write per 30 s) |
| Scanner (subprocess) | `musiton --scan <file>` loads one plugin file and prints its plugins; killed after 20 s | JSON on stdout → `plugins.json` cache in the data folder |
| AI control | With the setting "Allow an AI assistant to edit the song" (or `--remote-control`) the control port is open. `musiton --mcp` is a separate process speaking MCP (JSON-RPC 2.0 lines on stdin/stdout); each tool call becomes one control-port command (`song`, `catalog`, `edit` with an `ai::SongEdit`, `undo`, `play` …). `ai.rs` turns song edits into one undo `Edit` each (`ai_generate.rs`, `ai_notes.rs` reads `generate_notes` settings) | JSON lines over the control port `musiton-mcp NAME key=value …` sends one tool call the same way from a shell (`mcp::run_cli`). |
| Touchpad pinch (Linux) | winit 0.30 reports pinches on macOS only. `musiton-plugin-host/src/pinch.rs` (the crate that may use FFI) listens itself: on Wayland through `zwp_pointer_gestures_v1` with an event queue of its own on the window's connection, on X11 through XInput 2.4 on a connection of its own (main window only). The app asks it once per frame, `musiton_ui::view::set_pinch` passes the factor to the views, and it is dropped before the window closes. |
| Plugin self-test | `musiton --check-plugins <report.txt>` checks every installed plugin, each in its own `musiton --check-plugin …` process (load, sound, settings round trip, editor, sandbox); for remote checks where nobody can listen | plain-text report file |
| Remote control | `musiton --remote-control` opens a control port on 127.0.0.1 (token in `remote.json` in the data folder); `musiton --remote '<json>'` sends one command (state, open/save, play/stop/locate, click/drag/key/text into the window, screenshot, log, quit). Each connection gets its own thread; requests are taken in `App::logic`, which eframe runs also while the window is minimized or hidden (`ui` is not called then). After handling a command, `logic` asks eframe for a `ui` pass even while hidden (`RequestPaintWhileHidden`), where playback, the sound graph and fed input take effect. The MCP server waits at most 5 s (`control::MCP_TIMEOUT`) and sends that time along (`within`); the app drops a command whose client stopped waiting, so a retry does not run it twice. Input is injected through `raw_input_hook`, one step per frame (`remote.rs`); the Ctrl+K command search (`command_search.rs`) runs editor shortcuts through the same injector | one JSON line each way |

**"Send to Musiton", version 1** (contract with Soundify and other apps of the owner; also in the Knowledge repository, `Creative-Hub.md`): the shared folder is `%LOCALAPPDATA%\CreativeSuite\ToMusiton`, on Linux `$XDG_DATA_HOME/creative-suite/to-musiton` (else `~/.local/share/…`). A sender writes `<App> - <name>.wav.part` and renames it to `.wav` when it is complete, never over another file. Musiton takes only plain `.wav` files from the folder itself (no links, no sub-folders); one it cannot read four times in a row stays there and is told once per start.

**Watching with Timesaver** (`musiton_core::profile`, cargo feature `profiling`, on by default; without it every macro and function is empty): `zone!`, `frame_mark!` and `counter!` are real-time safe and only record on threads registered for the running recording. The audio callback uses a `profile::Guest`: other threads make its buffer when the stream opens or a recording starts, the callback only swaps it in. Musiton's own threads register with `profile::sync_thread` at a safe point (a DSP worker without an item, `App::logic`); that allocates their buffer once per recording. Every node of a graph gets a zone named after its type (`AudioNode::profile_name`). `App` starts and ends recordings (`app_profile.rs`): live from the start of the program or into a file. A live session starts the measuring of an installed Timesaver, and `profile::remember_crashes` keeps its latest part on disk until a normal end, so the threads record all the time; MusiRaw starts the live one in `main`.

**Frozen tracks** (`musiton-project/src/freeze.rs`, `app_freeze.rs`): `Track::frozen` holds the rendering (an asset, taken before the fader, without the strip's pan law and the plugins' latency) with the tempo and keys it was made for. `engine_graph` plays it in place of the instrument and effects while `Track::plays_frozen` says that it still fits. `UndoStack::perform` refuses edits that `freeze::locked_track` finds on a frozen track. `freeze::solo_song` is the song that is rendered: the track and all that steers its sidechains.

**Load window** (`app_load.rs`, `system_load.rs`, `musiton-ui/src/load_view.rs`): the callback adds its work and the length of its sound to `EngineShared` (`add_work`), each helper thread adds its own (`Workers::spent`). Twice a second the app takes the difference, always, so the history is there when the window opens. `CompiledGraph::loads` (`musiton-engine/src/load.rs`) holds one counter per node; they run only while the window is open or the assistant asks (`get_load`), because every node then reads the clock twice. `GraphInfo::owners` says for which track and device each node works. Cores, memory and graphics card are read once a second on a thread of its own that lives as long as the window (`sysinfo`, `/proc/self/fdinfo`, `gpu_busy_percent`, `nvidia-smi`).

There is no `EngineEvent` ring. The UI needs only the latest playhead, CPU load, dropout count, meters and recording status, so these are atomics in `EngineShared` and in the meters.

## 5. Core data structures (simplified)

```rust
// ---- musiton-core ----
pub const PPQ: i64 = 960;
pub struct Tick(pub i64);              // musical position
pub struct SamplePos(pub u64);         // absolute sample position
pub struct TempoMap { /* points + cached seconds per point; binary-search lookups, RT-safe */ }
pub struct TempoPoint { tick: Tick, bpm: f64, ramp: bool } // ramp = linear glide to the next point
pub struct TimeSig { num: u8, den: u8 }
pub struct Meter { segments: Vec<MeterSegment> }          // start signature + changes at bar starts;
                                                          // bar/beat lookups (bbt, bar_tick, bar_start …)
pub struct ParamInfo { id, name, min, max, default, kind /* linear/log/int/toggle/choice */, unit,
                      group /* titled knob box in the device panel; display only, never stored */ }
// Devices set groups with musiton_core::params::grouped(PARAMS, &[(group, &[ids])]).

// ---- musiton-project (UI-side source of truth, serialized as RON) ----
pub struct Project {
    pub version: u32, pub sample_rate: u32,
    pub tempo: TempoMap, pub time_sig: TimeSig, pub meter_changes: Vec<MeterChange>,
    pub tracks: Vec<Track>,                 // in display order
    pub master: ChannelStrip,
    pub assets: Vec<Asset>,                 // audio files in the project folder
    pub markers: Vec<Marker>,
    pub loop_range: Option<(Tick, Tick)>, pub loop_enabled: bool, pub metronome: bool,
    pub punch_range: Option<(Tick, Tick)>, pub punch_enabled: bool,
    pub next_id: u64,                       // never undone, so ids are never reused
}
pub enum TrackKind { Audio, Instrument, Bus, Folder }
pub struct Track {
    pub id: TrackId, pub name: String, pub color: [u8; 3], pub kind: TrackKind,
    pub clips: Vec<Clip>,
    pub strip: ChannelStrip,
    pub output: OutputRoute,                // Master | Bus(TrackId)
    pub record: RecordSetup,                // armed, monitor (Off/Auto/On), input (Mono/Stereo)
    pub devices: Vec<DeviceSlot>,           // instrument first (instrument tracks), then effects
    pub midi_effects: Vec<DeviceSlot>,      // MIDI effects before the instrument (saved only when not empty)
    pub automation: Vec<AutomationLane>,
    pub parent: Option<TrackId>,            // folder this track sits in
}
pub struct ChannelStrip { gain_db, pan, mute, solo, solo_safe, sends: Vec<SendRoute> }
pub struct SendRoute { target: TrackId, level_db: f32, pre_fader: bool }
pub enum Clip { Audio(AudioClip), Midi(MidiClip) }
pub struct AudioClip { id, asset, start: Tick, length: Tick, source_offset, gain_db, fade_in, fade_out, muted }
pub struct MidiClip  { id, start: Tick, length: Tick, notes: Vec<Note> }
pub struct Note { pitch: u8, velocity: u8, start: Tick /* relative to clip */, length: Tick, channel: u8 }
pub struct DeviceSlot { id: DeviceId, bypass: bool, kind: DeviceKind,
                        paths: Vec<ParallelPath> /* of a `parallel` device: slot + name */,
                        path: Option<PathRef> /* the path this effect is in: device + slot */ }
// The device list stays flat: an effect in a parallel path sits in `Track::devices` like any
// other, so automation, modulators, plugins and undo need no special case. `chain_at(devices,
// place)` lists one chain; remove and move devices with `remove_device` / `take_device`, which
// take a parallel device's effects along. A `path` that no longer exists means the main chain.
pub enum DeviceKind { Builtin { type_id: String, params: Vec<(u64, f32)> /* only changed ones */, samples } }
                    // Vst3 { … } comes with phase 12
pub struct AutomationLane { target: ParamTarget /* Volume | Pan | Device{device,param} */,
                            points: Vec<AutoPoint>, mode: AutoMode /* Off/Read/Write/Touch/Latch */ }
pub struct AutoPoint { tick: Tick, value: f32 /* normalized 0..1 */, curve: f32 /* −1..1 */ }

// Undo: every change is an `Edit` enum value. "Set" edits swap the stored value with the
// project's (apply = revert); add/remove edits carry the moved object; `Batch` = one step.
pub enum Edit { AddTrack{..}, RemoveTrack{..}, MoveTrack{..}, SetStrip{..}, AddClip{..},
                SetAutomation{..}, SetParent{..}, RelinkAsset{..}, Batch(Vec<Edit>), /* … */ }

// ---- musiton-engine (audio side) ----
pub struct ProcessContext<'a> {
    pub sample_rate: f32, pub frames: usize, pub playing: bool, pub sample_pos: u64,
    pub tempo: &'a TempoMap, pub meter: MeterSegment /* signature at the block start + where it began */, pub metronome: Option<Click>,
    pub inputs: &'a [Vec<f32>], pub recording: bool, pub punch: Option<(u64, u64)>,
    pub live_midi: &'a [Event],
}
pub struct Event { pub offset: u32 /* sample within block */, pub kind: EventKind }
pub enum EventKind { NoteOn { ch, key, vel }, NoteOff { ch, key }, Cc { ch, cc, val },
    Tune { ch, key, semis } /* pitch of one sounding note, every 64 samples; `core::bend::NoteBend` on the note */,
    Shade { ch, key, shade } /* pan and filter of one sounding note, right after its start; `core::shade::NoteShade` on the note, `devices::shade::Shade` in every voice */,
    AllNotesOff, Param { id, val } }
pub trait AudioNode: Send {
    fn num_inputs(&self) -> usize; fn num_outputs(&self) -> usize;
    fn prepare(&mut self, sample_rate: f32, max_block: usize);   // allocate here, never in process
    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]);
    fn reset(&mut self);
    fn latency(&self) -> u32 { 0 }                               // delay compensation
    fn sleeps_in_silence(&self) -> bool { false }                // effects may sleep (FxSlot)
    fn is_idle(&self) -> bool { false }                          // instruments: nothing left to play
    fn skip(&mut self, ctx: &ProcessContext) {}                  // instead of `process` while asleep
    fn tail_frames(&self) -> usize { 0 }                         // silent gaps before more sound
    fn params(&self) -> &[ParamInfo] { &[] }
    fn set_param(&mut self, id: ParamId, value: f32) {}
    fn receive(&mut self, data: Box<dyn Any + Send>) -> Option<Box<dyn Any + Send>>; // NodeData swap
}
pub enum EngineCommand { Play, Stop, CountIn{..}, Locate(SamplePos), SetLoop(..),
    SetTempoMap(Box<TempoMap>), SetMeter(Box<Meter>), SetKeys(Box<SongKeys>), SetMetronome(bool), SetInput(..),
    SetRecording(bool), SetPunch(..), SetMidiInput(..), PreviewNote{..}, Audition(..),
    SetAutomation(..), SwapGraph(Box<CompiledGraph>), NodeData{..}, SetParam{ node, id, val } }
```

**Key pattern:**
1. The UI edits the `Project`.
2. The app compares the project's structure with the running graph:
   - **Structural changes** (audio clips, routing, sends, record setup, instrument type or samples, effect chains) build a new `CompiledGraph`. It goes over the ring as `SwapGraph`, and the engine cross-fades old and new for 10 ms. The old graph goes to the GC thread.
   - **Parameter changes** (fader, pan, mute/solo, device parameters, bypass) are `SetParam` commands.
   - **Note edits** are `NodeData` commands. They swap data inside the running `MidiTrack` node, so instruments keep sounding.
3. **Command queue** (`musiton-engine/src/queue.rs`): two lanes. The *urgent* lane (1024) carries transport, tempo, meter, recording setup, live notes, the live-input switches of MIDI tracks and auditions; the *bulk* lane (8192) carries graphs, parameters, node data and automation. Each graph gets a number; Play, count-in, record-on and the live-input switches carry the number of the last graph sent before them, and the engine holds them (and the urgent commands behind them) until it runs that graph or a newer one; a Stop behind a held command cancels it, a held live-input switch whose graph was replaced is dropped. Per block the engine takes up to 256 commands per lane: urgent, bulk, then urgent again. `EngineHandle::send` never drops a command while the engine runs: what does not fit waits on the UI side, in order, and `flush()` (every frame; the app repaints every 10 ms while something waits) sends it later. While waiting, a newer command for the same knob / node data kind / tempo / meter / automation / audition replaces the older one in place (a tempo never moves ahead of a waiting Locate); a new graph replaces a waiting graph and the node-bound commands waiting before it (it is built with the current values), so the waiting room stays small even when the device stops; more than 4096 waiting urgent commands drop the oldest preview notes. `backlog()` reports waiting and queued commands; the status bar shows "Engine busy" when the engine falls behind. Offline (export, tests) `deliver` hands everything to the stopped engine.

## 6. Signal flow per block

1. Take queued commands, at most 256 per lane: urgent, bulk, urgent again; fenced commands wait for their graph (§5).
2. Advance the transport. Split the block at loop boundaries and, with automation, at the 32-sample steps aligned to the song position where an automated value changes (`Engine::automation_step` compares a fingerprint of all values; steps with unchanged values run as one piece and nothing is sent). Automation is evaluated at `pos − pos % 32`, so a render does not depend on the device buffer size. Modulators (`Track::modulators`: LFO, envelope, macro; shapes in `musiton_core::modulation`) are part of the same `Automation` value: each `ModRoute` takes the knob's setting (or its lane's value) and adds every source times its depth, in normalized units. LFOs follow the song position while playing (free time while stopped); envelopes follow the track's clip notes and rest while stopped.
3. Run the graph in topological order:
   1. **Per track:** clip audio, or MIDI events into the instrument. On instrument tracks the events first pass the MIDI-effect chain inside `MidiTrack` (`musiton_engine::midi_fx::MidiEffect`, effects in `musiton-devices/src/midi_fx/`): no allocation (fixed `EventBuf`s, `PendingQueue`), steps from absolute song positions (block-size independent), a free-running clock while stopped, and a `NoteLedger` at the chain's end so no note hangs. The recording tap sits before the chain. Knobs use `midi_fx_param(slot, id)` = `(1 << 40) + slot·1024 + id`, bypass at id 1000.
   2. **Effects:** each in an `FxSlot`, which gives click-free bypass. Effects that allow it (`AudioNode::sleeps_in_silence`: EQ, compressor, saturation, limiter, utility, gate, transient shaper, delay, reverb, bit crusher, multiband, analyzer, chorus, flanger, phaser, auto filter, tremolo) sleep after 0.5 s of silence in and out (−120 dB) and wake with the next sound. Instruments sleep the same way inside `MidiTrack` (`AudioNode::is_idle`: no key held, no voice sounding, silent for 0.5 s) until the next event; plugins never sleep. A sleeping node gets `skip` instead of `process`: LFOs, envelopes, noise and free-running oscillators move on **sample by sample exactly as awake**, so waking up sounds the same whenever sleep began (R-5; `musiton-devices/tests/sleep.rs` compares with nodes that never sleep at three block sizes). Share the per-sample step between `process` and `skip`; one jump over the block rounds differently. Tempo-synced effects take the beat of every sample from `effects::song_clock` (tempo map read at absolute multiples of 32 samples, so ramps do not depend on the block size). An effect with latency that is switched on again first runs unheard for that long, so it never plays sound from before the bypass.
      A parallel device (`musiton-engine/src/nodes/parallel.rs`) is several nodes: a `BandSplit` if a path hears only a band, then per path its effects and a `LatencyDelay` to the slowest path, then `PathMix` (level, pan, mute, solo, bypass against the equally late dry sound). Its settings are in `musiton_core::parallel`.
   3. **Strip:** fader, pan and mute/solo. A silent strip whose meter has run down only outputs silence.
   4. **Sends.**
   5. **Output:** to its bus or to master.
4. Buses run in dependency order, then the master strip. The metronome is added after the master fader; how it clicks, how loud previews are and how the MIDI keyboard reacts are `EnginePrefs` (command `SetPrefs`), which belong to the program and not to the song.
5. Meters are written to atomics, and recorded input goes to the disk ring.
6. Delay compensation: each track's instrument and effect latencies are summed; where tracks meet (a bus input or the master input), the earlier ones pass through a `LatencyDelay` so all arrive together. The metronome is delayed by the master's latency. A plugin that changes its latency triggers a graph rebuild.

## 7. Project file format and data folders

A song is a folder:

```
MySong/
├─ MySong.musiton     # RON text with a `version` field; migrate() per version; double-click opens it
│                     # (a video is referenced by absolute path, not copied in)
├─ audio/             # imported (converted to the project rate, 32-bit float WAV) and recorded files
├─ autosave/          # MySong.musiton autosave copy
├─ peaks/             # reserved for a waveform cache (peaks are computed in memory today)
├─ plugins/           # plugin states (one file per device, written atomically)
└─ versions/          # saved song versions (File → Versions…)
```

- Every struct uses `#[serde(default)]`, so new fields need no migration. Optional new fields are left out of the file when unused, so files of older versions stay unchanged.
- A file with a newer format version is refused with a clear message.
- Missing audio files open the relink dialog. They never cause a crash.
- Links between tracks and devices stay whole through `musiton-project/src/references.rs`: deleting a track removes the links to it, a device moved to another track takes its automation, modulation and MIDI links along, each in one undo step.
- Results of background work belong to the song they were started for: `MediaJobs::for_new_song` drops them when another song opens.
- Damage that can be repaired is, when a song is opened (`musiton-project/src/repair.rs`: ids used twice, clips and notes outside the possible range, broken warp points, buses that feed themselves …). Musiton says what it changed and keeps the file as it was: `<name> (before repair).musiton`. Files over 512 MB are refused.
- A plugin that crashed or does not hand out its settings keeps the last known ones: they are written instead (`plugin_set.rs`), and the device shows a warning sign.

Per-user folders (Windows paths shown; Linux uses the XDG equivalents):

| Path | Content |
|---|---|
| `%APPDATA%\Musiton\config\settings.json` | audio/MIDI devices, all settings (look, editing, new songs, sound, program), last export choices and view, recent projects |
| `%APPDATA%\Musiton\data\autosave\<session>\` | autosave of a song that was never saved, a folder per running window (`session.rs`), so two windows never share one |
| `%APPDATA%\Musiton\data\presets\<type>\` | user presets |
| `%APPDATA%\Musiton\data\sessions\` | one OS-locked file per running window; a stale one means a crash → recovery offer |
| `Documents\Musiton Demo\` | the demo song, written on first "Help → Open demo song" |

## 8. Testing

- **Offline renderer:** `musiton_engine::render_offline(engine, frames, channels, callback_frames)` runs exactly the device-callback code without a device. The app-level `export::render_project` builds a project's graph and renders it the same way.
- **Golden renders:** they live in each crate's `tests/golden/` folder as mono or stereo 32-bit float WAV.
  - Tolerances: engine 1e-5, devices 1e-4, app 1e-4. The app tolerance allows for libm differences between Windows and Linux.
  - Regenerate them with `MUSITON_BLESS=1 cargo test`.
- **Real-time safety:** in debug builds the audio callback runs inside `assert_no_alloc`, so any allocation aborts. The recording tests render under it as well.
- **Property tests:** `proptest` for TempoMap round-trips, undo/redo (apply + revert = identity) and serialization round-trips.
- **Benchmarks and performance:**
  - `criterion` benches per effect and instrument: `cargo bench -p musiton-devices`.
  - An ignored 32-track performance test: `demo::tests::perf_32_tracks`.
- **UI tests:** headless egui frames with synthetic pointer and keyboard events, in `crates/musiton-ui/tests/`. They cover adding and deleting tracks, locating, automation points, stacked lanes, rubber-band selection, and 50 tracks under 8 ms per frame.
- **Knob test:** jumping every continuous parameter of every device between min and max must not click.
