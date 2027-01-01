# Musiton

English · [Deutsch](README.de.md)

Musiton is a digital audio workstation (DAW): write, record, arrange and mix music in one program, with instruments and effects built in. It is for beginners, who get a learning book and ready genre templates, and for everyone who wants a fast native DAW on Windows 10/11 or Linux.

![Musiton with a song: its parts, tracks and clips above, the piano roll of the lead below](docs/images/main.png)

## Download

- **All apps of the suite:** the [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub/releases/latest) installs Musiton and keeps it up to date.
- **Windows:** [Musiton-setup.exe](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-setup.exe), or without installing [Musiton-portable.zip](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-portable.zip)
- **Zorin, Ubuntu, Mint, Debian:** [Musiton-linux-amd64.deb](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-linux-amd64.deb)
- **Fedora:** [Musiton-linux-x86_64.rpm](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-linux-x86_64.rpm)
- **Other Linux distributions:** [Musiton-linux-x86_64.tar.gz](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-linux-x86_64.tar.gz)

The Windows files are not signed, so Windows may warn you: "More info", then "Run anyway". Only do this with files from this repository's Releases page. GitHub Actions builds them from the source code here; compare the SHA-256 on the release page if you want to be sure.

Installed copies look for a new version at the start and update themselves when you say so.

## Highlights

- **Write notes quickly.** The piano roll knows the song's key and chords, bends single notes, and generates rhythms, melodies, chords and whole accompaniments that follow the chord lane.

  ![The piano roll: notes with slides and vibrato, the tones of the chord shaded](docs/images/piano-roll.png)

- **Sounds on board.** Synthesizers, drums, strings, electric piano, organ, a granular instrument and a player for SFZ and SoundFont libraries; more than 20 effects, each with presets and a live picture of what it does. VST3 and CLAP plugins work too, each in its own process if you like.

  ![Distortion and delay with their pictures above the knobs](docs/images/effects.png)

  ![The effect menu, sorted by what the effects are for](docs/images/effect-menu.png)

- **Mix and finish.** Faders, sends, buses, sidechain, automation of every knob, modulators; export as WAV, FLAC, MP3 or OGG, with stems.

  ![The mixer](docs/images/mixer.png)

- **Record and reshape audio.** Takes and comping, warping to the tempo, moving single hits, slicing loops, turning a sung melody into notes. Any instrument track can also be read and printed as sheet music.

  ![A melody as sheet music with chord names](docs/images/score.png)

- **Made for modest computers.** A load window shows what every track costs, and "Freeze" turns a heavy track into audio.

  ![The load window: history, tracks by cost, processor cores](docs/images/load-window.png)

## Use

1. Start Musiton and choose "New from template" (or Help → "Open demo song"), then press **Space** to play.
2. Double-click a clip to change its notes; drag instruments and sounds from the browser on the left into the song.
3. Open the tab "Device" for the sound of a track and "Mixer" for the balance.
4. File → "Export audio…" writes the finished song.

Help → "Learning book…" explains all of this from the first beat on, without assuming any knowledge.

![The learning book](docs/images/learning-book.png)

The [guide](docs/GUIDE.md) lists every feature with what to click, and how an AI assistant can work on the open song (MCP).

## Build from source

Install Rust with [rustup](https://rustup.rs) (on Windows also the Visual Studio 2022 Build Tools). On Linux, first install the system libraries:

```bash
sudo apt-get install -y libasound2-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libudev-dev
```
```bash
cargo run --release
```

More in the [guide](docs/GUIDE.md#build-from-source). For developers:

| File | For |
|---|---|
| [CLAUDE.md](CLAUDE.md) | Development rules, above all the real-time audio rules |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crates, threads, data model, signal flow, file format, testing |
| [ROADMAP.md](ROADMAP.md) | Phases with acceptance criteria and their status |
| [NOTES.md](NOTES.md) | Decisions, open issues, history |
| [crates/README.md](crates/README.md) | What each crate does |
| [AGENTS.md](AGENTS.md), [.claude/](.claude/README.md) | Instructions and skills for coding agents |

## Timesaver

Every Musiton can be watched by [Timesaver](https://github.com/spoerkfabian-oss/Timesaver), the suite's profiler: open it while Musiton runs and click "Live" to see each audio block with every device in it. The data stays on your computer. Options → "Timesaver may watch" switches it off. Details in the [guide](docs/GUIDE.md#timesaver).

## The suite

| App | What it is | Systems |
|---|---|---|
| [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub) | Installs, updates and starts the suite | Windows, Linux |
| [Ungine](https://github.com/spoerkfabian-oss/Ungine) | Game engine with editor | Windows, Linux |
| [Musiton](https://github.com/spoerkfabian-oss/Musiton) | Digital audio workstation | Windows, Linux |
| [Soundify](https://github.com/spoerkfabian-oss/Soundify) | Wavetable synthesizer, app and plugin | Windows, Linux |
| [Ambiton](https://github.com/spoerkfabian-oss/Ambiton) | Foley and sound-effect synthesizer | Windows, Linux |
| [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) | Profiler for code and frames | Windows, Linux |
| [Knowlify](https://github.com/spoerkfabian-oss/Knowlify) | Notes and canvas | Windows, Linux |
| [SysMon](https://github.com/spoerkfabian-oss/SysMon) | System monitor | Linux |
| [Vaultiton](https://github.com/spoerkfabian-oss/Vaultiton) | Archive for presets and assets | Windows, Linux |

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The built-in font Inter and the music signs (from Bravura) are under the SIL Open Font License ([Inter](crates/musiton-ui/assets/fonts/OFL.txt), [Bravura](crates/musiton-ui/assets/score/OFL.txt)). The Windows download also contains the plugins Surge XT, Surge XT Effects and Dexed (GPL-3.0).
