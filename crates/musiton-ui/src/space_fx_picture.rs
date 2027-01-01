//! Live pictures of the effects that repeat or move the sound: reverb, convolution reverb,
//! delay, chorus, flanger and phaser. Their time axes are fixed, so a longer time looks
//! longer.

use std::f32::consts::TAU;

use crate::device_picture::{db_to_gain, Ink, Look, Picture, N};

/// Longest time on the axis of reverbs (seconds).
const TAIL_SECS: f32 = 20.0;
/// Longest time on the axis of the delay.
const ECHO_SECS: f32 = 12.0;
/// What the LFO pictures show (seconds).
pub(crate) const LFO_SECS: f32 = 4.0;

/// Where `t` seconds are on the axis of a reverb: short times get more room than long ones.
fn tail_x(t: f32) -> f32 {
    (t.max(0.0) / TAIL_SECS).cbrt().min(1.0)
}

/// Marks for the time axis `x`.
fn seconds(mut p: Picture, x: fn(f32) -> f32) -> Picture {
    for (secs, label) in [(0.1, "0.1 s"), (1.0, "1 s"), (5.0, "5 s")] {
        p.marks.push((x(secs), label));
    }
    p
}

/// A line up for the left side and down for the right one, both 0 … 1.
fn both(x: f32, left: f32, right: f32) -> Vec<[f32; 2]> {
    let half = |v: f32| 0.5 * v.clamp(0.0, 1.0);
    vec![[x, 0.5 - half(right)], [x, 0.5 + half(left)]]
}

/// How a room answers a clap.
struct Tail<'a> {
    pre: f32,
    /// Seconds until it has fallen by 60 dB.
    decay: f32,
    width: f32,
    mix: f32,
    /// It gets louder instead and stops after this long.
    backwards: Option<f32>,
    /// Times of the first round of echoes after the pre-delay, left and right in turns.
    echoes: &'a [f32],
}

/// The sound itself (guide) and the room's answer: the left side up, the right side down.
fn tail(title: &'static str, t: &Tail) -> Picture {
    let loud = t.mix.sqrt();
    let level = |at: f32| {
        let since = at - t.pre;
        // The height is in decibels: the tail reaches the middle when it has fallen by 60 dB.
        let fallen = |secs: f32| (1.0 - secs / t.decay.max(1e-3)).max(0.0);
        match t.backwards {
            _ if since < 0.0 => 0.0,
            Some(length) if since > length => 0.0,
            Some(length) => loud * fallen(length - since),
            None => loud * fallen(since),
        }
    };
    let mut p = seconds(Picture::new(title), tail_x);
    p = p.line(Ink::Guide, vec![[0.0, 0.5], [1.0, 0.5]]);
    p = p.line(Ink::Guide, both(0.002, 1.0 - t.mix, 1.0 - t.mix));
    // An echo of one side is heard on the other one as far as the width allows.
    let (near, far) = (0.5 + 0.5 * t.width, 0.5 - 0.5 * t.width);
    for round in 1..=6 {
        for (k, echo) in t.echoes.iter().enumerate() {
            let at = t.pre + echo * round as f32;
            let h = level(at);
            let (l, r) = if k % 2 == 0 { (near, far) } else { (far, near) };
            p = p.line(Ink::Alt, both(tail_x(at), h * l, h * r));
        }
    }
    let end = t.backwards.map(|length| tail_x(t.pre + length));
    let at = |x: f32| level(TAIL_SECS * x.powi(3));
    let edge = move |x: f32| match end {
        // The sudden end is a straight line down.
        Some(end) if x > end => 0.0,
        _ => at(x),
    };
    p.curve(Ink::Main, N * 2, |x| 0.5 + 0.5 * edge(x))
        .curve(Ink::Main, N * 2, |x| 0.5 - 0.5 * edge(x))
}

