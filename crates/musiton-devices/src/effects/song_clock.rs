//! Song position in beats for tempo-synced effects.

use musiton_core::{TempoMap, PPQ};
use musiton_engine::node::ProcessContext;

/// Samples between two reads of the tempo map. They sit at absolute multiples of this
/// (not at block starts), so a tempo ramp sounds the same at any block size.
const STEP: u64 = 32;

/// Counts beats (quarter notes): while the song plays from the start of the current time
/// signature (a bar start), while it is stopped on from where it was, at the tempo there.
#[derive(Debug, Default)]
pub(crate) struct SongClock {
    /// Position while stopped.
    free: f64,
}

impl SongClock {
    /// The beats of the block of `frames` samples that `ctx` describes.
    pub(crate) fn block<'a>(&mut self, ctx: &ProcessContext<'a>, frames: usize) -> Beats<'a> {
        let sample_rate = f64::from(ctx.sample_rate);
        let mut beats = Beats {
            tempo: ctx.tempo,
            sample_rate,
            origin: ctx.meter.tick as f64,
            pos: ctx.sample_pos,
            grid: None,
            cell: u64::MAX,
            from: 0.0,
            step: 0.0,
        };
        if ctx.playing {
            self.free = beats.at(frames);
        } else {
            let tick = ctx.tempo.sample_to_tick(ctx.sample_pos as f64, sample_rate);
            let step = ctx.tempo.bpm_at(tick) / 60.0 / sample_rate;
            beats.grid = Some((self.free, step));
            self.free += step * frames as f64;
        }
        beats
    }

    /// Back to beat 0.
    pub(crate) fn reset(&mut self) {
        self.free = 0.0;
    }
}

/// The song position of each sample of one block, in beats.
#[derive(Debug)]
pub(crate) struct Beats<'a> {
    tempo: &'a TempoMap,
    sample_rate: f64,
    /// Start of the current time signature (ticks).
    origin: f64,
    /// Song position of the block's first sample.
    pos: u64,
    /// While stopped: beat of the first sample and beats per sample.
    grid: Option<(f64, f64)>,
    /// The stretch of [`STEP`] samples read last: its number, first beat, beats per sample.
    cell: u64,
    from: f64,
    step: f64,
}

impl Beats<'_> {
    /// Beat of sample `i` of the block.
    #[inline]
    pub(crate) fn at(&mut self, i: usize) -> f64 {
        if let Some((start, step)) = self.grid {
            return start + step * i as f64;
        }
        let pos = self.pos + i as u64;
        let cell = pos / STEP;
        if cell != self.cell {
            let beat = |sample: u64| {
                let tick = self.tempo.sample_to_tick(sample as f64, self.sample_rate);
                (tick - self.origin) / PPQ as f64
            };
            self.from = beat(cell * STEP);
            self.step = (beat((cell + 1) * STEP) - self.from) / STEP as f64;
            self.cell = cell;
        }
        self.from + self.step * (pos % STEP) as f64
    }

    /// Samples from beat `from` to beat `to`, along the tempo curve.
    pub(crate) fn samples(&self, from: f64, to: f64) -> f64 {
        if let Some((_, step)) = self.grid {
            return (to - from) / step.max(1e-9);
        }
        let sample = |beat: f64| {
            let tick = self.origin + beat * PPQ as f64;
            self.tempo.tick_to_sample(tick, self.sample_rate)
        };
        sample(to) - sample(from)
    }

    /// Beats per sample where [`Self::at`] was asked last.
    pub(crate) fn per_sample(&self) -> f64 {
        self.grid.map_or(self.step, |(_, step)| step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{MeterSegment, TempoPoint, Tick, TimeSig};

    fn beats(tempo: &TempoMap, playing: bool, from: u64, frames: usize, block: usize) -> Vec<f64> {
        let mut clock = SongClock::default();
        let mut out = Vec::new();
        while out.len() < frames {
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: block,
                playing,
                sample_pos: if playing {
                    from + out.len() as u64
                } else {
                    from
                },
                tempo,
                meter: MeterSegment {
                    tick: 4 * PPQ,
                    bar: 1,
                    sig: TimeSig::new(3, 4),
                },
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            let mut b = clock.block(&ctx, block);
            out.extend((0..block).map(|i| b.at(i)));
        }
        out.truncate(frames);
        out
    }

    #[test]
    fn beats_count_from_the_time_signature_and_ignore_the_block_size() {
        let mut ramp = TempoPoint::step(Tick(4 * PPQ), 90.0);
        ramp.ramp = true;
        let end = TempoPoint::step(Tick(8 * PPQ), 170.0);
        let tempo = TempoMap::from_points(vec![TempoPoint::step(Tick(0), 120.0), ramp, end]);
        // Four beats at 120 BPM: the 3/4 part starts at 2 s.
        let a = beats(&tempo, true, 96_000, 60_000, 256);
        assert!(a[0].abs() < 1e-6, "{}", a[0]);
        for block in [61, 1] {
            assert_eq!(
                a,
                beats(&tempo, true, 96_000, 60_000, block),
                "block {block}"
            );
        }
        for (i, b) in a.iter().enumerate().step_by(997) {
            let tick = tempo.sample_to_tick(96_000.0 + i as f64, 48_000.0);
            let exact = tick / PPQ as f64 - 4.0;
            assert!((b - exact).abs() < 1e-5, "sample {i}: {b} vs {exact}");
        }
    }

    #[test]
    fn it_runs_on_at_the_song_tempo_while_stopped() {
        let tempo = TempoMap::constant(120.0);
        let x = beats(&tempo, false, 0, 48_001, 256);
        assert_eq!(x[0], 0.0);
        assert!((x[48_000] - 2.0).abs() < 1e-9);
    }
}
