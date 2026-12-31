//! Convolution with long impulse responses, without latency and in small even portions.
//!
//! The first [`HEAD`] samples of the response are computed directly. The rest is cut into
//! equal parts that are multiplied as spectra (partitioned overlap-save): short parts right
//! after the head, long ones for the tail. A part of length `B` that starts at least `B`
//! samples into the response only needs input that is complete when its output begins, so
//! nothing is late.

use std::sync::Arc;

use crate::fft::Fft;

/// Samples computed directly, and the length of the short parts.
const HEAD: usize = 128;
/// Length of the long parts, which start this far into the response.
const LONG: usize = 2_048;
/// The work of a long part is spread over this many portions.
const PORTIONS: usize = 16;

/// Real and imaginary part of the spectra of both channels, one part after the other.
#[derive(Debug, Clone, Default)]
struct Spectra {
    /// Left re, left im, right re, right im.
    lanes: [Vec<f32>; 4],
}

impl Spectra {
    fn new(parts: usize, bins: usize) -> Self {
        Self {
            lanes: std::array::from_fn(|_| vec![0.0; parts * bins]),
        }
    }

    fn part(&self, lane: usize, part: usize, bins: usize) -> &[f32] {
        self.lanes
            .get(lane)
            .and_then(|x| x.get(part * bins..(part + 1) * bins))
            .unwrap_or(&[])
    }

    /// Takes over the spectra of two real signals from the FFT of left + i · right.
    fn split_from(&mut self, part: usize, bins: usize, re: &[f32], im: &[f32]) {
        let n = re.len();
        let [lr, li, rr, ri] = &mut self.lanes;
        let at = part * bins..(part + 1) * bins;
        let (Some(lr), Some(li), Some(rr), Some(ri)) = (
            lr.get_mut(at.clone()),
            li.get_mut(at.clone()),
            rr.get_mut(at.clone()),
            ri.get_mut(at),
        ) else {
            return;
        };
        let out = lr.iter_mut().zip(li).zip(rr).zip(ri);
        for (k, (((lr, li), rr), ri)) in out.enumerate() {
            let get = |x: &[f32], k: usize| x.get(k).copied().unwrap_or(0.0);
            let (a, b) = (get(re, k), get(im, k));
            let (c, d) = (get(re, (n - k) % n), get(im, (n - k) % n));
            (*lr, *li) = (0.5 * (a + c), 0.5 * (b - d));
            (*rr, *ri) = (0.5 * (b + d), 0.5 * (c - a));
        }
    }
}

/// A stretch of a response in parts of `block` samples.
#[derive(Debug, Clone)]
struct Section {
    block: usize,
    parts: usize,
    spectra: Spectra,
}

impl Section {
    fn new(block: usize, response: [&[f32]; 2]) -> Self {
        let parts = response[0].len().max(response[1].len()).div_ceil(block);
        let bins = block + 1;
        let mut spectra = Spectra::new(parts, bins);
        let fft = Fft::new(2 * block);
        for part in 0..parts {
            let [mut re, mut im] = response.map(|x| {
                let mut out = vec![0.0; 2 * block];
                let from = x.iter().skip(part * block).take(block);
                out.iter_mut().zip(from).for_each(|(o, x)| *o = *x);
                out
            });
            fft.run(&mut re, &mut im);
            spectra.split_from(part, bins, &re, &im);
        }
        Self {
            block,
            parts,
            spectra,
        }
    }
}

/// An impulse response, prepared for a [`Convolver`] (off the audio thread).
#[derive(Debug, Clone)]
pub struct Kernel {
    /// The first samples, last one first.
    head: [Vec<f32>; 2],
    short: Section,
    long: Section,
    frames: usize,
}

impl Kernel {
    /// From the response of the left and the right channel.
    pub fn new(left: &[f32], right: &[f32]) -> Self {
        let cut = |x: &'_ [f32], from: usize, to: usize| -> Vec<f32> {
            x.iter().take(to).skip(from).copied().collect()
        };
        let head = [left, right].map(|x| {
            let mut head = cut(x, 0, HEAD);
            head.resize(HEAD, 0.0);
            head.reverse();
            head
        });
        let section = |block, from, to| {
            let [l, r] = [left, right].map(|x| cut(x, from, to));
            Section::new(block, [&l, &r])
        };
        Self {
            head,
            short: section(HEAD, HEAD, LONG),
            long: section(LONG, LONG, usize::MAX),
            frames: left.len().max(right.len()),
        }
    }

    /// Length of the response.
    pub fn frames(&self) -> usize {
        self.frames
    }
}