/// The answer to a clap, and how long low and high sounds ring.
pub(crate) fn reverb(look: &Look) -> Vec<Picture> {
    // The reverb's eight delay lines (seconds at size 1).
    const LINES: [f32; 8] = [
        0.0297, 0.0371, 0.0411, 0.0437, 0.0533, 0.0599, 0.0677, 0.0731,
    ];
    let size = look.or("Size", 1.0).max(0.05);
    let decay = look.or("Decay", 2.0).max(0.05);
    let damping = look.or("Damping", 6_000.0).max(20.0);
    let echoes = LINES.map(|l| l * size);
    let answer = tail(
        "Reverb tail (left up, right down)",
        &Tail {
            pre: look.or("Pre-delay", 0.0).max(0.0),
            decay,
            width: look.or("Width", 1.0).clamp(0.0, 1.0),
            mix: look.or("Mix", 0.25).clamp(0.0, 1.0),
            backwards: None,
            echoes: &echoes,
        },
    );
    // Every round through a line takes a little off the highs.
    let round = echoes.iter().sum::<f32>() / echoes.len() as f32;
    let mut ring = Picture::new("How long lows and highs ring");
    ring.freq_axis = true;
    let ring = ring.curve(Ink::Main, N, move |x| {
        let hz = 20.0 * 1_000.0_f32.powf(x);
        let lost = 3.0 * round / decay + 0.5 * (1.0 + (hz / damping).powi(2)).log10();
        tail_x(3.0 * round / lost)
    });
    vec![answer, ring]
}

/// The answer of the chosen room, and what the low and high cut leave of it.
pub(crate) fn convolution(look: &Look) -> Vec<Picture> {
    // Decay of the mids and the way between two walls (seconds), as in the effect's rooms.
    let (decay, way) = match look.option("Room") {
        Some("Small room") => (0.35, 0.011),
        Some("Studio") => (0.55, 0.019),
        Some("Chamber") => (1.2, 0.016),
        Some("Church") => (2.9, 0.041),
        Some("Cathedral") => (5.5, 0.09),
        Some("Plate") => (2.2, 0.004),
        Some("Spring") => (2.0, 0.035),
        Some("Small speaker") => (0.03, 0.002),
        Some("Backwards") => (2.2, 0.2),
        _ => (2.0, 0.062),
    };
    let share = match look.option("Length") {
        Some("3/4") => 0.75,
        Some("1/2") => 0.5,
        Some("1/4") => 0.25,
        Some("1/8") => 0.125,
        _ => 1.0,
    };
    let backwards = (look.option("Room") == Some("Backwards")).then_some(1.5 * share);
    let answer = tail(
        "Echo of the room (left up, right down)",
        &Tail {
            pre: look.or("Pre-delay", 0.0).max(0.0),
            decay: decay * share,
            width: look.or("Width", 1.0).clamp(0.0, 1.0),
            mix: look.or("Mix", 0.25).clamp(0.0, 1.0),
            backwards,
            echoes: &[way, way * 1.27, way * 1.6, way * 1.93],
        },
    );
    vec![answer, crate::color_fx_picture::echo_tone(look)]
}

