//! Effect slot: runs an effect with a click-free bypass, and a lock-free analyzer tap.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use musiton_core::ids::ParamId;
use musiton_dsp::smooth::LinearRamp;

use crate::node::{AudioIo, AudioNode, Event, ParamInfo, ProcessContext};

/// Slot parameter: 1 = bypassed. (Effect parameters use ids below 100.)
pub const FX_BYPASS: ParamId = ParamId(200);
/// Bypass cross-fade time.
const BYPASS_MS: f32 = 10.0;
/// Below this level (−120 dB) a signal counts as silence.
pub(crate) const SILENCE: f32 = 1e-6;
/// How long input and output must stay silent before a sleeping effect stops.
pub(crate) const SLEEP_AFTER_SECS: f32 = 0.5;

/// Wraps an effect: inputs/outputs are the effect's; the first two outputs fade to the
/// first two inputs when bypassed. A fully bypassed effect is not processed. The bypassed
/// signal is delayed by the effect's latency, so bypassing keeps the timing that delay
/// compensation counts on.
///
/// Effects that allow it (`AudioNode::sleeps_in_silence`) sleep after half a second of
/// silence in and out (−120 dB): they output silence without being processed until sound
/// arrives again, which saves the CPU of quiet tracks and finished tails.
pub struct FxSlot {
    inner: Box<dyn AudioNode>,
    mix: LinearRamp,
    bypass_init: bool,
    /// The input delayed by the effect's latency (one ring per channel; empty = none).
    dry: [Vec<f32>; 2],
    dry_pos: usize,
    /// Samples a delaying effect still has to run unheard before the bypass fades out.
    warm_up: usize,
    /// Samples of silence (in and out) so far.
    quiet: usize,
    /// Silence needed before sleeping (0 = never sleeps).
    sleep_after: usize,
    asleep: bool,
    /// Receives the output (mono) for the device's live picture.
    tap: Option<Arc<Analyzer>>,
}

impl FxSlot {
    /// Slot for `inner`, initially bypassed or not.
    pub fn new(inner: Box<dyn AudioNode>, bypassed: bool) -> Self {
        Self {
            inner,
            mix: LinearRamp::new(if bypassed { 1.0 } else { 0.0 }, 1),
            bypass_init: bypassed,
            dry: [Vec::new(), Vec::new()],
            dry_pos: 0,
            warm_up: 0,
            quiet: 0,
            sleep_after: 0,
            asleep: false,
            tap: None,
        }
    }

    /// Also feeds the slot's output (mono) to `tap` (for a spectrum display).
    pub fn with_tap(mut self, tap: Arc<Analyzer>) -> Self {
        self.tap = Some(tap);
        self
    }

    /// Whether the effect is sleeping (for tests and meters).
    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    /// Whether only the dry signal is heard.
    fn is_bypassed(&self) -> bool {
        !self.mix.is_ramping() && self.mix.target() >= 1.0
    }

    fn feed_tap(&self, io: &mut AudioIo) {
        if let Some(tap) = &self.tap {
            for i in 0..io.frames() {
                let l = io.output(0).get(i).copied().unwrap_or(0.0);
                let r = io.output(1).get(i).copied().unwrap_or(l);
                tap.push(0.5 * (l + r));
            }
        }
    }

    /// Runs the effect unless it sleeps; keeps track of silence.
    fn run_inner(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        if self.sleep_after == 0 {
            self.inner.process(ctx, io, events);
            return;
        }
        let peak = |x: &[f32]| x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        let quiet_in = (0..io.num_inputs()).all(|ch| peak(io.input(ch)) < SILENCE);
        if self.asleep && quiet_in {
            for out in io.outputs() {
                out.fill(0.0);
            }
            self.inner.skip(ctx);
            return;
        }
        self.asleep = false;
        self.inner.process(ctx, io, events);
        let quiet_out = (0..io.num_outputs()).all(|ch| peak(io.output(ch)) < SILENCE);
        if quiet_in && quiet_out {
            self.quiet += io.frames();
            self.asleep = self.quiet >= self.sleep_after.max(self.inner.tail_frames());
        } else {
            self.quiet = 0;
        }
    }
}

