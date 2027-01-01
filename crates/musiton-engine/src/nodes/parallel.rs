//! The two ends of parallel effect paths (`musiton_core::parallel`): [`BandSplit`] offers
//! the sound and its lows, mids and highs to the paths, [`PathMix`] adds the paths up again.

use musiton_core::ids::ParamId;
use musiton_core::parallel::{id, PARAMS, SILENT_DB, SLOTS};
use musiton_dsp::crossover::ThreeBands;
use musiton_dsp::smooth::{LinearRamp, OnePole};

use super::FX_BYPASS;
use crate::node::{AudioIo, AudioNode, Event, ParamInfo, ProcessContext};

/// Smoothing time of every change.
const SMOOTH_MS: f32 = 20.0;

/// The first output channel of [`BandSplit`] for what a path hears (0 = everything,
/// 1 = lows, 2 = mids, 3 = highs).
pub fn band_output(hears: usize) -> usize {
    2 * hears.min(3)
}

fn default_of(id: u64) -> f32 {
    PARAMS.get(id as usize).map_or(0.0, |p| p.default)
}

/// Splits a stereo signal into lows, mids and highs. Outputs 0/1 are the whole signal with
/// the phase the bands add up to, so paths that hear everything and paths that hear a band
/// fit together.
#[derive(Debug)]
pub struct BandSplit {
    sample_rate: f32,
    freqs: [OnePole; 2],
    /// Frequencies the filters are set to.
    set: [f32; 2],
    bands: [ThreeBands; 2],
}

impl Default for BandSplit {
    fn default() -> Self {
        let freqs = [id::LOW_SPLIT, id::HIGH_SPLIT];
        Self {
            sample_rate: 48_000.0,
            freqs: freqs.map(|i| OnePole::new(default_of(i), SMOOTH_MS, 48_000.0)),
            set: [0.0; 2],
            bands: Default::default(),
        }
    }
}

impl AudioNode for BandSplit {
    fn num_inputs(&self) -> usize {
        2
    }

    fn num_outputs(&self) -> usize {
        8
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        self.sample_rate = sample_rate;
        self.freqs = self
            .freqs
            .map(|f| OnePole::new(f.target(), SMOOTH_MS, sample_rate));
        self.set = [0.0; 2];
        self.reset();
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        for i in 0..io.frames() {
            let [low, high] = &mut self.freqs;
            let freqs = [low.next_value(), high.next_value()];
            if freqs != self.set {
                self.set = freqs;
                let [left, right] = &mut self.bands;
                left.set(freqs, self.sample_rate);
                right.set_like(left);
            }
            for (ch, bands) in self.bands.iter_mut().enumerate() {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                let [low, mid, high] = bands.process(x);
                for (pair, y) in [low + mid + high, low, mid, high].into_iter().enumerate() {
                    if let Some(o) = io.output(2 * pair + ch).get_mut(i) {
                        *o = y;
                    }
                }
            }
        }
    }

    fn reset(&mut self) {
        self.bands.iter_mut().for_each(ThreeBands::reset);
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        let [low, high] = &mut self.freqs;
        match id.0 {
            id::LOW_SPLIT => low.set(value),
            id::HIGH_SPLIT => high.set(value),
            _ => {}
        }
    }
}

/// One path as [`PathMix`] mixes it.
#[derive(Debug)]
struct Path {
    slot: u8,
    level_db: f32,
    pan: f32,
    mute: bool,
    solo: bool,
    /// Gain of the left and the right channel.
    gains: [LinearRamp; 2],
}

impl Path {
    /// The gains its settings ask for; `soloed` = some path is soloed.
    fn wanted(&self, soloed: bool) -> [f32; 2] {
        if self.mute || (soloed && !self.solo) || self.level_db <= SILENT_DB {
            return [0.0; 2];
        }
        let gain = musiton_core::units::db_to_gain(self.level_db);
        // A balance: in the centre a path goes through unchanged.
        [1.0 - self.pan, 1.0 + self.pan].map(|side| gain * side.clamp(0.0, 1.0))
    }
}

/// Adds up the paths of a parallel device. Inputs 0/1 are the sound before the paths, which
/// is heard alone while the device is bypassed; then come two inputs per path. All of them
/// have to arrive equally late.
#[derive(Debug)]
pub struct PathMix {
    paths: Vec<Path>,
    /// 1 = bypassed.
    bypass: LinearRamp,
}

