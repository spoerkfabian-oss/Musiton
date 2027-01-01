# Musiton
[English](README.md) · Deutsch

Ein Musikprogramm (DAW): Schreibe, nimm auf, mische und exportiere ganze Songs, Instrumente und Effekte sind eingebaut. Es ist für alle, die Musik machen, vom ersten Beat an, und läuft unter Windows 10/11 und Linux.

![Ein Song mit seinen Spuren und darunter der Mixer, während er spielt](docs/images/main.png)

## Download
Am einfachsten geht es mit dem [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub): Er installiert und aktualisiert alle Apps der Suite. Oder nimm die neueste Datei von der [Release-Seite](https://github.com/spoerkfabian-oss/Musiton/releases/latest):

| System | Datei |
|---|---|
| Windows 10/11 | `Musiton-setup.exe`, oder `Musiton-portable.zip` zum Entpacken an einem beliebigen Ort |
| Ubuntu 22.04 oder neuer, Zorin 17, Mint, Debian | `Musiton-linux-amd64.deb` |
| Fedora 36 oder neuer | `Musiton-linux-x86_64.rpm` |
| Andere Linux-Systeme | `Musiton-linux-x86_64.tar.gz` (aktualisiert sich nicht selbst) |

Unter Linux brauchen MP3, OGG, FLAC und Video zusätzlich FFmpeg (`sudo apt install ffmpeg`).

> Die Windows-Dateien sind nicht signiert, deshalb warnt Windows vielleicht: „Weitere Informationen“, dann „Trotzdem ausführen“. Mach das nur mit Dateien von der Release-Seite dieses Repositorys. GitHub Actions baut sie aus dem Quellcode hier; wenn du sichergehen willst, vergleiche die SHA-256 auf der Release-Seite.

## Highlights
- **Eine Piano-Roll, die mitdenkt.** Sie färbt die Tonart des Songs ein, zeigt die Noten der anderen Spuren, zeichnet ganze Akkorde und gibt jeder Note auf Wunsch ihr eigenes Slide, Vibrato, Pan, Filter oder eine Zufalls-Chance.

  ![Die Piano-Roll mit Akkorden in E-Dur](docs/images/piano-roll.png)
- **Du siehst, was ein Effekt macht.** Jeder Effekt hat Live-Bilder, die seinen Reglern folgen, von der Kurve des Kompressors bis zum Ausklingen des Halls.

  ![Kompressor, Auto-Filter und Hall mit ihren Bildern](docs/images/effects.png)
- **Instrumente und Effekte sind eingebaut.** Synthesizer, Sampler, Drums, Streicher und mehr, mit Presets für jedes Genre. VST3- und CLAP-Plugins gehen auch, und viele kostenlose holst du mit einem Klick.

  ![Das Menü mit allen Effekten, sortiert nach ihrem Zweck](docs/images/effect-menu.png)
- **Noten aus jeder Spur.** Zum Drucken oder Speichern als PDF oder MusicXML.

  ![Eine Melodie als Notenblatt](docs/images/score.png)
- **Es steht dir nicht im Weg.** Songs in jeder Größe, Rückgängig für jede Änderung, automatisches Zwischenspeichern und ein Fenster, das zeigt, welche Spur oder welcher Effekt einen Song schwer macht.

Ein helles Aussehen gibt es auch:

![Eine Orchester-Vorlage im hellen Aussehen](docs/images/light.png)

## Benutzen
Musiton selbst ist auf Englisch.

1. Starte Musiton und wähle File → New from template, zum Beispiel „House“. Mit der Leertaste spielst du es ab.
2. Doppelklicke auf einen farbigen Clip, um seine Noten zu sehen und zu ändern. Strg+Z nimmt jeden Schritt zurück.
3. Klicke auf eine Spur und dann unten auf „Device“: Dort sind ihr Instrument, seine Presets und ihre Effekte.
4. Stelle unter „Mixer“ die Lautstärke jeder Spur ein.
5. File → „Export audio…“ macht daraus eine WAV- oder MP3-Datei.

Help → „Learning book“ erklärt alles vom ersten Beat bis zum fertigen Song. Alle Funktionen stehen in der [Anleitung](docs/GUIDE.md) (Englisch).

![Das Lernbuch im Fenster](docs/images/learning-book.png)

**MusiRaw**, ein kleines Programm für Songs im Raw-Stil, wird mit Musiton installiert.

## Aus dem Quellcode bauen
Installiere Rust von <https://rustup.rs>; die richtige Version wird automatisch gewählt. Unter Windows brauchst du zusätzlich die Visual Studio 2022 Build Tools, unter Debian und Ubuntu diese Pakete:

```bash
sudo apt-get install -y libasound2-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libudev-dev
```
```bash
cargo run --release
```

Die Dokumente für Entwickler sind auf Englisch:

- [docs/GUIDE.md](docs/GUIDE.md#build-from-source): Bauen im Detail, Tests, Fernsteuerung, KI-Steuerung (MCP)
- [ARCHITECTURE.md](ARCHITECTURE.md): wie der Code aufgebaut ist
- [ROADMAP.md](ROADMAP.md) und [NOTES.md](NOTES.md): Plan, Entscheidungen und offene Fragen
- [CLAUDE.md](CLAUDE.md): Regeln für die Arbeit an diesem Repository

## Timesaver
Musiton ist für [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) vorbereitet: Klicke dort auf „Live“, während Musiton läuft, und sieh, womit jeder Thread und jeder Effekt seine Zeit verbringt. Nach einem Absturz bleiben die letzten Sekunden erhalten. Die Daten bleiben auf deinem Computer. Ausschalten: Options → „Timesaver may watch“. Mehr in der [Anleitung](docs/GUIDE.md#timesaver).

## Die Suite
| App | Was es ist | Systeme |
|---|---|---|
| [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub) | Installiert, aktualisiert und startet die Suite | Windows, Linux |
| [Ungine](https://github.com/spoerkfabian-oss/Ungine) | Spiele-Engine mit Editor | Windows, Linux |
| [Musiton](https://github.com/spoerkfabian-oss/Musiton) | Musikprogramm (DAW) | Windows, Linux |
| [Soundify](https://github.com/spoerkfabian-oss/Soundify) | Wavetable-Synthesizer, App und Plugin | Windows, Linux |
| [Ambiton](https://github.com/spoerkfabian-oss/Ambiton) | Synthesizer für Geräusche und Soundeffekte | Windows, Linux |
| [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) | Profiler für Code und Frames | Windows, Linux |
| [Knowlify](https://github.com/spoerkfabian-oss/Knowlify) | Notizen und Canvas | Windows, Linux |
| [SysMon](https://github.com/spoerkfabian-oss/SysMon) | Systemmonitor | Linux |
| [Vaultiton](https://github.com/spoerkfabian-oss/Vaultiton) | Archiv für Presets und Assets | Windows, Linux |

## Lizenz
[MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE), wie du möchtest. Die Schrift Inter und die Notenzeichen (aus Bravura) stehen unter der SIL Open Font License ([Inter](crates/musiton-ui/assets/fonts/OFL.txt), [Bravura](crates/musiton-ui/assets/score/OFL.txt)). Die Plugins, die der Windows-Version beiliegen, haben eigene Lizenzen; sie liegen daneben.
