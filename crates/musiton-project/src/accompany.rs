//! Accompaniment: MIDI clips whose notes are played from the chord lane (a bass, chords or
//! an arpeggio in a style) or, for drums, from the bars of the song. Such a clip carries its settings in [`MidiClip::accompany`]; its
//! notes are ordinary notes that [`follow`] writes anew whenever the chords, the key, the
//! meter, the clip's place or its settings change. Once the user changes the notes
//! themselves, the clip loses its settings and is theirs.
//!
//! Everything here is deterministic, so undo brings back the notes as they were.

use std::collections::{HashMap, HashSet};

use musiton_core::ids::ClipId;
use musiton_core::scale::SongKeys;
use musiton_core::time::{MeterChange, Tick, TimeSig, PPQ};
use serde::{Deserialize, Serialize};

use crate::chords::{chord_at, ChordMark};
use crate::generate::{chord_tones, voiced, Rng};
use crate::model::{Clip, MidiClip, Note, Project};
use crate::note_edit::MIN_NOTE;

/// What an accompaniment plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    /// One low note at a time.
    Bass,
    /// The whole chord.
    Chords,
    /// The tones of the chord one after another.
    Arpeggio,
    /// A beat with fills, on the keys of General MIDI. It needs no chords.
    Drums,
}

impl Part {
    /// All parts with their names (used by name over MCP).
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Bass, "Bass"),
        (Self::Chords, "Chords"),
        (Self::Arpeggio, "Arpeggio"),
        (Self::Drums, "Drums"),
    ];

    /// Its name.
    pub fn name(self) -> &'static str {
        let found = Self::ALL.iter().find(|p| p.0 == self);
        found.map_or("", |p| p.1)
    }
}

/// How much an accompaniment plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Energy {
    /// Only the most important hits.
    Calm,
    /// The style as it is.
    #[default]
    Normal,
    /// With extra hits.
    Lively,
}

impl Energy {
    /// All levels with their names (used by name over MCP).
    pub const ALL: [(Self, &'static str); 3] = [
        (Self::Calm, "Calm"),
        (Self::Normal, "Normal"),
        (Self::Lively, "Lively"),
    ];

    fn next(self) -> Self {
        match self {
            Self::Calm => Self::Calm,
            Self::Normal | Self::Lively => Self::Lively,
        }
    }
}

/// Settings of a clip that follows the chord lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accompany {
    /// What it plays.
    pub part: Part,
    /// Name of its style in [`STYLES`] (an unknown one plays the first).
    pub style: String,
    /// How much it plays.
    #[serde(default)]
    pub energy: Energy,
    /// Octaves up or down.
    #[serde(default)]
    pub octave: i8,
}

impl Accompany {
    /// `part` in the style that fits the song's genre.
    pub fn new(part: Part, genre: Option<&str>) -> Self {
        let fits = |s: &&Style| genre.is_some_and(|g| s.genres.contains(&g));
        Self {
            part,
            style: STYLES
                .iter()
                .find(fits)
                .unwrap_or(&STYLES[0])
                .name
                .to_owned(),
            energy: Energy::Normal,
            octave: 0,
        }
    }

    fn style(&self) -> &'static Style {
        let found = STYLES.iter().find(|s| s.name == self.style);
        found.unwrap_or(&STYLES[0])
    }
}

/// Most octaves an accompaniment is moved.
pub const MAX_OCTAVE: i8 = 2;

/// Which tone a bass hit plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Root,
    Third,
    Fifth,
    Octave,
    /// A step below or above the root of a chord that starts right after it, else the
    /// fifth.
    Lead,
}

/// A hit of a pattern: (sixteenth in the bar, length in sixteenths or 0 = until the next
/// hit, what it plays, velocity, from which energy on: 0 to 2).
type Hit<T> = (i64, i64, T, u8, u8);

/// A style: what each part plays in a bar of 4/4. Shorter bars end early, longer ones
/// start again.
pub struct Style {
    /// Name (stored in songs and used over MCP: never renamed).
    pub name: &'static str,
    /// Genre ids it is chosen for.
    genres: &'static [&'static str],
    bass: &'static [Hit<Tone>],
    chords: &'static [Hit<()>],
    /// Sixteenths per note of the arpeggio.
    arp_step: i64,
    /// Its tones, counted from the lowest one up.
    arp: &'static [u8],
    /// Key of each hit of the drums.
    drums: &'static [Hit<u8>],
    /// What the drums play at the end of every fourth bar, in place of their pattern from
    /// its first hit on.
    fill: &'static [Hit<u8>],
    /// A crash cymbal opens a new part.
    crash: bool,
    /// Eighths swing: the second one of a beat comes a triplet late.
    swing: bool,
}

/// Keys of the drums (General MIDI; all of the drum synth and the drum rack).
const KICK: u8 = 36;
const RIM: u8 = 37;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const CLOSED: u8 = 42;
const LOW_TOM: u8 = 43;
const MID_TOM: u8 = 45;
const OPEN: u8 = 46;
const HIGH_TOM: u8 = 48;
const CRASH: u8 = 49;

use Tone::{Fifth, Lead, Octave, Root, Third};

