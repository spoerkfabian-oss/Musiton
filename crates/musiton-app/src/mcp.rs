//! `musiton --mcp`: a Model Context Protocol server on stdin/stdout, so an AI assistant
//! (Claude Desktop, Claude Code) can read and edit the song open in a running Musiton.
//! It speaks JSON-RPC 2.0, one message per line, and forwards each tool call to the app's
//! control port (`remote.rs`), which must be on: Settings → "Allow an AI assistant to edit
//! the song" (or `--remote-control`).

use std::io::{BufRead, Write};

use serde_json::{json, Value};

/// Command-line switch.
pub const ARG: &str = "--mcp";

/// Protocol version answered when the client does not name one.
const PROTOCOL: &str = "2025-06-18";

/// JSON-RPC error code when Musiton cannot be reached (server-defined range).
const UNREACHABLE: i64 = -32000;

/// The JSON schema of a track reference.
fn track() -> Value {
    json!({"description": "Track id (number) or track name", "type": ["integer", "string"]})
}

/// The schema of the "the device is a MIDI effect" switch.
fn midi() -> Value {
    json!({"type": "boolean", "description": "The device is a MIDI effect: device is its index among the track's MIDI effects (default false)"})
}

fn path() -> Value {
    json!({"type": "object", "description": "A path of a parallel device: its index in the chain and the path's name or number (1 = the first)",
        "properties": {"device": {"type": "integer"}, "path": {"type": "string"}}, "required": ["device", "path"]})
}

fn notes() -> Value {
    json!({
        "type": "array",
        "description": "Notes placed in beats from the clip start",
        "items": {
            "type": "object",
            "properties": {
                "pitch": {"type": ["integer", "string"], "description": "MIDI key or name like C4, F#2, Bb3 (C4 = 60)"},
                "beat": {"type": "number", "description": "Start in beats from the clip start (0 = first beat)"},
                "length": {"type": "number", "description": "Length in beats (default 1)"},
                "velocity": {"type": "integer", "description": "1..127 (default 100)"},
                "chance": {"type": "integer", "description": "1..100 (default 100): in how many percent of the rounds the note is played; good for ghost notes and fills"},
                "pan": {"type": "integer", "description": "-100 (left) to 100 (right), for this note only (default 0; the organ ignores it)"},
                "tone": {"type": "integer", "description": "Filter for this note only: below 0 darker (low-pass), above 0 thinner (high-pass), -100 to 100 (default 0)"},
                "lyric": {"type": "string", "description": "Syllable sung on the note; ends with - when the word goes on"},
                "bend": {
                    "type": "array",
                    "description": "How the pitch moves: up to 8 points [position in the note 0..1, semitones from the key -24..24], e.g. [[0, -2], [0.2, 0]] slides up into the note",
                    "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
                    "maxItems": 8
                },
                "vibrato": {
                    "type": "object",
                    "description": "Wobble of the pitch",
                    "properties": {
                        "semitones": {"type": "number", "description": "Depth up and down, 0..2 (gentle 0.3)"},
                        "hz": {"type": "number", "description": "Speed, 1..12 (default 5.5)"},
                        "from": {"type": "number", "description": "Where in the note it starts, 0..1 (default 0)"}
                    },
                    "required": ["semitones"]
                }
            },
            "required": ["pitch", "beat"]
        }
    })
}

