//! Factory presets of the built-in effects: (name, parameter values). A preset lists only
//! the parameters it changes; every other parameter is at its default when it is loaded.
//! Times are in seconds, gains in dB, frequencies in Hz (the units of each `PARAMS`).

/// A factory preset list: (name, (parameter id, value) pairs).
pub type Presets = &'static [(&'static str, &'static [(u64, f32)])];

/// EQ parameter id: `band` 0..8, `field` 0 type, 1 freq, 2 gain, 3 Q, 4 on.
const fn b(band: u64, field: u64) -> u64 {
    band * 5 + field
}
// EQ band types.
const BELL: f32 = 0.0;
const LOW_SHELF: f32 = 1.0;
const HIGH_SHELF: f32 = 2.0;
const LOW_CUT: f32 = 3.0;
const HIGH_CUT: f32 = 4.0;

/// EQ. Band 0 is the low cut, 1 the low shelf, 2..=5 bells, 6 the high shelf, 7 the high cut.
pub const EQ: Presets = &[
    (
        "Low cut 100",
        &[(b(0, 0), LOW_CUT), (b(0, 1), 100.0), (b(0, 4), 1.0)],
    ),
    (
        "Rumble cut 30",
        &[(b(0, 0), LOW_CUT), (b(0, 1), 30.0), (b(0, 4), 1.0)],
    ),
    (
        "Lead presence",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 120.0),
            (b(0, 4), 1.0),
            (b(4, 1), 3_000.0),
            (b(4, 2), 3.0),
            (b(4, 3), 0.9),
            (b(6, 2), 2.0),
        ],
    ),
    (
        "Festival lead tone",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 100.0),
            (b(0, 4), 1.0),
            (b(1, 0), LOW_SHELF),
            (b(1, 1), 330.0),
            (b(1, 2), -5.0),
            (b(6, 0), HIGH_SHELF),
            (b(6, 1), 5_000.0),
            (b(6, 2), 5.0),
        ],
    ),
    (
        "Pad clean",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 180.0),
            (b(0, 4), 1.0),
            (b(2, 1), 300.0),
            (b(2, 2), -3.0),
            (b(2, 3), 1.0),
            (b(6, 1), 9_000.0),
            (b(6, 2), 1.5),
        ],
    ),
    (
        "Kick shape",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 30.0),
            (b(0, 4), 1.0),
            (b(2, 0), BELL),
            (b(2, 1), 300.0),
            (b(2, 2), -4.0),
            (b(2, 3), 1.5),
            (b(4, 1), 3_500.0),
            (b(4, 2), 3.0),
            (b(4, 3), 0.8),
        ],
    ),
    (
        "Sub only",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 30.0),
            (b(0, 4), 1.0),
            (b(7, 0), HIGH_CUT),
            (b(7, 1), 120.0),
            (b(7, 4), 1.0),
        ],
    ),
    (
        "Vocal clean",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 90.0),
            (b(0, 4), 1.0),
            (b(2, 1), 300.0),
            (b(2, 2), -2.0),
            (b(4, 1), 3_500.0),
            (b(4, 2), 2.5),
            (b(6, 1), 11_000.0),
            (b(6, 2), 2.0),
        ],
    ),
    (
        "Dark master",
        &[
            (b(0, 0), LOW_CUT),
            (b(0, 1), 25.0),
            (b(0, 4), 1.0),
            (b(6, 1), 8_000.0),
            (b(6, 2), -3.0),
            (b(7, 0), HIGH_CUT),
            (b(7, 1), 16_000.0),
            (b(7, 4), 1.0),
        ],
    ),
];

