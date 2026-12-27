//! The built-in sounds the granular instrument plays while no sample is loaded: short
//! recordings that change all the time, made by additive synthesis and filtered noise.
//! They are computed once, off the audio thread, when the first instrument is made.

use std::sync::OnceLock;

use musiton_dsp::filter::{FilterMode, Svf};
use musiton_dsp::osc::{sin_turns, Noise};

use super::Source;
use crate::voices::note_hz;

/// Names of the sounds, in the order of the "Sound" parameter (append only).
pub const SOUNDS: &[&str] = &[
    "Choir", "Strings", "Glass", "Voice", "Metal", "Wind", "Drops", "Machine",
];
/// Sample rate they are made at.
const RATE: f32 = 32_000.0;
/// Their length in seconds.
const SECS: f32 = 2.5;
/// Loudness (RMS) of each.
const LEVEL: f32 = 0.16;

/// All sounds, made on the first call.
pub fn all() -> &'static [Source] {
    static ALL: OnceLock<Vec<Source>> = OnceLock::new();
    ALL.get_or_init(|| {
        let make: [fn() -> Vec<f32>; SOUNDS.len()] =
            [choir, strings, glass, voice, metal, wind, drops, machine];
        std::thread::scope(|s| {
            let running = make.map(|f| s.spawn(move || Source::builtin(&levelled(f()), RATE)));
            running
                .into_iter()
                .map(|t| t.join().unwrap_or_default())
                .collect()
        })
    })
}