/// All styles.
pub const STYLES: &[Style] = &[
    Style {
        name: "Pop",
        genres: &[],
        bass: &[
            (0, 0, Root, 100, 0),
            (6, 0, Root, 84, 1),
            (8, 0, Root, 94, 0),
            (11, 0, Octave, 74, 2),
            (14, 0, Lead, 82, 1),
        ],
        chords: &[
            (0, 0, (), 92, 0),
            (6, 0, (), 78, 1),
            (10, 0, (), 80, 1),
            (14, 0, (), 72, 2),
        ],
        arp_step: 2,
        arp: &[0, 2, 3, 4, 3, 2, 3, 2],
        drums: &[
            (0, 1, KICK, 110, 0),
            (2, 1, KICK, 78, 2),
            (8, 1, KICK, 104, 0),
            (10, 1, KICK, 92, 1),
            (4, 1, SNARE, 108, 0),
            (12, 1, SNARE, 108, 0),
            (15, 1, SNARE, 54, 2),
            (0, 1, CLOSED, 86, 0),
            (2, 1, CLOSED, 64, 1),
            (4, 1, CLOSED, 82, 0),
            (6, 1, CLOSED, 64, 1),
            (8, 1, CLOSED, 86, 0),
            (10, 1, CLOSED, 64, 1),
            (12, 1, CLOSED, 82, 0),
            (14, 1, CLOSED, 66, 1),
            (14, 2, OPEN, 70, 2),
        ],
        fill: &[
            (12, 1, SNARE, 104, 1),
            (12, 1, KICK, 96, 1),
            (13, 1, SNARE, 76, 2),
            (14, 1, HIGH_TOM, 96, 1),
            (15, 1, LOW_TOM, 100, 1),
        ],
        crash: true,
        swing: false,
    },
    Style {
        name: "Ballad",
        genres: &[],
        bass: &[
            (0, 0, Root, 86, 0),
            (8, 0, Fifth, 74, 1),
            (12, 0, Lead, 70, 2),
        ],
        chords: &[(0, 0, (), 76, 0), (8, 0, (), 66, 2)],
        arp_step: 2,
        arp: &[0, 2, 3, 4, 5, 4, 3, 2],
        drums: &[
            (0, 1, KICK, 96, 0),
            (8, 1, SNARE, 88, 0),
            (10, 1, KICK, 80, 1),
            (0, 1, CLOSED, 66, 0),
            (4, 1, CLOSED, 60, 0),
            (8, 1, CLOSED, 66, 0),
            (12, 1, CLOSED, 60, 0),
            (2, 1, CLOSED, 46, 1),
            (6, 1, CLOSED, 46, 1),
            (10, 1, CLOSED, 46, 1),
            (14, 1, CLOSED, 48, 1),
            (7, 1, KICK, 66, 2),
            (15, 1, RIM, 56, 2),
        ],
        fill: &[
            (12, 1, HIGH_TOM, 74, 1),
            (13, 1, HIGH_TOM, 58, 2),
            (14, 1, LOW_TOM, 82, 1),
        ],
        crash: true,
        swing: false,
    },
    Style {
        name: "Rock",
        genres: &[],
        bass: &[
            (0, 0, Root, 108, 0),
            (2, 0, Root, 92, 1),
            (4, 0, Root, 102, 0),
            (6, 0, Root, 92, 1),
            (8, 0, Root, 106, 0),
            (10, 0, Root, 92, 1),
            (12, 0, Root, 102, 0),
            (14, 0, Lead, 96, 1),
        ],
        chords: &[
            (0, 4, (), 106, 0),
            (4, 2, (), 90, 2),
            (6, 2, (), 94, 1),
            (8, 4, (), 102, 0),
            (12, 2, (), 92, 1),
            (14, 2, (), 96, 2),
        ],
        arp_step: 2,
        arp: &[0, 1, 2, 3, 2, 1, 2, 1],
        drums: &[
            (0, 1, KICK, 116, 0),
            (8, 1, KICK, 112, 0),
            (10, 1, KICK, 102, 1),
            (6, 1, KICK, 92, 2),
            (4, 1, SNARE, 116, 0),
            (12, 1, SNARE, 116, 0),
            (0, 1, CLOSED, 100, 0),
            (4, 1, CLOSED, 96, 0),
            (8, 1, CLOSED, 100, 0),
            (12, 1, CLOSED, 96, 0),
            (2, 1, CLOSED, 82, 1),
            (6, 1, CLOSED, 82, 1),
            (10, 1, CLOSED, 82, 1),
            (14, 1, CLOSED, 84, 1),
            (14, 2, OPEN, 92, 2),
        ],
        fill: &[
            (8, 1, SNARE, 108, 1),
            (8, 1, KICK, 104, 1),
            (9, 1, SNARE, 86, 2),
            (10, 1, SNARE, 100, 1),
            (11, 1, HIGH_TOM, 96, 2),
            (12, 1, HIGH_TOM, 108, 1),
            (13, 1, HIGH_TOM, 98, 2),
            (14, 1, LOW_TOM, 112, 1),
            (15, 1, LOW_TOM, 106, 1),
        ],
        crash: true,
        swing: false,
    },
    Style {
        name: "Funk",
        genres: &[],
        bass: &[
            (0, 2, Root, 110, 0),
            (3, 1, Root, 78, 1),
            (4, 1, Octave, 94, 2),
            (6, 2, Fifth, 90, 0),
            (10, 1, Root, 98, 0),
            (11, 1, Octave, 84, 1),
            (13, 1, Root, 76, 2),
            (14, 2, Lead, 94, 1),
        ],
        chords: &[
            (2, 1, (), 84, 1),
            (4, 2, (), 104, 0),
            (7, 1, (), 80, 1),
            (9, 1, (), 74, 2),
            (12, 2, (), 102, 0),
            (15, 1, (), 78, 2),
        ],
        arp_step: 1,
        arp: &[0, 3, 2, 3, 1, 3, 2, 4],
        drums: &[
            (0, 1, KICK, 114, 0),
            (3, 1, KICK, 88, 1),
            (10, 1, KICK, 104, 0),
            (13, 1, KICK, 84, 2),
            (4, 1, SNARE, 112, 0),
            (12, 1, SNARE, 112, 0),
            (7, 1, SNARE, 42, 1),
            (9, 1, SNARE, 46, 1),
            (15, 1, SNARE, 40, 2),
            (0, 1, CLOSED, 92, 0),
            (2, 1, CLOSED, 76, 0),
            (4, 1, CLOSED, 88, 0),
            (6, 1, CLOSED, 76, 0),
            (8, 1, CLOSED, 92, 0),
            (10, 1, CLOSED, 76, 0),
            (12, 1, CLOSED, 88, 0),
            (14, 1, CLOSED, 76, 0),
            (1, 1, CLOSED, 48, 2),
            (3, 1, CLOSED, 50, 1),
            (5, 1, CLOSED, 48, 2),
            (7, 1, CLOSED, 50, 1),
            (9, 1, CLOSED, 48, 2),
            (11, 1, CLOSED, 50, 1),
            (13, 1, CLOSED, 48, 2),
            (6, 2, OPEN, 84, 2),
        ],
        fill: &[
            (12, 1, SNARE, 110, 1),
            (13, 1, SNARE, 62, 1),
            (14, 1, KICK, 100, 1),
            (14, 2, OPEN, 90, 1),
            (15, 1, SNARE, 92, 2),
        ],
        crash: false,
        swing: false,
    },
    Style {
        name: "House",
        genres: &["house"],
        bass: &[
            (2, 2, Root, 104, 0),
            (6, 2, Root, 100, 0),
            (9, 1, Octave, 78, 2),
            (10, 2, Root, 104, 0),
            (13, 1, Fifth, 80, 1),
            (14, 2, Root, 98, 0),
        ],
        chords: &[
            (0, 2, (), 98, 0),
            (3, 2, (), 90, 0),
            (6, 2, (), 94, 1),
            (10, 2, (), 92, 0),
            (13, 2, (), 84, 1),
            (15, 1, (), 74, 2),
        ],
        arp_step: 1,
        arp: &[0, 2, 1, 3, 2, 4, 3, 1],
        drums: &[
            (0, 1, KICK, 116, 0),
            (4, 1, KICK, 114, 0),
            (8, 1, KICK, 116, 0),
            (12, 1, KICK, 114, 0),
            (4, 1, CLAP, 102, 0),
            (12, 1, CLAP, 102, 0),
            (2, 2, OPEN, 88, 0),
            (6, 2, OPEN, 86, 0),
            (10, 2, OPEN, 88, 0),
            (14, 2, OPEN, 86, 0),
            (0, 1, CLOSED, 62, 1),
            (1, 1, CLOSED, 54, 2),
            (4, 1, CLOSED, 62, 1),
            (5, 1, CLOSED, 54, 2),
            (8, 1, CLOSED, 62, 1),
            (9, 1, CLOSED, 54, 2),
            (12, 1, CLOSED, 62, 1),
            (13, 1, CLOSED, 54, 2),
            (7, 1, RIM, 70, 1),
            (11, 1, RIM, 64, 2),
        ],
        fill: &[
            (12, 1, KICK, 114, 1),
            (12, 1, CLAP, 102, 1),
            (13, 1, CLAP, 64, 2),
            (14, 1, CLAP, 80, 1),
            (14, 2, OPEN, 88, 1),
            (15, 1, CLAP, 92, 1),
        ],
        crash: true,
        swing: false,
    },
    Style {
        name: "Techno",
        genres: &["techno"],
        bass: &[
            (1, 1, Root, 80, 1),
            (2, 1, Root, 104, 0),
            (3, 1, Root, 86, 1),
            (5, 1, Root, 80, 1),
            (6, 1, Root, 104, 0),
            (7, 1, Octave, 82, 2),
            (9, 1, Root, 80, 1),
            (10, 1, Root, 104, 0),
            (11, 1, Root, 86, 1),
            (13, 1, Root, 80, 1),
            (14, 1, Root, 104, 0),
            (15, 1, Octave, 88, 2),
        ],
        chords: &[
            (3, 2, (), 96, 0),
            (6, 1, (), 78, 1),
            (11, 2, (), 88, 0),
            (14, 1, (), 80, 2),
        ],
        arp_step: 1,
        arp: &[0, 0, 3, 0, 2, 0, 4, 2],
        drums: &[
            (0, 1, KICK, 120, 0),
            (4, 1, KICK, 118, 0),
            (8, 1, KICK, 120, 0),
            (12, 1, KICK, 118, 0),
            (2, 1, OPEN, 84, 0),
            (6, 1, OPEN, 84, 0),
            (10, 1, OPEN, 84, 0),
            (14, 1, OPEN, 84, 0),
            (4, 1, CLAP, 84, 1),
            (12, 1, CLAP, 84, 1),
            (0, 1, CLOSED, 60, 1),
            (1, 1, CLOSED, 48, 2),
            (3, 1, CLOSED, 54, 1),
            (4, 1, CLOSED, 60, 1),
            (5, 1, CLOSED, 48, 2),
            (7, 1, CLOSED, 54, 1),
            (8, 1, CLOSED, 60, 1),
            (9, 1, CLOSED, 48, 2),
            (11, 1, CLOSED, 54, 1),
            (12, 1, CLOSED, 60, 1),
            (13, 1, CLOSED, 48, 2),
            (15, 1, CLOSED, 54, 1),
            (3, 1, RIM, 66, 2),
            (11, 1, RIM, 72, 2),
        ],
        fill: &[
            (12, 1, CLOSED, 70, 1),
            (13, 1, CLOSED, 60, 1),
            (14, 2, OPEN, 96, 1),
            (14, 1, RIM, 70, 2),
            (15, 1, RIM, 84, 1),
        ],
        crash: false,
        swing: false,
    },
    Style {
        name: "Hip-hop",
        genres: &["trap", "phonk"],
        bass: &[
            (0, 0, Root, 110, 0),
            (7, 0, Root, 96, 1),
            (10, 0, Root, 102, 0),
            (14, 0, Octave, 88, 2),
        ],
        chords: &[(0, 0, (), 84, 0), (7, 0, (), 70, 2), (10, 0, (), 74, 1)],
        arp_step: 2,
        arp: &[3, 2, 1, 2, 0, 2, 1, 2],
        drums: &[
            (0, 1, KICK, 116, 0),
            (7, 1, KICK, 92, 1),
            (10, 1, KICK, 108, 0),
            (8, 1, SNARE, 112, 0),
            (8, 1, CLAP, 86, 1),
            (0, 1, CLOSED, 84, 0),
            (2, 1, CLOSED, 64, 1),
            (4, 1, CLOSED, 78, 0),
            (6, 1, CLOSED, 64, 1),
            (8, 1, CLOSED, 84, 0),
            (10, 1, CLOSED, 64, 1),
            (12, 1, CLOSED, 78, 0),
            (14, 1, CLOSED, 66, 1),
            (5, 1, CLOSED, 52, 2),
            (7, 1, CLOSED, 54, 2),
            (13, 1, CLOSED, 56, 2),
            (15, 1, CLOSED, 60, 2),
            (14, 1, SNARE, 58, 2),
        ],
        fill: &[
            (12, 1, CLOSED, 72, 1),
            (13, 1, CLOSED, 80, 1),
            (14, 1, CLOSED, 88, 1),
            (14, 1, KICK, 92, 2),
            (15, 1, CLOSED, 96, 1),
            (15, 1, SNARE, 84, 1),
        ],
        crash: false,
        swing: false,
    },
    Style {
        name: "EDM",
        genres: &["edm", "hardstyle", "hyperpop", "tekk", "raw"],
        bass: &[
            (2, 2, Root, 108, 0),
            (3, 1, Root, 90, 2),
            (6, 2, Root, 106, 0),
            (7, 1, Root, 90, 2),
            (10, 2, Root, 108, 0),
            (11, 1, Root, 90, 2),
            (14, 2, Octave, 104, 1),
            (15, 1, Root, 90, 2),
        ],
        chords: &[
            (0, 3, (), 108, 0),
            (3, 3, (), 100, 0),
            (6, 2, (), 102, 1),
            (8, 3, (), 104, 0),
            (11, 3, (), 98, 1),
            (14, 2, (), 100, 1),
        ],
        arp_step: 1,
        arp: &[0, 1, 2, 3, 4, 3, 2, 1],
        drums: &[
            (0, 1, KICK, 122, 0),
            (4, 1, KICK, 120, 0),
            (8, 1, KICK, 122, 0),
            (12, 1, KICK, 120, 0),
            (4, 1, CLAP, 110, 0),
            (12, 1, CLAP, 110, 0),
            (2, 2, OPEN, 94, 1),
            (6, 2, OPEN, 94, 1),
            (10, 2, OPEN, 94, 1),
            (14, 2, OPEN, 94, 1),
            (0, 1, CLOSED, 66, 2),
            (1, 1, CLOSED, 58, 2),
            (4, 1, CLOSED, 66, 2),
            (5, 1, CLOSED, 58, 2),
            (8, 1, CLOSED, 66, 2),
            (9, 1, CLOSED, 58, 2),
            (12, 1, CLOSED, 66, 2),
            (13, 1, CLOSED, 58, 2),
        ],
        fill: &[
            (8, 1, KICK, 118, 1),
            (8, 1, SNARE, 84, 1),
            (10, 1, SNARE, 92, 1),
            (12, 1, SNARE, 100, 1),
            (13, 1, SNARE, 104, 1),
            (14, 1, SNARE, 110, 1),
            (15, 1, SNARE, 116, 1),
        ],
        crash: true,
        swing: false,
    },
    Style {
        name: "Film",
        genres: &["orchestral"],
        bass: &[
            (0, 0, Root, 92, 0),
            (8, 0, Octave, 78, 1),
            (12, 0, Fifth, 74, 2),
        ],
        chords: &[(0, 0, (), 80, 0), (12, 0, (), 72, 2)],
        arp_step: 1,
        arp: &[0, 2, 3, 2, 4, 2, 3, 2],
        drums: &[
            (0, 2, KICK, 110, 0),
            (0, 2, LOW_TOM, 100, 0),
            (6, 1, LOW_TOM, 76, 1),
            (8, 2, LOW_TOM, 92, 0),
            (10, 1, MID_TOM, 72, 2),
            (11, 1, MID_TOM, 78, 2),
            (12, 1, LOW_TOM, 86, 1),
            (14, 1, MID_TOM, 80, 1),
            (3, 1, MID_TOM, 64, 2),
        ],
        fill: &[
            (8, 1, KICK, 104, 1),
            (8, 1, LOW_TOM, 96, 1),
            (10, 1, MID_TOM, 88, 1),
            (12, 1, LOW_TOM, 100, 1),
            (13, 1, LOW_TOM, 92, 2),
            (14, 1, MID_TOM, 106, 1),
            (15, 1, HIGH_TOM, 110, 1),
        ],
        crash: true,
        swing: false,
    },
    Style {
        name: "Jazz",
        genres: &[],
        bass: &[
            (0, 4, Root, 96, 0),
            (4, 4, Third, 86, 1),
            (8, 4, Fifth, 92, 0),
            (11, 1, Octave, 70, 2),
            (12, 4, Lead, 88, 1),
        ],
        chords: &[
            (0, 4, (), 82, 0),
            (6, 2, (), 88, 0),
            (11, 2, (), 74, 2),
            (14, 2, (), 78, 1),
        ],
        arp_step: 2,
        arp: &[0, 1, 2, 3, 4, 3, 2, 1],
        drums: &[
            (0, 1, CLOSED, 84, 0),
            (4, 1, CLOSED, 92, 0),
            (6, 1, CLOSED, 68, 0),
            (8, 1, CLOSED, 84, 0),
            (12, 1, CLOSED, 92, 0),
            (14, 1, CLOSED, 68, 0),
            (0, 1, KICK, 58, 0),
            (8, 1, KICK, 52, 1),
            (6, 1, SNARE, 44, 1),
            (14, 1, KICK, 62, 2),
            (10, 1, SNARE, 50, 2),
            (12, 1, RIM, 58, 1),
        ],
        fill: &[
            (8, 1, SNARE, 72, 1),
            (10, 1, SNARE, 60, 1),
            (12, 1, HIGH_TOM, 78, 1),
            (14, 1, LOW_TOM, 84, 1),
            (14, 1, KICK, 70, 2),
        ],
        crash: false,
        swing: true,
    },
];