/// Compressor: threshold, ratio, attack, release, knee, makeup, mix, sidechain.
pub const COMPRESSOR: Presets = &[
    (
        "Glue bus",
        &[
            (0, -14.0),
            (1, 2.0),
            (2, 0.03),
            (3, 0.15),
            (4, 6.0),
            (5, 1.5),
        ],
    ),
    (
        "Punchy drums",
        &[
            (0, -20.0),
            (1, 4.0),
            (2, 0.02),
            (3, 0.1),
            (4, 3.0),
            (5, 3.0),
        ],
    ),
    (
        "Parallel drums",
        &[
            (0, -30.0),
            (1, 8.0),
            (2, 0.01),
            (3, 0.08),
            (4, 2.0),
            (5, 8.0),
            (6, 0.4),
        ],
    ),
    (
        "Vocal",
        &[
            (0, -20.0),
            (1, 3.0),
            (2, 0.015),
            (3, 0.12),
            (4, 6.0),
            (5, 4.0),
        ],
    ),
    (
        "Lead glue",
        &[
            (0, -20.0),
            (1, 3.0),
            (2, 0.01),
            (3, 0.12),
            (4, 6.0),
            (5, 4.0),
        ],
    ),
    (
        "Lead 6:1 fast",
        &[
            (0, -24.0),
            (1, 6.0),
            (2, 0.002),
            (3, 0.1),
            (4, 3.0),
            (5, 9.0),
        ],
    ),
    (
        "Bass 4:1",
        &[
            (0, -20.0),
            (1, 4.0),
            (2, 0.01),
            (3, 0.1),
            (4, 4.0),
            (5, 3.0),
        ],
    ),
    (
        "Sidechain pump",
        &[
            (0, -30.0),
            (1, 8.0),
            (2, 0.0005),
            (3, 0.2),
            (4, 0.0),
            (7, 1.0),
        ],
    ),
];

/// Ducker: depth, rate (1/4, 1/8, 1/2, 1 bar), hold, release, pre-dip.
pub const DUCKER: Presets = &[
    ("Gentle pump", &[(0, 6.0), (2, 0.02), (3, 0.2)]),
    ("Big room pump", &[(0, 12.0), (2, 0.03), (3, 0.22)]),
    ("Hard pump", &[(0, 20.0), (2, 0.04), (3, 0.25)]),
    ("Offbeat 1/8", &[(0, 10.0), (1, 1.0), (3, 0.12)]),
    (
        "Half-time swell",
        &[(0, 9.0), (1, 2.0), (2, 0.05), (3, 0.4)],
    ),
    (
        "Fast chop",
        &[(0, 24.0), (1, 1.0), (2, 0.0), (3, 0.08), (4, 0.005)],
    ),
];

/// Gate: threshold, attack, hold, release, range, sidechain.
pub const GATE: Presets = &[
    (
        "Tight drums",
        &[(0, -35.0), (1, 0.0005), (2, 0.05), (3, 0.08), (4, -80.0)],
    ),
    (
        "Kick tail trim",
        &[(0, -30.0), (1, 0.0003), (2, 0.08), (3, 0.06), (4, -60.0)],
    ),
    (
        "Noise gate",
        &[(0, -50.0), (1, 0.002), (2, 0.1), (3, 0.2), (4, -80.0)],
    ),
    (
        "Soft expander",
        &[(0, -40.0), (1, 0.005), (2, 0.05), (3, 0.3), (4, -12.0)],
    ),
    (
        "Gated tail",
        &[(0, -30.0), (1, 0.001), (2, 0.1), (3, 0.05), (4, -80.0)],
    ),
];

/// Transient shaper: attack, sustain, output, mix.
pub const TRANSIENT: Presets = &[
    ("Punch", &[(0, 0.6), (1, -0.2)]),
    ("Snap", &[(0, 0.8), (1, -0.5)]),
    ("Tight kick", &[(0, 0.4), (1, -0.6)]),
    ("Tame", &[(0, -0.5), (1, 0.0)]),
    ("More tail", &[(0, 0.0), (1, 0.6)]),
    ("Soft pluck", &[(0, -0.3), (1, 0.3)]),
];

/// Saturation: drive, character (Soft, Hard, Tube), tone, output, mix.
pub const SATURATION: Presets = &[
    (
        "Warm tube",
        &[(0, 6.0), (1, 2.0), (2, 12_000.0), (3, -3.0), (4, 0.7)],
    ),
    (
        "Tape glue",
        &[(0, 4.0), (1, 0.0), (2, 10_000.0), (3, -2.0), (4, 1.0)],
    ),
    (
        "Hard grit",
        &[(0, 18.0), (1, 1.0), (2, 8_000.0), (3, -8.0), (4, 0.7)],
    ),
    ("Hard 24 dB", &[(0, 24.0), (1, 1.0), (3, -10.0), (4, 1.0)]),
    (
        "Master clip",
        &[(0, 4.0), (1, 1.0), (2, 18_000.0), (3, -3.5), (4, 1.0)],
    ),
    (
        "808 drive",
        &[(0, 14.0), (1, 2.0), (2, 5_000.0), (3, -6.0), (4, 1.0)],
    ),
    (
        "Parallel crunch",
        &[(0, 20.0), (1, 1.0), (2, 12_000.0), (3, -6.0), (4, 0.3)],
    ),
];