/// The dry hit and its echoes (left up, right down), and how the echoes get darker.
pub(crate) fn delay(look: &Look) -> Vec<Picture> {
    let time = if look.or("Tempo sync", 0.0) > 0.5 {
        let b = look.option("Division").and_then(|d| look.beats(d));
        b.unwrap_or(1.0) * 60.0 / look.bpm.max(1.0)
    } else {
        look.or("Time", 0.375)
    }
    // The effect's longest delay is four seconds, also when a note value is longer.
    .clamp(1e-3, 4.0);
    let fb = look.or("Feedback", 0.35).clamp(0.0, 0.99);
    let mix = look.or("Mix", 0.3).clamp(0.0, 1.0);
    let ping = look.or("Ping-pong", 0.0) > 0.5;
    let x = |t: f32| (t / ECHO_SECS).sqrt();
    let mut p = seconds(Picture::new("Echoes (left up, right down)"), |t| {
        (t / ECHO_SECS).sqrt()
    });
    p = p
        .line(Ink::Guide, vec![[0.0, 0.5], [1.0, 0.5]])
        .line(Ink::Guide, both(0.002, 1.0 - mix, 1.0 - mix));
    // Echoes down to −40 dB, as far as the axis goes.
    let mut level = mix;
    for n in 0..64 {
        let at = x(time * (n + 1) as f32);
        if at > 1.0 || level <= 0.01 {
            break;
        }
        let (l, r) = match (ping, n % 2) {
            (false, _) => (level, level),
            (true, 0) => (level, 0.0),
            (true, _) => (0.0, level),
        };
        p = p.line(Ink::Main, both(at, l, r));
        level *= fb;
    }
    let high = look.or("High cut", 20_000.0).max(20.0);
    // The first echo is as bright as the sound; each further one passes the filter again.
    let after = move |echoes: i32, hz: f32| (1.0 + (hz / high).powi(2)).powf(-0.5 * echoes as f32);
    let tone = tone_picture("Second and fifth echo")
        .curve(Ink::Alt, N, move |x| tone_y(after(4, tone_hz(x))))
        .curve(Ink::Main, N, move |x| tone_y(after(1, tone_hz(x))));
    vec![p, tone]
}

/// Frequency at `x` of a picture with a frequency axis.
pub(crate) fn tone_hz(x: f32) -> f32 {
    20.0 * 1_000.0_f32.powf(x)
}

/// Height of `gain` in a tone picture (−36 … +18 dB).
pub(crate) fn tone_y(gain: f32) -> f32 {
    (20.0 * gain.max(1e-6).log10() + 36.0) / 54.0
}

/// An empty tone picture with its 0 dB line.
pub(crate) fn tone_picture(title: &'static str) -> Picture {
    let mut p = Picture::new(title);
    p.freq_axis = true;
    p.line(Ink::Guide, vec![[0.0, tone_y(1.0)], [1.0, tone_y(1.0)]])
}

/// The sine of an LFO at `turns`.
fn sine(turns: f32) -> f32 {
    (turns.rem_euclid(1.0) * TAU).sin()
}

/// A moving delay or filter: where it is over the next seconds, left and right.
struct Sweep<'a> {
    title: &'static str,
    rate: f32,
    /// How far the right side is ahead (turns).
    spread: f32,
    /// Height for a position of the LFO in turns; one function per voice.
    voices: &'a [&'a dyn Fn(f32) -> f32],
}

fn sweep(look: &Look, s: &Sweep) -> Picture {
    let mut p = Picture::new(s.title);
    for voice in s.voices {
        if s.spread > 0.0 {
            p = p.curve(Ink::Alt, N * 6, |x| voice(x * LFO_SECS * s.rate + s.spread));
        }
        p = p.curve(Ink::Main, N * 6, |x| voice(x * LFO_SECS * s.rate));
    }
    p.dot = lfo_dot(look, s.rate).and_then(|x| {
        let y = s.voices.first()?(x * LFO_SECS * s.rate);
        Some([x, y.clamp(0.0, 1.0)])
    });
    p
}

/// Where an LFO of `rate` Hz is now on an axis of [`LFO_SECS`], if that is on it.
pub(crate) fn lfo_dot(look: &Look, rate: f32) -> Option<f32> {
    let shown = f64::from(LFO_SECS * rate).max(1e-6);
    // Jump back by whole turns, so that the dot stays on the curve.
    let turns = (look.time? * f64::from(rate)).rem_euclid(shown.floor().max(1.0));
    let x = (turns / shown) as f32;
    (x <= 1.0).then_some(x)
}

/// A complex number, for filters that work with phases.
#[derive(Clone, Copy)]
struct Turn(f32, f32);

