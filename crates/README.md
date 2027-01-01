# crates/

The Cargo workspace crates. Each one is a Rust library except `musiton-app`, which builds the `musiton` program (and is also a library of the parts both programs share), and `musiraw`, which builds the `musiraw` program. How they fit together (dependency direction, threads, data model) is in [ARCHITECTURE.md](../ARCHITECTURE.md).

| Crate | Role |
|---|---|
| `musiton-core` | Shared basics: ticks/samples and the tempo map, time signature, ID types, dB/pan units, audio buffers and waveform peaks, parameter descriptions. |
| `musiton-dsp` | Pure signal processing: oscillators, filters, band splitting, envelopes, delay lines, smoothing, FFT, resampling. No threads, no I/O. |
| `musiton-engine` | The real-time audio engine: node graph, transport, metronome, mixer strips, clip and MIDI playback, automation and modulation, command ring and GC thread. |
| `musiton-devices` | Built-in instruments in `instruments/` (polysynth, sampler, SFZ player, FM, wavetable, acid bass, organ, electric piano, plucked strings, string ensemble, drum synth, mallets) and effects in `effects/` (EQ, compressor, delay, reverb, limiter, saturation, utility, chorus, flanger, phaser, auto filter, gate, transient shaper, ducker, tremolo / auto pan, bit crusher, multiband dynamics, multiband distortion, vintage, beat repeat, time shaper, loudness, convolution reverb, analyzer), with one registry in `lib.rs`; genre environments in `genres.rs`. |
| `musiton-io` | Audio and MIDI devices, reading/converting audio files, the recording disk thread, WAV/FLAC export (MP3/OGG through FFmpeg), video through FFmpeg. |
| `musiton-project` | The project model saved to `.musiton` files, loading/saving with migrations, and undo/redo (`Edit`). |
| `musiton-ui` | The editing views drawn with egui: arrangement, piano roll, mixer, device panel, shortcut list. |
| `musiton-plugin-host` | VST3 and CLAP hosting: scanning in a separate process, instances, sandbox processes, editors, state. The only crate allowed to use `unsafe`. |
| `musiton-app` | The program: window and dialogs (`main.rs`, `app_*.rs`), settings, autosave and crash recovery, export, demo song and genre templates, sound packs, library and plugin downloads, browser and start window, self-update, remote control and AI control (`musiton-mcp`, `--mcp`), `--print-song`, installer configuration. Its `examples/make_songs.rs` writes the songs made by the music-theory agents as files (not shipped). Its library part (`lib.rs`: engine graphs, assets and SoundFont loading, export, DAWproject import / export, templates, sound library, settings) is shared with MusiRaw. |
| `musiraw` | MusiRaw, the simple Raw-style program: chord bar with the measured Raw voicings, three Raw chord sounds with big controls, sections and song order, play / record / export; saves `.musiraw` plus a `.musiton` song next to it. |

Tests live in each crate's `tests/` folder (integration and golden-audio tests) and in `#[cfg(test)]` modules next to the code. Benchmarks are in `musiton-devices/benches/`.