fn levelled(mut x: Vec<f32>) -> Vec<f32> {
    let rms = (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt();
    let gain = LEVEL / rms.max(1e-6);
    for s in &mut x {
        *s *= gain;
    }
    x
}

/// One sample per step of `f(time in seconds)`.
fn render(mut f: impl FnMut(f32) -> f32) -> Vec<f32> {
    (0..(RATE * SECS) as usize)
        .map(|i| f(i as f32 / RATE))
        .collect()
}

/// Harmonics of a tone whose pitch and spectrum change over time.
struct Tone {
    phase: f32,
    hz: f32,
}

impl Tone {
    fn new(cents: f32) -> Self {
        Self {
            phase: cents.abs() * 0.137,
            hz: note_hz(60.0 + cents / 100.0),
        }
    }

    /// Next sample, `vibrato` in semitones away; `level(frequency, harmonic)`.
    fn next(&mut self, vibrato: f32, count: usize, level: impl Fn(f32, usize) -> f32) -> f32 {
        let hz = self.hz * (vibrato / 12.0).exp2();
        self.phase = (self.phase + hz / RATE).fract();
        (1..=count)
            .take_while(|n| hz * (*n as f32) < 0.45 * RATE)
            .map(|n| sin_turns((self.phase * n as f32).fract()) * level(hz * n as f32, n))
            .sum()
    }
}

/// Resonances of a vocal tract (Hz) for "ah", "oh", "ee" and "oo".
const VOWELS: [[f32; 3]; 4] = [
    [800.0, 1150.0, 2900.0],
    [450.0, 800.0, 2830.0],
    [300.0, 2200.0, 3000.0],
    [325.0, 700.0, 2700.0],
];

/// How much of frequency `hz` a mouth lets through that is `at` vowels along the list.
fn mouth(hz: f32, at: f32) -> f32 {
    let i = at.floor().max(0.0) as usize;
    let (a, b) = (VOWELS[i % 4], VOWELS[(i + 1) % 4]);
    let t = at.fract();
    (0..3)
        .map(|k| {
            let centre = a[k] + (b[k] - a[k]) * t;
            let d = (hz - centre) / (70.0 + 0.06 * centre);
            [1.0, 0.6, 0.3][k] / (1.0 + d * d)
        })
        .sum::<f32>()
        + 0.015
}

fn choir() -> Vec<f32> {
    let mut singers = [-9.0, -4.0, 1.0, 5.0, 11.0].map(Tone::new);
    render(|t| {
        let at = t * 1.1;
        singers
            .iter_mut()
            .enumerate()
            .map(|(i, s)| {
                let k = i as f32;
                let vibrato = 0.18 * sin_turns((t * (4.6 + 0.3 * k) + 0.21 * k).fract());
                s.next(vibrato, 20, |hz, n| {
                    // A choir keeps its note clear, whatever the vowel.
                    let note = if n == 1 { 0.9 } else { 0.0 };
                    note + mouth(hz, at) / n as f32
                })
            })
            .sum()
    })
}

fn strings() -> Vec<f32> {
    let mut players = [-7.0, -2.0, 3.0, 8.0].map(Tone::new);
    render(|t| {
        // The bow presses more and less.
        let bow = 0.55 + 0.45 * sin_turns((t * 0.8).fract());
        players
            .iter_mut()
            .enumerate()
            .map(|(i, s)| {
                let k = i as f32;
                let vibrato = 0.12 * sin_turns((t * (5.1 + 0.2 * k) + 0.3 * k).fract());
                s.next(vibrato, 30, |hz, n| {
                    1.0 / (n as f32 * (1.0 + hz / (1_200.0 + 4_000.0 * bow)))
                })
            })
            .sum()
    })
}

fn glass() -> Vec<f32> {
    const MODES: [(f32, f32, f32); 6] = [
        (1.0, 1.0, 0.3),
        (2.0, 0.5, 0.7),
        (3.01, 0.35, 1.1),
        (4.17, 0.3, 1.7),
        (6.02, 0.22, 2.3),
        (8.93, 0.15, 3.1),
    ];
    let hz = note_hz(60.0);
    render(|t| {
        MODES
            .iter()
            .map(|(ratio, level, beat)| {
                let shimmer = 0.6 + 0.4 * sin_turns((t * beat).fract());
                sin_turns((t * hz * ratio).fract()) * level * shimmer
            })
            .sum()
    })
}

fn voice() -> Vec<f32> {
    let mut singer = Tone::new(0.0);
    let mut noise = Noise::default();
    render(|t| {
        // Five syllables, each with a breath at its start and another vowel.
        let syllable = t * 2.0;
        let x = syllable.fract();
        let open = (x * 14.0).min(1.0) * ((1.0 - x) * 8.0).min(1.0);
        let vibrato = 0.25 * x * sin_turns((t * 5.6).fract()) - 0.8 * (1.0 - x * 10.0).max(0.0);
        let at = syllable.floor() * 1.7 + x * 0.8;
        let sung = singer.next(vibrato, 34, |hz, n| mouth(hz, at) / (n as f32).powf(0.4));
        let breath = noise.next_sample() * 0.12 * (1.0 - x * 6.0).max(0.0);
        sung * open + breath
    })
}

fn metal() -> Vec<f32> {
    let hz = note_hz(60.0);
    render(|t| {
        let bend = 2.0 + 5.0 * (0.5 + 0.5 * sin_turns((t * 0.4).fract()));
        let other = sin_turns((t * hz * 3.53).fract()) * bend * 0.12;
        let deep = sin_turns((t * hz * 0.5).fract()) * bend * 0.2;
        let x = sin_turns((t * hz + other + deep).rem_euclid(1.0));
        let y = sin_turns((t * hz * 2.76 + deep).rem_euclid(1.0));
        ((x + 0.5 * y) * 2.2).tanh()
    })
}

fn wind() -> Vec<f32> {
    let hz = note_hz(60.0);
    let mut noise = Noise::default();
    let mut bands = [1.0, 2.0, 4.0].map(|ratio| (ratio, Svf::default()));
    render(|t| {
        let x = noise.next_sample();
        bands
            .iter_mut()
            .map(|(ratio, band)| {
                let gust = 0.5 + 0.5 * sin_turns((t * (0.4 + 0.3 * *ratio)).fract());
                band.set(hz * *ratio, 0.93 + 0.05 * gust, RATE);
                band.process(x, FilterMode::BandPass) * (0.3 + gust) / *ratio
            })
            .sum()
    })
}

fn drops() -> Vec<f32> {
    // Overtones that make a major chord with a sixth.
    const RATIOS: [f32; 6] = [1.0, 2.0, 2.5, 3.0, 4.0, 5.0];
    let hz = note_hz(60.0);
    let mut noise = Noise::default();
    let mut random = move || (noise.next_sample() + 1.0) * 0.5;
    let mut out = render(|_| 0.0);
    for _ in 0..60 {
        let start = (random() * 0.96 * out.len() as f32) as usize;
        let ratio = RATIOS[(random() * 5.99) as usize];
        let (level, decay) = (0.3 + 0.7 * random(), 0.03 + 0.12 * random());
        for (i, s) in out.iter_mut().skip(start).enumerate() {
            let t = i as f32 / RATE;
            if t > decay * 8.0 {
                break;
            }
            let rise = (t * 700.0).min(1.0);
            *s += sin_turns((t * hz * ratio).fract()) * rise * level * (-t / decay).exp();
        }
    }
    out
}

fn machine() -> Vec<f32> {
    let hz = note_hz(60.0);
    let mut noise = Noise::default();
    let mut body = Svf::default();
    render(|t| {
        // A motor hum with a stroke eight times a second.
        let stroke = (-(t * 8.0).fract() * 6.0).exp();
        let hum: f32 = (1..=12)
            .map(|n| sin_turns((t * hz * 0.5 * n as f32).fract()) / (n as f32).powf(0.7))
            .sum();
        body.set(hz * (3.0 + 5.0 * stroke), 0.7, RATE);
        let clank = body.process(noise.next_sample() * stroke, FilterMode::BandPass);
        (hum * (0.35 + 0.65 * stroke) + 2.0 * clank).tanh()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_there_and_clean() {
        assert_eq!(all().len(), SOUNDS.len());
        for (source, name) in all().iter().zip(SOUNDS) {
            assert!(source.len > RATE as usize, "{name}");
            let x: Vec<f32> = (0..source.len)
                .map(|i| source.read(0, i as f64, 0))
                .collect();
            assert!(x.iter().all(|s| s.is_finite() && s.abs() < 1.5), "{name}");
            let mean = x.iter().sum::<f32>() / x.len() as f32;
            assert!(mean.abs() < 0.02, "{name}: offset {mean}");
        }
    }
}