impl Turn {
    /// `size` at an angle of `turns`.
    fn new(size: f32, angle: f32) -> Self {
        Self(size * angle.cos(), size * angle.sin())
    }
}

/// Loudness of the dry sound plus a copy that went through an all-pass or delay once and, by
/// feedback, again and again: |dry + wet · z / (1 − feedback · back)|. `back` is `z` with
/// whatever else the way back adds.
fn comb(dry: f32, wet: f32, feedback: f32, z: Turn, back: Turn) -> f32 {
    let (a, b) = (1.0 - feedback * back.0, -feedback * back.1);
    let d = (a * a + b * b).max(1e-6);
    let (re, im) = ((z.0 * a + z.1 * b) / d, (z.1 * a - z.0 * b) / d);
    (dry + wet * re).hypot(wet * im)
}

/// The moving delays of the voices, and where the voices lie behind the dry sound.
pub(crate) fn chorus(look: &Look) -> Vec<Picture> {
    /// Top of the picture: the longest delay there is.
    const TOP: f32 = 0.042;
    let rate = look.or("Rate", 0.8);
    let depth = look.or("Depth", 0.5);
    let delay = look.or("Delay", 0.012);
    let count = look.or("Voices", 2.0).round().clamp(1.0, 4.0) as usize;
    let mix = look.or("Mix", 0.5);
    let at = |turns: f32, v: usize| {
        delay * (1.0 + 0.4 * depth * sine(turns + v as f32 / count as f32)) / TOP
    };
    let voices: Vec<_> = (0..count).map(|v| move |turns: f32| at(turns, v)).collect();
    let voices: Vec<&dyn Fn(f32) -> f32> =
        voices.iter().map(|f| f as &dyn Fn(f32) -> f32).collect();
    let moving = sweep(
        look,
        &Sweep {
            title: "Delay of the voices",
            rate,
            spread: look.or("Spread", 0.0) * 0.5,
            voices: &voices,
        },
    );
    let mut levels = Picture::new("Dry sound and voices")
        .line(Ink::Guide, vec![[0.004, 0.0], [0.004, 1.0 - 0.5 * mix]]);
    let turns = look
        .time
        .map_or(0.0, |t| (t * f64::from(rate)).fract() as f32);
    for v in 0..count {
        let x = at(turns, v).min(1.0);
        levels = levels.line(Ink::Main, vec![[x, 0.0], [x, mix / count as f32]]);
    }
    vec![moving, levels]
}

/// The moving delay, and the comb it cuts into the sound.
pub(crate) fn flanger(look: &Look) -> Vec<Picture> {
    /// Top of the picture: the longest delay there is.
    const TOP: f32 = 0.01;
    let rate = look.or("Rate", 0.3);
    let depth = look.or("Depth", 0.7);
    let delay = look.or("Delay", 0.002);
    let feedback = look.or("Feedback", 0.5);
    let mix = look.or("Mix", 0.5);
    let spread = look.or("Spread", 0.0) * 0.5;
    let secs = move |turns: f32| (delay * (1.0 - depth * (0.5 + 0.5 * sine(turns)))).max(5e-5);
    let moving = sweep(
        look,
        &Sweep {
            title: "Delay",
            rate,
            spread,
            voices: &[&|turns| (secs(turns) / TOP).sqrt()],
        },
    );
    let turns = look
        .time
        .map_or(0.0, |t| (t * f64::from(rate)).fract() as f32);
    let gain = move |x: f32| {
        let z = Turn::new(1.0, -TAU * tone_hz(x) * secs(turns));
        comb(1.0 - 0.5 * mix, mix, feedback, z, z)
    };
    let sound = tone_picture("What it does to the sound");
    vec![
        moving,
        sound.curve(Ink::Main, N * 4, move |x| tone_y(gain(x))),
    ]
}