impl AudioNode for FxSlot {
    fn profile_name(&self) -> &'static str {
        self.inner.profile_name()
    }

    fn num_inputs(&self) -> usize {
        self.inner.num_inputs()
    }

    fn num_outputs(&self) -> usize {
        self.inner.num_outputs()
    }

    fn prepare(&mut self, sample_rate: f32, max_block: usize) {
        self.mix = LinearRamp::with_time(
            if self.bypass_init { 1.0 } else { 0.0 },
            BYPASS_MS,
            sample_rate,
        );
        self.inner.prepare(sample_rate, max_block);
        self.sleep_after = if self.inner.sleeps_in_silence() {
            (SLEEP_AFTER_SECS * sample_rate) as usize
        } else {
            0
        };
        self.quiet = 0;
        self.asleep = false;
        let latency = self.inner.latency() as usize;
        self.dry = [vec![0.0; latency], vec![0.0; latency]];
        self.dry_pos = 0;
        self.warm_up = 0;
    }

    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let fully_bypassed = self.is_bypassed() && self.warm_up == 0;
        if !fully_bypassed {
            self.run_inner(ctx, io, events);
        }
        let active = self.mix.is_ramping() || self.mix.target() != 0.0;
        let len = self.dry[0].len();
        // While the effect sleeps, the delayed copy has been silent for longer than it lasts.
        if !active && (len == 0 || (self.asleep && self.quiet >= len)) {
            self.feed_tap(io);
            return;
        }
        let n = io.frames();
        for i in 0..n {
            let b = if self.warm_up > 0 {
                self.warm_up -= 1;
                if self.warm_up == 0 {
                    self.mix.set_target(0.0);
                }
                1.0
            } else if active {
                self.mix.next_value()
            } else {
                0.0
            };
            for ch in 0..2 {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                // Keep the delayed copy current even while the effect plays, so a bypass
                // starts from the right samples.
                let dry = match self.dry[ch].get_mut(self.dry_pos) {
                    Some(slot) if len > 0 => std::mem::replace(slot, x),
                    _ => x,
                };
                if !active {
                    continue;
                }
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = if fully_bypassed {
                        dry
                    } else {
                        *o * (1.0 - b) + dry * b
                    };
                }
            }
            if len > 0 {
                self.dry_pos = (self.dry_pos + 1) % len;
            }
        }
        self.feed_tap(io);
    }

    fn reset(&mut self) {
        self.inner.reset();
        self.quiet = 0;
        self.asleep = false;
        for d in &mut self.dry {
            d.fill(0.0);
        }
    }

    fn latency(&self) -> u32 {
        self.inner.latency()
    }

    fn params(&self) -> &[ParamInfo] {
        self.inner.params()
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        if id == FX_BYPASS {
            let on = value > 0.5;
            self.warm_up = 0;
            if !on && self.is_bypassed() && !self.dry[0].is_empty() {
                // The effect still holds the sound from before the bypass: let it come out
                // unheard first, or it would play and then jump to the present (a click).
                self.warm_up = self.dry[0].len();
            } else {
                self.mix.set_target(if on { 1.0 } else { 0.0 });
            }
        } else {
            self.inner.set_param(id, value);
        }
    }

    fn receive(
        &mut self,
        data: Box<dyn std::any::Any + Send>,
    ) -> Option<Box<dyn std::any::Any + Send>> {
        self.inner.receive(data)
    }
}

/// Size of the mono analyzer ring (power of two).
pub const ANALYZER_SIZE: usize = 4096;

/// The most recent samples of a signal, mono or stereo, written by the audio thread and
/// read by the UI for displays (lock-free; a torn read only affects one frame of the
/// display).
pub struct Analyzer {
    /// Mono, or the left channel.
    buf: Vec<AtomicU32>,
    /// The right channel (empty for a mono analyzer).
    right: Vec<AtomicU32>,
    write: AtomicUsize,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self {
            buf: ring(ANALYZER_SIZE),
            right: Vec::new(),
            write: AtomicUsize::new(0),
        }
    }
}

fn ring(size: usize) -> Vec<AtomicU32> {
    (0..size).map(|_| AtomicU32::new(0)).collect()
}

