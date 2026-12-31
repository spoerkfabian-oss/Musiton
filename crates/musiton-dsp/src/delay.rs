//! Delay line with fractional (interpolated) reads.

/// A circular buffer delay line. Allocate with [`DelayLine::new`] off the audio thread.
#[derive(Debug, Clone, Default)]
pub struct DelayLine {
    buf: Vec<f32>,
    write: usize,
}

impl DelayLine {
    /// A line holding up to `max_samples` of delay.
    pub fn new(max_samples: usize) -> Self {
        Self {
            buf: vec![0.0; max_samples.max(2) + 2],
            write: 0,
        }
    }

    /// Writes the next sample.
    #[inline]
    pub fn push(&mut self, x: f32) {
        if let Some(s) = self.buf.get_mut(self.write) {
            *s = x;
        }
        self.write += 1;
        if self.write >= self.buf.len() {
            self.write = 0;
        }
    }

    /// Becomes the same as `other`, a line of the same length (does not allocate).
    pub fn copy_from(&mut self, other: &Self) {
        if self.buf.len() == other.buf.len() {
            self.buf.copy_from_slice(&other.buf);
            self.write = other.write;
        }
    }

    /// Goes on by `n` samples of silence, if the line holds nothing but silence already:
    /// fractional reads round by position, so a skipped stretch must move the line too.
    pub fn skip_silence(&mut self, n: usize) {
        if !self.buf.is_empty() {
            self.write = (self.write + n) % self.buf.len();
        }
    }

    /// Reads `delay` samples back (fractional, linear interpolation; ≥ 1).
    #[inline]
    pub fn read(&self, delay: f32) -> f32 {
        let len = self.buf.len();
        // A default (never allocated) line is silent.
        if len < 3 {
            return 0.0;
        }
        let d = delay.clamp(1.0, (len - 2) as f32);
        let pos = self.write as f32 - d;
        let pos = if pos < 0.0 { pos + len as f32 } else { pos };
        // `pos` is never negative here, so truncating is flooring (and avoids a libm call).
        let whole = pos as usize;
        let frac = pos - whole as f32;
        let i = if whole >= len { whole - len } else { whole };
        let j = if i + 1 >= len { 0 } else { i + 1 };
        let a = self.buf.get(i).copied().unwrap_or(0.0);
        let b = self.buf.get(j).copied().unwrap_or(0.0);
        a + (b - a) * frac
    }

    /// Like [`Self::read`] with cubic (Catmull-Rom) interpolation: a moving delay keeps
    /// the highs (≥ 2; exact at whole delays).
    #[inline]
    pub fn read_cubic(&self, delay: f32) -> f32 {
        let len = self.buf.len();
        if len < 5 {
            return 0.0;
        }
        let d = delay.clamp(2.0, (len - 2) as f32);
        let whole = d as usize;
        let t = d - whole as f32;
        // The neighbours from the newer to the older side of the wanted point.
        let at = |back: usize| {
            let i = self.write + len - back;
            let i = if i >= len { i - len } else { i };
            self.buf.get(i).copied().unwrap_or(0.0)
        };
        let (y0, y1, y2, y3) = (at(whole - 1), at(whole), at(whole + 1), at(whole + 2));
        let a = 0.5 * (3.0 * (y1 - y2) + y3 - y0);
        let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c = 0.5 * (y2 - y0);
        ((a * t + b) * t + c) * t + y1
    }

    /// Clears the content.
    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_line_is_silent_and_does_not_panic() {
        let mut d = DelayLine::default();
        d.push(1.0);
        assert_eq!(d.read(10.0), 0.0);
    }

    #[test]
    fn delays_by_whole_and_fractional_samples() {
        let mut d = DelayLine::new(100);
        for i in 0..50 {
            d.push(i as f32);
        }
        assert_eq!(d.read(1.0), 49.0);
        assert_eq!(d.read(10.0), 40.0);
        assert!((d.read(10.5) - 39.5).abs() < 1e-5);
        for i in 50..300 {
            d.push(i as f32);
        }
        assert_eq!(d.read(100.0), 200.0);
    }

    #[test]
    fn cubic_reads_are_exact_on_samples_and_precise_between_them() {
        assert_eq!(DelayLine::default().read_cubic(10.0), 0.0);
        let mut d = DelayLine::new(100);
        // 6 kHz at 48 kHz.
        let wave = |i: f32| (i * std::f32::consts::FRAC_PI_4).sin();
        for i in 0..250 {
            d.push(wave(i as f32));
        }
        assert_eq!(d.read_cubic(2.0), wave(248.0));
        assert_eq!(d.read_cubic(100.0), wave(150.0));
        for k in 0..40 {
            let back = 5.0 + 0.37 * k as f32;
            let (exact, cubic) = (wave(250.0 - back), d.read_cubic(back));
            assert!((cubic - exact).abs() < 0.03, "{back}: {cubic} vs {exact}");
            assert!((cubic - exact).abs() <= (d.read(back) - exact).abs() + 1e-3);
        }
    }
}
