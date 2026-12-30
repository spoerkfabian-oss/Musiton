//! Pan and filter of single notes, behind the voice of any instrument.

use musiton_core::shade::NoteShade;
use musiton_dsp::filter::{FilterMode, Svf};

/// Samples a sounding voice fades from its old pan and filter to the new ones.
const FADE: u32 = 64;
/// Cutoff (Hz) of the low-pass just below the middle and at its darkest.
const LOWS: (f32, f32) = (20_000.0, 150.0);
/// Cutoff (Hz) of the high-pass just above the middle and at its thinnest.
const HIGHS: (f32, f32) = (20.0, 6_000.0);

/// One pan and filter setting with the state of its filters.
#[derive(Debug, Clone, Default)]
struct Look {
    /// -1 (left) to 1 (right).
    pan: f32,
    /// -1 (dark) to 1 (thin).
    tone: f32,
    /// The filters have their cutoff.
    ready: bool,
    filters: [Svf; 2],
}

impl Look {
    fn new(note: NoteShade) -> Self {
        let note = note.clamped();
        Self {
            pan: f32::from(note.pan) / 100.0,
            tone: f32::from(note.tone) / 100.0,
            ..Self::default()
        }
    }

    fn is_plain(&self) -> bool {
        self.pan == 0.0 && self.tone == 0.0
    }

    fn prepare(&mut self, sample_rate: f32) {
        if self.ready {
            return;
        }
        self.ready = true;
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

    #[inline]
    fn stereo(&mut self, [mut l, mut r]: [f32; 2], sample_rate: f32) -> [f32; 2] {
        if self.tone != 0.0 {
            self.prepare(sample_rate);
            let mode = self.mode();
            let [a, b] = &mut self.filters;
            (l, r) = (a.process(l, mode), b.process(r, mode));
        }
        if self.pan == 0.0 {
            return [l, r];
        }
        [l * (1.0 - self.pan.max(0.0)), r * (1.0 + self.pan.min(0.0))]
    }

    #[inline]
    fn mono(&mut self, x: f32, sample_rate: f32) -> f32 {
        if self.tone == 0.0 {
            return x;
        }
        self.prepare(sample_rate);
        let mode = self.mode();
        let [f, _] = &mut self.filters;
        f.process(x, mode)
    }
}

/// The pan and filter of one voice.
#[derive(Debug, Clone, Default)]
pub struct Shade {
    now: Look,
    /// What it sounded like before, for `fade` more samples.
    before: Look,
    fade: u32,
    /// The voice has been heard since it started.
    heard: bool,
}

impl Shade {
    /// A note starts without pan and filter. A voice that is still `sounding` fades there.
    pub fn restart(&mut self, sounding: bool) {
        if sounding {
            self.heard = true;
            self.change(Look::default());
        } else {
            *self = Self::default();
        }
    }

    /// Changes to `note`: at once right after the note's start, else in a short fade.
    pub fn set(&mut self, note: NoteShade) {
        self.change(Look::new(note));
    }

    fn change(&mut self, to: Look) {
        let old = std::mem::replace(&mut self.now, to);
        if self.heard && self.fade == 0 {
            self.before = old;
            self.fade = FADE;
        }
    }

    /// Whether the note is heard more from one side.
    pub fn is_panned(&self) -> bool {
        self.now.pan != 0.0 || (self.fade > 0 && self.before.pan != 0.0)
    }

    /// Share of the old sound in the next sample, if it still has one.
    #[inline]
    fn next_fade(&mut self) -> Option<f32> {
        self.heard = true;
        if self.fade == 0 {
            return None;
        }
        let share = self.fade as f32 / FADE as f32;
        self.fade -= 1;
        (!self.now.is_plain() || !self.before.is_plain()).then_some(share)
    }

    /// The voice's next sample with its pan and filter.
    #[inline]
    pub fn stereo(&mut self, x: [f32; 2], sample_rate: f32) -> [f32; 2] {
        let fade = self.next_fade();
        let [l, r] = self.now.stereo(x, sample_rate);
        let Some(share) = fade else {
            return [l, r];
        };
        let [a, b] = self.before.stereo(x, sample_rate);
        [l + (a - l) * share, r + (b - r) * share]
    }

    /// Like [`Self::stereo`] with the filter only, for voices that share one speaker.
    #[inline]
    pub fn mono(&mut self, x: f32, sample_rate: f32) -> f32 {
        let fade = self.next_fade();
        let y = self.now.mono(x, sample_rate);
        match fade {
            Some(share) => y + (self.before.mono(x, sample_rate) - y) * share,
            None => y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_while_the_note_sounds_does_not_click() {
        let looks = [(0, 100), (0, -100), (100, 60), (0, 0), (-100, 0)];
        for (pan, tone) in looks {
            for (pan2, tone2) in looks {
                let mut s = Shade::default();
                s.set(NoteShade { pan, tone });
                let mut last = [0.0_f32; 2];
                let mut step = 0.0_f32;
                for i in 0..2_000 {
                    if i == 1_111 {
                        s.restart(true);
                        s.set(NoteShade {
                            pan: pan2,
                            tone: tone2,
                        });
                    }
                    let x = (i as f32 * 100.0 / 48_000.0 * std::f32::consts::TAU).sin();
                    let y = s.stereo([x, x], 48_000.0);
                    for (a, b) in y.iter().zip(&last) {
                        step = step.max((a - b).abs());
                    }
                    last = y;
                }
                // The sine itself moves by 0.013, a full fade by 1/64 more.
                assert!(step < 0.035, "{pan} {tone} to {pan2} {tone2}: {step}");
            }
        }
    }
}
