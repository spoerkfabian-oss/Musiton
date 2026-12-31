//! Small radix-2 FFT for spectrum displays and convolution.

use std::f32::consts::TAU;

/// cos and sin of the angles −2πk/n for k < n/2: all an FFT of length `n` needs.
fn twiddles(n: usize) -> Vec<(f32, f32)> {
    (0..n / 2)
        .map(|k| {
            let (s, c) = (-TAU * k as f32 / n as f32).sin_cos();
            (c, s)
        })
        .collect()
}

/// In-place FFT of `re` + i·`im` (both of the same power-of-two length).
fn fft(re: &mut [f32], im: &mut [f32], twiddles: &[(f32, f32)]) {
    let n = re.len();
    // Bit reversal.
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        for (re, im) in re.chunks_exact_mut(len).zip(im.chunks_exact_mut(len)) {
            let (re_a, re_b) = re.split_at_mut(half);
            let (im_a, im_b) = im.split_at_mut(half);
            let turns = twiddles.iter().step_by(n / len);
            for ((((ra, rb), ia), ib), (c, s)) in
                re_a.iter_mut().zip(re_b).zip(im_a).zip(im_b).zip(turns)
            {
                let tr = *rb * c - *ib * s;
                let ti = *rb * s + *ib * c;
                *rb = *ra - tr;
                *ib = *ia - ti;
                *ra += tr;
                *ia += ti;
            }
        }
        len *= 2;
    }
}

/// An FFT of one length with its tables (made off the audio thread, then allocation-free).
#[derive(Debug, Clone)]
pub struct Fft {
    turns: Vec<(f32, f32)>,
}

impl Fft {
    /// For `n` points (rounded up to a power of two, at least 2).
    pub fn new(n: usize) -> Self {
        Self {
            turns: twiddles(n.max(2).next_power_of_two()),
        }
    }

    /// In-place FFT of `re` + i·`im`. Swapping the two gives the inverse, `n` times as large.
    /// Does nothing when they are not as long as the FFT.
    pub fn run(&self, re: &mut [f32], im: &mut [f32]) {
        let n = 2 * self.turns.len();
        if re.len() == n && im.len() == n {
            fft(re, im, &self.turns);
        }
    }
}

/// `x` faded in and out with a Hann window; `twiddles` hold its cosines (the second half
/// is the first one negated).
fn hann(x: &[f32], twiddles: &[(f32, f32)]) -> Vec<f32> {
    let cos = twiddles.iter().map(|t| t.0);
    let cos = cos.clone().chain(cos.map(|c| -c));
    x.iter()
        .zip(cos)
        .map(|(s, c)| s * (0.5 - 0.5 * c))
        .collect()
}

/// Magnitudes (linear) of the first half of the spectrum of `x` (length = power of two),
/// Hann-windowed and normalized so a full-scale sine reads ≈ 1.
pub fn magnitude_spectrum(x: &[f32]) -> Vec<f32> {
    if x.len() < 2 || !x.len().is_power_of_two() {
        return Vec::new();
    }
    let mut plan = Spectrum::new(x.len());
    plan.magnitudes(x);
    plan.out
}

/// [`magnitude_spectrum`] for many blocks of one length: keeps its tables and buffers.
#[derive(Debug, Clone)]
pub struct Spectrum {
    turns: Vec<(f32, f32)>,
    re: Vec<f32>,
    im: Vec<f32>,
    out: Vec<f32>,
}

impl Spectrum {
    /// For blocks of `n` samples (rounded up to a power of two, at least 2).
    pub fn new(n: usize) -> Self {
        let n = n.max(2).next_power_of_two();
        Self {
            turns: twiddles(n),
            re: vec![0.0; n],
            im: vec![0.0; n],
            out: vec![0.0; n / 2],
        }
    }

    /// Block length.
    pub fn block(&self) -> usize {
        self.re.len()
    }

    /// The magnitudes of `x`; a shorter block is filled up with silence.
    pub fn magnitudes(&mut self, x: &[f32]) -> &[f32] {
        let n = self.re.len();
        let cos = self.turns.iter().map(|t| t.0);
        let cos = cos.clone().chain(cos.map(|c| -c));
        let padded = x.iter().copied().chain(std::iter::repeat(0.0));
        for ((re, s), c) in self.re.iter_mut().zip(padded).zip(cos) {
            *re = s * (0.5 - 0.5 * c);
        }
        self.im.fill(0.0);
        fft(&mut self.re, &mut self.im, &self.turns);
        for ((out, re), im) in self.out.iter_mut().zip(&self.re).zip(&self.im) {
            *out = (re * re + im * im).sqrt() * 4.0 / n as f32;
        }
        &self.out
    }
}

/// Like [`magnitude_spectrum`] for a stereo signal, at the cost of one FFT: the average
/// power of both channels, so sound that is out of phase does not vanish.
pub fn stereo_spectrum(left: &[f32], right: &[f32]) -> Vec<f32> {
    let n = left.len();
    if n < 2 || !n.is_power_of_two() || right.len() != n {
        return Vec::new();
    }
    let turns = twiddles(n);
    let mut re = hann(left, &turns);
    let mut im = hann(right, &turns);
    fft(&mut re, &mut im, &turns);
    // With Z = FFT(left + i·right): |L|² + |R|² = (|Z(k)|² + |Z(−k)|²) / 2.
    let power = |k: usize| re[k] * re[k] + im[k] * im[k];
    (0..n / 2)
        .map(|k| (0.25 * (power(k) + power((n - k) % n))).sqrt() * 4.0 / n as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_shows_up_in_its_bin() {
        let n = 2048;
        let bin = 100;
        let x: Vec<f32> = (0..n)
            .map(|i| (std::f32::consts::TAU * bin as f32 * i as f32 / n as f32).sin())
            .collect();
        let m = magnitude_spectrum(&x);
        assert_eq!(m.len(), n / 2);
        let peak = m
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        assert_eq!(peak, bin);
        assert!((m[bin] - 1.0).abs() < 0.05, "{}", m[bin]);
        assert!(magnitude_spectrum(&[0.0; 3]).is_empty());
    }

    #[test]
    fn stereo_reads_the_average_power_of_both_channels() {
        let n = 1024;
        let sine = |bin: f32| -> Vec<f32> {
            (0..n)
                .map(|i| (TAU * bin * i as f32 / n as f32).sin())
                .collect()
        };
        let (a, b) = (sine(50.0), sine(200.0));
        let same = stereo_spectrum(&a, &a);
        let mono = magnitude_spectrum(&a);
        assert!(same.iter().zip(&mono).all(|(s, m)| (s - m).abs() < 1e-4));
        // Out of phase it reads the same; on one side only 3 dB less.
        let flipped: Vec<f32> = a.iter().map(|x| -x).collect();
        assert!((stereo_spectrum(&a, &flipped)[50] - 1.0).abs() < 1e-3);
        let apart = stereo_spectrum(&a, &b);
        let half = 0.5_f32.sqrt();
        assert!((apart[50] - half).abs() < 1e-3 && (apart[200] - half).abs() < 1e-3);
        assert!(apart[120] < 1e-3);
        assert!(stereo_spectrum(&a, &b[1..]).is_empty());
    }
}