/// Sample `at` (counted from the start) in a ring of samples.
#[inline]
fn slot(ring: &[AtomicU32], at: usize) -> Option<&AtomicU32> {
    // A power of two: masking is cheap, and right when the count wraps around.
    ring.get(at & ring.len().wrapping_sub(1))
}

impl Analyzer {
    /// New shared mono analyzer of [`ANALYZER_SIZE`] samples.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// New shared stereo analyzer that keeps at least `size` samples per channel.
    pub fn stereo(size: usize) -> Arc<Self> {
        let size = size.next_power_of_two();
        Arc::new(Self {
            buf: ring(size),
            right: ring(size),
            write: AtomicUsize::new(0),
        })
    }

    /// Appends one sample (audio thread; the same on both channels of a stereo analyzer).
    #[inline]
    pub fn push(&self, x: f32) {
        self.push_stereo(x, x);
    }

    /// Appends one stereo sample (audio thread). A mono analyzer keeps the left channel.
    #[inline]
    pub fn push_stereo(&self, l: f32, r: f32) {
        let w = self.write.load(Ordering::Relaxed);
        for (ring, x) in [(&self.buf, l), (&self.right, r)] {
            if let Some(slot) = slot(ring, w) {
                slot.store(x.to_bits(), Ordering::Relaxed);
            }
        }
        self.write.store(w.wrapping_add(1), Ordering::Relaxed);
    }

    fn read(ring: &[AtomicU32], end: usize, n: usize) -> Vec<f32> {
        (0..n)
            .map(|k| {
                slot(ring, end.wrapping_sub(n - k))
                    .map_or(0.0, |s| f32::from_bits(s.load(Ordering::Relaxed)))
            })
            .collect()
    }

    /// The last `n` samples (mono, or the left channel), oldest first (UI thread).
    pub fn latest(&self, n: usize) -> Vec<f32> {
        let w = self.write.load(Ordering::Relaxed);
        Self::read(&self.buf, w, n.min(self.buf.len()))
    }