/// Delay: time (s), tempo sync, division, feedback, mix, ping-pong, high cut.
/// Divisions: 2 = 1/4, 3 = 1/8, 4 = 1/16, 6 = 1/4 dotted, 7 = 1/8 dotted, 9 = 1/8 triplet.
pub const DELAY: Presets = &[
    (
        "1/8 dotted",
        &[
            (1, 1.0),
            (2, 7.0),
            (3, 0.35),
            (4, 0.25),
            (5, 0.0),
            (6, 7_000.0),
        ],
    ),
    (
        "1/4 ping-pong",
        &[
            (1, 1.0),
            (2, 2.0),
            (3, 0.4),
            (4, 0.25),
            (5, 1.0),
            (6, 6_000.0),
        ],
    ),
    (
        "Slapback",
        &[
            (0, 0.11),
            (1, 0.0),
            (3, 0.1),
            (4, 0.2),
            (5, 0.0),
            (6, 5_000.0),
        ],
    ),
    (
        "Dub echo",
        &[(1, 1.0), (2, 6.0), (3, 0.6), (4, 0.3), (6, 3_500.0)],
    ),
    (
        "1/16 bounce",
        &[
            (1, 1.0),
            (2, 4.0),
            (3, 0.3),
            (4, 0.2),
            (5, 1.0),
            (6, 8_000.0),
        ],
    ),
    (
        "Triplet ping-pong",
        &[
            (1, 1.0),
            (2, 9.0),
            (3, 0.4),
            (4, 0.25),
            (5, 1.0),
            (6, 7_000.0),
        ],
    ),
    (
        "Long wash",
        &[(1, 1.0), (2, 0.0), (3, 0.55), (4, 0.3), (6, 4_000.0)],
    ),
];

/// Reverb: decay (s), size, damping (Hz), pre-delay (s), mix, width.
pub const REVERB: Presets = &[
    (
        "Small room",
        &[
            (0, 0.5),
            (1, 0.5),
            (2, 5_000.0),
            (3, 0.005),
            (4, 0.15),
            (5, 0.8),
        ],
    ),
    (
        "Drum room",
        &[(0, 0.7), (1, 0.6), (2, 6_000.0), (3, 0.01), (4, 0.2)],
    ),
    (
        "Plate",
        &[(0, 1.8), (1, 1.0), (2, 7_000.0), (3, 0.02), (4, 0.2)],
    ),
    (
        "Vocal plate",
        &[(0, 1.4), (1, 0.9), (2, 8_000.0), (3, 0.03), (4, 0.15)],
    ),
    ("Festival lead", &[(0, 1.2), (4, 0.1)]),
    (
        "Big hall",
        &[(0, 3.5), (1, 1.6), (2, 5_000.0), (3, 0.03), (4, 0.3)],
    ),
    (
        "Pad wash",
        &[(0, 6.0), (1, 2.0), (2, 4_000.0), (3, 0.04), (4, 0.4)],
    ),
];

/// Chorus: rate, depth, delay (s), voices, spread, mix.
pub const CHORUS: Presets = &[
    ("Light", &[(5, 0.25)]),
    (
        "Wide ensemble",
        &[(0, 0.5), (1, 0.6), (3, 4.0), (4, 1.0), (5, 0.5)],
    ),
    (
        "Slow shimmer",
        &[(0, 0.2), (1, 0.7), (2, 0.02), (3, 3.0), (4, 0.8), (5, 0.4)],
    ),
    (
        "Vintage",
        &[(0, 0.8), (1, 0.4), (2, 0.008), (3, 2.0), (5, 0.5)],
    ),
    (
        "Subtle thickener",
        &[(0, 0.3), (1, 0.3), (3, 2.0), (5, 0.2)],
    ),
];