/// What an accompaniment depends on besides its clip.
#[derive(Clone, PartialEq)]
struct Song {
    chords: Vec<ChordMark>,
    keys: SongKeys,
    sig: TimeSig,
    changes: Vec<MeterChange>,
}

/// The accompaniments of a song before an edit (see [`follow`]).
pub(crate) struct Before {
    /// `None` when there was none.
    song: Option<Song>,
    clips: HashMap<ClipId, MidiClip>,
}

impl Before {
    /// Notes how `p` is now.
    pub(crate) fn of(p: &Project) -> Self {
        let clips: HashMap<_, _> = p
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| match c {
                Clip::Midi(m) if m.accompany.is_some() => Some((m.id, m.clone())),
                _ => None,
            })
            .collect();
        let song = (!clips.is_empty()).then(|| Song {
            chords: p.chords.clone(),
            keys: p.keys.clone(),
            sig: p.time_sig,
            changes: p.meter_changes.clone(),
        });
        Self { song, clips }
    }
}

/// After a change of `p`, writes the notes of the accompaniments it concerns. A clip whose
/// notes were changed while everything they come from stayed the same is the user's from now
/// on. An accompaniment is never linked: each plays the chords where it lies.
pub(crate) fn follow(p: &mut Project, before: &Before) {
    let any = |c: &Clip| matches!(c, Clip::Midi(m) if m.accompany.is_some());
    if !p.tracks.iter().flat_map(|t| &t.clips).any(any) {
        return;
    }
    let same_song = before.song.as_ref().is_some_and(|s| {
        s.chords == p.chords
            && s.keys == p.keys
            && s.sig == p.time_sig
            && s.changes == p.meter_changes
    });
    let mut tracks = std::mem::take(&mut p.tracks);
    for c in tracks.iter_mut().flat_map(|t| &mut t.clips) {
        let Clip::Midi(m) = c else { continue };
        if m.accompany.is_none() {
            continue;
        }
        m.link = None;
        match before.clips.get(&m.id) {
            Some(old)
                if same_song
                    && old.accompany == m.accompany
                    && (old.start, old.length) == (m.start, m.length) =>
            {
                if old.notes != m.notes {
                    m.accompany = None;
                }
            }
            _ => m.notes = notes(p, m),
        }
    }
    p.tracks = tracks;
}

