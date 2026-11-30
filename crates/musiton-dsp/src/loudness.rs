//! Loudness of a finished render as ITU-R BS.1770-4 / EBU R 128 define it: integrated
//! loudness in LUFS (K-weighted, gated) and the true peak in dBTP (4× oversampled).

use std::f64::consts::PI;

/// Measured loudness of a render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Integrated loudness in LUFS; `None` when everything is below the −70 LUFS gate.
    pub integrated: Option<f64>,
    /// True peak in dBTP (`-inf` for silence).
    pub true_peak: f64,
}

/// A biquad in direct form I with f64 state.
#[derive(Clone, Copy)]
struct Stage {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Stage {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// The two K-weighting stages (high shelf, then high-pass) for `rate`, from the standard's
/// analog prototype so they fit any sample rate.
fn k_weighting(rate: f64) -> [Stage; 2] {
    let (f0, gain_db, q) = (
        1_681.974_450_955_533,
        3.999_843_853_973_347,
        0.707_175_236_955_419_6,
    );
    let k = (PI * f0 / rate).tan();
    let vh = 10f64.powf(gain_db / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Stage {
        b: [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        x: [0.0; 2],
        y: [0.0; 2],
    };
    let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let k = (PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Stage {
        b: [1.0, -2.0, 1.0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        x: [0.0; 2],
        y: [0.0; 2],
    };
    [shelf, high_pass]
}

/// Measures `channels` (left, right, … all weighted 1.0) at `rate`.
pub fn measure(channels: &[Vec<f32>], rate: f64) -> Loudness {
    Loudness {
        integrated: integrated(channels, rate),
        true_peak: true_peak(channels),
    }
}

fn integrated(channels: &[Vec<f32>], rate: f64) -> Option<f64> {
    let frames = channels.iter().map(Vec::len).max().unwrap_or(0);
    let block = (0.4 * rate).round() as usize;
    let hop = (0.1 * rate).round() as usize;
    if block == 0 || hop == 0 || frames < block {
        return None;
    }
    // Squared K-weighted samples summed over the channels, in 100 ms pieces.
    let mut energy = vec![0.0f64; frames];
    for ch in channels {
        let [mut shelf, mut high_pass] = k_weighting(rate);
        for (e, &x) in energy.iter_mut().zip(ch) {
            let y = high_pass.run(shelf.run(f64::from(x)));
            *e += y * y;
        }
    }
    let pieces: Vec<f64> = energy.chunks(hop).map(|c| c.iter().sum()).collect();
    let per_block = block / hop;
    let blocks: Vec<f64> = pieces
        .windows(per_block)
        .map(|w| w.iter().sum::<f64>() / (per_block * hop) as f64)
        .collect();
    let lufs = |z: f64| -0.691 + 10.0 * z.log10();
    let above = |gate: f64| -> Vec<f64> {
        blocks
            .iter()
            .copied()
            .filter(|&z| z > 0.0 && lufs(z) > gate)
            .collect()
    };
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let loud = above(-70.0);
    if loud.is_empty() {
        return None;
    }
    let relative = lufs(mean(&loud)) - 10.0;
    let gated = above(relative);
    (!gated.is_empty()).then(|| lufs(mean(&gated)))
}

/// Taps on each side of an interpolated point.
const TP_TAPS: i64 = 8;

fn true_peak(channels: &[Vec<f32>]) -> f64 {
    // Windowed-sinc interpolation at the three points between two samples.
    let phases: Vec<Vec<f64>> = (1..4)
        .map(|p| {
            let frac = f64::from(p) / 4.0;
            let taps: Vec<f64> = (-TP_TAPS + 1..=TP_TAPS)
                .map(|k| {
                    let t = k as f64 - frac;
                    let sinc = if t.abs() < 1e-12 {
                        1.0
                    } else {
                        (PI * t).sin() / (PI * t)
                    };
                    let w = 0.5 + 0.5 * (PI * t / TP_TAPS as f64).cos();
                    sinc * w
                })
                .collect();
            let sum: f64 = taps.iter().sum();
            taps.into_iter().map(|t| t / sum).collect()
        })
        .collect();
    let mut peak = 0.0f64;
    for ch in channels {
        let at = |i: i64| ch.get(usize::try_from(i).ok()?).map(|&x| f64::from(x));
        for i in 0..ch.len() as i64 {
            peak = peak.max(at(i).unwrap_or(0.0).abs());
            for taps in &phases {
                let v: f64 = taps
                    .iter()
                    .zip(-TP_TAPS + 1..=TP_TAPS)
                    .map(|(h, k)| h * at(i + k).unwrap_or(0.0))
                    .sum();
                peak = peak.max(v.abs());
            }
        }
    }
    20.0 * peak.log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f32, hz: f32, rate: f32, secs: f32, phase: f32) -> Vec<f32> {
        (0..(rate * secs) as usize)
            .map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / rate + phase).sin())
            .collect()
    }

    #[test]
    fn a_full_scale_sine_in_both_channels_is_0_lufs() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let s = sine(1.0, 997.0, rate, 5.0, 0.0);
            let l = measure(&[s.clone(), s], f64::from(rate));
            let lufs = l.integrated.unwrap();
            assert!(lufs.abs() < 0.1, "{rate}: {lufs}");
            let s = sine(0.1, 997.0, rate, 5.0, 0.0);
            let lufs = measure(&[s.clone(), s], f64::from(rate))
                .integrated
                .unwrap();
            assert!((lufs + 20.0).abs() < 0.1, "{rate}: {lufs}");
        }
    }

    #[test]
    fn quiet_parts_are_gated_out() {
        let rate = 48_000.0;
        let mut s = sine(0.1, 997.0, rate, 5.0, 0.0);
        s.extend(vec![0.0; 48_000 * 20]);
        let lufs = measure(&[s.clone(), s], 48_000.0).integrated.unwrap();
        assert!((lufs + 20.0).abs() < 0.2, "{lufs}");
        assert_eq!(measure(&[vec![0.0; 96_000]], 48_000.0).integrated, None);
    }

    #[test]
    fn true_peak_finds_peaks_between_samples() {
        // A quarter-rate sine sampled at 45°: every sample is ±0.707, the wave reaches 1.
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let s: Vec<f32> = (0..48_000)
            .map(|i| if i % 4 < 2 { h } else { -h })
            .collect();
        let tp = measure(&[s], 48_000.0).true_peak;
        assert!(tp > -0.5 && tp < 0.3, "{tp}");
        let s = sine(0.5, 997.0, 48_000.0, 1.0, 0.0);
        assert!((measure(&[s], 48_000.0).true_peak + 6.02).abs() < 0.1);
    }
}