/// (name, description, input schema properties, required, how the call becomes a command).
type Tool = (&'static str, &'static str, Value, Vec<&'static str>, Kind);

/// How a tool call becomes a control-port command.
#[derive(Clone, Copy)]
enum Kind {
    /// A plain command (`cmd` = the given name) with the arguments as fields.
    Command(&'static str),
    /// A song edit (`action` = the tool name).
    Edit,
}

fn tools() -> Vec<Tool> {
    use Kind::{Command, Edit};
    vec![
        ("get_song", "The open song as text (tempo, tracks, devices, notes by bar.beat.sixteenth with chord names) and the ids of tracks and clips. Read this first.", json!({}), vec![], Command("song")),
        ("get_catalog", "All built-in instruments, effects and MIDI effects with their parameters (name, range, unit, options), factory presets and the effect-chain presets, and the installed plugins (instrument or effect) with Musiton's presets for them (their parameters: get_params once loaded). The drum rack (\"drumrack\") has 16 pads on keys 36..51 with parameters \"Pad N sound\", \"level\", \"pan\", \"tune\", \"decay\" and \"choke\" (a hit cuts the other pads of its choke group, e.g. closed hat stops open hat); its presets are whole kits.", json!({}), vec![], Command("catalog")),
        ("get_state", "Transport, levels, audio status and problems of the running app.", json!({}), vec![], Command("state")),
        ("get_load", "What each track, instrument and effect costs, in percent of the time one processor core has for the sound, the most expensive first; also the work of the audio helper threads. Measures for about a second, so play the song first. Use it to find what causes dropouts.", json!({}), vec![], Command("load")),
        ("new_song", "Start a new song, empty or from a template (e.g. \"Raw\", \"House\"). Musiton asks the person about unsaved changes first.", json!({"template": {"type": "string"}}), vec![], Command("new")),
        ("add_track", "Add a track at the end: an instrument track with a built-in instrument (and optional preset), or an audio track without one. Returns the track id.", json!({"name": {"type": "string"}, "instrument": {"type": "string", "description": "Instrument type id from get_catalog"}, "preset": {"type": "string"}}), vec!["name"], Edit),
        ("remove_track", "Delete a track.", json!({"track": track()}), vec!["track"], Edit),
        ("set_instrument", "Replace the instrument of an instrument track. A drum rack set to \"drumrack\" again (e.g. with another kit preset) keeps its pad files: those pads stay on \"Sample\", the others take the kit. With sfz it loads a sample instrument (type \"sfz\", \"Sample instrument\") from an .sfz file or an .sf2 SoundFont, like the file picker; the samples load in the background, so check get_state (device \"sfz\": state, regions, problem).", json!({"track": track(), "instrument": {"type": "string", "description": "Instrument type id from get_catalog (not needed with sfz)"}, "plugin": {"type": "string", "description": "Name of an installed instrument plugin (see plugins in get_catalog) instead of a built-in instrument"}, "preset": {"type": "string"}, "sfz": {"type": "string", "description": "Absolute path of an .sfz or .sf2 file"}, "bank": {"type": "integer", "description": ".sf2 only: SoundFont bank (default 0, 128 = drums)"}, "program": {"type": "integer", "description": ".sf2 only: SoundFont program (default 0)"}}), vec!["track"], Edit),
        ("set_samples", "Load audio files into the plain Sampler of an instrument track as zones: each with a root key (where it plays at its original pitch), an optional key range (lo_key..hi_key) and velocity range (lo_vel..hi_vel, 1-127) and a fine tune in cents. The zone that covers the played key and velocity sounds, pitched from its root key. The files are copied into the song folder, so the song must be saved first. The track's first device becomes a Sampler if it is another instrument, except a drum rack (\"drumrack\"): its files go onto pads, one per root_key 36..51 (pad 1 = C2, no ranges or tune), and those pads' sound becomes \"Sample\"; other pads keep their files, replace or not (tune, decay, level, pan and choke group are the \"Pad N …\" parameters). Keys are numbers or names (\"C4\" = 60). Returns the zones as stored. A Granular instrument (\"granular\") takes exactly one zone and keeps its other knobs (root_key becomes its Root key). A Convolution reverb (\"convolution\", on any track, with its device index) takes exactly one recording of a room (root_key has no meaning there, give 60).", json!({"track": track(), "device": {"type": "integer", "description": "Index of the Sampler in the chain (default 0)"}, "zones": {"type": "array", "items": {"type": "object", "properties": {"path": {"type": "string", "description": "Absolute path of the audio file"}, "root_key": {"type": ["integer", "string"]}, "lo_key": {"type": ["integer", "string"], "description": "Default 0"}, "hi_key": {"type": ["integer", "string"], "description": "Default 127"}, "lo_vel": {"type": "integer", "description": "1-127, default 1"}, "hi_vel": {"type": "integer", "description": "1-127, default 127"}, "tune": {"type": "number", "description": "Cents, default 0"}}, "required": ["path", "root_key"]}}, "replace": {"type": "boolean", "description": "Replace the existing zones (default true); false adds to them"}}), vec!["track", "zones"], Command("set_samples")),
        ("get_params", "All parameters of a built-in device with name, current value (own units), text, default, range, unit and options. Device is the index in the chain (0 is the instrument on instrument tracks); with midi true it is the index among the track's MIDI effects. For a plugin: name, id, value and default from 0 to 1, text (how the plugin writes the value), steps (0 = continuous), unit and automatable.", json!({"track": track(), "device": {"type": "integer"}, "midi": midi()}), vec!["track", "device"], Command("params")),
        ("rename_track", "Rename a track.", json!({"track": track(), "name": {"type": "string"}}), vec!["track", "name"], Edit),
        ("move_clip", "Move a clip to another bar, and optionally to another track (MIDI clips to instrument tracks, audio clips to audio tracks). Name the clip by id or by a bar it starts at or covers.", json!({"track": track(), "clip": {"type": "integer", "description": "Clip id"}, "bar": {"type": "number", "description": "Instead of clip: the clip that starts at or covers this bar"}, "to_bar": {"type": "number", "description": "New start bar, 1 = song start"}, "to_track": track()}), vec!["track", "to_bar"], Edit),
        ("duplicate_clip", "Copy a clip to another bar (and optionally another track). Returns the new clip id.", json!({"track": track(), "clip": {"type": "integer", "description": "Clip id"}, "bar": {"type": "number", "description": "Instead of clip: the clip that starts at or covers this bar"}, "to_bar": {"type": "number", "description": "Start bar of the copy"}, "to_track": track(), "linked": {"type": "boolean", "description": "Link the copy (default false): from then on a change to the notes or sound of one changes all linked clips; position, length, fades and mute stay each clip's own"}}), vec!["track", "to_bar"], Edit),
        ("unlink_clip", "Make a linked clip (see link in the song's clips) independent of its copies.", json!({"track": track(), "clip": {"type": "integer", "description": "Clip id"}, "bar": {"type": "number", "description": "Instead of clip: the clip that starts at or covers this bar"}}), vec!["track"], Edit),
        ("set_automation", "Replace the automation lane of one parameter with points (straight lines between them); no points removes the lane. Values are in the parameter's units (Hz, dB, %) or an option name (plugins: as in set_param). Leave out device and use param \"volume\" (dB) or \"pan\" for the track's fader or pan.", json!({"track": track(), "device": {"type": "integer", "description": "Index in the chain"}, "midi": midi(), "param": {"type": "string"}, "points": {"type": "array", "items": {"type": "object", "properties": {"bar": {"type": "number", "description": "1 = song start"}, "beat": {"type": "number", "description": "Beats after the start of the bar (default 0)"}, "value": {"type": ["number", "string", "boolean"]}}, "required": ["bar", "value"]}}}), vec!["track", "param", "points"], Edit),
        ("add_effect", "Add a built-in effect at the end of a track's chain, optionally with parameter values by name. Returns its index in the chain.", json!({"track": track(), "effect": {"type": "string"}, "preset": {"type": "string", "description": "Factory preset from get_catalog; params then override single values"}, "params": {"type": "object", "description": "Parameter name → value"}, "path": path()}), vec!["track", "effect"], Edit),
        ("add_parallel", "Add a parallel device at the end of a track's chain: every path gets the sound, has effects of its own (add_effect with path), and all are mixed again. With bands true it has three paths for the lows, mids and highs; otherwise one path \"Original\", and add_path adds more. set_param sets \"Path 2 level\" (dB), \"Path 2 pan\", \"Path 2 mute\", \"Path 2 solo\", \"Path 2 hears\" (Everything, Lows, Mids, Highs), \"Low split\" and \"High split\" (Hz). Returns its index and its paths.", json!({"track": track(), "bands": {"type": "boolean"}}), vec!["track"], Edit),
        ("add_path", "Add a path to a parallel device. It starts at -12 dB. Returns its number.", json!({"track": track(), "device": {"type": "integer"}, "name": {"type": "string"}}), vec!["track", "device", "name"], Edit),
        ("remove_path", "Remove a path of a parallel device with its effects.", json!({"track": track(), "path": path()}), vec!["track", "path"], Edit),
        ("add_midi_effect", "Add a MIDI effect (see midi_effects in get_catalog: arpeggiator, chord, scale, velocity, random, note length) after the other MIDI effects of an instrument track; they change the notes before the instrument plays them, in order. Optionally a factory preset and parameter values by name. Returns its index among the MIDI effects (use it with midi true in get_params, set_param, set_automation and remove_device).", json!({"track": track(), "effect": {"type": "string", "description": "MIDI effect type id from get_catalog, e.g. \"arp\""}, "preset": {"type": "string", "description": "Factory preset from get_catalog; params then override single values"}, "params": {"type": "object", "description": "Parameter name → value"}}), vec!["track", "effect"], Edit),
        ("add_chain", "Append all effects of an effect-chain preset (see chains in get_catalog) to a track, e.g. \"Festival saw lead chain\". Returns the index of the first new device.", json!({"track": track(), "chain": {"type": "string"}}), vec!["track", "chain"], Edit),
        ("remove_device", "Remove a device by its index in the chain (0 is the instrument on instrument tracks), or with midi true a MIDI effect by its index among the MIDI effects.", json!({"track": track(), "device": {"type": "integer"}, "midi": midi()}), vec!["track", "device"], Edit),
        ("set_param", "Set a device parameter by name, in its own units (Hz, dB, ms, %), an option name, or true/false. With midi true, device is the index among the track's MIDI effects. For a plugin the parameter is a name or an id from get_params, and the value a number from 0 to 1 or a text as the plugin writes it (\"-6 dB\"); this is like turning the plugin's own knob, so undo does not take it back.", json!({"track": track(), "device": {"type": "integer"}, "midi": midi(), "param": {"type": "string"}, "value": {"type": ["number", "string", "boolean"]}}), vec!["track", "device", "param", "value"], Edit),
        ("set_mix", "Track volume (dB, −60..6), pan (−1..1), mute and solo.", json!({"track": track(), "volume_db": {"type": "number"}, "pan": {"type": "number"}, "mute": {"type": "boolean"}, "solo": {"type": "boolean"}}), vec!["track"], Edit),
        ("add_clip", "Add a MIDI clip with notes to an instrument track. Returns the clip id.", json!({"track": track(), "bar": {"type": "number", "description": "Start bar, 1 = song start"}, "bars": {"type": "number"}, "notes": notes()}), vec!["track", "bar", "bars"], Edit),
        ("set_notes", "Replace all notes of a MIDI clip.", json!({"track": track(), "clip": {"type": "integer"}, "notes": notes()}), vec!["track", "clip", "notes"], Edit),
        ("chop_notes", "Cut the notes of a MIDI clip that start in a beat range into a rhythm of grid steps, e.g. a held chord into stabs. Rhythms: Even, 3+3+2, 2+1+1, 1+1+2, 3+1 (steps per piece, repeated). Pitch and velocity stay, and the last piece ends where the note did. Returns the number of notes.", json!({"track": track(), "clip": {"type": "integer"}, "step": {"type": "string", "description": "Step length, e.g. 1/16 (default), 1/8, 1/8T"}, "rhythm": {"type": "string", "enum": ["Even", "3+3+2", "2+1+1", "1+1+2", "3+1"]}, "from_beat": {"type": "number", "description": "Range start in beats from the clip start (default 0)"}, "to_beat": {"type": "number", "description": "Range end in beats (default the clip end)"}}), vec!["track", "clip"], Edit),
        ("groove_notes", "Give the notes of a MIDI clip (those that start in a beat range) a groove: each goes to the nearest step, moved a little beside the grid, and some get louder. Either a ready groove (groove: Accents, Swing 1/16 light, Swing 1/16, Swing 1/16 strong, Shuffle 1/16, Swing 1/8, Shuffle 1/8, Boom bap, Laid back, Drunk, House hats, Samba) or the timing and velocities of another clip (from_clip). Give drums and bass the same groove.", json!({"track": track(), "clip": {"type": "integer"}, "groove": {"type": "string"}, "from_clip": {"type": "integer", "description": "Instead of groove: id of the MIDI clip to take it from"}, "timing": {"type": "number", "description": "0 to 1 (default): how far the notes move"}, "velocity": {"type": "number", "description": "0 to 1 (default): how much the loudness changes"}, "from_beat": {"type": "number", "description": "Range start in beats from the clip start (default 0)"}, "to_beat": {"type": "number", "description": "Range end in beats (default the clip end)"}}), vec!["track", "clip"], Edit),
        ("stretch_notes", "Make a phrase (the notes of a MIDI clip that start in a beat range) longer or shorter as a whole, from its first note on: starts and lengths are multiplied by factor, e.g. 0.5 = double time, 2 = half time, 0.6667 = into triplets. Refused when notes would start after the end of the clip.", json!({"track": track(), "clip": {"type": "integer"}, "factor": {"type": "number", "description": "0.05 to 20"}, "from_beat": {"type": "number", "description": "Range start in beats from the clip start (default 0)"}, "to_beat": {"type": "number", "description": "Range end in beats (default the clip end)"}}), vec!["track", "clip", "factor"], Edit),
        ("generate_notes", "Fill a MIDI clip (or a beat range of it) with generated notes, one undo step. Generators: rhythm (one key, hits on strong beats; params pitch, density, accent, variation, gate 0-1), euclid (params voices: up to 4 of {pitch, hits, steps, rotation, velocity}; default kick/snare/hat beat), seed (melody in the scale; params low, high, density, leap 0-1, lengths [\"1/16\",\"1/8\",\"1/4\",\"1/2\"], motif_bars 0-8, vel_low, vel_high), stacks (chords from the chord lane, else params progression I-V-vi-IV, vi-IV-I-V, I-vi-IV-V, ii-V-I, i-VI-III-VII, i-iv-v-i, i-VII-VI-VII, I-IV, ii-V-I-vi, i-VI-iv-V (case matters for i-VI-iv-V); bars_per_chord 1-4, size 3-5, voicing Close/Open, voice_leading, center, rhythm Sustain/Beats/Offbeats/Eighths), shape (params contour Rise/Fall/Arch/Valley/Wave/Zigzag, low, high, cycles, jitter, tie_repeats). The same seed gives the same notes. Returns the number of notes.", json!({"track": track(), "clip": {"type": "integer"}, "generator": {"type": "string", "enum": ["rhythm", "euclid", "seed", "stacks", "shape"]}, "seed": {"type": "integer", "description": "Random seed (default 0); try others for variations"}, "mode": {"type": "string", "enum": ["replace", "add"], "description": "replace (default) removes notes starting in the range first"}, "from_beat": {"type": "number", "description": "Range start in beats from the clip start (default 0)"}, "to_beat": {"type": "number", "description": "Range end in beats (default the clip end)"}, "key": {"type": "string", "description": "Key root, e.g. \"A\" or \"F#\" (without key and scale: the song's key, else C major)"}, "scale": {"type": "string", "description": "Scale, e.g. Major, Minor, Dorian, Minor pentatonic (default Major)"}, "step": {"type": "string", "description": "Grid step, e.g. 1/16 (default), 1/8"}, "follow_chords": {"type": "boolean", "description": "Use the chord lane (default true)"}, "params": {"type": "object", "description": "The generator's own settings (see above); missing ones keep their defaults"}}), vec!["track", "clip", "generator"], Edit),
        ("set_chords", "Replace the chord lane: the chords of the song, each until the next one. Clips made with accompany play them. get_song lists them as chords. An empty list clears the lane.", json!({"chords": {"type": "array", "items": {"type": "object", "properties": {"bar": {"type": "number", "description": "Bar (1 = song start)"}, "beat": {"type": "number", "description": "Beats after the start of the bar (default 0)"}, "chord": {"type": "string", "description": "e.g. C, Am7, F#m, Bbmaj7, Gsus4, Bm7b5, E7b9, C/E"}}, "required": ["bar", "chord"]}}}), vec!["chords"], Edit),
        ("accompany", "Let a MIDI clip follow the chord lane: its notes become a bass, chords or an arpeggio in a style and are written anew whenever the chords, the key or the clip's place change. Drums is a beat with a fill in every fourth bar, for a track with drums; it needs no chords. Changing its notes any other way makes it an ordinary clip again; part none does so without changing the notes. Calling it again changes only the settings given.", json!({"track": track(), "clip": {"type": "integer"}, "part": {"type": "string", "enum": ["Bass", "Chords", "Arpeggio", "Drums", "none"]}, "style": {"type": "string", "enum": musiton_project::accompany::STYLES.iter().map(|s| s.name).collect::<Vec<_>>(), "description": "Default: the one that fits the song's genre"}, "energy": {"type": "string", "enum": ["Calm", "Normal", "Lively"]}, "octave": {"type": "integer", "description": "-2 to 2"}}), vec!["track", "clip", "part"], Edit),
        ("set_lyrics", "Write lyrics under the notes of a MIDI clip in place of the old ones, one syllable per note in the order they play (of notes that start together the one that has a syllable, else the highest). Spaces separate words, hyphens the syllables of a word, _ leaves a note without a new syllable (the last one is held), _ inside keeps words on one note (oh_yeah), line breaks are kept: \"Twin-kle twin-kle lit-tle star\". Empty text removes them. get_song shows them per clip. Returns how many syllables found no note.", json!({"track": track(), "clip": {"type": "integer"}, "text": {"type": "string"}}), vec!["track", "clip", "text"], Edit),
        ("set_song_notes", "Replace the user's text notes about the song (ideas, to-do list, credits; Edit → Song notes). get_song returns them as song_notes: read them first and keep what is there.", json!({"text": {"type": "string"}}), vec!["text"], Edit),
        ("remove_clip", "Delete a clip.", json!({"track": track(), "clip": {"type": "integer"}}), vec!["track", "clip"], Edit),
        ("set_key", "Set the song's key, or a key change from a bar on. The piano roll shows it, scale and chord effects with \"Follow song key\" on and generate_notes without a key use it. Without a bar (or bar 1) it is the key the song starts with; key \"none\" removes the change in that bar (for bar 1 the next key then starts the song), or without a bar every key. With move_notes the notes and chords move to the same steps of the new key (drums stay). Returns all keys with their bars.", json!({"key": {"type": "string", "description": "Root, e.g. \"A\" or \"F#\", or \"none\""}, "scale": {"type": "string", "description": "Major (default), Minor, Harmonic minor, Dorian, Phrygian, Lydian, Mixolydian, Major pentatonic, Minor pentatonic or Blues"}, "bar": {"type": "integer", "description": "First bar of the key (default 1)"}, "move_notes": {"type": "boolean", "description": "Default false"}}), vec!["key"], Edit),
        ("set_tempo", "The tempo (BPM) of the whole song, or with bar a tempo change from there on; with ramp it glides to the next change, which must exist.", json!({"bpm": {"type": "number"}, "bar": {"type": "number"}, "ramp": {"type": "boolean"}}), vec!["bpm"], Edit),
        ("set_time_signature", "Time signature beats/unit (e.g. 3/4) of the song, or from a bar on.", json!({"beats": {"type": "integer"}, "unit": {"type": "integer"}, "bar": {"type": "integer"}}), vec!["beats", "unit"], Edit),
        ("set_loop", "The loop range: from bar, bars long. Without both there is none.", json!({"bar": {"type": "number"}, "bars": {"type": "number"}}), vec![], Edit),
        ("set_markers", "Replace all markers (names of song parts, shown in a row under the ruler). get_song lists them under places.", json!({"markers": {"type": "array", "items": {"type": "object", "properties": {"bar": {"type": "number"}, "name": {"type": "string"}}, "required": ["bar", "name"]}}}), vec!["markers"], Edit),
        ("edit_track", "Colour (#rrggbb), position (1 = top) and folder (id or name of a folder, or \"none\") of a track; what is left out stays.", json!({"track": track(), "color": {"type": "string"}, "position": {"type": "integer"}, "folder": {"type": ["integer", "string"]}}), vec!["track"], Edit),
        ("add_folder", "Add a folder for tracks at the end; edit_track puts tracks into it.", json!({"name": {"type": "string"}}), vec!["name"], Edit),
        ("edit_device", "Switch a device on or off, or move it to another index of its chain (to).", json!({"track": track(), "device": {"type": "integer"}, "on": {"type": "boolean"}, "to": {"type": "integer"}, "midi": midi()}), vec!["track", "device"], Edit),
        ("edit_clip", "Change a clip, given by id or by the bar it is at: length in bars, cut in two at a bar (split_at; returns right_clip); audio clips also gain_db, fade_in and fade_out in beats, muted.", json!({"track": track(), "clip": {"type": "integer"}, "bar": {"type": "number"}, "bars": {"type": "number"}, "split_at": {"type": "number"}, "gain_db": {"type": "number"}, "fade_in": {"type": "number"}, "fade_out": {"type": "number"}, "muted": {"type": "boolean"}}), vec!["track"], Edit),
        ("import_audio", "Put an audio file at a bar of an audio track, or of a new one named after the file. The file is copied into the song folder, so the song must be saved first. Returns track, clip and seconds.", json!({"path": {"type": "string", "description": "Absolute path"}, "track": track(), "bar": {"type": "number"}}), vec!["path", "bar"], Command("import_audio")),
        ("set_modulator", "Make, change (index) or remove a modulator of a track that moves parameters: lfo (shape sine, triangle, saw up, saw down, square, random; beats per cycle or hz), envelope (attack, decay, release in s, sustain 0..1; starts with each note) or macro (value 0..1, one knob for several). targets replace the old ones; amount is the share of the knob's way, -1..1; without device the param is volume or pan.", json!({"track": track(), "index": {"type": "integer"}, "remove": {"type": "boolean"}, "kind": {"type": "string", "enum": ["lfo", "envelope", "macro"]}, "shape": {"type": "string"}, "beats": {"type": "number"}, "hz": {"type": "number"}, "attack": {"type": "number"}, "decay": {"type": "number"}, "sustain": {"type": "number"}, "release": {"type": "number"}, "value": {"type": "number"}, "targets": {"type": "array", "items": {"type": "object", "properties": {"device": {"type": "integer"}, "midi": {"type": "boolean"}, "param": {"type": "string"}, "amount": {"type": "number"}}, "required": ["param", "amount"]}}}), vec!["track"], Edit),
        ("add_bus", "Add a bus track at the end (group or effect return, like \"+ Bus\"). Returns the track id.", json!({"name": {"type": "string"}}), vec!["name"], Edit),
        ("set_output", "Route a track's output to a bus track, or back to the master with \"master\".", json!({"track": track(), "output": {"description": "Bus track id or name, or \"master\"", "type": ["integer", "string"]}}), vec!["track", "output"], Edit),
        ("set_sidechain", "Choose the track that the sidechain of an effect (compressor, gate, multiband) listens to (taken before that track's fader), e.g. duck the bass with the kick. null or \"off\" turns it off.", json!({"track": track(), "device": {"type": "integer", "description": "Index of the effect in the chain"}, "source": {"description": "Source track id or name; null or \"off\" = off", "type": ["integer", "string", "null"]}}), vec!["track", "device", "source"], Edit),
        ("add_send", "Send a track to a bus track (or change the level of its existing send there).", json!({"track": track(), "bus": {"description": "Bus track id or name", "type": ["integer", "string"]}, "level_db": {"type": "number", "description": "Send level in dB, −60..6 (default −6)"}, "pre_fader": {"type": "boolean", "description": "Take the send before the fader (default false)"}}), vec!["track", "bus"], Edit),
        ("undo", "Undo the last change (assistant changes are one step each).", json!({}), vec![], Command("undo")),
        ("redo", "Redo the last undone change.", json!({}), vec![], Command("redo")),
        ("play", "Start playback.", json!({}), vec![], Command("play")),
        ("stop", "Stop playback.", json!({}), vec![], Command("stop")),
        ("locate", "Move the playhead to a bar (1 = song start).", json!({"bar": {"type": "number"}}), vec!["bar"], Command("locate")),
        ("save", "Save the song (to a new path, or to its file). A path that already holds another file is refused unless overwrite is true.", json!({"path": {"type": "string"}, "overwrite": {"type": "boolean", "description": "Allow writing over an existing file (default false)"}}), vec![], Command("save")),
        ("open_song", "Open a .musiton file. Refused while the open song has unsaved changes, unless discard_unsaved is true (the changes are lost).", json!({"path": {"type": "string", "description": "Absolute path of the .musiton file"}, "discard_unsaved": {"type": "boolean"}}), vec!["path"], Command("open_song")),
        ("render", "Render the song, a bar range or only some tracks to a WAV file (32-bit float, faster than real time; playback and the open song are not touched). Returns the file, seconds, peak_db (sample peak, dBFS), rms_db, lufs, true_peak_db and clipped (peak above 0 dBFS) with a warning.", json!({"path": {"type": "string", "description": "Absolute path of the .wav file"}, "from_bar": {"type": "number", "description": "First bar (default 1)"}, "to_bar": {"type": "number", "description": "Bar the render ends at, exclusive (default: end of the last clip)"}, "tracks": {"type": "array", "items": track(), "description": "Only these tracks are heard (like solo); default all"}, "tail_secs": {"type": "number", "description": "Seconds of reverb/delay tail after the end (default 2)"}, "overwrite": {"type": "boolean", "description": "Allow writing over an existing file (default false)"}}), vec!["path"], Command("render")),
        ("freeze_track", "Freeze a track: it plays a rendering of its instrument and effects, which saves processor time, and is locked (edits are refused; volume, pan, mute and solo stay free) until mode unfreeze. Mode bounce puts the rendering on a new audio track and mutes the original. The song must have been saved once. Answers when the rendering is finished; get_song shows frozen tracks.", json!({"track": track(), "mode": {"type": "string", "enum": ["freeze", "unfreeze", "bounce"], "description": "Default freeze"}}), vec!["track"], Command("freeze_track")),
        ("warp_clip", "Time-stretch an audio clip (pitch stays) and move its hits. Returns the file tempo (bpm, null = not warped), the markers and the hits of the clip with the place each one plays at; without changes it only reports them. quantize draws all hits to a grid; markers holds moments of the file at places of the song, the audio between them is stretched evenly. The clip's start is always held.", json!({"track": track(), "clip": {"type": "integer", "description": "Clip id"}, "bar": {"type": "number", "description": "Instead of clip: the clip that starts at or covers this bar"}, "on": {"type": "boolean", "description": "Switch warping on or off (off removes the markers)"}, "bpm": {"type": "number", "description": "Tempo of the file; the clip follows the song's tempo from it (default when switched on: the song's tempo, which changes nothing)"}, "quantize": {"type": "string", "description": "Grid: \"Bar\", \"1/4\", \"1/8\", \"1/16\", \"1/8T\" …"}, "strength": {"type": "number", "description": "0 to 1 (default): how far the hits move to the grid"}, "markers": {"type": "array", "description": "Replaces all markers", "items": {"type": "object", "properties": {"secs": {"type": "number", "description": "Seconds of the file after the clip's start, as in hits"}, "bar": {"type": "number"}, "beat": {"type": "number", "description": "Beats after the start of the bar (default 0)"}}, "required": ["secs", "bar"]}}}), vec!["track"], Command("warp_clip")),
        ("export_score", "Write the notes of an instrument track as sheet music: a .pdf (A4 pages) or .musicxml file (for MuseScore and other notation programs), with the key, meter, tempo, chord names and lyrics of the song. Rhythms are rounded to the shortest note value; triplets are found.", json!({"track": track(), "path": {"type": "string", "description": "Absolute path ending in .pdf or .musicxml"}, "staves": {"type": "string", "enum": ["auto", "treble", "bass", "piano", "drums"], "description": "Default auto: what fits the notes; piano = two staves"}, "shortest": {"type": "integer", "enum": [8, 16, 32], "description": "Shortest note value (default 16)"}, "overwrite": {"type": "boolean", "description": "Allow writing over an existing file (default false)"}}), vec!["track", "path"], Command("export_score")),
        ("melody_to_notes", "Write the melody of an audio clip (one voice or one instrument that plays one note at a time) as notes onto a new instrument track (polysynth; change it with set_instrument) under it. Every note gets the slides and vibrato that were sung as its bend, unless plain is true. The audio clip stays as it is. Returns the new track and the number of notes.", json!({"track": track(), "clip": {"type": "integer", "description": "Clip id"}, "bar": {"type": "number", "description": "Instead of clip: the clip that starts at or covers this bar"}, "plain": {"type": "boolean", "description": "Straight notes without bends (default false)"}}), vec!["track"], Command("melody_to_notes")),
        ("slice_clip", "Cut an audio clip (a loop) at its hits. The slices go onto a new instrument track, one per key from first_key (36) up, with a MIDI clip that plays the loop as before; rearrange its notes for a new beat. The original clip is muted. By default a drum rack with a pad per hit (the 16 strongest), with sampler true one sampler (up to 64). The song must have been saved once.", json!({"track": track(), "clip": {"type": "integer", "description": "Clip id"}, "bar": {"type": "number", "description": "Instead of clip: the clip that starts at or covers this bar"}, "sampler": {"type": "boolean", "description": "Default false"}}), vec!["track"], Command("slice_clip")),
        ("analyze_sample", "What an audio file is, heard from its sound or read from its name: is_loop, tempo (BPM), key (loops) or note (one-shots, with cents), and for tempo and key the source (heard / name). A field is missing when it is not clear. Use it before placing a loop (warp it to the song tempo) or to choose a sampler's root key.", json!({"path": {"type": "string", "description": "Absolute path of the audio file"}}), vec!["path"], Command("analyze_sample")),
        ("find_similar_samples", "The audio files that sound most like another one, nearest first, with their distance (0 = the same, below 1 = very alike): loops for a loop, one-shots for a one-shot. Searches Musiton's own sounds, the folders under Places in the browser and the song's folder, or only the given folder. Files heard before answer at once; new ones are listened to for up to a minute, then complete is false and calling again goes on.", json!({"path": {"type": "string", "description": "Absolute path of the audio file to compare with"}, "folder": {"type": "string", "description": "Absolute path of a folder to search instead"}, "limit": {"type": "integer", "description": "Most results (default 10, up to 100)"}}), vec!["path"], Command("find_similar_samples")),
        ("screenshot", "Save a picture of the window to a PNG file.", json!({"path": {"type": "string"}}), vec!["path"], Command("screenshot")),
    ]
}

/// Names of all tools the server offers.
pub fn tool_names() -> Vec<&'static str> {
    tools().into_iter().map(|t| t.0).collect()
}

/// The `tools/list` answer.
fn list() -> Value {
    let tools: Vec<Value> = tools()
        .into_iter()
        .map(|(name, description, properties, required, _)| {
            json!({
                "name": name,
                "description": description,
                "inputSchema": {"type": "object", "properties": properties, "required": required},
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// The control-port command for a tool call, or `None` for an unknown tool.
pub fn command(name: &str, args: &Value) -> Option<Value> {
    let (_, _, _, _, kind) = tools().into_iter().find(|t| t.0 == name)?;
    let mut fields = args.as_object().cloned().unwrap_or_default();
    Some(match kind {
        Kind::Command(cmd) => {
            fields.insert("cmd".into(), json!(cmd));
            Value::Object(fields)
        }
        Kind::Edit => {
            fields.insert("action".into(), json!(name));
            json!({"cmd": "edit", "edit": fields})
        }
    })
}

/// What the assistant reads of Musiton's answer.
fn answer_text(answer: &Value) -> String {
    let Some(song) = answer.get("text").and_then(Value::as_str) else {
        return answer.to_string();
    };
    // The song as text, and after it what else there is to know (ids, chords, markers …).
    let mut rest = answer.as_object().cloned().unwrap_or_default();
    rest.retain(|k, v| !["ok", "text", "tracks"].contains(&k.as_str()) && !v.is_null());
    let ids = answer.get("tracks").cloned().unwrap_or_default();
    format!("{song}\nIds: {ids}\nMore: {}", Value::Object(rest))
}

/// The answer to one JSON-RPC message (`None` for notifications).
fn handle(
    msg: &Value,
    send: &dyn Fn(Value) -> Result<Value, crate::control::ControlError>,
) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "musiton", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Musiton is a DAW. Call get_song first, get_catalog for instruments, effects and their parameters. Positions are bars (1 = start) and beats; every edit is one undo step for the person using Musiton.",
        }),
        "ping" => json!({}),
        "tools/list" => list(),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (text, error) = match command(name, &args) {
                None => (format!("unknown tool {name}"), true),
                Some(cmd) => match send(cmd) {
                    Ok(answer) => {
                        let ok = answer.get("ok").and_then(Value::as_bool) != Some(false);
                        (answer_text(&answer), !ok)
                    }
                    // Musiton itself could not be reached: a protocol error, so the
                    // assistant does not mistake it for a failed edit.
                    Err(e) => {
                        return Some(json!({"jsonrpc": "2.0", "id": id,
                            "error": {"code": UNREACHABLE, "message": e.to_string()}}));
                    }
                },
            };
            json!({"content": [{"type": "text", "text": text}], "isError": error})
        }
        _ => {
            return Some(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": format!("unknown method {method}")}}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// How to use the tools from a command line.
const USAGE: &str = "\
musiton-mcp                        MCP server on stdin/stdout (for AI apps)
musiton-mcp tools                  all tools, one line each
musiton-mcp tools NAME             one tool with its arguments
musiton-mcp NAME [KEY=VALUE ...]   run a tool, e.g.: set_mix track=Bass volume_db=-6
musiton-mcp NAME '{...}'           the same with the arguments as JSON
Musiton must be open with \"Allow an AI assistant to edit the song\" turned on.";

/// The arguments of a tool on the command line: one JSON object, or `key=value` pairs whose
/// values are JSON where they can be and text otherwise.
fn cli_args(name: &str, words: &[String]) -> Result<Value, String> {
    if let [one] = words {
        if one.trim_start().starts_with('{') {
            return serde_json::from_str(one).map_err(|e| format!("not valid JSON: {e}"));
        }
    }
    let all = tools();
    let known = all.iter().find(|t| t.0 == name).map(|t| &t.2);
    let mut args = serde_json::Map::new();
    for word in words {
        let (key, text) = word
            .split_once('=')
            .ok_or_else(|| format!("{word}: write key=value"))?;
        // A track called "808" or a lyric "1" stays text where only text is meant.
        let only_text = known.is_some_and(|k| k[key]["type"] == "string");
        let value = if only_text {
            json!(text)
        } else {
            serde_json::from_str(text).unwrap_or_else(|_| json!(text))
        };
        args.insert(key.into(), value);
    }
    Ok(Value::Object(args))
}

/// One call from the command line: what to print, or what went wrong.
fn cli(
    words: &[String],
    send: &dyn Fn(Value) -> Result<Value, crate::control::ControlError>,
) -> Result<String, String> {
    let (first, rest) = words.split_first().ok_or(USAGE)?;
    let all = tools();
    if first == "tools" {
        let Some(name) = rest.first() else {
            // The first sentence says what it is for.
            let line = |t: &Tool| format!("{}: {}", t.0, t.1.split(". ").next().unwrap_or(t.1));
            return Ok(all.iter().map(line).collect::<Vec<_>>().join("\n"));
        };
        let t = all.iter().find(|t| t.0 == name);
        let (name, about, properties, required, _) = t.ok_or(format!("unknown tool {name}"))?;
        let mut text = format!("{name}: {about}");
        for (key, schema) in properties.as_object().into_iter().flatten() {
            let needed = if required.contains(&key.as_str()) {
                " (needed)"
            } else {
                ""
            };
            text.push_str(&format!("\n  {key}{needed}: {schema}"));
        }
        return Ok(text);
    }
    if ["help", "--help", "-h"].contains(&first.as_str()) {
        return Ok(USAGE.into());
    }
    let args = cli_args(first, rest)?;
    let cmd = command(first, &args).ok_or(format!("unknown tool {first}\n\n{USAGE}"))?;
    let answer = send(cmd).map_err(|e| e.to_string())?;
    let text = answer_text(&answer);
    if answer.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(text);
    }
    Ok(text)
}

/// Sends a command to the running Musiton and waits for its answer.
fn to_musiton(cmd: Value) -> Result<Value, crate::control::ControlError> {
    let timeout = crate::control::timeout_for(&cmd);
    crate::control::send_within(cmd, timeout)
}

/// Runs one tool given as command-line words, then ends the program.
pub fn run_cli(words: &[String]) -> ! {
    match cli(words, &to_musiton) {
        Ok(text) => {
            // A reader that stops early (`| head`) is no error.
            let _ = writeln!(std::io::stdout(), "{text}");
            std::process::exit(0)
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}

/// Longest message read (64 MiB).
const MAX_MESSAGE: usize = 64 << 20;

/// The next line of `input`, whatever its bytes are; `None` at the end. Of a line longer
/// than `most` only the start is kept (which is no valid message, so it gets an error).
fn read_message(input: &mut impl BufRead, most: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let part = input.fill_buf()?;
        if part.is_empty() {
            return Ok((!line.is_empty()).then_some(line));
        }
        let end = part.iter().position(|b| *b == b'\n');
        let piece = part.get(..end.unwrap_or(part.len())).unwrap_or_default();
        let room = most.saturating_sub(line.len()).min(piece.len());
        line.extend_from_slice(piece.get(..room).unwrap_or_default());
        let used = piece.len() + usize::from(end.is_some());
        input.consume(used);
        if end.is_some() {
            // An empty line is one, too.
            return Ok(Some(line));
        }
    }
}

/// Runs the server until stdin closes.
pub fn run() -> ! {
    // Shown in the assistant's server log (e.g. Claude Desktop's mcp-server-musiton.log).
    eprintln!(
        "musiton MCP server {} ready; it talks to the running Musiton ({})",
        env!("CARGO_PKG_VERSION"),
        crate::control::endpoint_file()
            .map_or_else(|| "no data folder".into(), |f| f.display().to_string())
    );
    let mut stdin = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    while let Ok(Some(line)) = read_message(&mut stdin, MAX_MESSAGE) {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let answer = match serde_json::from_slice::<Value>(&line) {
            Ok(msg) => handle(&msg, &to_musiton),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null,
                "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(a) = answer {
            if writeln!(out, "{a}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_and_damaged_lines_do_not_end_the_server() {
        let mut input = std::io::Cursor::new(b"{}\n\n\xff\xfe\n0123456789\nlast".to_vec());
        let mut got = Vec::new();
        while let Some(line) = read_message(&mut input, 5).unwrap() {
            got.push(line);
        }
        let want: [&[u8]; 5] = [b"{}", b"", b"\xff\xfe", b"01234", b"last"];
        assert_eq!(got, want);
    }

    #[test]
    fn tool_calls_become_control_port_commands() {
        let sent = std::cell::RefCell::new(Vec::new());
        let send = |cmd: Value| {
            sent.borrow_mut().push(cmd);
            Ok(json!({"ok": true, "clip": 7}))
        };
        let init = handle(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            &send,
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "musiton");
        assert!(handle(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            &send
        )
        .is_none());
        let tools = handle(&json!({"id": 2, "method": "tools/list"}), &send).unwrap();
        assert!(tools["result"]["tools"].as_array().unwrap().len() > 15);
        let call = handle(
            &json!({"id": 3, "method": "tools/call", "params": {"name": "add_clip",
                "arguments": {"track": "Bass", "bar": 1, "bars": 2, "notes": []}}}),
            &send,
        )
        .unwrap();
        assert_eq!(call["result"]["isError"], false);
        let cmd = sent.borrow()[0].clone();
        assert_eq!(cmd["cmd"], "edit");
        assert_eq!(cmd["edit"]["action"], "add_clip");
        assert_eq!(cmd["edit"]["track"], "Bass");
        handle(
            &json!({"id": 4, "method": "tools/call", "params": {"name": "play"}}),
            &send,
        );
        assert_eq!(sent.borrow()[1]["cmd"], "play");
        for (name, args) in [
            ("add_bus", json!({"name": "Drums"})),
            ("set_output", json!({"track": "Kick", "output": "Drums"})),
            (
                "set_sidechain",
                json!({"track": "Bass", "device": 1, "source": null}),
            ),
            (
                "add_send",
                json!({"track": "Bass", "bus": 5, "level_db": -12}),
            ),
        ] {
            let cmd = command(name, &args).unwrap();
            assert_eq!(cmd["cmd"], "edit");
            assert_eq!(cmd["edit"]["action"], name);
        }
        let unknown = handle(&json!({"id": 5, "method": "nope"}), &send).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        let gone = |_: Value| {
            Err(crate::control::ControlError::Unreachable {
                port: 1,
                why: "refused".into(),
            })
        };
        let err = handle(
            &json!({"id": 6, "method": "tools/call", "params": {"name": "get_state"}}),
            &gone,
        )
        .unwrap();
        assert_eq!(err["id"], 6);
        assert_eq!(err["error"]["code"], UNREACHABLE);
        assert!(err["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Musiton not reachable"));
    }

    #[test]
    fn tools_run_from_the_command_line() {
        let sent = std::cell::RefCell::new(Vec::new());
        let send = |cmd: Value| {
            sent.borrow_mut().push(cmd);
            Ok(json!({"ok": sent.borrow().len() < 4, "error": "no"}))
        };
        let run = |words: &[&str]| {
            let words: Vec<String> = words.iter().map(|w| (*w).into()).collect();
            cli(&words, &send)
        };
        assert_eq!(run(&["tools"]).unwrap().lines().count(), tools().len());
        assert!(run(&["tools", "set_mix"])
            .unwrap()
            .contains("track (needed)"));
        run(&["set_mix", "track=Deep = bass", "volume_db=-6", "mute=true"]).unwrap();
        run(&["rename_track", "track=3", "name=808"]).unwrap();
        run(&[
            "set_markers",
            r#"{"markers": [{"bar": 9, "name": "Drop"}]}"#,
        ])
        .unwrap();
        assert!(run(&["play"]).is_err(), "Musiton said no");
        let sent = sent.borrow();
        let edit =
            json!({"action": "set_mix", "track": "Deep = bass", "volume_db": -6, "mute": true});
        assert_eq!(sent[0]["edit"], edit);
        assert_eq!(sent[1]["edit"]["name"], "808");
        assert_eq!(sent[1]["edit"]["track"], 3);
        assert_eq!(sent[2]["edit"]["markers"][0]["bar"], 9);
        for bad in [&["nope"][..], &["play", "x"], &["play", "{"], &[]] {
            assert!(run(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn add_chain_and_the_preset_argument_are_tools() {
        let cmd = command("add_chain", &json!({"track": "Lead", "chain": "Vocal"})).unwrap();
        assert_eq!(cmd["edit"]["action"], "add_chain");
        let cmd = command(
            "add_effect",
            &json!({"track": 1, "effect": "reverb", "preset": "Plate"}),
        )
        .unwrap();
        assert_eq!(cmd["edit"]["preset"], "Plate");
        let all = tools();
        let add = all.iter().find(|t| t.0 == "add_effect").unwrap();
        assert!(add.2.get("preset").is_some());
    }

    #[test]
    fn generate_notes_lists_every_progression() {
        let all = tools();
        let tool = all.iter().find(|t| t.0 == "generate_notes").unwrap();
        for (name, _) in musiton_project::generate::PROGRESSIONS {
            assert!(tool.1.contains(name), "{name} is missing");
        }
    }

    #[test]
    fn midi_effects_have_tools_and_a_midi_switch() {
        let cmd = command(
            "add_midi_effect",
            &json!({"track": "Keys", "effect": "arp", "preset": "Hat roll 1/32"}),
        )
        .unwrap();
        assert_eq!(cmd["edit"]["action"], "add_midi_effect");
        assert_eq!(cmd["edit"]["effect"], "arp");
        let all = tools();
        for name in ["get_params", "set_param", "remove_device", "set_automation"] {
            let tool = all.iter().find(|t| t.0 == name).unwrap();
            assert_eq!(tool.2["midi"]["type"], "boolean", "{name}");
            assert!(!tool.3.contains(&"midi"), "{name}: midi is optional");
        }
        let cmd = command("set_param", &json!({"track": 1, "device": 0, "midi": true})).unwrap();
        assert_eq!(cmd["edit"]["midi"], true);
    }
}