    /// The last `n` samples of both channels, oldest first, and how many samples have been
    /// written in total (UI thread). Both channels are read at the same position. A mono
    /// analyzer returns its channel twice.
    pub fn latest_stereo(&self, n: usize) -> ([Vec<f32>; 2], usize) {
        let w = self.write.load(Ordering::Relaxed);
        let n = n.min(self.buf.len());
        let left = Self::read(&self.buf, w, n);
        let right = if self.right.is_empty() {
            left.clone()
        } else {
            Self::read(&self.right, w, n)
        };
        ([left, right], w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzer_returns_latest_in_order() {
        let a = Analyzer::new();
        for i in 0..5000 {
            a.push(i as f32);
        }
        assert_eq!(a.latest(3), vec![4997.0, 4998.0, 4999.0]);
        assert_eq!(a.latest(10_000).len(), ANALYZER_SIZE);
        assert_eq!(a.latest_stereo(1), ([vec![4999.0], vec![4999.0]], 5000));
    }

    #[test]
    fn a_stereo_analyzer_keeps_both_channels_together() {
        let a = Analyzer::stereo(10_000);
        for i in 0..20_000 {
            a.push_stereo(i as f32, -(i as f32));
        }
        let ([l, r], end) = a.latest_stereo(16_384);
        assert_eq!((l.len(), end), (16_384, 20_000));
        assert_eq!((l[0], l[16_383]), (3_616.0, 19_999.0));
        assert!(l.iter().zip(&r).all(|(l, r)| *l == -*r));
        assert_eq!(a.latest(1), vec![19_999.0]);
    }

    /// An impulse through a slot whose effect delays by 10 frames comes out 10 frames
    /// late whether the effect plays or is bypassed.
    #[test]
    fn bypass_keeps_the_effects_latency() {
        use crate::nodes::LatencyDelay;
        use musiton_core::{MeterSegment, TempoMap};
        let tempo = TempoMap::default();
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames: 64,
            playing: true,
            sample_pos: 0,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: false,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        for bypassed in [false, true] {
            let mut slot = FxSlot::new(Box::new(LatencyDelay::new(10)), bypassed);
            slot.prepare(48_000.0, 64);
            let mut input = vec![0.0; 64];
            input[3] = 1.0;
            let ins = vec![input.clone(), input];
            let mut outs = vec![vec![0.0; 64]; 2];
            slot.process(&ctx, &mut AudioIo::new(&ins, &mut outs, 64), &[]);
            let at: Vec<usize> = (0..64).filter(|&i| outs[0][i] != 0.0).collect();
            assert_eq!(at, vec![13], "bypassed = {bypassed}");
        }
    }

    /// Switched on again after a bypass, a delaying effect does not play the sound it kept
    /// from before.
    #[test]
    fn switching_a_delaying_effect_on_again_plays_no_old_sound() {
        use crate::nodes::LatencyDelay;
        use musiton_core::{MeterSegment, TempoMap};
        let tempo = TempoMap::default();
        for block in [64, 7] {
            let mut slot = FxSlot::new(Box::new(LatencyDelay::new(100)), false);
            slot.prepare(48_000.0, block);
            let x = |i: usize| (i as f32 * 0.05).sin();
            let (off, on) = (640 / block, 1_920 / block);
            for k in 0..4_000 / block {
                if k == off || k == on {
                    slot.set_param(FX_BYPASS, if k == off { 1.0 } else { 0.0 });
                }
                let input: Vec<f32> = (0..block).map(|i| x(k * block + i)).collect();
                let ins = vec![input.clone(), input];
                let mut outs = vec![vec![0.0; block]; 2];
                let ctx = ProcessContext {
                    sample_rate: 48_000.0,
                    frames: block,
                    playing: true,
                    sample_pos: (k * block) as u64,
                    tempo: &tempo,
                    meter: MeterSegment::default(),
                    key: None,
                    metronome: false,
                    inputs: &[],
                    recording: false,
                    punch: None,
                    live_midi: &[],
                };
                slot.process(&ctx, &mut AudioIo::new(&ins, &mut outs, block), &[]);
                // Effect and bypass both play the input 100 samples late, all the time.
                for (i, y) in outs[0].iter().enumerate() {
                    if let Some(t) = (k * block + i).checked_sub(100) {
                        assert!((y - x(t)).abs() < 1e-5, "sample {}", k * block + i);
                    }
                }
            }
        }
    }

    /// A test effect that halves its input and counts how often it runs.
    struct Half(std::sync::Arc<AtomicUsize>);

    impl AudioNode for Half {
        fn num_inputs(&self) -> usize {
            2
        }
        fn num_outputs(&self) -> usize {
            2
        }
        fn prepare(&mut self, _: f32, _: usize) {}
        fn process(&mut self, _: &ProcessContext, io: &mut AudioIo, _: &[Event]) {
            self.0.fetch_add(1, Ordering::Relaxed);
            for ch in 0..2 {
                let x: Vec<f32> = io.input(ch).to_vec();
                for (o, v) in io.output(ch).iter_mut().zip(x) {
                    *o = v * 0.5;
                }
            }
        }
        fn reset(&mut self) {}
        fn sleeps_in_silence(&self) -> bool {
            true
        }
    }

    #[test]
    fn silent_effects_sleep_and_wake_with_the_next_sound() {
        use musiton_core::{MeterSegment, TempoMap};
        let tempo = TempoMap::default();
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames: 480,
            playing: true,
            sample_pos: 0,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: false,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        let runs = std::sync::Arc::new(AtomicUsize::new(0));
        let mut slot = FxSlot::new(Box::new(Half(runs.clone())), false);
        slot.prepare(48_000.0, 480);
        let silence = vec![vec![0.0; 480]; 2];
        let mut outs = vec![vec![1.0; 480]; 2];
        // Half a second is 50 blocks of 10 ms; after that the effect stops running.
        for _ in 0..100 {
            slot.process(&ctx, &mut AudioIo::new(&silence, &mut outs, 480), &[]);
        }
        assert!(slot.is_asleep());
        assert_eq!(runs.load(Ordering::Relaxed), 50);
        assert!(outs.iter().flatten().all(|v| *v == 0.0), "asleep = silence");
        let sound = vec![vec![0.5; 480]; 2];
        slot.process(&ctx, &mut AudioIo::new(&sound, &mut outs, 480), &[]);
        assert!(!slot.is_asleep());
        assert_eq!(runs.load(Ordering::Relaxed), 51);
        assert!(outs[0].iter().all(|v| (*v - 0.25).abs() < 1e-6));
    }
}
