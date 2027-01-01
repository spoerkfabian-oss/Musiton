//! Live pictures of the colour and dynamics effects: bit crusher, multiband dynamics,
//! multiband distortion, loudness, vintage and the convolution reverb.

use crate::device_picture::{db_to_gain, Ink, Look, Picture, N};
use crate::space_fx_picture::{over_time, tone_hz, tone_picture, tone_y, Follow};

/// A sine before (guide) and after crushing: the held samples and rounded levels as steps.
pub(crate) fn bitcrusher(look: &Look) -> Picture {
    let steps = (look.or("Bits", 8.0) - 1.0).exp2();
    let drive = db_to_gain(look.or("Drive", 0.0));
    let out = db_to_gain(look.or("Output", 0.0));
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    // The sine is one period of 250 Hz, so 12 kHz shows 48 steps and 500 Hz two.
    let holds = (look.or("Rate", 12_000.0) / 250.0).max(1.0);
    let sine = |x: f32| 0.6 * (x * std::f32::consts::TAU).sin();
    // Jitter holds some samples longer than others.
    let jitter = look.or("Jitter", 0.0).clamp(0.0, 1.0);
    let mut starts = Vec::new();
    let mut at = 0.0_f32;
    while at < 1.0 && starts.len() < 1_024 {
        starts.push(at);
        let k = (starts.len() as u32).wrapping_mul(2_654_435_761) >> 16;
        let wobble = k as f32 / 32_768.0 - 1.0;
        at += (1.0 + 0.9 * jitter * wobble) / holds;
    }
    Picture::new("Bits and rate")
        .curve(Ink::Guide, N, move |x| 0.5 + 0.5 * sine(x))
        .curve(Ink::Main, N * 4, |x| {
            let n = starts.partition_point(|s| *s <= x + 1e-5).max(1);
            let held = sine(starts.get(n - 1).copied().unwrap_or(0.0));
            let crushed = ((held * drive).clamp(-1.0, 1.0) * steps).round() / steps;
            0.5 + 0.5 * (sine(x) * (1.0 - mix) + crushed * out * mix)
        })
}

/// The gain of every band over the live spectrum, and what each band's compressor and
/// lift do to its level.
pub(crate) fn multiband(look: &Look) -> Vec<Picture> {
    const BANDS: [[&str; 5]; 3] = [
        [
            "Low threshold",
            "Low ratio",
            "Low lift below",
            "Low lift ratio",
            "Low gain",
        ],
        [
            "Mid threshold",
            "Mid ratio",
            "Mid lift below",
            "Mid lift ratio",
            "Mid gain",
        ],
        [
            "High threshold",
            "High ratio",
            "High lift below",
            "High lift ratio",
            "High gain",
        ],
    ];
    let splits = [look.or("Low split", 120.0), look.or("High split", 2_500.0)];
    let amount = look.or("Amount", 1.0);
    let output = look.or("Output", 0.0);
    let gains = BANDS.map(|names| look.or(names[4], 0.0) + output);

    let at = |hz: f32| (hz.max(20.0) / 20.0).log10() / 3.0;
    let mut bands = Picture::new("Band gains");
    bands.freq_axis = true;
    for hz in splits {
        bands = bands.line(Ink::Guide, vec![[at(hz), 0.0], [at(hz), 1.0]]);
    }
    // −24 … +24 dB. Each split hands over at 24 dB per octave.
    let bands =
        bands
            .line(Ink::Guide, vec![[0.0, 0.5], [1.0, 0.5]])
            .curve(Ink::Main, N * 2, move |x| {
                let hz = 20.0 * 1_000.0_f32.powf(x);
                let [above_low, above_high] = splits.map(|s| 1.0 / (1.0 + (s / hz).powi(4)));
                let [low, mid, high] = gains.map(db_to_gain);
                let rest = mid + (high - mid) * above_high;
                0.5 + 20.0 * (low + (rest - low) * above_low).max(1e-6).log10() / 48.0
            });

    // Input → output level (−60 … 0 dB) of the three bands, next to each other.
    let mut levels = Picture::new("Low, mid and high level");
    for (b, names) in BANDS.iter().enumerate() {
        let left = b as f32 / 3.0 + 0.01;
        let width = 1.0 / 3.0 - 0.02;
        let threshold = look.or(names[0], -24.0);
        let ratio = look.or(names[1], 2.0);
        let below = look.or(names[2], -40.0).min(threshold);
        let lift_ratio = look.or(names[3], 1.0);
        let points = (0..=N / 2)
            .map(|i| {
                let x = i as f32 / (N / 2) as f32;
                let level = x * 60.0 - 60.0;
                let down = -bend(level - threshold, ratio);
                let lift = bend(below - level, lift_ratio).min(24.0);
                let out = level + amount * (down + lift) + gains[b];
                [left + x * width, ((out + 60.0) / 60.0).clamp(0.0, 1.0)]
            })
            .collect();
        levels = levels
            .line(Ink::Guide, vec![[left, 0.0], [left + width, 1.0]])
            .line(Ink::Main, points);
    }
    // How fast all three react: the band that is turned down most.
    let most = BANDS.iter().map(|names| {
        let over = -look.or(names[0], -24.0);
        bend(over, look.or(names[1], 2.0))
    });
    let follow = over_time(&Follow {
        loud: -amount * most.fold(0.0, f32::max),
        quiet: 0.0,
        attack: look.or("Attack", 0.01),
        hold: 0.0,
        release: look.or("Release", 0.12),
    });
    vec![bands, levels, follow]
}

