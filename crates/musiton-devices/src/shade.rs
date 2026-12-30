//! Pan and filter of single notes, behind the voice of any instrument.

use musiton_core::shade::NoteShade;
use musiton_dsp::filter::{FilterMode, Svf};

/// Samples a sounding voice takes to a new pan or filter.
const GLIDE: u32 = 64;
/// Cutoff (Hz) of the low-pass just below the middle and at its darkest.
const LOWS: (f32, f32) = (20_000.0, 150.0);
/// Cutoff (Hz) of the high-pass just above the middle and at its thinnest.
const HIGHS: (f32, f32) = (20.0, 6_000.0);

/// The pan and filter of one voice.
#[derive(Debug, Clone, Default)]
pub struct Shade {
    pan: f32,
    /// -1 (dark) to 1 (thin).
    tone: f32,
    to: (f32, f32),
    left: u32,
    started: bool,
    filters: [Svf; 2],
}

impl Shade {
    /// A note starts without pan and filter. A voice that is still `sounding` glides there.
    pub fn restart(&mut self, sounding: bool) {
        if sounding {
            self.to = (0.0, 0.0);
            self.left = GLIDE;
            self.started = true;
        } else {
            *self = Self::default();
        }
    }

    /// Moves to `note`; right after the note's start it is there at once.
    pub fn set(&mut self, note: NoteShade) {
        let share = |x: i8| f32::from(x.clamp(-100, 100)) / 100.0;
        self.to = (share(note.pan), share(note.tone));
        self.left = if self.started { GLIDE } else { 1 };
        self.started = true;
    }

    /// Whether the note is heard from one side.
    pub fn is_panned(&self) -> bool {
        self.pan != 0.0 || self.to.0 != 0.0
    }

    #[inline]
    fn tick(&mut self, sample_rate: f32) {
        if self.left == 0 {
            return;
        }
        let part = 1.0 / self.left as f32;
        let before = self.tone;
        self.pan += (self.to.0 - self.pan) * part;
        self.tone += (self.to.1 - self.tone) * part;
        self.left -= 1;
        if self.tone == before {
            return;
        }
        if before == 0.0 {
            self.filters.iter_mut().for_each(Svf::reset);
        }
        let (near, far) = if self.tone < 0.0 { LOWS } else { HIGHS };
        let cutoff = near * (far / near).powf(self.tone.abs());
        for f in &mut self.filters {
            f.set(cutoff, 0.2, sample_rate);
        }
    }

    fn mode(&self) -> FilterMode {
        if self.tone < 0.0 {
            FilterMode::LowPass
        } else {
            FilterMode::HighPass
        }
    }

    /// The voice's next sample with its pan and filter.
    #[inline]
    pub fn stereo(&mut self, [mut l, mut r]: [f32; 2], sample_rate: f32) -> [f32; 2] {
        self.tick(sample_rate);
        if self.tone != 0.0 {
            let mode = self.mode();
            let [a, b] = &mut self.filters;
            (l, r) = (a.process(l, mode), b.process(r, mode));
        }
        if self.pan == 0.0 {
            return [l, r];
        }
        [l * (1.0 - self.pan.max(0.0)), r * (1.0 + self.pan.min(0.0))]
    }

    /// Like [`Self::stereo`] with the filter only, for voices that share one speaker.
    #[inline]
    pub fn mono(&mut self, x: f32, sample_rate: f32) -> f32 {
        self.tick(sample_rate);
        if self.tone == 0.0 {
            return x;
        }
        let mode = self.mode();
        let [f, _] = &mut self.filters;
        f.process(x, mode)
    }
}
