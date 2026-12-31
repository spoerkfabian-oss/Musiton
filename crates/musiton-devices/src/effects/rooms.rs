//! The impulse responses of the convolution reverb: rooms computed here (first echoes from
//! the walls, then a tail of noise that dies away), and the recordings of the user. No
//! recordings are shipped, so there is no licence to keep.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use musiton_core::audio::AudioData;
use musiton_dsp::convolve::Kernel;
use musiton_dsp::crossover::Lr4Split;
use musiton_dsp::resample::cubic;

/// Rooms to choose from (stored by index: only append).
pub const NAMES: &[&str] = &[
    "Small room",
    "Studio",
    "Chamber",
    "Concert hall",
    "Church",
    "Cathedral",
    "Plate",
    "Spring",
    "Small speaker",
    "Backwards",
];

/// Longest response (seconds).
const MAX_SECS: f32 = 10.0;
/// Speed of sound (m/s).
const SOUND: f32 = 343.0;

/// A room or a device that sounds like one.
struct Room {
    /// Width, depth and height (m); zeros = no walls, only the tail.
    size: [f32; 3],
    /// How much a wall throws back.
    walls: f32,
    /// Seconds until the lows, mids and highs have fallen by 60 dB.
    decay: [f32; 3],
    /// Share of the tail against the first echoes.
    tail: f32,
}

const ROOMS: [Room; 7] = [
    Room {
        size: [3.6, 4.7, 2.5],
        walls: 0.7,
        decay: [0.35, 0.35, 0.25],
        tail: 0.5,
    },
    Room {
        size: [7.3, 9.1, 3.9],
        walls: 0.6,
        decay: [0.6, 0.55, 0.4],
        tail: 0.6,
    },
    Room {
        size: [5.2, 6.9, 4.3],
        walls: 0.85,
        decay: [1.1, 1.2, 0.8],
        tail: 1.0,
    },
    Room {
        size: [23.0, 41.0, 16.0],
        walls: 0.75,
        decay: [2.3, 2.0, 1.2],
        tail: 1.2,
    },
    Room {
        size: [14.0, 33.0, 12.0],
        walls: 0.85,
        decay: [3.2, 2.9, 1.5],
        tail: 1.5,
    },
    Room {
        size: [31.0, 87.0, 29.0],
        walls: 0.85,
        decay: [6.5, 5.5, 2.2],
        tail: 2.0,
    },
    Room {
        size: [0.0; 3],
        walls: 0.0,
        decay: [1.6, 2.2, 1.6],
        tail: 1.0,
    },
];

/// Repeatable noise.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
    }
}

/// The response of room `index` at `rate`, not yet at an even level.
fn compute(index: usize, rate: f32) -> [Vec<f32>; 2] {
    match (NAMES.get(index).copied(), ROOMS.get(index)) {
        (Some("Spring"), _) => spring(rate),
        (Some("Small speaker"), _) => speaker(rate),
        (Some("Backwards"), _) => {
            let mut out = ROOMS.get(6).map(|r| space(r, rate)).unwrap_or_default();
            for x in &mut out {
                x.truncate((1.5 * rate) as usize);
                x.reverse();
            }
            out
        }
        (_, Some(room)) => space(room, rate),
        _ => Default::default(),
    }
}

