//! Factory presets: calm pads, vocal effects, harsh textures and film sounds. They set the
//! grains, so they also work on a sample of the user's own.

use super::id::*;

/// Factory presets: (name, parameter values).
#[rustfmt::skip]
pub const PRESETS: &[(&str, &[(u64, f32)])] = &[
    ("Init", &[]),
    // Calm pads.
    ("Choir cloud", &[(SOUND, 0.0), (SPEED, 0.12), (SPRAY, 0.25), (SIZE, 0.28), (DENSITY, 34.0), (WIDTH, 0.9), (CUTOFF, 6_000.0), (ATTACK, 0.9), (RELEASE, 1.8), (VOLUME, 0.78)]),
    ("Silk strings", &[(SOUND, 1.0), (SPEED, 0.2), (SPRAY, 0.3), (SIZE, 0.32), (DENSITY, 30.0), (WIDTH, 0.8), (CUTOFF, 4_200.0), (ATTACK, 0.7), (RELEASE, 1.5), (VOLUME, 0.9)]),
    ("Glass garden", &[(SOUND, 2.0), (SPEED, 0.1), (SPRAY, 0.6), (SIZE, 0.2), (DENSITY, 22.0), (OCTAVES, 0.35), (WIDTH, 1.0), (ATTACK, 0.4), (RELEASE, 2.0), (VOLUME, 0.62)]),
    ("Frozen breath", &[(SOUND, 0.0), (POSITION, 0.45), (SPEED, 0.0), (SPRAY, 0.04), (SIZE, 0.4), (DENSITY, 26.0), (OCTAVES, 0.15), (WIDTH, 1.0), (CUTOFF, 3_000.0), (ATTACK, 1.4), (RELEASE, 2.2), (VOLUME, 1.0)]),
    ("Slow rain", &[(SOUND, 6.0), (SPEED, 0.3), (SPRAY, 0.9), (SIZE, 0.25), (DENSITY, 16.0), (WIDTH, 1.0), (OCTAVES, 0.2), (ATTACK, 0.2), (RELEASE, 1.8), (VOLUME, 0.58)]),
    // Vocal effects.
    ("Vocal chops", &[(SOUND, 3.0), (SPEED, 1.0), (SPRAY, 0.0), (SIZE, 0.11), (SYNC, 4.0), (SHAPE, 0.7), (WIDTH, 0.3), (ATTACK, 0.003), (RELEASE, 0.12), (VOLUME, 0.44)]),
    ("Vocal stutter", &[(SOUND, 3.0), (POSITION, 0.05), (SPEED, 0.0), (SPRAY, 0.0), (SIZE, 0.055), (SYNC, 5.0), (SHAPE, 0.6), (WIDTH, 0.5), (ATTACK, 0.003), (RELEASE, 0.1), (VOLUME, 0.5)]),
    ("Backwards voices", &[(SOUND, 3.0), (SPEED, -0.5), (SPRAY, 0.35), (SIZE, 0.3), (DENSITY, 14.0), (REVERSE, 1.0), (WIDTH, 0.9), (ATTACK, 0.15), (RELEASE, 0.9), (VOLUME, 0.85)]),
    ("Angel shimmer", &[(SOUND, 3.0), (SPEED, 0.3), (SPRAY, 0.5), (SIZE, 0.16), (DENSITY, 45.0), (OCTAVES, 0.5), (WIDTH, 1.0), (ATTACK, 0.3), (RELEASE, 1.6), (VOLUME, 0.68)]),
    // Harsh textures.
    ("Metal swarm", &[(SOUND, 4.0), (SPEED, 0.6), (SPRAY, 0.8), (SIZE, 0.035), (DENSITY, 90.0), (SHAPE, 0.6), (PITCH_SPREAD, 0.35), (WIDTH, 1.0), (ATTACK, 0.005), (RELEASE, 0.25), (VOLUME, 0.55)]),
    ("Broken machine", &[(SOUND, 7.0), (SPEED, 1.6), (SPRAY, 0.4), (SIZE, 0.06), (SYNC, 4.0), (SHAPE, 0.9), (OCTAVES, 0.25), (REVERSE, 0.5), (WIDTH, 0.7), (ATTACK, 0.002), (RELEASE, 0.15), (VOLUME, 0.56)]),
    ("Digital dust", &[(SOUND, 4.0), (SPRAY, 1.0), (SIZE, 0.012), (DENSITY, 70.0), (SHAPE, 1.0), (PITCH_SPREAD, 7.0), (WIDTH, 1.0), (CUTOFF, 16_000.0), (ATTACK, 0.002), (RELEASE, 0.3), (VOLUME, 0.5)]),
    ("Torn bass", &[(SOUND, 7.0), (TUNE, -12.0), (SPEED, 0.5), (SPRAY, 0.05), (SIZE, 0.05), (DENSITY, 55.0), (SHAPE, 0.4), (WIDTH, 0.25), (CUTOFF, 2_400.0), (RESONANCE, 0.3), (ATTACK, 0.003), (RELEASE, 0.12), (VOLUME, 0.52)]),
    // Film.
    ("Distant storm", &[(SOUND, 5.0), (TUNE, -12.0), (SPEED, 0.2), (SPRAY, 0.7), (SIZE, 0.45), (DENSITY, 20.0), (WIDTH, 1.0), (CUTOFF, 2_000.0), (ATTACK, 1.5), (RELEASE, 2.4), (VOLUME, 0.75)]),
    ("Dark drone", &[(SOUND, 7.0), (TUNE, -12.0), (SPEED, 0.05), (SPRAY, 0.6), (SIZE, 0.4), (DENSITY, 24.0), (WIDTH, 0.9), (CUTOFF, 900.0), (RESONANCE, 0.2), (ATTACK, 1.2), (RELEASE, 2.0), (VOLUME, 0.78)]),
    ("Tension strings", &[(SOUND, 1.0), (SPEED, 0.8), (SPRAY, 0.5), (SIZE, 0.09), (DENSITY, 60.0), (SHAPE, 0.3), (PITCH_SPREAD, 0.6), (WIDTH, 1.0), (ATTACK, 0.5), (RELEASE, 0.8), (VOLUME, 0.58)]),
    ("Wonder", &[(SOUND, 2.0), (SPEED, 0.4), (SPRAY, 0.4), (SIZE, 0.09), (SYNC, 4.0), (OCTAVES, 0.4), (WIDTH, 1.0), (ATTACK, 0.01), (RELEASE, 1.2), (VOLUME, 0.6)]),
];