/// `sum += x · h` for complex numbers in separate slices.
#[inline]
fn add_product(sum: (&mut [f32], &mut [f32]), x: (&[f32], &[f32]), h: (&[f32], &[f32])) {
    let x = x.0.iter().zip(x.1);
    let h = h.0.iter().zip(h.1);
    for (((sr, si), (xr, xi)), (hr, hi)) in sum.0.iter_mut().zip(sum.1).zip(x).zip(h) {
        *sr += xr * hr - xi * hi;
        *si += xr * hi + xi * hr;
    }
}

/// The running side of a [`Section`].
#[derive(Debug, Clone)]
struct Stage {
    fft: Fft,
    /// The previous and the current input block of both channels.
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
    /// Work space.
    re: Vec<f32>,
    im: Vec<f32>,
    /// Spectra of the last inputs, a ring with the newest at `newest`.
    past: Spectra,
    newest: usize,
    /// Spectrum of the next output, with the parts below `done` in it.
    sum: Spectra,
    done: usize,
    /// Position in the current block.
    at: usize,
}

impl Stage {
    fn new(section: &Section) -> Self {
        let (block, bins) = (section.block, section.block + 1);
        let pair = |n: usize| [vec![0.0; n], vec![0.0; n]];
        Self {
            fft: Fft::new(2 * block),
            input: pair(2 * block),
            output: pair(block),
            re: vec![0.0; 2 * block],
            im: vec![0.0; 2 * block],
            past: Spectra::new(section.parts, bins),
            newest: 0,
            sum: Spectra::new(1, bins),
            done: 1,
            at: 0,
        }
    }

    /// Adds part `part` of the section, times the input it meets at the next output.
    fn add_part(&mut self, section: &Section, part: usize, newest: usize) {
        let bins = section.block + 1;
        // Part 0 meets the newest input, part 1 the one before …
        let ago = (newest + section.parts - part) % section.parts;
        let (left, right) = self.sum.lanes.split_at_mut(2);
        for (ch, sum) in [left, right].into_iter().enumerate() {
            if let [re, im] = sum {
                add_product(
                    (re, im),
                    (
                        self.past.part(2 * ch, ago, bins),
                        self.past.part(2 * ch + 1, ago, bins),
                    ),
                    (
                        section.spectra.part(2 * ch, part, bins),
                        section.spectra.part(2 * ch + 1, part, bins),
                    ),
                );
            }
        }
    }

    #[inline]
    fn next(&mut self, section: &Section, x: [f32; 2]) -> [f32; 2] {
        if section.parts == 0 {
            return [0.0; 2];
        }
        let block = section.block;
        let y = [0, 1].map(|ch| self.output[ch].get(self.at).copied().unwrap_or(0.0));
        for (input, x) in self.input.iter_mut().zip(x) {
            if let Some(slot) = input.get_mut(block + self.at) {
                *slot = x;
            }
        }
        self.at += 1;
        // Ahead of time: the parts that only need input from before this block.
        if self.at.is_multiple_of(block / PORTIONS) {
            let until = (section.parts * self.at).div_ceil(block);
            self.catch_up(section, until);
        }
        if self.at == block {
            self.at = 0;
            self.turn(section);
        }
        y
    }

    fn catch_up(&mut self, section: &Section, until: usize) {
        while self.done < until {
            // The newest input is not there yet: count from where it will be.
            let next = (self.newest + 1) % section.parts;
            self.add_part(section, self.done, next);
            self.done += 1;
        }
    }

    /// The input block is full: computes the output of the next one.
    fn turn(&mut self, section: &Section) {
        let (block, bins) = (section.block, section.block + 1);
        self.catch_up(section, section.parts);
        self.re.copy_from_slice(&self.input[0]);
        self.im.copy_from_slice(&self.input[1]);
        self.fft.run(&mut self.re, &mut self.im);
        self.newest = (self.newest + 1) % section.parts;
        self.past.split_from(self.newest, bins, &self.re, &self.im);
        self.add_part(section, 0, self.newest);
        // Left + i · right again, for one inverse FFT.
        let n = 2 * block;
        let [lr, li, rr, ri] = &mut self.sum.lanes;
        let sum = lr.iter_mut().zip(li).zip(rr).zip(ri);
        for (k, (((lr, li), rr), ri)) in sum.enumerate() {
            if let (Some(re), Some(im)) = (self.re.get_mut(k), self.im.get_mut(k)) {
                (*re, *im) = (*lr - *ri, *li + *rr);
            }
            if let (1.., Some(re), Some(im)) = (k, self.re.get_mut(n - k), self.im.get_mut(n - k)) {
                (*re, *im) = (*lr + *ri, *rr - *li);
            }
            (*lr, *li, *rr, *ri) = (0.0, 0.0, 0.0, 0.0);
        }
        self.fft.run(&mut self.im, &mut self.re);
        let scale = 1.0 / n as f32;
        for (out, x) in self.output.iter_mut().zip([&self.re, &self.im]) {
            let valid = x.iter().skip(block);
            out.iter_mut().zip(valid).for_each(|(o, x)| *o = x * scale);
        }
        for input in &mut self.input {
            input.copy_within(block.., 0);
        }
        self.done = 1;
    }

