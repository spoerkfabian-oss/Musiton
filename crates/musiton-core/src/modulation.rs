//! Modulator shapes shared by the engine (which applies them) and the UI (which shows
//! them): LFO waves, tempo-synced or free rates, and a linear ADSR envelope.

use serde::{Deserialize, Serialize};

use crate::time::PPQ;

/// LFO wave shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoShape {
    /// Sine.
    #[default]
    Sine,
    /// Triangle.
    Triangle,
    /// Rising saw.
    SawUp,
    /// Falling saw.
    SawDown,
    /// Square.
    Square,
    /// A new random value each cycle (sample and hold); the same values on every play.
    Random,
}

impl LfoShape {
    /// Every shape, in menu order.
    pub const ALL: [LfoShape; 6] = [
        LfoShape::Sine,
        LfoShape::Triangle,
        LfoShape::SawUp,
        LfoShape::SawDown,
        LfoShape::Square,
        LfoShape::Random,
    ];

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            LfoShape::Sine => "Sine",
            LfoShape::Triangle => "Triangle",
            LfoShape::SawUp => "Saw up",
            LfoShape::SawDown => "Saw down",
            LfoShape::Square => "Square",
            LfoShape::Random => "Random",
        }
    }

    /// Value −1..1 at `phase` (in cycles; any real number).
    pub fn value(self, phase: f64) -> f32 {
        let f = phase.rem_euclid(1.0) as f32;
        match self {
            LfoShape::Sine => (std::f32::consts::TAU * f).sin(),
            LfoShape::Triangle => {
                if f < 0.25 {
                    4.0 * f
                } else if f < 0.75 {
                    2.0 - 4.0 * f
                } else {
                    4.0 * f - 4.0
                }
            }
            LfoShape::SawUp => 2.0 * f - 1.0,
            LfoShape::SawDown => 1.0 - 2.0 * f,
            LfoShape::Square => {
                if f < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            LfoShape::Random => {
                let mut x = (phase.floor() as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                x ^= x >> 31;
                x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                x ^= x >> 27;
                (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
            }
        }
    }
}

/// How fast an LFO runs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LfoRate {
    /// Cycles per second.
    Hz(f32),
    /// One cycle per this many beats (follows the tempo).
    Beats(f32),
}

impl Default for LfoRate {
    fn default() -> Self {
        LfoRate::Beats(1.0)
    }
}

/// Tempo-synced lengths offered: (beats per cycle, label).
pub const SYNC_RATES: [(f32, &str); 8] = [
    (0.25, "1/16"),
    (0.5, "1/8"),
    (1.0, "1/4"),
    (2.0, "1/2"),
    (4.0, "1 bar"),
    (8.0, "2 bars"),
    (16.0, "4 bars"),
    (32.0, "8 bars"),
];

/// LFO value −1..1 at song position `tick` / `seconds` (synced rates use the tick, free
/// rates the seconds); `phase` (0..1) shifts the wave.
pub fn lfo(shape: LfoShape, rate: LfoRate, phase: f32, tick: f64, seconds: f64) -> f32 {
    let cycles = match rate {
        LfoRate::Hz(hz) => seconds * f64::from(hz),
        LfoRate::Beats(beats) => tick / (PPQ as f64 * f64::from(beats.max(1e-3))),
    };
    shape.value(cycles + f64::from(phase))
}

/// A linear attack-decay-sustain-release envelope (times in seconds, sustain 0..1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Adsr {
    /// Attack time.
    pub attack: f32,
    /// Decay time.
    pub decay: f32,
    /// Sustain level.
    pub sustain: f32,
    /// Release time.
    pub release: f32,
}

impl Default for Adsr {
    fn default() -> Self {
        Adsr {
            attack: 0.01,
            decay: 0.3,
            sustain: 0.5,
            release: 0.3,
        }
    }
}

impl Adsr {
    /// Level `t` seconds after the note-on while the key is held.
    fn held(&self, t: f64) -> f32 {
        let t = t.max(0.0) as f32;
        if t < self.attack {
            return t / self.attack;
        }
        let t = t - self.attack;
        if t < self.decay {
            return 1.0 + (self.sustain - 1.0) * t / self.decay;
        }
        self.sustain
    }

    /// Level `since_on` seconds after a note-on whose key was let go after `held` seconds.
    pub fn level(&self, since_on: f64, held: f64) -> f32 {
        if since_on < held {
            return self.held(since_on);
        }
        let from = self.held(held);
        let r = (since_on - held) as f32;
        if r >= self.release {
            0.0
        } else {
            from * (1.0 - r / self.release)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_span_minus_one_to_one() {
        for s in LfoShape::ALL {
            for i in 0..200 {
                let v = s.value(f64::from(i) / 37.0);
                assert!((-1.0..=1.0).contains(&v), "{s:?} {v}");
            }
        }
        assert!(LfoShape::Sine.value(0.25) > 0.999);
        assert!(LfoShape::Triangle.value(0.75) < -0.999);
        // Random holds its value for a whole cycle and repeats on every play.
        let r = LfoShape::Random;
        assert_eq!(r.value(3.1), r.value(3.9));
        assert_ne!(r.value(3.5), r.value(4.5));
    }

    #[test]
    fn synced_rates_follow_ticks_and_free_rates_follow_seconds() {
        let q = PPQ as f64;
        // A quarter-note sine peaks a sixteenth into its cycle.
        let v = lfo(LfoShape::Sine, LfoRate::Beats(1.0), 0.0, q / 4.0, 99.0);
        assert!(v > 0.999);
        let v = lfo(LfoShape::Sine, LfoRate::Hz(2.0), 0.0, 1e6, 0.125);
        assert!(v > 0.999);
    }

    #[test]
    fn envelope_attacks_decays_holds_and_releases() {
        let e = Adsr {
            attack: 0.1,
            decay: 0.2,
            sustain: 0.5,
            release: 0.4,
        };
        assert!((e.level(0.05, 1.0) - 0.5).abs() < 1e-6);
        assert!((e.level(0.1, 1.0) - 1.0).abs() < 1e-6);
        assert!((e.level(0.2, 1.0) - 0.75).abs() < 1e-6);
        assert!((e.level(0.8, 1.0) - 0.5).abs() < 1e-6);
        assert!((e.level(1.2, 1.0) - 0.25).abs() < 1e-6);
        assert_eq!(e.level(2.0, 1.0), 0.0);
        // Let go during the attack: release from where it got to.
        assert!((e.level(0.05, 0.05) - 0.5).abs() < 1e-6);
    }
}
