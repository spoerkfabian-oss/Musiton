//! What the user likes: how the metronome sounds, how loud previews are and how the keyboard
//! reacts. Belongs to the program, not to the song (never heard in an export).

/// Level of previewed sounds (−6 dB: one-shots are often normalized to full scale).
pub const AUDITION_GAIN: f32 = 0.5;

/// The sound of the metronome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClickSound {
    /// A short beep.
    #[default]
    Beep,
    /// A dry, high tick.
    Tick,
    /// Lower and softer, like a wood block.
    Wood,
}

impl ClickSound {
    /// Frequency on the bar's first beat, on the others (Hz), and how fast it fades (the time
    /// constant in seconds).
    pub(crate) fn tone(self) -> (f32, f32, f32) {
        match self {
            Self::Beep => (1760.0, 880.0, 0.008),
            Self::Tick => (4200.0, 3100.0, 0.002),
            Self::Wood => (1050.0, 700.0, 0.006),
        }
    }
}

/// How the metronome clicks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Click {
    /// Volume (1 = the usual one).
    pub level: f32,
    /// Its sound.
    pub sound: ClickSound,
    /// The first beat of a bar is higher and louder.
    pub accent: bool,
    /// A quiet click between the beats, too.
    pub offbeats: bool,
}

impl Default for Click {
    fn default() -> Self {
        Self {
            level: 1.0,
            sound: ClickSound::Beep,
            accent: true,
            offbeats: false,
        }
    }
}

/// How hard the notes of the MIDI keyboard are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touch {
    /// The velocity played, to this power (1 = as it is, less = louder, more = softer).
    Curve(f32),
    /// Every note has this velocity (0..1).
    Fixed(f32),
}

impl Touch {
    /// The velocity of a key struck with `velocity` (0..1). Never 0, which would be silence.
    pub fn apply(self, velocity: f32) -> f32 {
        let v = match self {
            Self::Curve(1.0) => velocity,
            Self::Curve(power) => velocity.max(0.0).powf(power),
            Self::Fixed(v) => v,
        };
        v.clamp(1.0 / 127.0, 1.0)
    }
}

/// All of it, sent to the engine with [`crate::EngineCommand::SetPrefs`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnginePrefs {
    /// The metronome.
    pub click: Click,
    /// Gain of sounds previewed in the browser.
    pub audition: f32,
    /// The MIDI keyboard.
    pub touch: Touch,
}

impl Default for EnginePrefs {
    fn default() -> Self {
        Self {
            click: Click::default(),
            audition: AUDITION_GAIN,
            touch: Touch::Curve(1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_bends_the_velocity_but_never_to_silence() {
        for v in [1.0 / 127.0, 0.3, 0.5, 1.0] {
            assert_eq!(Touch::Curve(1.0).apply(v), v);
            assert_eq!(Touch::Fixed(0.8).apply(v), 0.8);
        }
        assert!(Touch::Curve(0.6).apply(0.5) > 0.6);
        assert!(Touch::Curve(1.7).apply(0.5) < 0.4);
        assert!(Touch::Curve(3.0).apply(1.0 / 127.0) >= 1.0 / 127.0);
        assert_eq!(Touch::Curve(0.6).apply(1.0), 1.0);
    }
}