fn space(room: &Room, rate: f32) -> [Vec<f32>; 2] {
    let [low, mid, high] = room.decay;
    let secs = low.max(mid).max(high) * 1.1;
    let len = (secs * rate) as usize;
    let mut out = [vec![0.0; len], vec![0.0; len]];
    let [w, d, h] = room.size;
    // How long sound crosses the room on average; the echoes melt together soon after.
    let crossing = if w > 0.0 {
        4.0 * w * d * h / (2.0 * (w * d + w * h + d * h)) / SOUND
    } else {
        0.0
    };
    if w > 0.0 {
        echoes(room, rate, &mut out);
    }
    for (ch, x) in out.iter_mut().enumerate() {
        let mut noise = Noise(7 + 31 * ch as u32);
        let (mut lows, mut highs) = (Lr4Split::default(), Lr4Split::default());
        lows.set(300.0, rate);
        highs.set(4_000.0, rate);
        // Below it noise as loud as the echoes would be louder than them for longer rooms.
        let level = room.tail * (0.02 / mid).sqrt() * (48_000.0 / rate).sqrt();
        for (i, x) in x.iter_mut().enumerate() {
            let t = i as f32 / rate;
            let (a, rest) = lows.process(noise.next());
            let (b, c) = highs.process(rest);
            let fall = |secs: f32| (-6.9 * t / secs).exp();
            let rise = 1.0 - (-t / (2.0 * crossing).max(0.002)).exp();
            *x += level * rise * (a * fall(low) + b * fall(mid) + c * fall(high));
        }
    }
    out
}

/// The echoes of a shoebox room up to the fifth wall, heard by two ears.
fn echoes(room: &Room, rate: f32, out: &mut [Vec<f32>; 2]) {
    let from = [0.37, 0.24, 0.45].map(f64::from);
    let at = [0.55, 0.71, 0.4].map(f64::from);
    let size = room.size.map(f64::from);
    // The source seen in mirror `n` of a pair of walls.
    let mirror = |axis: usize, n: i32| {
        let inside = if n % 2 == 0 {
            from[axis]
        } else {
            1.0 - from[axis]
        };
        (f64::from(n) + inside) * size[axis]
    };
    for (ch, x) in out.iter_mut().enumerate() {
        let ear = at[0] * size[0] + if ch == 0 { -0.12 } else { 0.12 };
        let distance = |n: [i32; 3]| {
            let a = mirror(0, n[0]) - ear;
            let b = mirror(1, n[1]) - at[1] * size[1];
            let c = mirror(2, n[2]) - at[2] * size[2];
            (a * a + b * b + c * c).sqrt()
        };
        let direct = distance([0; 3]);
        let range = || -5..=5_i32;
        for (a, b) in range().flat_map(|a| range().map(move |b| (a, b))) {
            for c in range() {
                let walls = a.abs() + b.abs() + c.abs();
                if walls == 0 || walls > 5 {
                    continue;
                }
                let way = distance([a, b, c]);
                // Relative to the direct sound, which is the dry signal.
                let i = ((way - direct).max(0.0) / f64::from(SOUND) * f64::from(rate)) as usize;
                let gain = room.walls.powi(walls) * (direct / way) as f32;
                // The head shades the far ear; every other echo is upside down.
                let side = (mirror(0, a) - at[0] * size[0]).signum() as f32;
                let near = if (ch == 0) == (side < 0.0) { 1.0 } else { 0.7 };
                let sign = if (a + 2 * b + 3 * c) % 2 == 0 {
                    1.0
                } else {
                    -1.0
                };
                if let Some(x) = x.get_mut(i) {
                    *x += gain * near * sign;
                }
            }
        }
    }
}

/// Two springs: every echo is a chirp, because high tones run slower through a spring.
fn spring(rate: f32) -> [Vec<f32>; 2] {
    let len = (2.4 * rate) as usize;
    [0.033_f32, 0.041].map(|way| {
        let mut out = vec![0.0; len];
        for n in 0..40 {
            let start = way * (2 * n + 1) as f32;
            let gain = 0.8_f32.powi(n) * if n % 2 == 0 { 1.0 } else { -1.0 };
            // From 100 Hz up to 4.5 kHz, longer with every turn.
            let long = 0.02 * (1.0 + 0.7 * n as f32);
            let from = (start * rate) as usize;
            for (i, x) in out.iter_mut().skip(from).enumerate() {
                let t = i as f32 / rate / long;
                if t >= 1.0 {
                    break;
                }
                let turns = long * (100.0 * t + 4_400.0 * t * t * t / 3.0);
                let window = (std::f32::consts::PI * t).sin();
                *x += gain * window * (std::f32::consts::TAU * turns).sin() / long.sqrt();
            }
        }
        out
    })
}