    fn reset(&mut self) {
        let spectra = self.past.lanes.iter_mut().chain(&mut self.sum.lanes);
        let blocks = self.input.iter_mut().chain(&mut self.output);
        spectra.chain(blocks).for_each(|x| x.fill(0.0));
        (self.newest, self.done, self.at) = (0, 1, 0);
    }
}

/// Convolves a stereo signal with a [`Kernel`] (left with left, right with right).
#[derive(Debug, Clone)]
pub struct Convolver {
    kernel: Arc<Kernel>,
    /// The last [`HEAD`] inputs, written twice so that they always lie in one piece.
    recent: [Vec<f32>; 2],
    at: usize,
    short: Stage,
    long: Stage,
}

impl Convolver {
    /// Allocates everything (off the audio thread).
    pub fn new(kernel: Arc<Kernel>) -> Self {
        Self {
            recent: [vec![0.0; 2 * HEAD], vec![0.0; 2 * HEAD]],
            at: 0,
            short: Stage::new(&kernel.short),
            long: Stage::new(&kernel.long),
            kernel,
        }
    }

    /// Length of the response.
    pub fn frames(&self) -> usize {
        self.kernel.frames()
    }

    /// The next sample.
    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let short = self.short.next(&self.kernel.short, x);
        let long = self.long.next(&self.kernel.long, x);
        let mut out = [short[0] + long[0], short[1] + long[1]];
        for ch in 0..2 {
            let recent = &mut self.recent[ch];
            for at in [self.at, self.at + HEAD] {
                if let Some(slot) = recent.get_mut(at) {
                    *slot = x[ch];
                }
            }
            // Oldest first, like the reversed head.
            let last = recent.get(self.at + 1..self.at + 1 + HEAD).unwrap_or(&[]);
            // Eight sums side by side, which the compiler turns into vector code.
            let mut sums = [0.0_f32; 8];
            for (x, h) in last
                .chunks_exact(8)
                .zip(self.kernel.head[ch].chunks_exact(8))
            {
                for ((s, x), h) in sums.iter_mut().zip(x).zip(h) {
                    *s += x * h;
                }
            }
            out[ch] += sums.iter().sum::<f32>();
        }
        self.at = (self.at + 1) % HEAD;
        out
    }

    /// Forgets the sound so far.
    pub fn reset(&mut self) {
        self.recent.iter_mut().for_each(|x| x.fill(0.0));
        self.at = 0;
        self.short.reset();
        self.long.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, mut seed: u32) -> Vec<f32> {
        (0..n)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 8_388_608.0 - 1.0
            })
            .collect()
    }

    #[test]
    fn it_is_the_same_as_adding_up_every_echo() {
        for len in [1, 100, 128, 129, 2_048, 2_049, 9_000] {
            let h = [noise(len, 1), noise(len, 2)];
            let mut fx = Convolver::new(Arc::new(Kernel::new(&h[0], &h[1])));
            // A few single hits, so the direct sum stays short.
            let hits = [(0, 1.0), (77, -0.5), (2_047, 0.7), (4_100, 0.3)];
            for n in 0..14_000_usize {
                let x = hits.iter().find(|(at, _)| *at == n).map_or(0.0, |h| h.1);
                let y = fx.process([x, -x]);
                for (ch, sign) in [(0, 1.0), (1, -1.0)] {
                    let echo = |(at, x): &(usize, f32)| {
                        let h = n.checked_sub(*at).and_then(|t| h[ch].get(t));
                        h.map_or(0.0, |h| sign * x * h)
                    };
                    let want: f32 = hits.iter().map(echo).sum();
                    assert!(
                        (y[ch] - want).abs() < 1e-5,
                        "{len} at {n}: {} {want}",
                        y[ch]
                    );
                }
            }
            assert_eq!(fx.frames(), len);
        }
    }

    #[test]
    fn after_a_reset_it_starts_afresh() {
        let h = noise(5_000, 3);
        let mut fx = Convolver::new(Arc::new(Kernel::new(&h, &h)));
        let x = noise(6_000, 4);
        let first: Vec<_> = x.iter().map(|x| fx.process([*x; 2])).collect();
        fx.reset();
        let again: Vec<_> = x.iter().map(|x| fx.process([*x; 2])).collect();
        assert_eq!(first, again);
    }
}