/// The notes clip `m` plays by its settings (none where the lane has no chord yet; drums
/// need none).
pub fn notes(p: &Project, m: &MidiClip) -> Vec<Note> {
    let Some(a) = &m.accompany else {
        return m.notes.clone();
    };
    let chords = segments(&p.chords, m);
    let meter = p.meter();
    let bars = Bars {
        list: meter
            .bars(m.start, Tick(m.start.0.saturating_add(m.length.0)))
            .take(MAX_BARS)
            .map(|(bar, tick, sig)| (bar, tick.0 - m.start.0, sig.ticks_per_bar()))
            .collect(),
        end: m.length.0,
    };
    let style = a.style();
    let mut out = match a.part {
        Part::Bass => bass(style, a, &chords, &bars, p, m.start.0),
        Part::Chords => chord_part(style, a, &chords, &bars),
        Part::Arpeggio => arpeggio(style, a, &chords, &bars),
        Part::Drums => drums(style, a.energy, &bars),
    };
    out.retain(|n| n.length.0 >= MIN_NOTE);
    out.sort_by_key(|n| (n.start, n.pitch));
    out
}

/// A chord of the lane in a clip: from, to (relative to the clip).
struct Segment<'a> {
    from: i64,
    to: i64,
    chord: &'a ChordMark,
}