/// The curves of the three bands next to each other (what goes in, −1 … 1, against what comes
/// out), and where the bands and the tone filter are.
pub(crate) fn multidrive(look: &Look) -> Vec<Picture> {
    const BANDS: [[&str; 3]; 3] = [
        ["Low character", "Low drive", "Low level"],
        ["Mid character", "Mid drive", "Mid level"],
        ["High character", "High drive", "High level"],
    ];
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let output = look.or("Output", 0.0);
    let mut picture = Picture::new("Low, mid and high distortion");
    for (b, names) in BANDS.iter().enumerate() {
        let left = b as f32 / 3.0 + 0.01;
        let width = 1.0 / 3.0 - 0.02;
        let kind = look.option(names[0]).unwrap_or("Soft");
        let drive = look.or(names[1], 6.0);
        let level = look.or(names[2], 0.0);
        let shape = |x: f32| {
            let v = x * db_to_gain(drive);
            let y = match kind {
                "Clean" => return x * db_to_gain(level),
                "Hard" => v.clamp(-1.0, 1.0),
                "Tube" if v >= 0.0 => (v * 1.2).tanh() / 1.2_f32.tanh(),
                "Fold" => v.sin(),
                "Octave up" => v.abs().tanh(),
                _ => v.tanh(),
            };
            y * db_to_gain(level - drive / 2.0)
        };
        let points = (0..=N)
            .map(|i| {
                let x = i as f32 / N as f32;
                let x_in = x * 2.0 - 1.0;
                let y = (shape(x_in) * mix + x_in * (1.0 - mix)) * db_to_gain(output);
                let y = (y + 1.0) / 2.0;
                [left + x * width, y.clamp(0.0, 1.0)]
            })
            .collect();
        picture = picture
            .line(Ink::Guide, vec![[left, 0.0], [left + width, 1.0]])
            .line(Ink::Main, points);
    }
    let splits = [look.or("Low split", 150.0), look.or("High split", 2_500.0)];
    let tone = look.or("Tone", 16_000.0).max(20.0);
    let levels = BANDS.map(|names| look.or(names[2], 0.0));
    let mut bands = tone_picture("Bands and tone");
    for hz in splits {
        let x = (hz.max(20.0) / 20.0).log10() / 3.0;
        bands = bands.line(Ink::Guide, vec![[x, 0.0], [x, 1.0]]);
    }
    let bands = bands.curve(Ink::Main, N * 2, move |x| {
        let hz = tone_hz(x);
        let [above_low, above_high] = splits.map(|s| 1.0 / (1.0 + (s / hz).powi(4)));
        let [low, mid, high] = levels.map(db_to_gain);
        let rest = mid + (high - mid) * above_high;
        let wet = (low + (rest - low) * above_low) / (1.0 + (hz / tone).powi(2)).sqrt();
        tone_y((wet * mix + 1.0 - mix) * db_to_gain(output))
    });
    vec![picture, bands]
}

