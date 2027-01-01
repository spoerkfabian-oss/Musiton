# Musiton
English · [Deutsch](README.de.md)

A digital audio workstation: write, record, mix and export whole songs, with instruments and effects built in. It is for everyone who makes music, from the first beat on, and runs on Windows 10/11 and Linux.

![A song with its tracks and the mixer below, while it plays](docs/images/main.png)

## Download
The easiest way is the [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub): it installs and updates the whole suite. Or take the newest file from the [releases](https://github.com/spoerkfabian-oss/Musiton/releases/latest):

| System | File |
|---|---|
| Windows 10/11 | `Musiton-setup.exe`, or `Musiton-portable.zip` to unpack anywhere |
| Ubuntu 22.04 or newer, Zorin 17, Mint, Debian | `Musiton-linux-amd64.deb` |
| Fedora 36 or newer | `Musiton-linux-x86_64.rpm` |
| Other Linux systems | `Musiton-linux-x86_64.tar.gz` (does not update itself) |

On Linux, MP3, OGG, FLAC and video also need FFmpeg (`sudo apt install ffmpeg`).

> The Windows files are not signed, so Windows may warn you: "More info", then "Run anyway". Only do this with files from this repository's Releases page. GitHub Actions builds them from the source code here; compare the SHA-256 on the release page if you want to be sure.

## Highlights
- **A piano roll that helps.** It shades the song's key, shows the notes of the other tracks, draws whole chords and gives every note its own slide, vibrato, pan, filter or chance.

  ![The piano roll with chords in E major](docs/images/piano-roll.png)
- **You see what an effect does.** Every effect has live pictures that follow its knobs, from the compressor's curve to the reverb's tail.

  ![Compressor, auto filter and reverb with their pictures](docs/images/effects.png)
- **Instruments and effects built in.** Synthesizers, samplers, drums, strings and more, with presets for each genre. VST3 and CLAP plugins work too, and many free ones are one click away.

  ![The menu with all effects, sorted by what they are for](docs/images/effect-menu.png)
- **Sheet music from any track.** Print it, or save it as PDF or MusicXML.

  ![A melody as sheet music](docs/images/score.png)
- **It stays out of your way.** Songs of any size, undo for every edit, autosave, and a window that shows which track or effect makes a song heavy.

There is a light look as well:

![An orchestra template in the light look](docs/images/light.png)

## Use
1. Start Musiton and choose File → New from template, for example "House". Press Space to play it.
2. Double-click a coloured clip to see and change its notes. Ctrl+Z takes back every step.
3. Click a track, then "Device" at the bottom: there are its instrument, its presets and its effects.
4. Set the volume of each track under "Mixer".
5. File → "Export audio…" makes a WAV or MP3 file.

Help → "Learning book" explains everything from the first beat to the finished song. All functions are in the [guide](docs/GUIDE.md).

![The learning book in the window](docs/images/learning-book.png)

**MusiRaw**, a small program for songs in the Raw style, is installed along with Musiton.

## Build from source
Install Rust from <https://rustup.rs>; the right version is picked automatically. On Windows you also need the Visual Studio 2022 Build Tools, on Debian and Ubuntu these packages:

```bash
sudo apt-get install -y libasound2-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libudev-dev
```
```bash
cargo run --release
```

- [docs/GUIDE.md](docs/GUIDE.md#build-from-source): building in detail, tests, remote control, AI control (MCP)
- [ARCHITECTURE.md](ARCHITECTURE.md): how the code is organised
- [ROADMAP.md](ROADMAP.md) and [NOTES.md](NOTES.md): plan, decisions and open questions
- [CLAUDE.md](CLAUDE.md): rules for working on this repo

## Timesaver
Musiton is ready for [Timesaver](https://github.com/spoerkfabian-oss/Timesaver): click "Live" there while Musiton runs, to see what each thread and effect spends its time on. After a crash the last seconds are kept. The data stays on your computer. To switch it off: Options → "Timesaver may watch". More in the [guide](docs/GUIDE.md#timesaver).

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
[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you prefer. The font Inter and the music signs (from Bravura) are under the SIL Open Font License ([Inter](crates/musiton-ui/assets/fonts/OFL.txt), [Bravura](crates/musiton-ui/assets/score/OFL.txt)). The plugins that come with the Windows version have their own licences, which lie next to them.