fn segments<'a>(lane: &'a [ChordMark], m: &MidiClip) -> Vec<Segment<'a>> {
    let mut out: Vec<Segment> = Vec::new();
    let first = chord_at(lane, m.start).into_iter();
    let later = lane.iter().filter(|c| c.tick > m.start);
    for chord in first.chain(later) {
        let from = (chord.tick.0 - m.start.0).max(0);
        if from >= m.length.0 {
            break;
        }
        if let Some(last) = out.last_mut() {
            last.to = from;
        }
        out.push(Segment {
            from,
            to: m.length.0,
            chord,
        });
    }
    out
}

/// The bars a clip lies in.
struct Bars {
    /// Number in the song (so clips beside each other have their fills together), start
    /// relative to the clip and length of each.
    list: Vec<(i64, i64, i64)>,
    /// End of the clip.
    end: i64,
}

/// More bars than any song has; a clip of a broken file could be endless.
const MAX_BARS: usize = 4096;

const SIXTEENTH: i64 = PPQ / 4;

/// Where a sixteenth of a bar lies (ticks from its start).
fn place(step: i64, swing: bool) -> i64 {
    let straight = step * SIXTEENTH;
    // The first half of a beat takes two thirds of it.
    match step % 4 {
        1 if swing => straight + PPQ / 12,
        2 if swing => straight + PPQ / 6,
        3 if swing => straight + PPQ / 12,
        _ => straight,
    }
}

/// A hit in the clip.
struct Played<T> {
    from: i64,
    to: i64,
    what: T,
    vel: u8,
    /// It sounds until the next one, also over a change of the chord.
    held: bool,
}

impl Bars {
    /// The hits of `pattern` played with `energy`. One that began before the clip sounds on
    /// in it.
    fn hits<T: Copy>(&self, pattern: &[Hit<T>], energy: Energy, swing: bool) -> Vec<Played<T>> {
        let mut hits: Vec<Played<T>> = Vec::new();
        for &(bar, start, bar_len) in &self.list {
            // Every fourth bar ends with a little more.
            let fourth = bar.rem_euclid(4) == 3;
            for repeat in 0..=(bar_len - 1) / (16 * SIXTEENTH) {
                for &(step, len, what, vel, level) in pattern {
                    let at = place(repeat * 16 + step, swing);
                    let fill = fourth && at * 2 >= bar_len;
                    let energy = if fill { energy.next() } else { energy };
                    if at >= bar_len || level > energy as u8 {
                        continue;
                    }
                    let mut rng = Rng::new(bar as u64, at as u64);
                    let vel = f32::from(vel) + (rng.unit() - 0.5) * 8.0;
                    let from = start + at;
                    // The hit before ends here at the latest.
                    if let Some(last) = hits.last_mut() {
                        last.to = last.to.min(from);
                    }
                    let held = len == 0;
                    hits.push(Played {
                        from,
                        to: if held {
                            i64::MAX
                        } else {
                            start + place(repeat * 16 + step + len, swing)
                        },
                        what,
                        vel: vel.round().clamp(1.0, 127.0) as u8,
                        held,
                    });
                }
            }
        }
        for h in &mut hits {
            h.from = h.from.max(0);
            h.to = h.to.min(self.end);
        }
        hits.retain(|h| h.to > h.from);
        hits
    }
}

/// The parts of a hit in the chords it sounds over: (from, to, index of the chord). A held
/// one goes on with the next chord, others end with theirs.
fn over<T>(chords: &[Segment], hit: &Played<T>) -> Vec<(i64, i64, usize)> {
    let first = chords.partition_point(|s| s.to <= hit.from);
    let sounding = chords.iter().enumerate().skip(first);
    let parts = sounding
        .take_while(|(_, s)| s.from < hit.to)
        .map(|(i, s)| (hit.from.max(s.from), hit.to.min(s.to), i));
    parts.take(if hit.held { usize::MAX } else { 1 }).collect()
}

/// The hits of a pattern, and one for every chord too short or late to get one.
fn all_chords<T: Copy>(mut hits: Vec<Played<T>>, chords: &[Segment], what: T) -> Vec<Played<T>> {
    let mut played = vec![false; chords.len()];
    for (_, _, i) in hits.iter().flat_map(|h| over(chords, h)) {
        if let Some(p) = played.get_mut(i) {
            *p = true;
        }
    }
    for (s, _) in chords.iter().zip(played).filter(|(_, played)| !played) {
        hits.push(Played {
            from: s.from,
            to: s.to.min(s.from + PPQ),
            what,
            vel: 84,
            held: false,
        });
    }
    hits
}

fn note(pitch: i32, velocity: u8, from: i64, to: i64) -> Note {
    Note {
        pitch: pitch.clamp(0, 127) as u8,
        velocity,
        start: Tick(from),
        length: Tick(to - from),
        channel: 0,
        lyric: Default::default(),
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    }
}

/// Lowest root of the bass: E1, the lowest string of a bass guitar.
const LOWEST: i32 = 28;

fn bass(
    style: &Style,
    a: &Accompany,
    chords: &[Segment],
    bars: &Bars,
    p: &Project,
    clip_start: i64,
) -> Vec<Note> {
    let base = LOWEST + 12 * i32::from(a.octave);
    let class = |i: usize| {
        let chord = chords.get(i).map(|s| s.chord);
        chord.map(|c| i32::from(c.bass.unwrap_or(c.root) % 12))
    };
    let root = |class: i32| base + (class - base).rem_euclid(12);
    let mut out = Vec::new();
    for hit in all_chords(
        bars.hits(style.bass, a.energy, style.swing),
        chords,
        Tone::Root,
    ) {
        for (k, (from, to, i)) in over(chords, &hit).into_iter().enumerate() {
            let (Some(chord), Some(low)) = (chords.get(i).map(|s| s.chord), class(i)) else {
                continue;
            };
            let low = root(low);
            // Distance of a tone of the chord from its bass note, if it has it.
            let tones = chord.pitch_classes();
            let has = |steps: &[i32]| {
                let found = steps.iter().find(|s| {
                    let class = (low + **s).rem_euclid(12);
                    tones.iter().any(|t| i32::from(*t) == class)
                });
                found.copied()
            };
            let fifth = low + has(&[7, 6, 8]).unwrap_or(12);
            let next = class(i + 1).filter(|_| chords.get(i).is_some_and(|s| s.to == to));
            let pitch = match (hit.what, next) {
                // A new chord under a held hit starts on its root.
                _ if k > 0 => low,
                (Tone::Root, _) => low,
                (Tone::Third, _) => has(&[4, 3]).map_or(fifth, |t| low + t),
                (Tone::Octave, _) => low + 12,
                (Tone::Lead, Some(next)) if root(next) != low => {
                    let next = root(next);
                    let scale = p.keys.at(Tick(clip_start + from));
                    let whole = scale.is_some_and(|s| {
                        !s.contains((next - 1).clamp(0, 127) as u8)
                            && s.contains((next - 2).clamp(0, 127) as u8)
                    });
                    next - if whole { 2 } else { 1 }
                }
                (Tone::Fifth | Tone::Lead, _) => fifth,
            };
            out.push(note(pitch, hit.vel, from, to));
        }
    }
    out
}