/// A cheap little speaker: hardly any lows or highs and a boxy ringing.
fn speaker(rate: f32) -> [Vec<f32>; 2] {
    let len = (0.06 * rate) as usize;
    let out: Vec<f32> = (0..len)
        .map(|i| {
            let t = i as f32 / rate;
            let ring = |hz: f32, secs: f32| {
                (-t / secs).exp() * (std::f32::consts::TAU * hz * t).sin() * hz / 1_000.0
            };
            ring(480.0, 0.003) + 0.8 * ring(1_150.0, 0.0012) + 0.9 * ring(2_700.0, 0.0006)
        })
        .collect();
    [out.clone(), out]
}

/// A recording at `rate`, from where it begins to sound.
fn recording(audio: &AudioData, rate: f32) -> [Vec<f32>; 2] {
    let step = f64::from(audio.sample_rate) / f64::from(rate);
    let peak = audio.channels.iter().flatten();
    let peak = peak.fold(0.0_f32, |m, x| m.max(x.abs()));
    let starts = |x: &Vec<f32>| x.iter().position(|x| x.abs() > 0.003 * peak);
    let first = audio.channels.iter().filter_map(starts).min();
    // A little before, so the attack is whole.
    let first = first.unwrap_or(0).saturating_sub(16);
    let channel = |ch: usize| {
        let Some(x) = audio.channels.get(ch).or(audio.channels.first()) else {
            return Vec::new();
        };
        let x = x.get(first..).unwrap_or(&[]);
        let frames = ((x.len() as f64 / step) as usize).min((MAX_SECS * rate) as usize);
        // A broken value in the file would never leave the filters again.
        let value = |i: usize| Some(cubic(x, i as f64 * step)).filter(|x| x.is_finite());
        (0..frames).map(|i| value(i).unwrap_or(0.0)).collect()
    };
    [channel(0), channel(1)]
}

/// Cuts the response to `share` of its length, dying away towards the end, and gives it the
/// loudness of the dry sound (for noise).
fn finish(mut x: [Vec<f32>; 2], share: f32) -> [Vec<f32>; 2] {
    let frames = x[0].len().max(x[1].len());
    let keep = ((frames as f32 * share) as usize).max(1);
    if share < 1.0 {
        for x in &mut x {
            x.truncate(keep);
            for (i, x) in x.iter_mut().enumerate() {
                *x *= (-5.0 * i as f32 / keep as f32).exp();
            }
        }
    }
    // The end of a response that was cut off must not click.
    let fade = (keep / 10).min(480);
    for x in &mut x {
        for (i, x) in x.iter_mut().rev().take(fade).enumerate() {
            *x *= i as f32 / fade as f32;
        }
    }
    let energy = x.iter().flatten().map(|x| x * x).sum::<f32>() / 2.0;
    if energy > 1e-12 {
        let gain = 1.0 / energy.sqrt();
        x.iter_mut().flatten().for_each(|x| *x *= gain);
    }
    x
}

/// Where a response comes from.
#[derive(Debug, Clone)]
pub enum Source {
    /// One of [`NAMES`].
    Room(usize),
    /// A recording of the user.
    Own(Arc<AudioData>),
}

/// A [`Kernel`] that is in use, and what it was made from.
struct Known {
    room: Option<usize>,
    own: Weak<AudioData>,
    share: f32,
    rate: f32,
    kernel: Weak<Kernel>,
}

static KNOWN: Mutex<Vec<Known>> = Mutex::new(Vec::new());

