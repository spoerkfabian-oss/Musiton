//! Metronome click (how it sounds: [`Click`]).

use crate::node::{AudioIo, AudioNode, Event, ProcessContext};
use crate::Click;

/// Accented click level.
const ACCENT_LEVEL: f32 = 0.5;
/// Normal click level.
const BEAT_LEVEL: f32 = 0.35;
/// Level of a click between the beats.
const OFFBEAT_LEVEL: f32 = 0.14;
/// Click length (seconds); after this the voice stops.
const CLICK_LEN: f32 = 0.05;

/// Plays a short sine "blip" on every beat while the transport runs and the metronome is on.
/// One mono output.
#[derive(Debug, Default)]
pub struct Metronome {
    sample_rate: f32,
    decay: f32,
    len: u32,
    phase: f32,
    inc: f32,
    env: f32,
    remaining: u32,
}

impl Metronome {
    /// New metronome (call `prepare` before use).
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a click on the `first` beat of a bar, on another one, or `between` two beats.
    pub(crate) fn trigger(&mut self, click: &Click, first: bool, between: bool) {
        let (accent_hz, beat_hz, fade) = click.sound.tone();
        let (hz, level) = match (first && click.accent, between) {
            (_, true) => (beat_hz, OFFBEAT_LEVEL),
            (true, _) => (accent_hz, ACCENT_LEVEL),
            _ => (beat_hz, BEAT_LEVEL),
        };
        self.decay = (-1.0 / (fade * self.sample_rate.max(1.0))).exp();
        self.phase = 0.0;
        self.inc = hz / self.sample_rate.max(1.0);
        self.env = level * click.level;
        self.remaining = self.len;
    }

    /// The next sample of the click (0 when none sounds).
    #[inline]
    pub(crate) fn next_sample(&mut self) -> f32 {
        if self.remaining == 0 {
            return 0.0;
        }
        self.remaining -= 1;
        let s = (self.phase * std::f32::consts::TAU).sin() * self.env;
        self.phase = (self.phase + self.inc).fract();
        self.env *= self.decay;
        s
    }
}

impl AudioNode for Metronome {
    fn num_inputs(&self) -> usize {
        0
    }

    fn num_outputs(&self) -> usize {
        1
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.len = (CLICK_LEN * sample_rate) as u32;
        self.remaining = 0;
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        let sr = f64::from(ctx.sample_rate);
        let click = ctx.metronome.unwrap_or_default();
        // Clicks per beat.
        let per_beat = if click.offbeats { 2 } else { 1 };
        // Beats are counted from the start of the current time signature (a bar start).
        let origin = ctx.meter.tick;
        let step = ctx.meter.sig.ticks_per_beat() / per_beat;
        let steps_per_bar = i64::from(ctx.meter.sig.num) * per_beat;
        let pos = ctx.sample_pos as i64;
        let active = ctx.playing && ctx.metronome.is_some() && step > 0;
        let step_sample = |k: i64| {
            ctx.tempo
                .tick_to_sample((origin + k * step) as f64, sr)
                .round() as i64
                - pos
        };

        // First beat whose (rounded) sample position is inside or after this block.
        let now = ctx.tempo.sample_to_tick(pos as f64, sr) - origin as f64;
        let mut k = (now / step.max(1) as f64).floor() as i64 - 1;
        let mut next = step_sample(k);
        while active && next < 0 {
            k += 1;
            next = step_sample(k);
        }

        let out = io.output(0);
        for (i, s) in out.iter_mut().enumerate() {
            while active && next == i as i64 {
                let first = k.rem_euclid(steps_per_bar) == 0;
                self.trigger(&click, first, k.rem_euclid(per_beat) != 0);
                k += 1;
                next = step_sample(k);
            }
            *s = self.next_sample();
        }
    }

    fn reset(&mut self) {
        self.remaining = 0;
    }
}