/// The notches on their way up and down, and what they do to the sound now.
pub(crate) fn phaser(look: &Look) -> Vec<Picture> {
    let rate = look.or("Rate", 0.4);
    let depth = look.or("Depth", 0.7);
    let center = look.or("Center", 800.0).max(20.0);
    let feedback = look.or("Feedback", 0.4);
    let mix = look.or("Mix", 0.5);
    let stages = look
        .option("Stages")
        .and_then(|s| s.split_whitespace().next()?.parse::<f32>().ok())
        .unwrap_or(6.0);
    let hz = move |turns: f32| (center * (2.0 * depth * sine(turns)).exp2()).clamp(20.0, 20_000.0);
    let moving = sweep(
        look,
        &Sweep {
            title: "Where the notches are",
            rate,
            spread: look.or("Spread", 0.0) * 0.5,
            voices: &[&|turns| (hz(turns) / 20.0).log10() / 3.0],
        },
    );
    let turns = look
        .time
        .map_or(0.0, |t| (t * f64::from(rate)).fract() as f32);
    let now = hz(turns);
    let gain = move |x: f32| {
        let angle = -2.0 * stages * (tone_hz(x) / now).atan();
        // The way back takes one sample more (here at 48 kHz).
        let back = Turn::new(1.0, angle - TAU * tone_hz(x) / 48_000.0);
        comb(
            1.0 - 0.5 * mix,
            0.5 * mix,
            feedback,
            Turn::new(1.0, angle),
            back,
        )
    };
    let sound = tone_picture("What it does to the sound");
    vec![
        moving,
        sound.curve(Ink::Main, N * 4, move |x| tone_y(gain(x))),
    ]
}

/// How a level control follows a loud moment between two quiet ones.
pub(crate) struct Follow {
    /// Gain in dB while it is loud and while it is quiet.
    pub loud: f32,
    /// See [`Follow::loud`].
    pub quiet: f32,
    /// Seconds to get there, to wait after the loud moment, and to get back.
    pub attack: f32,
    /// See [`Follow::attack`].
    pub hold: f32,
    /// See [`Follow::attack`].
    pub release: f32,
}

/// The gain over time: the loud moment begins at a tenth and ends in the middle.
pub(crate) fn over_time(f: &Follow) -> Picture {
    const BEGIN: f32 = 0.1;
    const END: f32 = 0.5;
    /// Lowest gain shown (dB).
    const LOW: f32 = -40.0;
    let toward =
        |from: f32, to: f32, t: f32, secs: f32| to + (from - to) * (-t / secs.max(1e-5)).exp();
    let (loud, quiet) = (f.loud, f.quiet);
    let at = |x: f32| {
        if x < BEGIN {
            return quiet;
        }
        // Short times get more room than long ones.
        let since = 0.3 * ((x.min(END) - BEGIN) / (END - BEGIN)).powi(3);
        let reached = toward(quiet, loud, since, f.attack);
        if x <= END {
            return reached;
        }
        let after = 3.0 * ((x - END) / (1.0 - END)).powi(3);
        if after < f.hold {
            reached
        } else {
            toward(reached, quiet, after - f.hold, f.release)
        }
    };
    let y = |db: f32| 0.05 + 0.8 * (1.0 - db / LOW).clamp(0.0, 1.125);
    Picture::new("Gain when it gets loud and quiet again")
        .line(Ink::Guide, vec![[BEGIN, 0.0], [BEGIN, 1.0]])
        .line(Ink::Guide, vec![[END, 0.0], [END, 1.0]])
        .line(Ink::Guide, vec![[0.0, y(0.0)], [1.0, y(0.0)]])
        .curve(Ink::Main, N * 2, move |x| y(at(x)))
}