/// The prepared response of `source` (`share` of its length) at `rate`. Shared with every
/// other reverb that uses the same one: every rebuild of the audio graph asks again. Not for
/// the audio thread.
pub fn kernel(source: &Source, share: f32, rate: f32) -> Arc<Kernel> {
    let (room, own) = match source {
        Source::Room(i) => (Some(*i), Weak::new()),
        Source::Own(audio) => (None, Arc::downgrade(audio)),
    };
    let find = || {
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|k| k.kernel.strong_count() > 0);
        let same =
            |k: &&Known| (k.room, k.share, k.rate) == (room, share, rate) && k.own.ptr_eq(&own);
        known.iter().find(same).and_then(|k| k.kernel.upgrade())
    };
    if let Some(kernel) = find() {
        return kernel;
    }
    let response = match source {
        Source::Room(i) => compute(*i, rate),
        Source::Own(audio) => recording(audio, rate),
    };
    let [left, right] = finish(response, share);
    let kernel = Arc::new(Kernel::new(&left, &right));
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    known.push(Known {
        room,
        own,
        share,
        rate,
        kernel: Arc::downgrade(&kernel),
    });
    kernel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_room_sounds_and_dies_away() {
        for (i, name) in NAMES.iter().enumerate() {
            for rate in [44_100.0, 96_000.0] {
                let [l, r] = finish(compute(i, rate), 1.0);
                assert!(l.len() > 1_000 && l.len() == r.len(), "{name}");
                assert!(l.iter().chain(&r).all(|x| x.is_finite()), "{name}");
                let energy = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
                let (left, right) = (energy(&l), energy(&r));
                assert!((left + right - 2.0).abs() < 0.01, "{name}");
                assert!(
                    (left / right).clamp(0.6, 1.6) == left / right,
                    "{name}: {left} {right}"
                );
                let (early, late) = l.split_at(l.len() / 2);
                let later_is_louder = energy(late) > energy(early);
                assert_eq!(later_is_louder, *name == "Backwards", "{name}");
            }
        }
    }

    #[test]
    fn a_recording_begins_with_its_sound_and_keeps_its_length() {
        let mut x = vec![0.0; 24_000];
        x[4_800] = 0.5;
        x[14_400] = -0.25;
        let audio = AudioData {
            sample_rate: 24_000,
            channels: vec![x],
        };
        let [l, r] = finish(recording(&audio, 48_000.0), 1.0);
        assert_eq!(l, r);
        let peak = |x: &[f32]| {
            let all = x.iter().map(|x| x.abs()).enumerate();
            all.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0
        };
        // 0.4 s apart, whatever the rate.
        assert_eq!(peak(&l), 32);
        assert_eq!(peak(&l[1_000..]) + 1_000, 32 + 19_200);
        assert!(finish(recording(&audio, 48_000.0), 0.5)[0].len() < l.len() / 2 + 2);
    }

    #[test]
    fn a_missing_or_broken_recording_does_no_harm() {
        let audio = |channels| AudioData {
            sample_rate: 48_000,
            channels,
        };
        let [l, r] = finish(recording(&audio(Vec::new()), 48_000.0), 1.0);
        assert!(l.iter().chain(&r).all(|x| *x == 0.0));
        let mut x = vec![0.1; 1_000];
        x[500] = f32::NAN;
        x[600] = f32::INFINITY;
        let [l, _] = finish(recording(&audio(vec![x]), 48_000.0), 1.0);
        assert!(l.len() == 1_000 && l.iter().all(|x| x.is_finite()));
        assert!(l[100] > 0.0);
    }

    #[test]
    fn the_same_response_is_shared() {
        let a = kernel(&Source::Room(0), 1.0, 48_000.0);
        let b = kernel(&Source::Room(0), 1.0, 48_000.0);
        assert!(Arc::ptr_eq(&a, &b));
        let shorter = kernel(&Source::Room(0), 0.5, 48_000.0);
        assert!(shorter.frames() < a.frames());
        let own = |x: f32| {
            Arc::new(AudioData {
                sample_rate: 48_000,
                channels: vec![vec![x; 100]],
            })
        };
        let (one, two) = (Source::Own(own(0.1)), Source::Own(own(0.2)));
        let first = kernel(&one, 1.0, 48_000.0);
        assert!(Arc::ptr_eq(&first, &kernel(&one, 1.0, 48_000.0)));
        assert!(!Arc::ptr_eq(&first, &kernel(&two, 1.0, 48_000.0)));
    }
}