impl PathMix {
    /// A mixer for the paths in `slots`, with the values of `params`.
    pub fn new(slots: &[u8], params: &[(u64, f32)]) -> Self {
        let path = |&slot: &u8| Path {
            slot,
            level_db: default_of(id::level(slot)),
            pan: 0.0,
            mute: false,
            solo: false,
            gains: [LinearRamp::new(0.0, 1), LinearRamp::new(0.0, 1)],
        };
        let slots = slots.iter().take(SLOTS);
        let mut mix = Self {
            paths: slots.map(path).collect(),
            bypass: LinearRamp::new(0.0, 1),
        };
        for &(id, value) in params {
            mix.set_param(ParamId(id), value);
        }
        mix.aim();
        mix
    }

    fn aim(&mut self) {
        let soloed = self.paths.iter().any(|p| p.solo);
        for p in &mut self.paths {
            let wanted = p.wanted(soloed);
            for (ramp, gain) in p.gains.iter_mut().zip(wanted) {
                ramp.set_target(gain);
            }
        }
    }
}

impl AudioNode for PathMix {
    fn num_inputs(&self) -> usize {
        2 + 2 * self.paths.len()
    }

    fn num_outputs(&self) -> usize {
        2
    }

    fn prepare(&mut self, sample_rate: f32, _max_block: usize) {
        let fresh = |r: &LinearRamp| LinearRamp::with_time(r.target(), SMOOTH_MS, sample_rate);
        self.bypass = fresh(&self.bypass);
        for p in &mut self.paths {
            p.gains = [fresh(&p.gains[0]), fresh(&p.gains[1])];
        }
    }

    fn process(&mut self, _ctx: &ProcessContext, io: &mut AudioIo, _events: &[Event]) {
        for i in 0..io.frames() {
            let dry = self.bypass.next_value();
            let mut sum = [0.0_f32; 2];
            for (n, p) in self.paths.iter_mut().enumerate() {
                for (ch, ramp) in p.gains.iter_mut().enumerate() {
                    let x = io.input(2 + 2 * n + ch).get(i).copied().unwrap_or(0.0);
                    sum[ch] += x * ramp.next_value();
                }
            }
            for (ch, wet) in sum.into_iter().enumerate() {
                let x = io.input(ch).get(i).copied().unwrap_or(0.0);
                if let Some(o) = io.output(ch).get_mut(i) {
                    *o = if dry == 0.0 {
                        wet
                    } else {
                        wet * (1.0 - dry) + x * dry
                    };
                }
            }
        }
    }

    fn reset(&mut self) {}