/// What a high cut and an output level leave (`order` 2 = 12 dB per octave).
pub(crate) fn high_cut(title: &'static str, hz: f32, order: i32, level_db: f32) -> Picture {
    // A 12 dB filter is out of the way when it is fully open, as in the effects.
    let closed = if order > 1 {
        1.0 - ((hz - 16_000.0) / 4_000.0).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let level = db_to_gain(level_db);
    tone_picture(title).curve(Ink::Main, N, move |x| {
        let w = tone_hz(x) / hz.max(20.0);
        let cut = (1.0 + w.powi(2 * order)).powf(-0.5);
        tone_y((1.0 + (cut - 1.0) * closed) * level)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::params::ParamInfo;

    fn look<'a>(
        params: &'a [ParamInfo],
        value: &'a dyn Fn(&ParamInfo) -> f32,
        time: Option<f64>,
    ) -> Look<'a> {
        Look {
            type_id: "",
            params,
            value,
            bpm: 120.0,
            time,
            beat: None,
            bar: 4.0,
            key: None,
        }
    }

    /// Where the tail has fallen to a tenth of its start.
    fn falls_at(p: &Picture) -> f32 {
        let curve = &p.lines[p.lines.len() - 2].points;
        let top = curve.iter().map(|p| p[1] - 0.5).fold(0.0, f32::max);
        let last = curve.iter().rev().find(|p| p[1] - 0.5 > top * 0.1);
        last.unwrap()[0]
    }

    #[test]
    fn a_longer_reverb_looks_longer_and_highs_ring_shorter() {
        let params = [
            ParamInfo::new(0, "Decay", 0.2, 20.0, 2.0),
            ParamInfo::new(1, "Damping", 1_000.0, 20_000.0, 4_000.0),
            ParamInfo::new(2, "Mix", 0.0, 1.0, 1.0),
        ];
        let draw = |decay: f32| {
            reverb(&look(
                &params,
                &|p| if p.name == "Decay" { decay } else { p.default },
                None,
            ))
        };
        let (short, long) = (draw(0.5), draw(5.0));
        assert!(falls_at(&long[0]) > 1.5 * falls_at(&short[0]));
        let ring = &long[1].lines[0].points;
        assert!(ring[0][1] > ring[N][1] + 0.2);
    }

    #[test]
    fn the_flanger_cuts_notches_and_the_dot_stays_on_the_curve() {
        let params = [
            ParamInfo::new(0, "Rate", 0.05, 5.0, 0.7),
            ParamInfo::new(1, "Mix", 0.0, 1.0, 1.0),
            ParamInfo::new(2, "Feedback", -0.95, 0.95, 0.0),
            ParamInfo::new(3, "Depth", 0.0, 1.0, 0.8),
        ];
        let value = |p: &ParamInfo| p.default;
        for time in [0.3, 3.9, 77.7] {
            let pics = flanger(&look(&params, &value, Some(time)));
            let dot = pics[0].dot.unwrap();
            let curve = &pics[0].lines.last().unwrap().points;
            let near = (dot[0] * (curve.len() - 1) as f32).round() as usize;
            assert!((curve[near][1] - dot[1]).abs() < 0.03, "{time}");
            let sound = &pics[1].lines[1].points;
            let low = sound.iter().map(|p| p[1]).fold(1.0, f32::min);
            assert!(low < tone_y(0.6), "{low}");
        }
    }

    #[test]
    fn the_gain_follows_attack_hold_and_release() {
        let draw = |attack, hold, release| {
            over_time(&Follow {
                loud: -20.0,
                quiet: 0.0,
                attack,
                hold,
                release,
            })
            .lines[3]
                .points
                .clone()
        };
        let at = |c: &[[f32; 2]], x: f32| c[(x * (c.len() - 1) as f32).round() as usize][1];
        let (fast, slow) = (draw(0.001, 0.0, 0.05), draw(0.1, 0.0, 1.0));
        assert!(at(&fast, 0.25) < at(&slow, 0.25) - 0.1);
        assert!(at(&fast, 0.8) > at(&slow, 0.8) + 0.1);
        assert!(at(&draw(0.001, 0.4, 0.05), 0.7) < at(&fast, 0.7) - 0.1);
    }
}