/// What the loudness effect does to quiet and loud sound in the mids (−60 … 0 dB in and
/// out). `musiton-app/tests/effect_pictures.rs` compares it with the effect.
pub(crate) fn loudness(look: &Look) -> Picture {
    let amount = look.or("Amount", 0.4).clamp(0.0, 1.0);
    // Ratio, drive, and gain of the mids with the makeup, as in the effect.
    let (ratio, drive, gain) = match look.option("Character") {
        Some("Warm") => (3.0, 1.8, 12.0),
        Some("Bright") => (3.0, 1.5, 12.0),
        Some("Heavy") => (8.0, 2.4, 11.0),
        _ => (3.0_f32, 1.4_f32, 12.0),
    };
    Picture::new("Quiet and loud")
        .line(Ink::Guide, vec![[0.0, 0.0], [1.0, 1.0]])
        .curve(Ink::Main, N, move |x| {
            let level = x * 60.0 - 60.0;
            let bands = bend(-40.0 - level, 2.0).min(24.0) - bend(level + 26.0, ratio);
            let v = db_to_gain(level + amount * (bands + gain));
            let v = v + ((v * drive).tanh() / drive.tanh() - v) * amount;
            (20.0 * v.max(1e-6).log10().min(0.0) + 60.0) / 60.0
        })
}

/// What the low and high cut of the convolution reverb leave of the echo.
pub(crate) fn echo_tone(look: &Look) -> Picture {
    let low_cut = look.or("Low cut", 100.0).max(1.0);
    let high_cut = look.or("High cut", 12_000.0).max(1.0);
    let mut tone = Picture::new("Tone of the echo");
    tone.freq_axis = true;
    // −36 … +18 dB, like the filter pictures.
    let zero = 36.0 / 54.0;
    tone.line(Ink::Guide, vec![[0.0, zero], [1.0, zero]])
        .curve(Ink::Main, N, move |x| {
            let hz = 20.0 * 1_000.0_f32.powf(x);
            // Two one-pole filters each way.
            let cut = |w: f32| 1.0 / (1.0 + w * w);
            let gain = cut(low_cut / hz) * cut(hz / high_cut);
            (20.0 * gain.max(1e-6).log10() + 36.0) / 54.0
        })
}

/// How many dB a level `over` dB beyond a threshold is pulled back at `ratio` (6 dB knee).
fn bend(over: f32, ratio: f32) -> f32 {
    let slope = 1.0 - 1.0 / ratio.max(1.0);
    if over.abs() <= 3.0 {
        slope * (over + 3.0).powi(2) / 12.0
    } else {
        slope * over.max(0.0)
    }
}

/// How far wow and flutter bend the pitch (two turns of the wow), and what the low and
/// high cut leave over the live spectrum.
pub(crate) fn vintage(look: &Look) -> Vec<Picture> {
    // Cycles per second and swing (seconds) of wow and flutter, as in the effect.
    let (wow, flutter) = match look.option("Style") {
        Some("Cassette") => ((0.8, 0.002_8), (8.5, 0.000_2)),
        Some("Vinyl") => ((0.556, 0.004), (4.0, 0.000_15)),
        _ => ((0.5, 0.004), (6.0, 0.000_15)),
    };
    let amounts = [look.or("Wow", 0.2), look.or("Flutter", 0.15)];
    let span = 2.0 / wow.0;
    // ±50 cents over the full height.
    let pitch = move |t: f32| {
        let bend = |(hz, swing): (f32, f32)| {
            let turns = std::f32::consts::TAU * hz;
            -swing * turns * (turns * t).cos()
        };
        let ratio = 1.0 + amounts[0] * bend(wow) + amounts[1] * bend(flutter);
        (0.5 + 1_200.0 * ratio.log2() / 100.0).clamp(0.0, 1.0)
    };
    let mut wobble = Picture::new("Pitch")
        .line(Ink::Guide, vec![[0.0, 0.5], [1.0, 0.5]])
        .curve(Ink::Main, N * 4, move |x| pitch(x * span));
    wobble.dot = look.time.map(|t| {
        let t = t.rem_euclid(f64::from(span)) as f32;
        [t / span, pitch(t)]
    });

    let low_cut = look.or("Low cut", 20.0);
    let high_cut = look.or("High cut", 14_000.0);
    // Fully open, the high cut is out of the way.
    let closed = 1.0 - ((high_cut - 16_000.0) / 4_000.0).clamp(0.0, 1.0);
    let mut tone = Picture::new("Tone");
    tone.freq_axis = true;
    // −36 … +18 dB, like the filter pictures.
    let zero = 36.0 / 54.0;
    let tone =
        tone.line(Ink::Guide, vec![[0.0, zero], [1.0, zero]])
            .curve(Ink::Main, N, move |x| {
                let hz = 20.0 * 1_000.0_f32.powf(x);
                let cut = |w: f32| 1.0 / (1.0 + w.powi(4)).sqrt();
                let high = 1.0 + (cut(hz / high_cut) - 1.0) * closed;
                (20.0 * (cut(low_cut / hz) * high).max(1e-6).log10() + 36.0) / 54.0
            });
    vec![wobble, tone, wear(look)]
}