    fn params(&self) -> &[ParamInfo] {
        &PARAMS
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        if id == FX_BYPASS {
            self.bypass.set_target(if value > 0.5 { 1.0 } else { 0.0 });
            return;
        }
        let Some(slot) = id::slot_of(id.0) else {
            return;
        };
        let Some(p) = self.paths.iter_mut().find(|p| p.slot == slot) else {
            return;
        };
        match id.0 {
            x if x == id::level(slot) => p.level_db = value,
            x if x == id::pan(slot) => p.pan = value.clamp(-1.0, 1.0),
            x if x == id::mute(slot) => p.mute = value > 0.5,
            x if x == id::solo(slot) => p.solo = value > 0.5,
            _ => return,
        }
        self.aim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{MeterSegment, TempoMap};

    const FRAMES: usize = 4_800;

    /// Runs `node` over `input`, in blocks of 256.
    fn run(node: &mut dyn AudioNode, input: &[Vec<f32>]) -> Vec<Vec<f32>> {
        let tempo = TempoMap::default();
        let mut out = vec![Vec::new(); node.num_outputs()];
        for at in (0..FRAMES).step_by(256) {
            let n = 256.min(FRAMES - at);
            let ins: Vec<Vec<f32>> = input.iter().map(|x| x[at..at + n].to_vec()).collect();
            let mut outs = vec![vec![0.0; n]; out.len()];
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: n,
                playing: true,
                sample_pos: at as u64,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            node.process(&ctx, &mut AudioIo::new(&ins, &mut outs, n), &[]);
            for (o, b) in out.iter_mut().zip(outs) {
                o.extend(b);
            }
        }
        out
    }

    fn sine(hz: f32, amp: f32) -> Vec<f32> {
        let step = hz / 48_000.0 * std::f32::consts::TAU;
        (0..FRAMES).map(|i| amp * (i as f32 * step).sin()).collect()
    }

    /// Dry 0.25, path 0: 0.5 on both sides, path 3: 0.1 left and 0.2 right.
    fn inputs() -> Vec<Vec<f32>> {
        [0.25, 0.25, 0.5, 0.5, 0.1, 0.2]
            .map(|v| vec![v; FRAMES])
            .to_vec()
    }

    /// Where the mixer settles with `params`.
    fn settled(params: &[(u64, f32)]) -> [f32; 2] {
        let mut mix = PathMix::new(&[0, 3], params);
        mix.prepare(48_000.0, 256);
        let out = run(&mut mix, &inputs());
        [0, 1].map(|ch| out[ch][FRAMES - 1])
    }

    fn near(a: [f32; 2], b: [f32; 2]) {
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-4, "{a:?} instead of {b:?}");
        }
    }

    #[test]
    fn the_paths_add_up_with_their_level_pan_mute_and_solo() {
        near(settled(&[(id::level(0), 0.0)]), [0.6, 0.7]);
        near(settled(&[(id::level(3), 20.0)]), [1.5, 2.5]);
        near(settled(&[(id::level(0), SILENT_DB)]), [0.1, 0.2]);
        near(settled(&[(id::pan(0), 1.0)]), [0.1, 0.7]);
        near(settled(&[(id::pan(0), -0.5)]), [0.6, 0.45]);
        near(settled(&[(id::mute(3), 1.0)]), [0.5, 0.5]);
        near(settled(&[(id::solo(3), 1.0)]), [0.1, 0.2]);
        // Mute wins over solo; a path that is not there cannot solo.
        near(
            settled(&[(id::solo(3), 1.0), (id::mute(3), 1.0)]),
            [0.0, 0.0],
        );
        near(settled(&[(id::solo(7), 1.0)]), [0.6, 0.7]);
        near(settled(&[(FX_BYPASS.0, 1.0)]), [0.25, 0.25]);
    }

    #[test]
    fn a_single_path_at_zero_db_changes_nothing_and_starts_at_once() {
        let x = sine(330.0, 0.7);
        let silent = vec![0.0; FRAMES];
        let mut mix = PathMix::new(&[2], &[(id::level(2), 0.0)]);
        mix.prepare(48_000.0, 256);
        let out = run(&mut mix, &[silent.clone(), silent, x.clone(), x.clone()]);
        assert_eq!(out[0], x);
        assert_eq!(out[1], x);
    }

    #[test]
    fn changes_do_not_click() {
        let mut mix = PathMix::new(&[0, 3], &[(id::level(0), 0.0)]);
        mix.prepare(48_000.0, 256);
        let mut last = run(&mut mix, &inputs())[0][FRAMES - 1];
        for (id, value) in [(FX_BYPASS.0, 1.0), (FX_BYPASS.0, 0.0), (id::mute(0), 1.0)] {
            mix.set_param(ParamId(id), value);
            for y in &run(&mut mix, &inputs())[0] {
                assert!((y - last).abs() < 0.002, "{last} to {y}");
                last = *y;
            }
        }
    }

    #[test]
    fn the_bands_hold_their_part_and_add_up_to_the_whole() {
        let mut split = BandSplit::default();
        split.prepare(48_000.0, 256);
        let mixed: Vec<f32> = sine(50.0, 0.3)
            .iter()
            .zip(sine(9_000.0, 0.3))
            .map(|(a, b)| a + b)
            .collect();
        let out = run(&mut split, &[mixed.clone(), mixed]);
        assert_eq!(out.len(), 8);
        for ch in 0..2 {
            for (i, whole) in out[ch].iter().enumerate() {
                let sum = out[2 + ch][i] + out[4 + ch][i] + out[6 + ch][i];
                assert!((sum - whole).abs() < 1e-5);
            }
        }
        let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
        let part = |hears: usize| rms(&out[band_output(hears)][FRAMES / 2..]);
        assert!((part(1) - 0.212).abs() < 0.02, "lows {}", part(1));
        assert!(part(2) < 0.02, "mids {}", part(2));
        assert!((part(3) - 0.212).abs() < 0.02, "highs {}", part(3));
    }
}
