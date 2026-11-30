//! General MIDI program names and drum kits, for the "GM sound" menu.

/// The 128 General MIDI programs (program number = index).
pub const PROGRAMS: [&str; 128] = [
    "Acoustic Grand Piano",
    "Bright Acoustic Piano",
    "Electric Grand Piano",
    "Honky-tonk Piano",
    "Electric Piano 1",
    "Electric Piano 2",
    "Harpsichord",
    "Clavinet",
    "Celesta",
    "Glockenspiel",
    "Music Box",
    "Vibraphone",
    "Marimba",
    "Xylophone",
    "Tubular Bells",
    "Dulcimer",
    "Drawbar Organ",
    "Percussive Organ",
    "Rock Organ",
    "Church Organ",
    "Reed Organ",
    "Accordion",
    "Harmonica",
    "Tango Accordion",
    "Nylon Guitar",
    "Steel Guitar",
    "Jazz Guitar",
    "Clean Guitar",
    "Muted Guitar",
    "Overdriven Guitar",
    "Distortion Guitar",
    "Guitar Harmonics",
    "Acoustic Bass",
    "Finger Bass",
    "Pick Bass",
    "Fretless Bass",
    "Slap Bass 1",
    "Slap Bass 2",
    "Synth Bass 1",
    "Synth Bass 2",
    "Violin",
    "Viola",
    "Cello",
    "Contrabass",
    "Tremolo Strings",
    "Pizzicato Strings",
    "Orchestral Harp",
    "Timpani",
    "String Ensemble 1",
    "String Ensemble 2",
    "Synth Strings 1",
    "Synth Strings 2",
    "Choir Aahs",
    "Voice Oohs",
    "Synth Voice",
    "Orchestra Hit",
    "Trumpet",
    "Trombone",
    "Tuba",
    "Muted Trumpet",
    "French Horn",
    "Brass Section",
    "Synth Brass 1",
    "Synth Brass 2",
    "Soprano Sax",
    "Alto Sax",
    "Tenor Sax",
    "Baritone Sax",
    "Oboe",
    "English Horn",
    "Bassoon",
    "Clarinet",
    "Piccolo",
    "Flute",
    "Recorder",
    "Pan Flute",
    "Blown Bottle",
    "Shakuhachi",
    "Whistle",
    "Ocarina",
    "Square Lead",
    "Saw Lead",
    "Calliope Lead",
    "Chiff Lead",
    "Charang Lead",
    "Voice Lead",
    "Fifths Lead",
    "Bass + Lead",
    "New Age Pad",
    "Warm Pad",
    "Polysynth Pad",
    "Choir Pad",
    "Bowed Pad",
    "Metallic Pad",
    "Halo Pad",
    "Sweep Pad",
    "Rain",
    "Soundtrack",
    "Crystal",
    "Atmosphere",
    "Brightness",
    "Goblins",
    "Echoes",
    "Sci-fi",
    "Sitar",
    "Banjo",
    "Shamisen",
    "Koto",
    "Kalimba",
    "Bagpipe",
    "Fiddle",
    "Shanai",
    "Tinkle Bell",
    "Agogo",
    "Steel Drums",
    "Woodblock",
    "Taiko Drum",
    "Melodic Tom",
    "Synth Drum",
    "Reverse Cymbal",
    "Guitar Fret Noise",
    "Breath Noise",
    "Seashore",
    "Bird Tweet",
    "Telephone Ring",
    "Helicopter",
    "Applause",
    "Gunshot",
];

/// The families of eight programs each.
pub const FAMILIES: [&str; 16] = [
    "Piano",
    "Chromatic percussion",
    "Organ",
    "Guitar",
    "Bass",
    "Strings",
    "Ensemble",
    "Brass",
    "Reed",
    "Pipe",
    "Synth lead",
    "Synth pad",
    "Synth effects",
    "Ethnic",
    "Percussive",
    "Sound effects",
];

/// Drum kits of GM / GS banks: (program in bank 128, name).
pub const DRUM_KITS: [(u16, &str); 8] = [
    (0, "Standard kit"),
    (8, "Room kit"),
    (16, "Power kit"),
    (24, "Electronic kit"),
    (25, "TR-808 kit"),
    (32, "Jazz kit"),
    (40, "Brush kit"),
    (48, "Orchestra kit"),
];

/// Bank of the drum kits.
pub const DRUM_BANK: u16 = 128;

/// The name of a SoundFont preset path `…#bank:program` ("Nylon Guitar", "Jazz kit").
pub fn preset_name(path: &str) -> Option<String> {
    let (_, preset) = path.rsplit_once('#')?;
    let (bank, program) = preset.split_once(':')?;
    let (bank, program): (u16, u16) = (bank.parse().ok()?, program.parse().ok()?);
    if bank == DRUM_BANK {
        return Some(
            DRUM_KITS
                .iter()
                .find(|k| k.0 == program)
                .map_or_else(|| format!("Drum kit {program}"), |k| k.1.to_owned()),
        );
    }
    let name = PROGRAMS.get(usize::from(program))?;
    Some(if bank == 0 {
        (*name).to_owned()
    } else {
        format!("{name} (bank {bank})")
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn preset_names() {
        assert_eq!(
            super::preset_name("a/GM.sf2#0:24").as_deref(),
            Some("Nylon Guitar")
        );
        assert_eq!(
            super::preset_name("GM.sf2#128:25").as_deref(),
            Some("TR-808 kit")
        );
        assert_eq!(super::preset_name("x.sfz"), None);
    }
}
