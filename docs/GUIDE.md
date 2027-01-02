# Musiton: guide

Everything Musiton can do, how to install and build it, and its tools for assistants and tests. The short overview is in the [README](../README.md); inside the program, Help → Learning book explains it step by step.

**Status:** all phases of the [roadmap](../ROADMAP.md) and the "Later" list are built. Plugin hosting (phase 12) still needs its acceptance test on Windows. Decisions and known issues are in [NOTES.md](../NOTES.md).

## What it can do

- **Arrangement:** audio, instrument, bus and folder tracks; clips can be moved, trimmed, split, duplicated, faded and given their own gain and volume envelope (decay / sustain), reversed and consolidated (Ctrl+J); Edit → Insert time / Duplicate time work on the loop range. Snap grid and rubber-band selection.
- **Move single hits of a recording:** double-click an audio clip (or right-click → "Move hits…"): the editor shows its waveform large with a mark above every hit. Drag a hit to another place (it snaps to the grid, Alt = free); the hits beside it stay where they are and the audio between is stretched, the pitch stays. "Hits to grid" draws all hits to the grid, the slider says how far. A double-click sets or removes a marker, "Remove markers" undoes all. Attacks stay sharp and on time to the sample.
- **Grooves:** "Notes" → "Groove" in the piano roll gives the selected notes (or all) one of twelve ready grooves (swing, shuffle, boom bap, laid back, samba …) with sliders for timing and velocity; trying several is one undo step and always starts from the notes before. "Keep this clip's groove" remembers the timing and loudness of a clip for others, in every song.
- **Chance:** a note can be played only some of the time (right-click it → "Chance", or "View" → "Chance" for a bar per note). Every round of a loop leaves out other notes; playing from the start and exporting always give the same result.
- **Pan and filter per note:** right-click a note → "Pan" and "Filter" (below 0 darker, above 0 thinner), or a bar per note under "View" → "Pan" / "Filter". Works with every built-in instrument (the organ only has the filter: its notes share one speaker); plugins get them as note expressions, if they support those.
- **Capture:** what you play on the MIDI keyboard is remembered without recording. "Capture" in the top bar (Ctrl+Shift+C) makes a clip of the last phrase: played along with the song it lies where it was played (of a loop the last round), played on its own it starts at the playhead's bar, and an empty song takes over the tempo you played.
- **Sheet music:** the `Score` tab at the bottom shows the selected instrument track as sheet music: clefs and staves that fit the notes (or treble, bass, piano, drums), key and time signatures with their changes, chords, a second voice, ties, triplets, beams, chord names and lyrics. Played rhythms are rounded to the shortest note you choose, only on paper. A click jumps to that place, the page follows the song. "Print…" opens A4 pages in the PDF program, "Save as PDF…" and "Save as MusicXML…" (MuseScore and other notation programs) make files.
- **Melody to notes:** sing, hum or play a melody (one note at a time) into an audio track, right-click the clip → "Melody to notes" → "With slides and vibrato" (every note gets the pitch curve that was sung) or "Only the notes" (straight, in tune). A new track under it plays the melody with the polysynth; choose any other instrument for it. A voice that is a little flat or sharp as a whole is put in tune. Chords and drums give no notes.
- **Slice a loop:** right-click an audio clip → "Slice at hits" → "Drum rack" (every hit on its own pad, the 16 strongest) or "Sampler" (every hit on its own key, up to 64). A new track plays the loop exactly as before; move its notes in the piano roll to build a new beat. The original clip is muted.
- **Freeze and bounce:** right-click a track → "Freeze" renders it with its instrument and effects, so it needs almost no processor time. A snowflake shows it; the track is locked until you click "Unfreeze", only volume, pan, mute and solo stay free. An orange snowflake means that the song's tempo or key has changed since: the track plays live again until it is frozen anew. "Bounce to audio track" puts the rendering on a new audio track and mutes the original.
- **Linked clips:** Alt+drag a clip (or Ctrl+Shift+L, or Ctrl+Shift+V to paste) makes a copy that stays linked: changing the notes or the sound (audio file, warp, gain, envelope) of one changes all. Each copy keeps its own place, length, fades and mute. Linked clips show a chain; selecting one outlines the others. Ctrl+U or "Unlink" in the right-click menu makes a clip independent; splitting it or trimming its start does too.
- **Processor use:** a song plays on one core until that is more than half busy, then up to three more help: fewer dropouts and less battery use. On Linux the sound goes before other programs, and Options → Settings → "Full power while a song plays" (on by default) keeps the computer on its "Performance" power mode from play until ten seconds after stop.
- **Load window:** click "CPU" at the bottom (or "View → Load") to see what makes a song heavy, in a window of its own: every track with its instrument and effects, the most expensive on top; the last five minutes with peaks and dropouts, and the bar where they happened (click one to go there); the processor's cores, memory and Musiton's sound helpers; and how long a picture takes to draw. How busy the graphics card is shows where the system tells it: Intel and AMD under Linux, NVIDIA under Linux and Windows. Musiton remembers the window's place (not under Wayland); click "CPU" again to bring it back to the main window.
- **Song key:** "Key" in the transport bar sets the key of the song (new songs have none until you choose one); "+" next to it, or a right-click on the ruler → "Key change here…", changes it from a bar on. Small flags in the ruler ("Am", "C") show the keys: click one to change or remove it. The piano roll shades the scale of the key at every bar ("Scale: Song key") and builds drawn chords from it, "Generate…" uses it, new Scale and Chord effects follow it ("Follow song key"), and the Polysynth's just intonation can take its root from it ("Root from song key"). When a key change would leave notes behind, Musiton asks whether they move along: the melody keeps its place in the scale, drums and audio stay.
- **Song parts:** right-click the bar numbers → "Song part here…" names a part (Intro, Verse, Chorus …). A coloured row under the ruler shows the parts: click one to jump there, double-click to rename it, right-click → "Loop this part" or "Delete". The parts travel with DAWproject files. Over MCP: `set_markers`.
- **Chord lane:** "View → Chords" above the tracks shows chord symbols on the timeline; double-click to add one, click to change or delete it, "Detect" fills it from the notes of the instrument tracks. The piano roll shades the tones of the chord above each part of the clip ("Chord tones").
- **Accompaniment:** right-click a MIDI clip → "Accompaniment" → Bass, Chords or Arpeggio, or on a drum track Drums (a beat with a fill in every fourth bar; it needs no chords; also in the piano roll's "Notes" menu), and the clip plays along with the chord lane, in one of ten styles (Pop, Ballad, Rock, Funk, House, Techno, Hip-hop, EDM, Film, Jazz; the first choice fits the song's genre). An empty chord lane is filled from the song's notes first. A row above the notes sets part, style, how much it plays (Calm, Normal, Lively) and the octave. Change, move or add chords, move or lengthen the clip, and the notes follow. As soon as you change a note yourself, or click "Keep as my notes", the clip is an ordinary one. Over MCP: `set_chords`, `accompany`.
- **MIDI controllers:** right-click any knob of a built-in device → "Link to MIDI controller", then turn a knob on the controller (a small "CC" tag shows the link; saved with the song). Akai MPK mini, Novation Launchkey and Arturia MiniLab 3 are recognised: their eight knobs move the first eight knobs of the selected track's instrument. Other controllers: Options → MIDI controller… → "Learn knobs".
- **DAWproject:** File → Export DAWproject… / Import DAWproject… exchanges songs with Bitwig Studio, Studio One, Cubase and other DAWs that read `.dawproject`: tracks and folders, volume / pan / mute, MIDI clips with notes, audio clips with their files, tempo and time signature changes, markers. Devices and automation stay behind (each DAW has its own); imported instrument tracks get a Polysynth. An import becomes a new song folder next to the file.
- **LMMS songs:** File → Import LMMS song… turns an `.mmp` / `.mmpz` file into a new Musiton song beside it: tracks, notes, beats (repetitions are linked clips), sample tracks, tempo, volume, pan and mixer levels. LMMS' own instruments and effects do not exist in Musiton: samples play in the sampler, drums whose sample is missing in the drum synth, other synths in the nearest built-in one. Edit → Song notes lists what sounds different or is missing.
- **Ableton Link (optional build):** tempo and play / stop shared with other apps on the network (Options → Ableton Link). Link is licensed under the GPL, so it is only in builds made with `cargo build --release -p musiton-app --features link`, which are GPL as a whole; the normal download leaves it out.
- **Song versions:** File → Versions… keeps named versions of the song (in the song folder's `versions/`); "Restore" brings one back, Undo returns to where you were.
- **Tempo and time signature:** a tempo lane with tempo changes and gradual ramps; time signature changes at any bar ("+" next to "Time sig" in the transport bar, shown as "3/4" on the ruler). The metronome, grid, MIDI and clip positions follow both.
- **Audio:** import of WAV, FLAC, MP3, OGG, AIFF and M4A / AAC; recording with punch-in/out, loop takes, latency compensation and a count-in (1 or 2 bars, next to "Rec"); "Retry" throws the take away and records again from where it started. Transport: "Play" / "Pause" (Space) keeps the position, "Stop" goes back to where playing started. Comping: "Takes" shows every recorded take under its track; drag over a take to use it for that range. Warp: right-click a clip → "Warp to tempo" to make loops follow the song tempo (pitch stays).
- **MIDI:** keyboard input, recording (replace or overdub), piano roll with velocity and controller lanes (mod wheel, volume, pan, expression, sustain pedal, any CC) and quantize, and .mid import/export including controllers and lyrics.
- **Step sequencer:** the "Steps" tab shows the open MIDI clip as a grid (1/8, 1/16 or 1/32 steps); drum-mode samplers get one row per pad; Shift+click accents a step.
- **Plugins:** VST3 and CLAP instruments and effects (Options → Plugins… lists what was found; plugins are scanned in a separate process, so a crashing plugin cannot take Musiton down). Their settings are saved with the song; delays of plugins are compensated; each plugin can run in its own process ("Run in sandbox"), so a crash inside it cannot take Musiton down. Plugin editors open in their own window (Windows). A song whose plugin is not installed keeps the plugin's settings; it plays again once the plugin is installed and scanned.
- **Instruments and effects:**
  - Instruments: a polysynth (3 oscillators + sine sub, "Pure" button for beat-free just intonation, unison up to 9 voices, 12/24 dB filter, pitch envelope, chord glide, analog drift, anti-aliased drive, dynamic just intonation or overtone tuning with root detection, per-note pitch bend, beat-free stereo width), a sampler with a drum mode, a sample instrument that plays SFZ multi-sample libraries and SoundFonts (Load SFZ… also opens `.sf2`; "GM sound" picks any of the 128 General MIDI instruments or a drum kit from the GM sound set — GeneralUser GS or MuseScore General, which Options → Sound library downloads), an FM synth (4 operators, 8 algorithms), a wavetable synth, an acid bass, a drawbar organ with rotary speaker, an electric piano, plucked strings (guitar, harp, pizzicato), a string ensemble (vibrato, bow noise, wooden body), mallets (marimba, vibraphone, xylophone, glockenspiel, tubular bells, kalimba by modal synthesis), a morph synth (two complete wavetable sounds A and B and a Morph knob that blends between them — automate or modulate it to turn a pad into a pluck, organ into glass, a dark bass into a bright one; "Layer A / B" shows each sound's knobs, "Copy A to B" and "Swap A and B" help build pairs), a granular instrument (a cloud of short grains out of a sound: calm pads, vocal chops, harsh textures and film sounds; eight built-in sounds, or "Load sample…" for one of your own, which the presets then play; "Speed" 0 freezes it, "Grain rate" puts the grains on the beat), a drum synth (General MIDI drum keys, no samples) and a drum rack (16 pads on C2–D#3, each a synthesized drum sound or its own sample with level, pan, tune, decay and a choke group — a closed hat cuts the open hat; click a pad to hear and edit it, right-click to load a sample; kits for 808, 909, Tekk, Lo-fi and EDM). Every instrument has factory presets.
  - Shipped plugins: Surge XT, Surge XT Effects and Dexed come with Musiton on Windows (in its `plugins` folder, GPL-3.0).
  - Plugin downloads (Options → Plugin downloads…): more free open-source plugins with one click (Soundify, RipplerX, sfizz, Gate-12, Filtr, Time-12, Reevr, Fire, Wolf Shaper, Spectral Compressor, Diopser, Crisp, Buffr Glitch, Soft Vacuum and more); Musiton fetches the newest release for your system from the maker's GitHub page, keeps the 64-bit VST3 / CLAP plugins and their licences in its data folder and scans them. Downloads are checked against the checksum GitHub publishes, and "Update" gets the newest version of an installed one. On Windows CHOW Tape Model opens its download page instead (it has its own installer). On Linux the list also has Surge XT, Dexed, Cardinal and Dragonfly Reverb (unpacking needs the `tar` program, which every distribution has).
  - Presets for Soundify: the browser ("Instruments" → Plugins → Soundify) lists eight sounds that fit the song's genre (wide saw lead, reese, sync screech, bell, vowel pad, stab, growl bass, pluck); drag one onto a track.
  - Plugin windows open on Windows and on Linux (X11, or XWayland under Wayland).
  - Effects: EQ with spectrum view, compressor, delay, FDN reverb, limiter, saturation (2× oversampled), utility, chorus, flanger, phaser, auto filter / wah, gate (with sidechain), transient shaper, a tempo-synced ducker (pumping without sidechain routing), tremolo / auto pan (on the beat grid or free), a bit crusher, multiband dynamics (three bands, each with a compressor and a lift for quiet sound; with sidechain, e.g. to duck only the lows of a bass), multiband distortion (lows, mids and highs each with their own character, drive and level: clean, soft, hard, tube, fold, octave up), vintage (tape, cassette or vinyl: warmth, wow and flutter, hiss and crackle), beat repeat (stutters and fills on the beat grid at the end of every 1 to 8 bars, with pitch, fade, gate and chance; "Hold" repeats at once and can be automated), a time shaper (up to 16 steps to paint: repeats, tape stop, speed up, reverse, half speed, scratch, and a level for each; in time with the song), loudness (one knob for a louder, denser sound, in four characters: clean, warm, bright, heavy), a convolution reverb (seven rooms, a spring, a small speaker and a reversed room, or your own recording of a room with "Load recording…") and an analyzer (large spectrum with peak hold and the note under the mouse, waveform, stereo picture with a mono check; put it on a master bus to see the whole song).
  - Parallel paths: "+ Add effect", "Parallel paths" sends the sound through up to 16 effect chains at once and mixes them again. Each path has a name, level, pan, mute and solo, and hears everything or only the lows, mids or highs; click a path to see its effects. A new path starts quietly (-12 dB), so the sound you have stays. "Move to" puts an effect into a path or back into the main chain; level, pan and split frequencies can be automated and modulated.
  - Presets for all of them: every effect has 4 to 10 factory presets (EQ "Low cut 100", "Lead presence", "Dark master"; compressor "Glue bus", "Punchy drums", "Vocal", "Lead 6:1 fast", "Sidechain pump"; saturation "Warm tube", "Hard grit", "Master clip"; reverb "Small room", "Plate", "Big hall"; delay "1/8 dotted", "1/4 ping-pong", "Slapback"; and so on), picked with ‹ › on the effect's header like the instrument presets. "A/B" next to them compares two settings of an effect: A keeps what you have, change B, then switch between A and B while the song plays ("=" copies one to the other).
  - The "+ Add effect" menu shows all effects at once, sorted by what they are for (tone, space, tools, volume, distortion, movement), with a search over effects, effect chains and plugins; Enter adds the first hit.
  - The pictures above the knobs follow every knob: how long a reverb rings and how wide and bright it is, the echoes of a delay, the notches of a phaser, how fast a compressor reacts.
  - Effect chains: "+ Add effect" → "Effect chains" appends a whole chain (e.g. "Festival saw lead chain", "Big room lead", "Supersaw pad", "Pluck", "Rolling bass", "Sub", "Kick (big room)", "Drum bus", "Master (EDM loud)", "Master (gentle)", "Hardstyle kick", "Reese bass", "Vocal", "Lo-fi beat", "Phonk drums", "Trance gate pad", "Hyperpop lead", "Drum fills", "Orchestra bus") to the selected track in one undo step; the list follows the song's genre ("Show all" lists every chain). Over MCP: `add_effect` takes a `preset`, `add_chain {track, chain}` appends a chain, `get_catalog` lists effect presets and chains.
  - Live pictures: each device shows what it does above its knobs, in three sizes (S, L, XL in the device header); effects show their live output spectrum behind frequency pictures (filter curves), and when modulators move a knob the unmodulated curve stays dashed. Instruments step through their presets with ‹ ›. The pictures and follows them (and automation and modulators while playing): envelope and filter curve on synths, compression / gate / limiting curves, saturation curve, the echoes of the delay, the reverb tail, the stereo picture of the utility, the transient shaper's hit, the ducker's dip the moving LFO of chorus, flanger, phaser and auto filter, the tremolo's volume, the bit crusher's steps, the multiband's bands and curves the wobble and tone of vintage and the repeats of the beat repeat.
- **Mixer:** faders, pan, mute, solo and solo-safe; sends and buses; meters in the mixer and in the track headers. Sidechain: a compressor, gate or multiband can listen to another track (e.g. duck the bass with the kick).
- **Looper pads:** the "Pads" tab starts with 16 pads and adds a row whenever you need more. Right-click a pad to fill it from the selected clip, or click an empty pad to record the selected track's live MIDI into it (1, 2, 4 or 8 bars, from the next bar; it then loops at once). Click a pad to start or stop it on the next bar; one pad per track runs at a time and plays instead of the track's clips. With "Write to song" on, what the pads played becomes clips when the song stops (one undo step).
- **Automation:** lanes for volume, pan and every device parameter, with curves; read, write, touch and latch modes. "Capture automation" (Edit menu) turns knob moves made while playing into automation afterwards.
- **MIDI effects:** instrument tracks have a MIDI-effects rack above the instrument ("+ Add MIDI effect", or drag from the browser's "MIDI effects" category): arpeggiator (up / down / up-down / random / as played / chord, 1/4 … 1/32 and triplets, octaves, gate, swing, hold), chord (intervals or chords of a scale), scale (snap or remove notes outside a key), velocity (curve, range, fixed), random (pitch, velocity, timing, repeatable by seed) and note length. They follow the song tempo, can be reordered, bypassed, automated and modulated, have presets, and never leave a note hanging. Recording and looper pads keep what you play (before the effects). Over MCP: `add_midi_effect`, and `midi: true` on `get_params` / `set_param` / `set_automation` / `remove_device`.
- **Modulators:** under the device chain, "+ LFO", "+ Envelope" and "+ Macro" add a modulator to the track; drag its handle (":: LFO 1") onto any knob and it moves that knob (a purple ring shows how far, a dot where it is now). LFOs follow the tempo or run free (sine, triangle, saws, square, random); envelopes start with every note of the track's clips; a macro moves several knobs with one slider.
- **Video:** File → Import video… shows the video in a window in sync with the song, and puts its sound on a new audio track. The video's start can be shifted.
- **Export:** WAV 16/24/32f, FLAC 16/24, MP3 (320 kbit/s) and OGG Vorbis (MP3 and OGG use the bundled FFmpeg), with normalize, dither and stems; faster than real time, or in real time for cloud plugins.
- **Learning book:** Help → Learning book… (also in the start window) explains making music with Musiton in 25 short pages: the first beat, the window, notes, chords, sounds, effects, mixing, export, recipes for genres, help when something is wrong and a small dictionary. It has a search, drawings, step patterns and "Try it" buttons, and shows the keys you have set. The text lies in `crates/musiton-app/book/`.
- **Command search:** Ctrl+K finds any command, shortcut or setting by typing a few letters.
- **Safety:** autosave, crash recovery, a dialog for relinking missing audio files, and error dialogs instead of crashes. Every window has its own autosave: after a crash each unsaved song is offered, one after the other. A damaged song is repaired when it is opened; Musiton says what it changed and keeps the old file next to it ("… (before repair)"). A plugin that crashed, did not load or did not save its settings has a warning sign (⚠) next to its name: point at it to read why; "Restart plugin" brings it back with its last settings. Another song opens only after the recording has stopped, and "Save as" waits for recordings, imports and freezing. A recording whose track was deleted meanwhile gets a new track.
- **Demo song:** Help → Open demo song.
- **Genre templates:** File → New from template, sorted by genre: Raw (Raw, Raw slowed, Raw flow), Phonk & trap (Trap), Dance (House, Techno), Hard dance (Tekk, Hardstyle), Pop (Hyperpop), Orchestral (Epic orchestral). Each opens a ready song with matching instruments, effects, tempo and a short example of beat and melody.
- **Genre environments:** the selector in the transport bar sets the song's genre (templates do it for you); instrument and preset lists then show only what fits (a Raw song shows no orchestra). "Show all" lists everything again.
- **Sound library:** Options → Sound library downloads free sample libraries from their original sources (VCSL and VSCO-2 orchestra, Virtuosity and Big Rusty drum kits, Black and Blue basses, Black and Green guitars, Meatbass double bass, all CC0; Salamander grand piano, CC BY 3.0), with progress, cancel and continue. Play them with the "Sample instrument" (Load SFZ…); the Epic orchestral template uses VSCO-2 when it is installed. If an instrument needs more than 2 GB of memory, or more than half of what is free, Musiton asks before it loads it. Broken values in an SFZ file are skipped, and samples outside the library's own folders are left out; the message after loading says how many.
- **Sound packs:** the browser's "Sounds" category shows one-shot sounds of the song's genre (kick, snare, hats, 808, cowbell, stabs …), made by Musiton's own instruments on first use. Drag them into a track or the sampler.
- **Browser:** categories on the left (Sounds, Instruments, Effects, Libraries, the song's folder and your own folders under "Places"), a folder tree and a search over the shown category. Click a sample to hear it ("Preview"), double-click to add it, drag it onto a track. Instruments, effects, their presets and plugins can be dragged onto a track (or onto empty space for a new track); an SFZ file dropped on an instrument track loads it.
- **Sounds from other apps:** "Send to Musiton" in an app of the Creative Hub (Soundify, from its build with that button on) puts a sound into the browser under "Received"; a card offers to put it on a new track. Nothing is played or placed by itself. What was sent while Musiton was closed is there at the next start.
- **Smart samples:** the browser shows next to each sample what it is: tempo and key of a loop ("140 Fm"), the note of a one-shot ("F1"). The tooltip says whether it was heard or read from the file name; when it is not clear, nothing is shown. Right-click a sample → "Find similar sounds" lists the 50 nearest among Musiton's sounds, your Places and the song's own audio ("Include libraries" adds the downloaded ones). A dropped loop with another tempo stays as it is, and a card offers "Warp to tempo"; the clip menu's "Warp to tempo" starts from the file's own tempo, with ÷2 and ×2. A sample loaded into the plain Sampler sets its root key when it has a clear note (on a track that already has notes, a card offers it).
- **Keyboard shortcuts:** Help → Keyboard shortcuts… offers four sets: Musiton, FL Studio, Ableton Live and Reaper (commands that the other program does not have keep Musiton's key). Click a key to change it; if it is taken, Musiton asks first. Every set keeps its own changes, "Restore the set" forgets them. The keys named in this file are those of the Musiton set.
- **Editing shortcuts:** Ctrl+C / Ctrl+X / Ctrl+V copy, cut and paste clips (at the playhead) and notes (at the mouse); Alt+drag a clip's right edge repeats it; Alt+drag notes copies them; Ctrl+Shift+D duplicates a track with its instrument, effects, plugin settings and automation; Ctrl+L loops the selected clips; Z zooms to them (or the whole song); arrow keys move clips and notes by a grid step; T or the "Tap" button sets the tempo by tapping. Ctrl+wheel or two fingers apart / together on a touchpad zoom the song, the piano roll and the audio view (on Linux with Wayland, or X.Org 21.1 and newer).
- **Piano roll tools:** Draw (D), Paint (P: drag to fill every grid step; notes already there stay), Line (N: a straight line filled with notes of the scale), Select (E) and Pitch (I: bends single notes, see below). "Add" chooses what they add: single notes, chords from the scale, or one of 28 chords (minor, maj7, sus4, 9 …) on the key you click. "Chop" cuts notes into a rhythm (even, 3+3+2, 2+1+1 …; C repeats the last one), "Stretch" makes a phrase half, two thirds, one and a half times or twice as long; Alt+drag the end of a selected note to stretch freely.
- **Piano roll helpers:** one toolbar row. "Notes" holds everything that changes the selected notes (or all): Quantize and its strength, transpose, Arpeggiate (up / down / up-down), Strum, Chop, Stretch, Groove and "Generate…"; the same menu opens with a right-click on an empty spot (a right-click on a note opens the menu of that note, Shift+right-click deletes it at once). "View" holds ghost notes of the other clips, chord tones and the lane under the notes (velocity or a controller).
- **Settings:** Options → Settings has five pages, each with "Restore this page". Look: theme, one of seven colours, interface size, track height, how long messages stay, title bar. Editing: knob speed, velocity of drawn notes, hearing notes, what "Stop" does (back to where playing began, stay, song start). New songs: tempo, time signature, genre, metronome. Sound: metronome sound, volume, stress and off-beat clicks, preview volume, how the MIDI keyboard reacts (light, normal, firm, always the same). Program: what is shown at the start (start window, last song, empty song), autosave, chime, power, AI control. The last export choices, the grid and the "View" lanes are remembered. A right-click on a knob of a built-in device lets you type its value.
- **Look:** flat and square, dark or light; clips carry the name of their track, notes its colour. "View" above the tracks shows or hides automation, chords, tempo and takes. A small arrow folds an instrument or effect to its title. Ctrl with plus or minus makes everything bigger or smaller, Ctrl+0 brings back the normal size (Options → Settings → Look keeps it).
- **Window:** the menu row is also the title bar: drag it to move the window, double-click it for full size, pull at the window's edges to change its size. The three buttons at its right end minimize, maximize and close (yellow-pink, turquoise-violet and orange-red, soft at rest and full under the mouse). Options → Settings → "Title bar of the system" gives the usual frame back.
- **Piano roll view:** a double-click on a MIDI clip opens it over the full height (Esc goes back); "Own window" puts it into a window of its own, e.g. on a second screen. Bar numbers on top (click = play from there), note names on the keys and on wide notes, quiet notes paler.
- **Tidy layout:** instrument knobs sit in titled boxes (oscillators, filter, envelopes, LFO, output …); the mixer's faders fill the panel with a pan knob beside mute and solo; track headers name their instrument; mute and solo light up when on. The top bar keeps transport, tempo, key and loop; count-in, overdub and punch are in "Recording", the genre filter ("Sounds for") is atop the browser, the test tone in Options. "Hide browser" and "Full height" on the lower tab row make room for the editor.
- **Note generators:** "Notes → Generate…" in the piano roll opens a column beside the notes that fills the clip, the loop or the selected notes' span with generated notes: **Rhythm** (one key, hits on the strong beats, density / accent / variation), **Euclid** (up to four evenly spread patterns, by default kick, snare and hats), **Seed** (a melody in the piano roll's scale that lands on chord-lane tones, with a repeating motif), **Stacks** (chords from the chord lane or a progression such as I–V–vi–IV, smooth voice leading, held or as stabs) and **Shape** (notes following a rise, fall, arch, wave …). Press "Generate", then turn the settings or "New seed" and hear each version while the loop plays; "Apply" keeps it, "Cancel" puts the old notes back. The whole try-out is one undo step, and the result is ordinary notes. Over MCP: `generate_notes`.
- **Pitch of single notes:** right-click a note in the piano roll → slide up or down into it, bend up and back, fall off at the end, vibrato or wide vibrato (with depth and speed); with several notes selected it goes on all of them, "Straight again" removes it. To draw a curve yourself, take the "Pitch" tool (I) and drag on the note: every drag adds or moves a point (up to 8), in whole semitones or with Alt anything between; right-click a point to remove it. All built-in instruments except the drums follow it, each note on its own, and so do VST3 and CLAP plugins that understand note expression (not every plugin does; Soundify does not). It stays with the note when that is moved, copied, stretched or chopped, but .mid and DAWproject files do not carry it. Over MCP: `bend` and `vibrato` in `add_clip` / `set_notes`.
- **Lyrics:** "Notes → Lyrics…" in the piano roll opens a text field; what you type goes under the selected notes (or all), one syllable per note. A space goes to the next note, a hyphen splits a word ("Twin-kle"), `_` holds the last syllable, `oh_yeah` puts two words on one note. The words stay with their notes when those are moved or copied, and .mid import and export include them.
- **Song notes:** Edit → Song notes… is a text window for ideas, a to-do list or credits, saved with the song.
- **Undo history:** Edit → Undo history… lists every step; click one to go back (or forward) to it.
- **Notices:** messages appear as small cards in the lower right; after an export the card shows the loudness (LUFS, true peak) and a "Show in folder" button, and a short chime plays (Settings). File → Open song folder.
- **Follow:** the timeline follows the playhead smoothly (View → Follow; page by page is there too).
- **Start window:** recent songs (missing ones greyed out), an empty song, the demo or a template; File → Start window… shows it again.

### MusiRaw
A second, simple program for songs in the Raw style (`musiraw`, installed next to Musiton with its own Start-menu entry; also File → Open MusiRaw in Musiton, or `MusiRaw.exe` in the portable folder). Click chords in the chord bar (the chords of the key, keys 1–9, or all chords): each is voiced in the measured Raw shape and tuned in just intonation. Choose the chord sound (Raw stab, Raw reese, Supersaw), sub and drums, and shape them with five big sliders (Bright, Body, Glide, Room, Sub). "Loud" puts a limiter on the whole song (louder, peaks under −0.3 dB). Songs have sections (Intro, Part, Chorus, Build, Break, Outro) in an order; the style (Raw sixteenths, Flow, Slides, Slowed, Ambient) sets the rhythm. "Record" replaces the chord that is playing with the one you click. Export WAV writes the song; "Save" also writes a `.musiton` song next to the `.musiraw` file, and "Open in Musiton" opens it there.

## Install (Windows)

Every push to `main` builds Windows and Linux downloads and publishes them as a GitHub release (`build-<n>`, the five newest are kept).

**Updates:** once installed, Musiton looks for a newer build at every start (and on Help → Check for updates…). "Download update" fetches it; "Restart and update" closes Musiton (asking to save first), then replaces the portable folder's files and starts again, or runs the new setup for an installed copy. On Linux, copies installed from the `.deb` or `.rpm` update the same way: Musiton closes, the system asks for your password, the package manager installs the new package and Musiton starts again. Copies built by hand or unpacked from the `.tar.gz` do not update themselves.

First download:

1. On GitHub, open **Actions → Installers**.
2. Open the latest green run.
3. Download one of its two artifacts (or take `Musiton-setup.exe` / `Musiton-portable.zip` from the newest release under **Releases**):
   - **Musiton-setup**: an installer. It adds a Start-menu entry and lets double-clicking a `.musiton` project open Musiton.
   - **Musiton-portable**: `Musiton.exe` with `ffmpeg.exe` (for video). Unzip it anywhere, keep both files together and double-click `Musiton.exe`; nothing is installed.

If Musiton does not start, look at `%APPDATA%\Musiton\data\musiton.log`. If the graphics driver cannot run the default renderer, Musiton restarts itself with OpenGL. If that also fails, it shows a message instead of closing silently.

### Linux (Zorin, Ubuntu, Fedora …)

Each release also has Linux packages (64-bit, Ubuntu 22.04 / Zorin 17 / Fedora 36 or newer):

- **Zorin, Ubuntu, Mint, Debian:** download `Musiton-linux-amd64.deb` and double-click it (Software installs it), or in a terminal:
  ```bash
  sudo apt install ./Musiton-linux-amd64.deb
  ```
- **Fedora (KDE and others):** download `Musiton-linux-x86_64.rpm` and open it with Discover, or in a terminal:
  ```bash
  sudo dnf install ./Musiton-linux-x86_64.rpm
  ```
- **Any other distribution:** unpack `Musiton-linux-x86_64.tar.gz` and start `Musiton/musiton`.

The packages put Musiton and MusiRaw into the application menu (Multimedia / Sound & Video) and let a double-click on a `.musiton` project open Musiton. Sound goes through ALSA, which the desktop's sound server serves (PulseAudio on Zorin 17, PipeWire on Fedora). For video and MP3/FLAC export install FFmpeg (`sudo apt install ffmpeg`; on Fedora `sudo dnf install ffmpeg-free`). Installed packages update themselves like the Windows version (Help → Check for updates…; installing asks for your password). Plugins (VST3 / CLAP) are found in `~/.vst3`, `~/.clap`, `/usr/lib/vst3` and `/usr/lib/clap`; Surge XT, Dexed and the other plugins of the Windows installer are not bundled (install them from your distribution or their websites).

The packages are built by `scripts/make-linux-packages.sh` (see `packaging/linux/`).

### Building the .exe on Linux

A Windows `.exe` can also be cross-compiled on Linux with MinGW (this is how the cloud test builds are made):

```bash
sudo apt-get install -y mingw-w64
```
```bash
rustup target add x86_64-pc-windows-gnu
```
```bash
cargo build --release -p musiton-app --target x86_64-pc-windows-gnu
```
```bash
x86_64-w64-mingw32-strip -o Musiton.exe target/x86_64-pc-windows-gnu/release/musiton.exe
```

The result needs only DLLs that every Windows has. The official downloads are built natively by GitHub Actions (MSVC).

## Build from source

1. Install Rust with [rustup](https://rustup.rs). On Windows you also need the MSVC toolchain and the Visual Studio 2022 Build Tools. The Rust version is picked automatically from `rust-toolchain.toml`.
2. On Linux, install these system libraries:
   ```bash
   sudo apt-get install -y libasound2-dev libxkbcommon-dev libwayland-dev libgtk-3-dev libudev-dev
   ```
3. Run Musiton from the repository folder:
   ```bash
   cargo run --release
   ```
   Video needs an `ffmpeg` program on the `PATH` (or next to the executable, or named by the `MUSITON_FFMPEG` environment variable). Everything else works without it.
   A debug build (`cargo run`) is optimized enough to play in real time. It also aborts on any memory allocation on the audio thread, which is meant for development.

### Remote control and plugin self-test (for automated tests)

- `musiton --remote-control` starts Musiton with a control port on this computer only (127.0.0.1). `musiton --remote '{"cmd":"state"}'` then sends one command and prints the answer (`--remote @file.json` reads it from a file). Commands: `state`, `open`, `demo`, `save`, `play`, `stop`, `locate`, `click`, `drag`, `hover`, `scroll`, `key`, `text`, `screenshot`, `log`, `quit` (see `crates/musiton-app/src/remote.rs`).
- `musiton --check-plugins report.txt` checks every installed plugin (loads, makes sound, keeps its settings, editor, sandbox) and writes a report.

### AI control (MCP)

Options → Settings → "AI control: Allow an AI assistant to edit the song" opens a control port on this computer only. `musiton-mcp` (`musiton-mcp.exe` next to `Musiton.exe`) is a Model Context Protocol server (stdin/stdout) that connects an assistant such as Claude Desktop or Claude Code to the running Musiton: it can read the song, list instruments and effects, start a song from a template, add tracks, clips and notes, fill clips with generated rhythms, melodies and chords (`generate_notes`), cut notes into a rhythm and stretch phrases (`chop_notes`, `stretch_notes`), give clips a groove (`groove_notes`), add effects, set parameters, mix and tempo, add bus tracks, route a track's output or a send to a bus, choose a compressor's or gate's sidechain source, load an SFZ or SoundFont as a track's instrument (`set_instrument` with `sfz`) or an installed plugin (`plugin`, with Musiton's presets for it), read, set and automate a plugin's parameters by name (`get_params`, `set_param`, `set_automation`), read every parameter of a device with a Sampler's zones (`get_params`), load audio files into the plain Sampler as zones with root key, key and velocity range and tune (`set_samples`, needs a saved song: the files are copied into the song folder), tell the tempo, key or note of an audio file (`analyze_sample`) and find samples that sound like it (`find_similar_samples`), stretch an audio clip and move its hits (`warp_clip`), write a sung melody as notes (`melody_to_notes`), write a track as sheet music (`export_score`), set the song's key and key changes (`set_key`), rename tracks, move and duplicate clips, solo and mute, write automation lanes (`set_automation`), open a song (`open_song`, refused over unsaved changes unless `discard_unsaved`), save (`overwrite: true` replaces an existing file), render the song, a bar range or chosen tracks to a WAV file with peak, RMS and LUFS reported (`render`; a second render while an export runs waits for it, and the MCP timeout grows with the bar range), play, stop and undo. Every change is one undo step, except turning a plugin's parameters (like its own knobs). It is a small console program, so it also works where a window program cannot talk over stdin/stdout, and it writes a "ready" line to the assistant's server log; tool calls explain what is missing when Musiton is not running or AI control is off, and give up after 5 s with an error ("Musiton not reachable on port …") instead of waiting. Musiton answers and carries the command out also while its window is minimized; a command it could not start in time is dropped, so trying again does not do it twice. `musiton --mcp` does the same.
- Claude Desktop plugin (Cowork): the portable folder has `plugin\musiton-claude-plugin.zip`. In Claude Desktop: Customize → Plugins → Add → Upload plugin, choose that zip, start a new Cowork session. Details in `packaging/claude-plugin/README.md`.
- Tools for arranging: `edit_track` (colour, place, folder), `add_folder`, `edit_device` (on/off, order), `edit_clip` (length, cut, level, fades, mute), `import_audio`, `set_loop`, `set_markers`, `set_time_signature`, `set_tempo` (also changes and glides from a bar on), `set_modulator` (LFO, envelope, macro).
- **From the command line:** every tool also runs as a command: `musiton-mcp tools` lists them, `musiton-mcp tools NAME` explains one, `musiton-mcp set_mix track=Bass volume_db=-6` runs it (lists and objects as JSON: `musiton-mcp NAME '{…}'`). For an assistant with a shell (Claude Code) this is the lighter way: it reads only the tools it needs, while the MCP list of all tools is about 42 KB of text. The skill `.claude/skills/musiton-control/` explains it in a few lines; copy that folder to `~/.claude/skills/` to have it everywhere. Apps without a shell (Claude Desktop) need MCP.
- Check the connection: `powershell -ExecutionPolicy Bypass -File test-mcp.ps1` in the portable folder prints PASS when Musiton answered a `get_state` call.
- Claude Desktop: add `"musiton": {"command": "C:\\…\\musiton-mcp.exe"}` under `"mcpServers"` in `%APPDATA%\Claude\claude_desktop_config.json`, quit the app completely (tray icon → Quit) and start a new chat.
- Claude Code: `claude mcp add musiton -- "<path to>/musiton-mcp"`. Inside this repository Claude Code finds it by itself through `.mcp.json` (`scripts/musiton-mcp.sh` starts the built `musiton-mcp`, or builds it first).

### Songs made by the music-theory agents
They are not part of Musiton (no templates, not in the installer). `cargo run -p musiton-app --example make_songs [folder]` writes them as `.musiton` files (default `target/songs`): "Phonk song" (drift phonk, 130 BPM) and "Energy" (big room + hardstyle, 150 BPM). Their builders are in `crates/musiton-app/examples/songs/`.

### Song as text

`musiton --print-song "Raw song"` (a template name, `demo` or a `.musiton` file) prints the tempo, every track with its devices, and the notes by bar.beat.sixteenth with chord names; repeated chords are joined (`×12`). The music-theory review agents read songs this way.

### Checks before every commit

```bash
cargo fmt --all
```
```bash
cargo clippy --workspace --all-targets -- -D warnings
```
```bash
cargo test --workspace
```

### Timesaver
For finding stutters, slow devices and bugs. [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) is a separate program that shows what a running program spends its time on. Every Musiton and MusiRaw is ready for it.

- **Always on:** if Timesaver is installed, Musiton starts its measuring in the background, unless that is switched off in Timesaver. Musiton itself sends its data only to this computer (127.0.0.1, port 47800).
- **After a crash:** Musiton keeps the last 30 to 60 seconds of its measurements on disk, also without Timesaver, and deletes them when it is closed normally. After a crash they stay, and Timesaver lists them under "Recordings".
- **Watch live:** open Timesaver and click "Live" while Musiton runs. Timesaver lists every program that runs, by name and build.
- **Switch it off:** Options → "Timesaver may watch" (also counts for MusiRaw from its next start).
- **Record:** Options → "Record a profile" writes `profiles/profile-N.trace` in the data folder until it is switched off (or `--profile=file`: until Musiton is closed). Open the file in Timesaver.
- **What you see:** the threads "Audio" (each block, with every device in it), `musiton-live-N` (its helpers), "UI" (each picture), "Export" and "Plugin scan"; the values "Buffer frames" and "Audio load %".
- **Build without it:** `cargo build --release -p musiton-app --no-default-features`.

### Useful extras

- Regenerate the golden reference renders after an intended sound change:
  ```bash
  MUSITON_BLESS=1 cargo test --workspace
  ```
- Run the 32-track performance measurement:
  ```bash
  cargo test --release -p musiton-app perf -- --ignored --nocapture
  ```
- Run the CPU benchmarks of the effects and instruments:
  ```bash
  cargo bench -p musiton-devices
  ```
- Build the installer locally (Windows):
  ```bash
  cargo install cargo-packager --locked
  ```
  ```bash
  cd crates/musiton-app && cargo packager --release
  ```

## Repository layout

| Path | What it is |
|---|---|
| `crates/` | The Cargo workspace crates (see [crates/README.md](../crates/README.md)). |
| `.github/workflows/` | CI and the installer build (see [.github/workflows/README.md](../.github/workflows/README.md)). |
| `docs/` | This guide and the pictures of the README (see [docs/README.md](README.md)). |
| `.cargo/` | Workspace-wide Cargo settings (see [.cargo/README.md](../.cargo/README.md)). |
| `rust-toolchain.toml` | Pinned Rust version. |

## Documentation

| File | For |
|---|---|
| [CLAUDE.md](../CLAUDE.md) | Development rules, above all the real-time audio rules. |
| [ARCHITECTURE.md](../ARCHITECTURE.md) | Crates, threads, data model, signal flow, file format, testing. |
| [ROADMAP.md](../ROADMAP.md) | Phases with acceptance criteria and their status. |
| [NOTES.md](../NOTES.md) | Owner decisions, open issues, key technical decisions and a short history. |
| [AGENTS.md](../AGENTS.md), [.claude/](../.claude/README.md) | Instructions, skills and music-theory review agents for coding agents. |