/// Flanger: rate, depth, delay (s), feedback, spread, mix.
pub const FLANGER: Presets = &[
    ("Jet", &[(0, 0.1), (1, 0.8), (2, 0.002), (3, 0.7), (5, 0.5)]),
    (
        "Slow sweep",
        &[
            (0, 0.08),
            (1, 0.6),
            (2, 0.003),
            (3, 0.5),
            (4, 0.5),
            (5, 0.5),
        ],
    ),
    (
        "Metallic",
        &[(0, 0.3), (1, 0.5), (2, 0.001), (3, -0.8), (5, 0.4)],
    ),
    (
        "Subtle",
        &[(0, 0.2), (1, 0.4), (2, 0.004), (3, 0.3), (5, 0.3)],
    ),
    (
        "Barber pole",
        &[(0, 1.5), (1, 0.5), (2, 0.0025), (3, 0.6), (5, 0.5)],
    ),
];

/// Phaser: stages (4, 6, 8, 12), rate, depth, center, feedback, spread, mix.
pub const PHASER: Presets = &[
    (
        "Classic 4",
        &[(0, 0.0), (1, 0.5), (2, 0.7), (3, 700.0), (4, 0.3), (6, 0.5)],
    ),
    (
        "Slow 8",
        &[
            (0, 2.0),
            (1, 0.15),
            (2, 0.8),
            (3, 600.0),
            (4, 0.5),
            (5, 0.5),
        ],
    ),
    (
        "Deep 12",
        &[
            (0, 3.0),
            (1, 0.25),
            (2, 1.0),
            (3, 500.0),
            (4, 0.7),
            (5, 0.4),
            (6, 0.6),
        ],
    ),
    (
        "Subtle swirl",
        &[(0, 1.0), (1, 0.3), (2, 0.4), (3, 900.0), (4, 0.2), (6, 0.3)],
    ),
    (
        "Fast shimmer",
        &[
            (0, 2.0),
            (1, 2.5),
            (2, 0.5),
            (3, 1_200.0),
            (4, 0.4),
            (6, 0.4),
        ],
    ),
];

/// Auto filter: mode (low, high, band), cutoff, resonance, LFO rate, shape (sine, triangle,
/// square, random), LFO amount (oct), envelope (oct), spread, mix.
pub const AUTOFILTER: Presets = &[
    (
        "Slow sweep",
        &[
            (0, 0.0),
            (1, 600.0),
            (2, 0.5),
            (3, 0.2),
            (4, 0.0),
            (5, 2.0),
            (8, 1.0),
        ],
    ),
    (
        "Wah envelope",
        &[(0, 2.0), (1, 500.0), (2, 0.7), (5, 0.0), (6, 2.5)],
    ),
    (
        "Chop low-pass",
        &[(0, 0.0), (1, 400.0), (2, 0.3), (3, 4.0), (4, 2.0), (5, 2.0)],
    ),
    (
        "Rising high-pass",
        &[(0, 1.0), (1, 200.0), (2, 0.4), (3, 0.1), (4, 1.0), (5, 3.0)],
    ),
    (
        "Wobble",
        &[
            (0, 0.0),
            (1, 300.0),
            (2, 0.75),
            (3, 3.0),
            (4, 1.0),
            (5, 2.5),
        ],
    ),
];

/// Limiter: ceiling, release (s), input gain.
pub const LIMITER: Presets = &[
    ("Safety", &[(0, -1.0), (1, 0.1), (2, 0.0)]),
    ("Gentle", &[(0, -0.5), (1, 0.2), (2, 2.0)]),
    ("Transparent", &[(0, -0.3), (1, 0.1), (2, 3.0)]),
    ("Loud", &[(0, -0.3), (1, 0.05), (2, 6.0)]),
    ("Max", &[(0, -0.3), (1, 0.02), (2, 9.0)]),
];

/// Utility: gain, balance, width, invert left, invert right.
pub const UTILITY: Presets = &[
    ("Mono", &[(2, 0.0)]),
    ("Narrow", &[(2, 0.6)]),
    ("Widen", &[(2, 1.4)]),
    ("Wide pad", &[(2, 1.7)]),
    ("Quiet -6 dB", &[(0, -6.0)]),
    ("Boost +6 dB", &[(0, 6.0)]),
    ("Flip polarity", &[(3, 1.0), (4, 1.0)]),
];