/// The key chords and arpeggios stay around: middle C.
const MIDDLE: i32 = 60;

fn center(a: &Accompany) -> u8 {
    (MIDDLE + 12 * i32::from(a.octave)).clamp(0, 127) as u8
}

fn chord_part(style: &Style, a: &Accompany, chords: &[Segment], bars: &Bars) -> Vec<Note> {
    let mut voices: Vec<Vec<u8>> = Vec::new();
    for s in chords {
        let tones = chord_tones(&s.chord.above_bass(), 4);
        let before = voices.last().map(Vec::as_slice).filter(|v| !v.is_empty());
        voices.push(voiced(&tones, center(a), before).unwrap_or_default());
    }
    let mut out = Vec::new();
    for hit in all_chords(bars.hits(style.chords, a.energy, style.swing), chords, ()) {
        for (from, to, i) in over(chords, &hit) {
            let keys = voices.get(i).into_iter().flatten();
            out.extend(keys.map(|k| note(i32::from(*k), hit.vel, from, to)));
        }
    }
    out
}

fn arpeggio(style: &Style, a: &Accompany, chords: &[Segment], bars: &Bars) -> Vec<Note> {
    let step = match a.energy {
        Energy::Calm => style.arp_step * 2,
        // Sixteenths do not swing.
        Energy::Lively if !style.swing => 1,
        Energy::Normal | Energy::Lively => style.arp_step,
    };
    // A lively one that gets no more notes climbs an octave higher.
    let climbs = a.energy == Energy::Lively && style.arp_step == step;
    let order = style.arp.len().max(1) as i64;
    let steps = 16 / step;
    let pattern: Vec<Hit<u8>> = (0..steps)
        .map(|k| {
            let tone = style.arp.get((k % order) as usize).copied().unwrap_or(0);
            let higher = climbs && k * 2 >= steps;
            let vel = match k * step {
                0 => 100,
                s if s % 4 == 0 => 90,
                s if s % 2 == 0 => 82,
                _ => 74,
            };
            (k * step, step, tone + if higher { 2 } else { 0 }, vel, 0)
        })
        .collect();
    let lowest = i32::from(center(a)) - 5;
    let mut out = Vec::new();
    for hit in bars.hits(&pattern, a.energy, style.swing) {
        let Some(&(from, to, i)) = over(chords, &hit).first() else {
            continue;
        };
        let Some(chord) = chords.get(i).map(|s| s.chord) else {
            continue;
        };
        let tones = chord_tones(&chord.above_bass(), 4);
        let Some(&first) = tones.first() else {
            continue;
        };
        let root = lowest + (i32::from(first) - lowest).rem_euclid(12);
        // The tones from the root up, however the chord lists them.
        let mut above: Vec<i32> = tones
            .iter()
            .map(|t| (i32::from(*t) - i32::from(first)).rem_euclid(12))
            .collect();
        above.sort_unstable();
        let (n, tone) = (above.len(), usize::from(hit.what));
        let Some(rel) = above.get(tone % n) else {
            continue;
        };
        let pitch = root + rel + 12 * (tone / n) as i32;
        // A little shorter than the step, so repeated keys are struck again.
        let to = to - (to - from) / 10;
        out.push(note(pitch, hit.vel, from, to));
    }
    out
}