/// One wave after the drive, with the noise and the crackle on top.
fn wear(look: &Look) -> Picture {
    let drive = db_to_gain(look.or("Drive", 0.0));
    let noise = look.or("Noise", 0.0);
    let crackle = look.or("Crackle", 0.0);
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let output = db_to_gain(look.or("Output", 0.0));
    let random = |k: u32| (k.wrapping_mul(2_654_435_761) >> 16) as f32 / 32_768.0 - 1.0;
    let wave = |x: f32| 0.7 * (x * std::f32::consts::TAU).sin();
    Picture::new("Warmth, noise and crackle")
        .curve(Ink::Guide, N, move |x| 0.5 + 0.5 * wave(x))
        .curve(Ink::Main, N * 4, move |x| {
            let k = (x * (N * 4) as f32).round() as u32;
            // Loud parts are pressed together, quiet ones come closer to them.
            let warm = (wave(x) * drive).tanh() / drive.tanh().max(0.5);
            let pop = if k % 61 == 30 {
                random(k).signum()
            } else {
                0.0
            };
            let worn = warm + 0.15 * noise * random(k) + 0.4 * crackle * pop;
            0.5 + 0.5 * (wave(x) * (1.0 - mix) + worn * mix) * output
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::params::ParamInfo;

    fn draw(params: &[ParamInfo], picture: impl Fn(&Look) -> Vec<Picture>) -> Vec<Picture> {
        picture(&Look {
            type_id: "",
            params,
            value: &|p| p.default,
            bpm: 120.0,
            time: Some(0.0),
            beat: None,
            bar: 4.0,
            key: None,
        })
    }

    #[test]
    fn fewer_bits_draw_fewer_steps() {
        let steps = |bits: f32| {
            let params = [ParamInfo::new(0, "Bits", 1.0, 16.0, bits)];
            let pics = draw(&params, |l| vec![bitcrusher(l)]);
            let mut levels: Vec<f32> = pics[0].lines[1].points.iter().map(|p| p[1]).collect();
            levels.sort_by(f32::total_cmp);
            levels.dedup();
            levels.len()
        };
        // A sine of 0.6 on a grid of 0.5: −0.5, 0 and 0.5.
        assert_eq!(steps(2.0), 3);
        assert!(steps(4.0) > 5 && steps(8.0) > steps(4.0));
    }

    #[test]
    fn multiband_draws_the_gain_and_the_curve_of_each_band() {
        let params = [
            ParamInfo::new(0, "Low gain", -24.0, 12.0, -12.0),
            ParamInfo::new(1, "High threshold", -60.0, 0.0, -30.0),
            ParamInfo::new(2, "High ratio", 1.0, 20.0, 4.0),
            ParamInfo::new(3, "Mid ratio", 1.0, 20.0, 1.0),
        ];
        let pics = draw(&params, multiband);
        let gains = &pics[0].lines.last().unwrap().points;
        // −12 dB in the lows, 0 dB in the highs.
        assert!((gains[0][1] - 0.25).abs() < 0.01);
        assert!((gains.last().unwrap()[1] - 0.5).abs() < 0.01);
        // 0 dB in comes out at 0 dB (mid) and at −30 + 30/4 dB (high).
        let top = |line: usize| pics[1].lines[line].points.last().unwrap()[1] * 60.0 - 60.0;
        assert!(top(3).abs() < 0.01);
        assert!((top(5) + 22.5).abs() < 0.01, "{}", top(5));
    }

    #[test]
    fn vintage_bends_the_pitch_by_the_wow_and_cuts_both_ends() {
        let params = [
            ParamInfo::new(0, "Wow", 0.0, 1.0, 1.0),
            ParamInfo::new(1, "Flutter", 0.0, 1.0, 0.0),
            ParamInfo::new(2, "Low cut", 20.0, 1_000.0, 200.0),
            ParamInfo::new(3, "High cut", 1_000.0, 20_000.0, 4_000.0),
        ];
        let pics = draw(&params, vintage);
        let pitch = &pics[0].lines[1].points;
        let top = pitch.iter().map(|p| p[1]).fold(0.0, f32::max);
        // Tape: about 22 cents up on a scale of ±50.
        assert!((top - 0.72).abs() < 0.01, "{top}");
        assert!(pics[0].dot.is_some());
        let tone = &pics[1].lines[1].points;
        assert!(tone[0][1] < 0.1 && tone[N][1] < 0.3 && tone[N / 2][1] > 0.6);
    }
}
