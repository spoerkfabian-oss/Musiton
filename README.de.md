# Musiton

[English](README.md) · Deutsch

Musiton ist ein Musikprogramm (DAW): Musik schreiben, aufnehmen, anordnen und mischen in einem Programm, mit eingebauten Instrumenten und Effekten. Es ist für Anfänger gemacht, die ein Lernbuch und fertige Vorlagen bekommen, und für alle, die eine schnelle DAW unter Windows 10/11 oder Linux möchten. Die Oberfläche ist englisch.

![Musiton mit einem Lied: oben die Songteile, Spuren und Clips, unten die Piano Roll der Melodie](docs/images/main.png)

## Download

- **Alle Apps der Suite:** Der [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub/releases/latest) installiert Musiton und hält es aktuell.
- **Windows:** [Musiton-setup.exe](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-setup.exe), oder ohne Installation [Musiton-portable.zip](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-portable.zip)
- **Zorin, Ubuntu, Mint, Debian:** [Musiton-linux-amd64.deb](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-linux-amd64.deb)
- **Fedora:** [Musiton-linux-x86_64.rpm](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-linux-x86_64.rpm)
- **Andere Linux-Systeme:** [Musiton-linux-x86_64.tar.gz](https://github.com/spoerkfabian-oss/Musiton/releases/latest/download/Musiton-linux-x86_64.tar.gz)

Die Windows-Dateien sind nicht signiert, deshalb warnt Windows vielleicht: „Weitere Informationen“, dann „Trotzdem ausführen“. Mach das nur mit Dateien von der Releases-Seite dieses Repositorys. GitHub Actions baut sie aus dem Quellcode hier; wenn du sicher sein willst, vergleiche die SHA-256-Summe auf der Release-Seite.

Installierte Versionen suchen beim Start nach einer neuen Version und aktualisieren sich, wenn du zustimmst.

## Highlights

- **Schnell Noten schreiben.** Die Piano Roll kennt Tonart und Akkorde des Lieds, biegt einzelne Noten und erzeugt Rhythmen, Melodien, Akkorde und ganze Begleitungen, die der Akkordspur folgen.

  ![Die Piano Roll: Noten mit Slides und Vibrato, die Töne des Akkords sind hinterlegt](docs/images/piano-roll.png)

- **Klänge sind dabei.** Synthesizer, Schlagzeug, Streicher, E-Piano, Orgel, ein Granular-Instrument und ein Abspieler für SFZ- und SoundFont-Bibliotheken; über 20 Effekte, jeder mit Presets und einem Live-Bild davon, was er tut. VST3- und CLAP-Plugins gehen auch, auf Wunsch jedes in einem eigenen Prozess.

  ![Verzerrer und Delay mit ihren Bildern über den Reglern](docs/images/effects.png)

  ![Das Effektmenü, sortiert nach Zweck](docs/images/effect-menu.png)

- **Mischen und fertigstellen.** Fader, Sends, Busse, Sidechain, Automation für jeden Regler, Modulatoren; Export als WAV, FLAC, MP3 oder OGG, auch mit Einzelspuren.

  ![Der Mixer](docs/images/mixer.png)

- **Audio aufnehmen und umformen.** Takes und Comping, Anpassen ans Tempo, einzelne Schläge verschieben, Loops zerschneiden, eine gesungene Melodie in Noten verwandeln. Jede Instrumentenspur lässt sich auch als Notenblatt lesen und drucken.

  ![Eine Melodie als Notenblatt mit Akkordnamen](docs/images/score.png)

- **Auch für ältere Rechner.** Ein Lastfenster zeigt, was jede Spur kostet, und „Freeze“ macht aus einer schweren Spur eine Audiospur.

  ![Das Lastfenster: Verlauf, Spuren nach Kosten, Prozessorkerne](docs/images/load-window.png)

## Bedienung

1. Starte Musiton und wähle „New from template“ (oder Help → „Open demo song“), dann drücke die **Leertaste** zum Abspielen.
2. Doppelklicke einen Clip, um seine Noten zu ändern; ziehe Instrumente und Klänge aus dem Browser links ins Lied.
3. Der Reiter „Device“ zeigt den Klang einer Spur, „Mixer“ die Lautstärken.
4. File → „Export audio…“ schreibt das fertige Lied.

Help → „Learning book…“ erklärt das alles vom ersten Beat an, ganz ohne Vorwissen (auf Englisch).

![Das Lernbuch](docs/images/learning-book.png)

Das [Handbuch](docs/GUIDE.md) (englisch) nennt jede Funktion und was man dafür anklickt, auch wie ein KI-Assistent am offenen Lied arbeiten kann (MCP).

## Selbst bauen

Installiere Rust mit [rustup](https://rustup.rs) (unter Windows auch die Visual Studio 2022 Build Tools). Unter Linux zuerst die Systembibliotheken:

```bash
sudo apt-get install -y libasound2-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libudev-dev
```
```bash
cargo run --release
```

Mehr im [Handbuch](docs/GUIDE.md#build-from-source). Für Entwickler (auf Englisch):

| Datei | Wofür |
|---|---|
| [CLAUDE.md](CLAUDE.md) | Entwicklungsregeln, vor allem für den Echtzeit-Ton |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crates, Threads, Datenmodell, Signalweg, Dateiformat, Tests |
| [ROADMAP.md](ROADMAP.md) | Phasen mit ihren Zielen und dem Stand |
| [NOTES.md](NOTES.md) | Entscheidungen, offene Punkte, Verlauf |
| [crates/README.md](crates/README.md) | Was jedes Crate tut |
| [AGENTS.md](AGENTS.md), [.claude/](.claude/README.md) | Anweisungen und Skills für KI-Agenten |

## Timesaver

[Timesaver](https://github.com/spoerkfabian-oss/Timesaver), der Profiler der Suite, kann jedem Musiton zusehen: Öffne ihn, während Musiton läuft, und klicke auf „Live“. Du siehst dann jeden Audioblock mit jedem Gerät darin. Die Daten bleiben auf deinem Rechner. Options → „Timesaver may watch“ schaltet das ab. Mehr im [Handbuch](docs/GUIDE.md#timesaver).

## Die Suite

| App | Was sie ist | Systeme |
|---|---|---|
| [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub) | Installiert, aktualisiert und startet die Suite | Windows, Linux |
| [Ungine](https://github.com/spoerkfabian-oss/Ungine) | Game-Engine mit Editor | Windows, Linux |
| [Musiton](https://github.com/spoerkfabian-oss/Musiton) | Musikstudio (DAW) | Windows, Linux |
| [Soundify](https://github.com/spoerkfabian-oss/Soundify) | Wavetable-Synthesizer, App und Plugin | Windows, Linux |
| [Ambiton](https://github.com/spoerkfabian-oss/Ambiton) | Synthesizer für Geräusche und Soundeffekte | Windows, Linux |
| [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) | Profiler für Code und Bilder | Windows, Linux |
| [Knowlify](https://github.com/spoerkfabian-oss/Knowlify) | Notizen und Zeichenfläche | Windows, Linux |
| [SysMon](https://github.com/spoerkfabian-oss/SysMon) | Systemmonitor | Linux |
| [Vaultiton](https://github.com/spoerkfabian-oss/Vaultiton) | Archiv für Presets und Dateien | Windows, Linux |

## Lizenz

Wahlweise unter [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE). Die eingebaute Schrift Inter und die Notenzeichen (aus Bravura) stehen unter der SIL Open Font License ([Inter](crates/musiton-ui/assets/fonts/OFL.txt), [Bravura](crates/musiton-ui/assets/score/OFL.txt)). Der Windows-Download enthält außerdem die Plugins Surge XT, Surge XT Effects und Dexed (GPL-3.0).