fn drums(style: &Style, energy: Energy, bars: &Bars) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::new();
    for &(bar, start, bar_len) in &bars.list {
        let mut hit = |step: i64, len: i64, key: u8, vel: u8| {
            let (from, to) = (place(step, style.swing), place(step + len, style.swing));
            if from >= bar_len || start + from < 0 {
                return;
            }
            let mut rng = Rng::new(bar as u64, (from * 128) as u64 + u64::from(key));
            let vel = f32::from(vel) + (rng.unit() - 0.5) * 8.0;
            let vel = vel.round().clamp(1.0, 127.0) as u8;
            let to = (start + to).min(bars.end);
            out.push(note(i32::from(key), vel, start + from, to));
        };
        let steps = (bar_len + SIXTEENTH - 1) / SIXTEENTH;
        // Fills are made for whole bars of 4/4.
        let fills = energy > Energy::Calm && steps == 16 && bar.rem_euclid(4) == 3;
        let fill = if fills { style.fill } else { &[] };
        let pattern_ends = fill.first().map_or(steps, |h| h.0);
        for repeat in 0..=(steps - 1) / 16 {
            for &(step, len, key, vel, level) in style.drums {
                let step = repeat * 16 + step;
                if step < pattern_ends && level <= energy as u8 {
                    hit(step, len, key, vel);
                }
            }
        }
        for &(step, len, key, vel, level) in fill {
            if level <= energy as u8 {
                hit(step, len, key, vel);
            }
        }
        let every = if energy == Energy::Lively { 4 } else { 8 };
        if style.crash && energy > Energy::Calm && bar.rem_euclid(every) == 0 {
            hit(0, 4, CRASH, 100);
        }
    }
    // One hand plays the hi-hat: an open one takes the place of a closed one.
    let open: HashSet<i64> = out
        .iter()
        .filter(|n| n.pitch == OPEN)
        .map(|n| n.start.0)
        .collect();
    out.retain(|n| n.pitch != CLOSED || !open.contains(&n.start.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Edit, Track, UndoStack};
    use musiton_core::ids::TrackId;

    const BAR: i64 = 4 * PPQ;

    fn mark(tick: i64, root: u8, shape: &str) -> ChordMark {
        ChordMark {
            tick: Tick(tick),
            root,
            shape: shape.into(),
            bass: None,
        }
    }

    /// Am | F | C G (half a bar each) | C with a clip of four bars for `a`.
    fn song(a: Accompany) -> (Project, UndoStack) {
        let chords = vec![
            mark(0, 9, "m"),
            mark(BAR, 5, ""),
            mark(2 * BAR, 0, ""),
            mark(2 * BAR + BAR / 2, 7, "7"),
            mark(3 * BAR, 0, ""),
        ];
        let mut p = Project {
            chords,
            ..Project::default()
        };
        let track = TrackId(p.alloc_id());
        p.tracks.push(Track {
            id: track,
            ..Track::default()
        });
        let clip = MidiClip {
            id: ClipId(p.alloc_id()),
            length: Tick(4 * BAR),
            accompany: Some(a),
            ..MidiClip::default()
        };
        let mut undo = UndoStack::new();
        let clip = Some(Clip::Midi(clip));
        undo.perform(&mut p, Edit::AddClip { track, clip }, false)
            .unwrap();
        (p, undo)
    }

    fn clip(p: &Project, i: usize) -> &MidiClip {
        match &p.tracks[0].clips[i] {
            Clip::Midi(m) => m,
            Clip::Audio(_) => panic!("audio"),
        }
    }

    fn replace(p: &mut Project, undo: &mut UndoStack, change: impl FnOnce(&mut MidiClip)) {
        let mut m = clip(p, 0).clone();
        change(&mut m);
        let edit = Edit::ReplaceClip {
            track: p.tracks[0].id,
            clip: Clip::Midi(m),
        };
        undo.perform(p, edit, false).unwrap();
    }

    #[test]
    fn every_style_plays_tones_of_the_chords_without_overlaps() {
        for style in STYLES {
            for (part, name) in Part::ALL.into_iter().filter(|p| p.0 != Part::Drums) {
                let mut counts = Vec::new();
                for (energy, _) in Energy::ALL {
                    let a = Accompany {
                        style: style.name.into(),
                        energy,
                        ..Accompany::new(part, None)
                    };
                    let (p, _) = song(a);
                    let m = clip(&p, 0);
                    let label = format!("{} {name} {energy:?}", style.name);
                    counts.push(m.notes.len());
                    for n in &m.notes {
                        let end = n.start.0 + n.length.0;
                        assert!(n.start.0 >= 0 && end <= m.length.0, "{label}: {n:?}");
                        let chord = chord_at(&p.chords, n.start).unwrap();
                        // One tick before its end the same chord still sounds.
                        assert_eq!(chord_at(&p.chords, Tick(end - 1)), Some(chord), "{label}");
                        let inside = chord.pitch_classes().contains(&(n.pitch % 12));
                        // Only a bass may lead to the next chord.
                        assert!(inside || part == Part::Bass, "{label}: {n:?} in {chord:?}");
                        let range = match part {
                            Part::Bass => 27..=52,
                            Part::Chords => 48..=76,
                            Part::Arpeggio => 55..=96,
                            Part::Drums => 0..=0,
                        };
                        assert!(range.contains(&n.pitch), "{label}: {n:?}");
                    }
                    for (i, a) in m.notes.iter().enumerate() {
                        let again = m.notes[i + 1..].iter().find(|b| b.pitch == a.pitch);
                        let over = again.is_some_and(|b| b.start.0 < a.start.0 + a.length.0);
                        assert!(!over, "{label}: {a:?} {again:?}");
                    }
                    // Every chord is played.
                    for c in &p.chords {
                        let to = c.tick.0 + BAR / 2;
                        let mut starts = m.notes.iter().map(|n| n.start.0);
                        assert!(starts.any(|s| (c.tick.0..to).contains(&s)), "{label}");
                    }
                }
                let grows = counts[0] <= counts[1] && counts[1] <= counts[2];
                assert!(
                    grows && counts[0] < counts[2],
                    "{} {name} {counts:?}",
                    style.name
                );
            }
        }
    }

    #[test]
    fn every_style_has_a_beat_with_fills_and_needs_no_chords() {
        for style in STYLES {
            let mut counts = Vec::new();
            for (energy, _) in Energy::ALL {
                let a = Accompany {
                    style: style.name.into(),
                    energy,
                    ..Accompany::new(Part::Drums, None)
                };
                let (mut p, mut undo) = song(a);
                let label = format!("{} {energy:?}", style.name);
                let notes = clip(&p, 0).notes.clone();
                undo.perform(&mut p, Edit::SetChords(Vec::new()), false)
                    .unwrap();
                assert_eq!(clip(&p, 0).notes, notes, "{label}: chords change nothing");
                assert!(clip(&p, 0).accompany.is_some());
                counts.push(notes.len());
                let of_bar = |bar: i64| {
                    let inside = notes.iter().filter(move |n| n.start.0 / BAR == bar);
                    inside.map(move |n| (n.start.0 - bar * BAR, n.pitch))
                };
                for bar in 0..4 {
                    assert!(of_bar(bar).any(|n| n.1 == KICK), "{label}: kick in {bar}");
                }
                let same = of_bar(1).eq(of_bar(3));
                assert_eq!(same, energy == Energy::Calm, "{label}: fill");
                assert!(of_bar(1).eq(of_bar(2)), "{label}");
                for (i, a) in notes.iter().enumerate() {
                    assert!((KICK..=51).contains(&a.pitch), "{label}: {a:?}");
                    assert!(a.start.0 + a.length.0 <= 4 * BAR, "{label}: {a:?}");
                    let again = notes[i + 1..].iter().find(|b| b.pitch == a.pitch);
                    let over = again.is_some_and(|b| b.start.0 < a.start.0 + a.length.0);
                    assert!(!over, "{label}: {a:?} {again:?}");
                }
            }
            assert!(
                counts[0] < counts[1] && counts[1] < counts[2],
                "{} {counts:?}",
                style.name
            );
        }
    }

    #[test]
    fn drums_keep_to_short_bars_and_jazz_swings() {
        let a = Accompany {
            style: "Jazz".into(),
            ..Accompany::new(Part::Drums, None)
        };
        let (mut p, mut undo) = song(a);
        let starts = |p: &Project| -> Vec<i64> {
            let hats = clip(p, 0).notes.iter().filter(|n| n.pitch == CLOSED);
            hats.map(|n| n.start.0).collect()
        };
        assert!(starts(&p).contains(&(PPQ + PPQ * 2 / 3)));
        assert!(!starts(&p).contains(&(PPQ + PPQ / 2)));
        let waltz = TimeSig { num: 3, den: 4 };
        undo.perform(&mut p, Edit::SetTimeSig(waltz), false)
            .unwrap();
        for bar in 0..5 {
            assert!(starts(&p).contains(&(bar * 3 * PPQ)), "{bar}");
        }
    }

    #[test]
    fn a_pop_bass_plays_the_roots_and_leads_into_the_next_chord() {
        let (mut p, _) = song(Accompany::new(Part::Bass, None));
        p.chords[1].bass = Some(0);
        let m = clip(&p, 0).clone();
        let notes = notes(&p, &m);
        let at = |tick: i64| notes.iter().find(|n| n.start.0 == tick).map(|n| n.pitch);
        // A, then F over C (its bass note), G in the middle of the third bar.
        assert_eq!(
            (at(0), at(BAR), at(2 * BAR + BAR / 2)),
            (Some(33), Some(36), Some(31))
        );
        // From A to C: B, which A minor has, just before the bar ends.
        assert_eq!(at(14 * SIXTEENTH), Some(35));
    }

    #[test]
    fn the_notes_follow_until_they_are_changed_by_hand() {
        let (mut p, mut undo) = song(Accompany::new(Part::Bass, None));
        let first = clip(&p, 0).notes.clone();
        let mut chords = p.chords.clone();
        chords[0] = mark(0, 2, "m");
        undo.perform(&mut p, Edit::SetChords(chords), false)
            .unwrap();
        let second = clip(&p, 0).notes.clone();
        assert_eq!((first[0].pitch, second[0].pitch), (33, 38));
        undo.undo(&mut p).unwrap();
        assert_eq!(clip(&p, 0).notes, first);
        undo.redo(&mut p).unwrap();
        assert_eq!(clip(&p, 0).notes, second);

        // A louder note: from now on the clip is the user's.
        replace(&mut p, &mut undo, |m| m.notes[0].velocity = 1);
        assert_eq!(clip(&p, 0).accompany, None);
        let own = clip(&p, 0).notes.clone();
        undo.perform(&mut p, Edit::SetChords(Vec::new()), false)
            .unwrap();
        assert_eq!(clip(&p, 0).notes, own);
        // Undone, it follows again.
        undo.undo(&mut p).unwrap();
        undo.undo(&mut p).unwrap();
        assert!(clip(&p, 0).accompany.is_some());
        assert_eq!(clip(&p, 0).notes, second);
        undo.redo(&mut p).unwrap();
        assert_eq!((&clip(&p, 0).accompany, &clip(&p, 0).notes), (&None, &own));
    }

    #[test]
    fn moved_shortened_and_copied_clips_play_the_chords_where_they_lie() {
        let (mut p, mut undo) = song(Accompany::new(Part::Chords, None));
        replace(&mut p, &mut undo, |m| {
            m.start = Tick(BAR);
            m.length = Tick(BAR);
        });
        let m = clip(&p, 0).clone();
        assert!(m.accompany.is_some());
        assert!(m.notes.iter().all(|n| [5, 9, 0].contains(&(n.pitch % 12))));
        // A linked copy elsewhere has other chords, so neither is linked.
        let (track, link) = (p.tracks[0].id, Some(musiton_core::ids::LinkId(99)));
        let mut copy = m.clone();
        copy.id = ClipId(p.alloc_id());
        (copy.start, copy.link) = (Tick(0), link);
        let edits = vec![
            Edit::ReplaceClip {
                track,
                clip: Clip::Midi(MidiClip { link, ..m.clone() }),
            },
            Edit::AddClip {
                track,
                clip: Some(Clip::Midi(copy)),
            },
        ];
        undo.perform(&mut p, Edit::Batch(edits), false).unwrap();
        assert_eq!(clip(&p, 0), &m);
        let copy = clip(&p, 1);
        assert_eq!(copy.link, None);
        assert!(copy
            .notes
            .iter()
            .all(|n| [9, 0, 4].contains(&(n.pitch % 12))));
    }

    #[test]
    fn it_waits_for_the_first_chord_and_keeps_to_short_bars() {
        let (mut p, mut undo) = song(Accompany::new(Part::Chords, None));
        let chords = vec![mark(BAR, 0, "")];
        undo.perform(&mut p, Edit::SetChords(chords), false)
            .unwrap();
        assert_eq!(clip(&p, 0).notes[0].start, Tick(BAR));
        let waltz = TimeSig { num: 3, den: 4 };
        undo.perform(&mut p, Edit::SetTimeSig(waltz), false)
            .unwrap();
        // The first hit of every bar of three beats.
        for bar in 2..5 {
            let at = Tick(bar * 3 * PPQ);
            assert!(clip(&p, 0).notes.iter().any(|n| n.start == at), "{bar}");
        }
    }

    #[test]
    fn a_change_of_the_meter_inside_the_clip_moves_the_hits() {
        let (mut p, mut undo) = song(Accompany::new(Part::Chords, None));
        let changes = vec![MeterChange {
            bar: 2,
            sig: TimeSig { num: 3, den: 4 },
        }];
        undo.perform(&mut p, Edit::SetMeterChanges(changes), false)
            .unwrap();
        for bar in 0..4 {
            let at = Tick(BAR + bar * 3 * PPQ);
            assert!(clip(&p, 0).notes.iter().any(|n| n.start == at), "{bar}");
        }
    }

    #[test]
    fn long_clips_play_to_their_end_and_endless_ones_do_not_hang() {
        let a = Accompany {
            energy: Energy::Lively,
            ..Accompany::new(Part::Arpeggio, Some("edm"))
        };
        let (mut p, mut undo) = song(a);
        replace(&mut p, &mut undo, |m| m.length = Tick(600 * BAR));
        let last = clip(&p, 0).notes.last().unwrap().start.0;
        assert!(last >= 599 * BAR, "{last}");
        replace(&mut p, &mut undo, |m| m.length = Tick(i64::MAX / 4));
        assert!(clip(&p, 0).notes.len() < 100_000);
    }

    #[test]
    fn linked_copies_keep_their_notes_when_one_follows_the_chords() {
        let (mut p, mut undo) = song(Accompany::new(Part::Bass, None));
        replace(&mut p, &mut undo, |m| m.accompany = None);
        let track = p.tracks[0].id;
        let link = Some(musiton_core::ids::LinkId(99));
        let one = MidiClip {
            link,
            ..clip(&p, 0).clone()
        };
        let two = MidiClip {
            id: ClipId(p.alloc_id()),
            start: Tick(8 * BAR),
            ..one.clone()
        };
        p.tracks[0].clips = vec![Clip::Midi(one.clone()), Clip::Midi(two.clone())];
        let before = p.clone();
        // Settings and other notes in one edit.
        let changed = MidiClip {
            accompany: Some(Accompany::new(Part::Chords, None)),
            notes: Vec::new(),
            ..one
        };
        let edit = Edit::ReplaceClip {
            track,
            clip: Clip::Midi(changed),
        };
        undo.perform(&mut p, edit, false).unwrap();
        assert_eq!(clip(&p, 1), &two);
        let after = p.clone();
        undo.undo(&mut p).unwrap();
        assert_eq!(p, before);
        undo.redo(&mut p).unwrap();
        assert_eq!(p, after);
    }
}
