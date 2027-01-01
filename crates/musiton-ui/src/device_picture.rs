//! Live pictures in the device panel: each built-in device draws what it does from its
//! current parameter values (stored, automated or modulated), so turning a knob shows
//! its effect at once — envelope shapes, filter curves, dynamics curves, saturation
//! curves, echoes, reverb tails, ducking and LFO motion. The MIDI effects' pictures are in
//! [`crate::midi_picture`].

use egui::{Color32, Pos2, Sense, Shape, Stroke, Ui};
use musiton_core::params::{ParamInfo, ParamKind};

use crate::space_fx_picture::{self as space, lfo_dot, LFO_SECS};

/// What a picture is drawn from.
pub struct Look<'a> {
    /// Device type id.
    pub type_id: &'a str,
    /// The device's parameters.
    pub params: &'a [ParamInfo],
    /// The current (plain) value of a parameter.
    pub value: &'a dyn Fn(&ParamInfo) -> f32,
    /// Song tempo in BPM.
    pub bpm: f32,
    /// Song position in seconds while playing: moving parts follow it.
    pub time: Option<f64>,
    /// Song position in beats (quarter notes) since the current time signature began,
    /// while playing: parts synced to the tempo follow it, also after tempo changes.
    pub beat: Option<f64>,
    /// Length of a bar in beats.
    pub bar: f32,
    /// The song's key at this position, if it has one.
    pub key: Option<musiton_core::scale::Scale>,
}

impl Look<'_> {
    /// Length in beats of a note value such as "1/8", "1/4 dotted", "1/16 triplet",
    /// "1 bar" or "4 bars" (bars of the current time signature).
    pub(crate) fn beats(&self, label: &str) -> Option<f32> {
        match label.split_once(' ') {
            Some((n, "bar" | "bars")) => Some(n.parse::<f32>().ok()? * self.bar),
            _ => beats(label),
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<f32> {
        self.params
            .iter()
            .find(|p| p.name == name)
            .map(|p| (self.value)(p))
    }

    pub(crate) fn or(&self, name: &str, default: f32) -> f32 {
        self.get(name).unwrap_or(default)
    }

    /// The chosen option's label of a choice parameter.
    pub(crate) fn option(&self, name: &str) -> Option<&'static str> {
        let p = self.params.iter().find(|p| p.name == name)?;
        let ParamKind::Choice(opts) = p.kind else {
            return None;
        };
        opts.get((self.value)(p).round().max(0.0) as usize).copied()
    }
}

/// How a line is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// The device's result (bright, thick).
    Main,
    /// A second result (e.g. the right channel of a ping-pong delay).
    Alt,
    /// A guide (the unprocessed signal, a marker).
    Guide,
}

/// One line of a picture, in unit space (x and y in 0..1, y up).
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Points.
    pub points: Vec<[f32; 2]>,
    /// How it is drawn.
    pub ink: Ink,
}

/// A small picture of what a device does.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    /// Caption ("Envelope", "Filter" …).
    pub title: &'static str,
    /// Lines, drawn in order.
    pub lines: Vec<Line>,
    /// A moving point while the song plays (e.g. where an LFO is now).
    pub dot: Option<[f32; 2]>,
    /// x is frequency, 20 Hz … 20 kHz on a log scale (shows the live spectrum and a grid).
    pub freq_axis: bool,
    /// Places on the x axis with their labels (e.g. times).
    pub marks: Vec<(f32, &'static str)>,
}

/// Width from the cursor to the edge of what is visible. A header row wider than the window
/// widens everything below it, so `available_width` alone can reach beyond the window.
pub(crate) fn visible_width(ui: &Ui) -> f32 {
    let visible = ui.clip_rect().right() - ui.cursor().left() - 16.0;
    ui.available_width().min(visible)
}

/// How big a device's pictures are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PicSize {
    /// Small.
    S,
    /// Large (default).
    #[default]
    L,
    /// Extra large: as wide as the panel.
    XL,
}

impl Picture {
    pub(crate) fn new(title: &'static str) -> Self {
        Self {
            title,
            lines: Vec::new(),
            dot: None,
            freq_axis: false,
            marks: Vec::new(),
        }
    }

    pub(crate) fn line(mut self, ink: Ink, points: Vec<[f32; 2]>) -> Self {
        self.lines.push(Line { points, ink });
        self
    }

    /// A curve sampled at `n + 1` points of `f(x)` for x in 0..1 (y clamped to 0..1).
    pub(crate) fn curve(self, ink: Ink, n: usize, f: impl Fn(f32) -> f32) -> Self {
        let points = (0..=n)
            .map(|i| {
                let x = i as f32 / n as f32;
                [x, f(x).clamp(0.0, 1.0)]
            })
            .collect();
        self.line(ink, points)
    }
}

/// Points per curve.
pub(crate) const N: usize = 96;

pub(crate) fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Length in beats of a note value such as "1/8", "1/4 dotted", "1/8 triplet", "1 bar".
fn beats(label: &str) -> Option<f32> {
    if label.starts_with("1 bar") {
        return Some(4.0);
    }
    let mut words = label.split_whitespace();
    let (num, den) = words.next()?.split_once('/')?;
    let base = 4.0 * num.parse::<f32>().ok()? / den.parse::<f32>().ok()?;
    Some(match words.next() {
        Some("dotted") => base * 1.5,
        Some("triplet") => base * 2.0 / 3.0,
        _ => base,
    })
}

/// The pictures for a device (none for devices without one).
pub fn pictures(look: &Look) -> Vec<Picture> {
    if let Some(midi) = crate::midi_picture::pictures(look) {
        return midi;
    }
    let mut out = Vec::new();
    match look.type_id {
        "eq" => {}         // The EQ has its own curve over the spectrum.
        "analyzer" => {}   // It has a view of its own (`analyzer_view`).
        "timeshaper" => {} // Its steps are the picture (`time_steps`).
        "compressor" => out.extend(compressor(look)),
        "gate" => out.extend(gate(look)),
        "limiter" => out.extend(limiter(look)),
        "saturation" => {
            out.push(saturation(look));
            out.push(space::high_cut("Tone", look.or("Tone", 20_000.0), 1, 0.0));
        }
        "delay" => out.extend(space::delay(look)),
        "reverb" => out.extend(space::reverb(look)),
        "utility" => out.push(utility(look)),
        "transient" => out.push(transient(look)),
        "ducker" => out.push(ducker(look)),
        "chorus" => out.extend(space::chorus(look)),
        "flanger" => out.extend(space::flanger(look)),
        "phaser" => out.extend(space::phaser(look)),
        "tremolo" => out.push(tremolo(look)),
        "bitcrusher" => {
            out.push(crate::color_fx_picture::bitcrusher(look));
            out.push(space::high_cut("Tone", look.or("Tone", 20_000.0), 2, 0.0));
        }
        "multidrive" => out.extend(crate::color_fx_picture::multidrive(look)),
        "multiband" => out.extend(crate::color_fx_picture::multiband(look)),
        "loudness" => out.push(crate::color_fx_picture::loudness(look)),
        "vintage" => out.extend(crate::color_fx_picture::vintage(look)),
        "convolution" => out.extend(space::convolution(look)),
        "granular" => {
            out.push(grains(look));
            out.push(envelope(look));
            out.push(filter(look));
        }
        "beatrepeat" => {
            out.push(crate::tempo_fx_picture::beat_repeat(look));
            let tone = look.or("Tone", 20_000.0);
            out.push(space::high_cut("Tone of the repeats", tone, 2, 0.0));
        }
        "autofilter" => {
            out.push(filter(look));
            out.push(lfo(look, "LFO rate", look.option("LFO shape")));
        }
        _ => {
            if look.get("Attack").is_some() || look.get("Release").is_some() {
                out.push(envelope(look));
            }
            if look.get("Cutoff").is_some() && look.get("Resonance").is_some() {
                out.push(filter(look));
            }
        }
    }
    out
}

/// Amplitude envelope of a held note and its release (note-off marked).
fn envelope(look: &Look) -> Picture {
    let a = look.or("Attack", 0.002).max(0.0);
    let r = look.or("Release", 0.0).max(0.0);
    let sustain = look.get("Sustain");
    let d = look.or("Decay", if sustain.is_some() { 0.0 } else { 1.0 });
    // Without a sustain level the note dies away over "Decay" (−60 dB).
    let (s, plateau) = match sustain {
        Some(s) => (s.clamp(0.0, 1.0), 0.3 * (a + d + r).max(0.05)),
        None => (0.0, 0.0),
    };
    let off = a + if sustain.is_some() { d + plateau } else { d };
    let total = (off + r).max(1e-3);
    let held = |t: f32| {
        if t < a {
            t / a.max(1e-6)
        } else if sustain.is_some() {
            s + (1.0 - s) * (-(t - a) * 5.0 / d.max(1e-6)).exp()
        } else {
            (-(t - a) * 6.9 / d.max(1e-6)).exp()
        }
    };
    let at_off = held(off);
    let level = move |x: f32| {
        let t = x * total;
        if t <= off {
            held(t)
        } else {
            at_off * (-(t - off) * 6.9 / r.max(1e-6)).exp()
        }
    };
    let mark = off / total;
    Picture::new("Envelope")
        .line(Ink::Guide, vec![[mark, 0.0], [mark, 1.0]])
        .curve(Ink::Main, N * 2, level)
}

/// The grains that start within half a second: how long, how close and how hard they are.
fn grains(look: &Look) -> Picture {
    const SPAN: f32 = 0.5;
    /// Most of them lie over each other (as in the instrument).
    const OVERLAP: f32 = 12.0;
    let size = look.or("Grain size", 0.12).max(0.001);
    let rate = look.option("Grain rate").and_then(|r| look.beats(r));
    let every = match rate {
        Some(b) => b * 60.0 / look.bpm.max(1.0),
        None => 1.0 / look.or("Density", 40.0).max(0.1),
    }
    .max(size / OVERLAP);
    let fade = (0.5 * (1.0 - look.or("Hardness", 0.0))).max(0.01);
    let window = |t: f32| {
        let edge = (t.min(1.0 - t) / fade).clamp(0.0, 1.0);
        0.5 - 0.5 * (edge * std::f32::consts::PI).cos()
    };
    let mut p = Picture::new("Grains");
    let count = (SPAN / every).ceil() as usize;
    for k in 0..count.min(100) {
        let start = k as f32 * every / SPAN;
        let points = (0..=16)
            .map(|i| i as f32 / 16.0)
            .map(|t| [start + t * size / SPAN, 0.9 * window(t)])
            .filter(|p| p[0] <= 1.0)
            .collect();
        p = p.line(if k == 0 { Ink::Main } else { Ink::Guide }, points);
    }
    p
}

/// Filter response over 20 Hz … 20 kHz (−36 … +18 dB); with an envelope also where it goes
/// when the sound is loud.
fn filter(look: &Look) -> Picture {
    let mut fc = look.or("Cutoff", 1_000.0).max(20.0);
    if let (Some(t), Some(amount)) = (look.time, look.get("LFO amount")) {
        let rate = look.or("LFO rate", 1.0);
        fc *= (amount * (t as f32 * rate * std::f32::consts::TAU).sin()).exp2();
    }
    let q = 0.707 + look.or("Resonance", 0.0).clamp(0.0, 1.0) * 8.0;
    let mode = look
        .option("Mode")
        .or_else(|| look.option("Filter"))
        .unwrap_or("Low-pass");
    let steep = look
        .option("Filter slope")
        .is_some_and(|s| s.starts_with("24"));
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let response = move |x: f32, fc: f32| {
        let w = 20.0 * 1000.0_f32.powf(x) / fc;
        // The filter as a complex number: its top over `a + jb`.
        let (a, b) = (1.0 - w * w, w / q);
        let size = (a * a + b * b).max(1e-12);
        let (re, im) = match mode {
            "High-pass" => (-w * w * a / size, w * w * b / size),
            "Band-pass" => (b * b / size, b * a / size),
            _ => (a / size, -b / size),
        };
        let mag = if steep {
            re * re + im * im
        } else {
            (1.0 - mix + mix * re).hypot(mix * im)
        };
        (20.0 * mag.max(1e-6).log10() + 36.0) / 54.0
    };
    let zero = 36.0 / 54.0;
    let mut p = Picture::new("Filter");
    p.freq_axis = true;
    p = p.line(Ink::Guide, vec![[0.0, zero], [1.0, zero]]);
    let envelope = look.get("Envelope").filter(|e| *e != 0.0);
    if let Some(octaves) = envelope {
        let loud = (fc * octaves.exp2()).clamp(20.0, 20_000.0);
        p = p.curve(Ink::Alt, N, |x| response(x, loud));
    }
    p.curve(Ink::Main, N, |x| response(x, fc))
}

/// Input → output level (−60 … 0 dB on both axes).
fn transfer(title: &'static str, out_db: impl Fn(f32) -> f32) -> Picture {
    Picture::new(title)
        .line(Ink::Guide, vec![[0.0, 0.0], [1.0, 1.0]])
        .curve(Ink::Main, N, |x| (out_db(x * 60.0 - 60.0) + 60.0) / 60.0)
}

fn compressor(look: &Look) -> Vec<Picture> {
    let thr = look.or("Threshold", -18.0);
    let ratio = look.or("Ratio", 4.0).max(1.0);
    let knee = look.or("Knee", 0.0);
    let makeup = look.or("Makeup", 0.0);
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let change = move |level: f32| {
        let over = level - thr;
        let slope = 1.0 / ratio - 1.0;
        let gr = if knee > 0.0 && over.abs() <= knee / 2.0 {
            slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
        } else if over > 0.0 {
            slope * over
        } else {
            0.0
        };
        // Mix adds the untouched sound.
        20.0 * (1.0 - mix + mix * db_to_gain(gr + makeup))
            .max(1e-6)
            .log10()
    };
    let curve = transfer("Compression", move |level| level + change(level));
    let follow = space::over_time(&space::Follow {
        loud: change(0.0),
        quiet: change(-60.0),
        attack: look.or("Attack", 0.005),
        hold: 0.0,
        release: look.or("Release", 0.15),
    });
    vec![curve, follow]
}

fn gate(look: &Look) -> Vec<Picture> {
    let thr = look.or("Threshold", -40.0);
    let range = look.or("Range", -80.0);
    let change = move |level: f32| if level >= thr { 0.0 } else { range };
    let follow = space::over_time(&space::Follow {
        loud: 0.0,
        quiet: range,
        attack: look.or("Attack", 0.001),
        hold: look.or("Hold", 0.05),
        release: look.or("Release", 0.1),
    });
    vec![transfer("Gate", move |level| level + change(level)), follow]
}

fn limiter(look: &Look) -> Vec<Picture> {
    let ceiling = look.or("Ceiling", -0.3);
    let input = look.or("Input gain", 0.0);
    let curve = transfer("Limiting", move |level| (level + input).min(ceiling));
    // A hit at 0 dB and then sound that fits: the limiter looks ahead, so it is never late.
    let follow = space::over_time(&space::Follow {
        loud: ceiling - input - 6.0,
        quiet: 0.0,
        attack: 0.0,
        hold: 0.0,
        release: look.or("Release", 0.05),
    });
    vec![curve, follow]
}

/// Volume of both channels over a few seconds.
fn tremolo(look: &Look) -> Picture {
    use musiton_core::modulation::LfoShape;
    let depth = look.or("Depth", 0.5).clamp(0.0, 1.0);
    let spread = look.or("Spread", 0.0).clamp(0.0, 1.0);
    let phase = look.or("Phase", 0.0);
    let name = look.option("Shape").unwrap_or("Sine");
    let shape = LfoShape::ALL
        .into_iter()
        .find(|s| s.name() == name)
        .unwrap_or_default();
    let top = match shape {
        LfoShape::Sine | LfoShape::Triangle => 0.25,
        _ => 0.0,
    };
    let synced = look.or("Tempo sync", 1.0) > 0.5;
    let period = look.option("Division").and_then(|d| look.beats(d));
    let period = period.unwrap_or(1.0).max(1e-3);
    let rate = if synced {
        look.bpm.max(1.0) / 60.0 / period
    } else {
        look.or("Rate", 4.0)
    };
    let raw = move |x: f32, right: bool| {
        let at = f64::from(x * LFO_SECS * rate + phase) + top;
        let v = match shape {
            LfoShape::Random if right => shape.value(at) * (1.0 - 2.0 * spread),
            _ if right => shape.value(at + 0.5 * f64::from(spread)),
            _ => shape.value(at),
        };
        1.0 - depth * 0.5 * (1.0 - v)
    };
    // Jumps take 2 to 42 ms (three time constants), as in the effect.
    let edge = (0.002 + 0.04 * look.or("Smooth", 0.1)) / 3.0;
    let steps = N * 16;
    let glide = 1.0 - (-LFO_SECS / steps as f32 / edge).exp();
    let wave = |right: bool| -> Vec<[f32; 2]> {
        // A run-up, so that the picture starts as it goes on.
        let mut g = raw(-0.1, right);
        let mut points = Vec::with_capacity(steps + 1);
        for i in -(steps as i32) / 10..=steps as i32 {
            let x = i as f32 / steps as f32;
            g += (raw(x, right) - g) * glide;
            if i >= 0 {
                points.push([x, 0.05 + 0.9 * g.clamp(0.0, 1.0)]);
            }
        }
        points
    };
    let beats = look.beat.map(|b| b / f64::from(period));
    let now = if synced {
        beats.map(|b| b / f64::from(rate))
    } else {
        look.time
    };
    let mut p = Picture::new("Volume");
    if spread > 0.0 {
        p = p.line(Ink::Alt, wave(true));
    }
    let left = wave(false);
    let there = Look { time: now, ..*look };
    p.dot = lfo_dot(&there, rate).and_then(|x| {
        let point = left.get((x * steps as f32).round() as usize)?;
        Some([x, point[1]])
    });
    p.line(Ink::Main, left)
}

/// Waveshaper: input −1 … 1 → output −1 … 1.
fn saturation(look: &Look) -> Picture {
    let drive = db_to_gain(look.or("Drive", 0.0));
    let out = db_to_gain(look.or("Output", 0.0));
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let kind = look.option("Character").unwrap_or("Soft");
    let shape = move |x: f32| match kind {
        "Hard" => x.clamp(-1.0, 1.0),
        "Tube" if x >= 0.0 => (x * 1.2).tanh() / 1.2_f32.tanh(),
        _ => x.tanh(),
    };
    Picture::new("Saturation")
        .line(Ink::Guide, vec![[0.0, 0.0], [1.0, 1.0]])
        .curve(Ink::Main, N, move |x| {
            let i = x * 2.0 - 1.0;
            let y = (mix * shape(i * drive) + (1.0 - mix) * i) * out;
            (y + 1.0) / 2.0
        })
}

/// Stereo picture: left and right as two rays, spread by the width, scaled by balance.
fn utility(look: &Look) -> Picture {
    let width = look.or("Width", 1.0).clamp(0.0, 2.0);
    let bal = look.or("Balance", 0.0).clamp(-1.0, 1.0);
    let gain = db_to_gain(look.or("Gain", 0.0)).min(2.0) / 2.0;
    let quarter = std::f32::consts::FRAC_PI_4;
    // A side turned over points down from the middle of the picture.
    let flipped = |name: &str| look.or(name, 0.0) > 0.5;
    let (flip_l, flip_r) = (flipped("Invert L"), flipped("Invert R"));
    let side = |points: Vec<[f32; 2]>, flip: bool| -> Vec<[f32; 2]> {
        let turn = |[x, y]: [f32; 2]| [x, if flip { 0.5 - 0.5 * y } else { y }];
        points.into_iter().map(turn).collect()
    };
    // A ray from the bottom centre at angle `a` (0 = straight up) and length `len`.
    let ray = |a: f32, len: f32| {
        vec![
            [0.5, 0.0],
            [0.5 + 0.5 * len * a.sin(), (len * a.cos()).max(0.0)],
        ]
    };
    let spread = quarter * width;
    Picture::new("Stereo")
        // Normal width at full level, for comparison.
        .line(Ink::Guide, ray(-quarter, 1.0))
        .line(Ink::Guide, ray(quarter, 1.0))
        .line(
            Ink::Main,
            side(ray(-spread, gain * (1.0 - bal).min(1.0)), flip_l),
        )
        .line(
            Ink::Alt,
            side(ray(spread, gain * (1.0 + bal).min(1.0)), flip_r),
        )
}

/// A drum hit before (guide) and after shaping.
fn transient(look: &Look) -> Picture {
    let attack = look.or("Attack", 0.0);
    let sustain = look.or("Sustain", 0.0);
    let out = db_to_gain(look.or("Output", 0.0));
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let hit = |x: f32| {
        if x < 0.03 {
            x / 0.03
        } else {
            (-(x - 0.03) * 7.0).exp()
        }
    };
    Picture::new("Transient")
        .curve(Ink::Guide, N, move |x| hit(x) * 0.5)
        .curve(Ink::Main, N, move |x| {
            let early = (-x * 25.0).exp();
            let g = db_to_gain(12.0 * (attack * early + sustain * (1.0 - early)));
            hit(x) * (1.0 - mix + mix * g * out) * 0.5
        })
}

/// Volume over two beats of the ducking rate.
fn ducker(look: &Look) -> Picture {
    let period = look.option("Rate").and_then(beats).unwrap_or(1.0) * 60.0 / look.bpm.max(1.0);
    let floor = db_to_gain(-look.or("Depth", 12.0));
    let hold = look.or("Hold", 0.03);
    let rel = look.or("Release", 0.15).max(1e-3);
    let pre = look.or("Pre-dip", 0.0);
    let span = period * 2.0;
    let gain = move |t: f32| {
        // Hits fall on every period; the dip starts "Pre-dip" before each one.
        let since = t.rem_euclid(period);
        let until = period - since;
        let g = if until < pre {
            floor + (1.0 - floor) * until / pre.max(1e-6)
        } else if since < hold {
            floor
        } else {
            1.0 - (1.0 - floor) * (-(since - hold) * 4.0 / rel).exp()
        };
        g.clamp(0.0, 1.0)
    };
    let mut p = Picture::new("Ducking").curve(Ink::Main, N * 2, move |x| gain(x * span));
    if let Some(t) = look.time {
        let x = (t as f32).rem_euclid(span) / span;
        p.dot = Some([x, gain(x * span)]);
    }
    p
}

/// An LFO over a few seconds (sine unless `shape` says otherwise), scaled by its amount.
fn lfo(look: &Look, rate_name: &str, shape: Option<&'static str>) -> Picture {
    let rate = look.or(rate_name, 1.0).max(1e-3);
    let depth = look
        .get("Depth")
        .or_else(|| look.get("LFO amount").map(|a| a / 4.0))
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    let wave = move |phase: f32| {
        let p = phase.rem_euclid(1.0);
        match shape {
            Some("Triangle") => 1.0 - 4.0 * (p - 0.5).abs(),
            Some("Square") => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Some("Random") => {
                let k = phase.floor() as i32 as u32;
                (k.wrapping_mul(2_654_435_761) >> 16) as f32 / 32_768.0 - 1.0
            }
            _ => (p * std::f32::consts::TAU).sin(),
        }
    };
    let y = move |phase: f32| 0.5 + 0.45 * depth * wave(phase);
    let mut p = Picture::new("LFO").line(Ink::Guide, vec![[0.0, 0.5], [1.0, 0.5]]);
    let spread = look.or("Spread", 0.0) * 0.5;
    if spread > 0.0 {
        p = p.curve(Ink::Alt, N * 8, |x| y(x * LFO_SECS * rate + spread));
    }
    p = p.curve(Ink::Main, N * 8, |x| y(x * LFO_SECS * rate));
    p.dot = lfo_dot(look, rate).map(|x| [x, y(x * LFO_SECS * rate)]);
    p
}

/// What [`show`] draws besides the pictures.
#[derive(Default)]
pub struct Extras<'a> {
    /// The same pictures without modulation: drawn dashed where they differ.
    pub base: &'a [Picture],
    /// Live spectrum (dB at log-spaced frequencies 20 Hz … 20 kHz) behind frequency pictures.
    pub spectrum: Option<&'a [f32]>,
    /// Size.
    pub size: PicSize,
}

/// Draws a dashed polyline.
fn dashed(painter: &egui::Painter, pts: &[Pos2], stroke: Stroke) {
    for w in pts.windows(2) {
        painter.add(Shape::dashed_line(&[w[0], w[1]], stroke, 4.0, 3.0));
    }
}

/// Draws the pictures side by side.
pub fn show(ui: &mut Ui, pictures: &[Picture], extras: &Extras) {
    if pictures.is_empty() {
        return;
    }
    let v = ui.visuals();
    let (bg, main, alt, guide, text) = (
        v.extreme_bg_color,
        // The EQ curve's colours.
        if v.dark_mode {
            Color32::from_rgb(255, 210, 80)
        } else {
            Color32::from_rgb(190, 120, 0)
        },
        Color32::from_rgb(90, 140, 210),
        v.weak_text_color().gamma_multiply(0.6),
        v.weak_text_color(),
    );
    let n = pictures.len() as f32;
    let size = match extras.size {
        PicSize::S => egui::vec2(200.0, 64.0),
        PicSize::L => egui::vec2(320.0, 120.0),
        PicSize::XL => egui::vec2(
            ((visible_width(ui) - 8.0 * (n - 1.0)) / n).max(320.0),
            200.0,
        ),
    };
    let big = extras.size != PicSize::S;
    ui.horizontal_wrapped(|ui| {
        for (i, pic) in pictures.iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, bg);
            let inner = rect.shrink(4.0);
            let to = |[x, y]: [f32; 2]| {
                Pos2::new(
                    inner.left() + x * inner.width(),
                    inner.bottom() - y * inner.height(),
                )
            };
            if pic.freq_axis {
                // Live spectrum (−90 … 0 dB over the full height), filled.
                if let Some(spec) = extras.spectrum.filter(|s| s.len() > 2) {
                    // Smoothed over three neighbours, drawn as a filled area.
                    let k = (spec.len() - 1) as f32;
                    let y = |j: usize| {
                        let a = spec[j.saturating_sub(1)];
                        let c = spec[(j + 1).min(spec.len() - 1)];
                        let db = (a + 2.0 * spec[j] + c) / 4.0;
                        ((db + 90.0) / 90.0).clamp(0.0, 1.0)
                    };
                    let fill = main.gamma_multiply(0.22);
                    let mut mesh = egui::Mesh::default();
                    for j in 0..spec.len() {
                        let x = j as f32 / k;
                        mesh.colored_vertex(to([x, 0.0]), fill);
                        mesh.colored_vertex(to([x, y(j)]), fill);
                        if j > 0 {
                            let i = (2 * j) as u32;
                            mesh.add_triangle(i - 2, i - 1, i);
                            mesh.add_triangle(i - 1, i + 1, i);
                        }
                    }
                    painter.add(Shape::mesh(mesh));
                    let top: Vec<Pos2> =
                        (0..spec.len()).map(|j| to([j as f32 / k, y(j)])).collect();
                    painter.add(Shape::line(
                        top,
                        Stroke::new(1.0, main.gamma_multiply(0.45)),
                    ));
                }
            }
            let hertz = [(100.0_f32, "100"), (1_000.0, "1k"), (10_000.0, "10k")];
            let hertz = hertz.map(|(f, label)| ((f / 20.0).log10() / 3.0, label));
            let shown = if pic.freq_axis { &hertz[..] } else { &[] };
            if big {
                for &(x, label) in shown.iter().chain(&pic.marks) {
                    let top = to([x, 1.0]);
                    painter.vline(
                        top.x,
                        inner.y_range(),
                        Stroke::new(1.0, guide.gamma_multiply(0.5)),
                    );
                    painter.text(
                        to([x, 0.0]) + egui::vec2(3.0, -2.0),
                        egui::Align2::LEFT_BOTTOM,
                        label,
                        egui::FontId::proportional(9.0),
                        text,
                    );
                }
            }
            // The unmodulated picture, dashed, where modulation moves it.
            let base = extras.base.get(i).filter(|b| *b != pic);
            if let Some(b) = base {
                for line in b.lines.iter().filter(|l| l.ink == Ink::Main) {
                    let pts: Vec<Pos2> = line.points.iter().copied().map(to).collect();
                    dashed(&painter, &pts, Stroke::new(1.5, guide));
                }
            }
            for line in &pic.lines {
                let (color, width) = match line.ink {
                    Ink::Main => (main, if big { 2.5 } else { 2.0 }),
                    Ink::Alt => (alt, 1.0),
                    Ink::Guide => (guide, 1.0),
                };
                let pts: Vec<Pos2> = line.points.iter().copied().map(to).collect();
                painter.add(Shape::line(pts, Stroke::new(width, color)));
            }
            if let Some(dot) = pic.dot {
                painter.circle_filled(to(dot), 3.0, Color32::WHITE);
            }
            painter.text(
                rect.left_top() + egui::vec2(6.0, 4.0),
                egui::Align2::LEFT_TOP,
                pic.title,
                egui::FontId::proportional(if big { 12.0 } else { 10.0 }),
                text,
            );
            if base.is_some() {
                painter.text(
                    rect.right_top() + egui::vec2(-6.0, 4.0),
                    egui::Align2::RIGHT_TOP,
                    "- - modulated",
                    egui::FontId::proportional(10.0),
                    text,
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look<'a>(
        type_id: &'a str,
        params: &'a [ParamInfo],
        value: &'a dyn Fn(&ParamInfo) -> f32,
    ) -> Look<'a> {
        Look {
            type_id,
            params,
            value,
            bpm: 120.0,
            time: None,
            beat: None,
            bar: 4.0,
            key: None,
        }
    }

    const ADSR: [ParamInfo; 4] = [
        ParamInfo::new(0, "Attack", 0.001, 5.0, 0.1),
        ParamInfo::new(1, "Decay", 0.001, 5.0, 0.3),
        ParamInfo::new(2, "Sustain", 0.0, 1.0, 0.5),
        ParamInfo::new(3, "Release", 0.001, 10.0, 0.3),
    ];

    #[test]
    fn envelope_rises_holds_the_sustain_and_dies_away() {
        let value = |p: &ParamInfo| p.default;
        let pics = pictures(&look("synth", &ADSR, &value));
        assert_eq!(pics.len(), 1);
        let curve = &pics[0].lines[1].points;
        assert!(curve[0][1] < 0.01);
        let peak = curve.iter().map(|p| p[1]).fold(0.0, f32::max);
        assert!(peak > 0.95);
        // At the note-off marker the level is the sustain level.
        let mark = pics[0].lines[0].points[0][0];
        let at = curve.iter().find(|p| p[0] >= mark).unwrap()[1];
        assert!((at - 0.5).abs() < 0.05, "{at}");
        assert!(curve.last().unwrap()[1] < 0.01);
    }

    #[test]
    fn compressor_curve_bends_above_the_threshold() {
        let params = [
            ParamInfo::new(0, "Threshold", -60.0, 0.0, -30.0),
            ParamInfo::new(1, "Ratio", 1.0, 20.0, 4.0),
        ];
        let value = |p: &ParamInfo| p.default;
        let pics = pictures(&look("compressor", &params, &value));
        let curve = &pics[0].lines[1].points;
        // −60 dB in stays −60 dB; 0 dB in comes out at −30 + 30/4 = −22.5 dB.
        assert!(curve[0][1].abs() < 1e-3);
        let top = curve.last().unwrap()[1] * 60.0 - 60.0;
        assert!((top + 22.5).abs() < 0.1, "{top}");
    }

    #[test]
    fn synced_delay_spaces_echoes_by_the_note_value_and_fades_them() {
        let params = [
            ParamInfo::toggle(0, "Tempo sync", true),
            ParamInfo::choice(1, "Division", &["1/4", "1/8"], 1),
            ParamInfo::new(2, "Feedback", 0.0, 0.95, 0.5),
            ParamInfo::new(3, "Mix", 0.0, 1.0, 0.5),
        ];
        let value = |p: &ParamInfo| p.default;
        let pics = pictures(&look("delay", &params, &value));
        let taps: Vec<&Line> = pics[0].lines.iter().skip(2).collect();
        // 0.5 · 0.5ⁿ stays above 0.01 for six echoes.
        assert_eq!(taps.len(), 6);
        // The place on the axis is the square root of the time: here 0.25 and 0.5 s.
        let time = |tap: &Line| tap.points[0][0].powi(2);
        assert!((time(taps[1]) - 2.0 * time(taps[0])).abs() < 1e-4);
        assert!(taps[1].points[1][1] < taps[0].points[1][1]);
        assert_eq!(beats("1/4 dotted"), Some(1.5));
        assert_eq!(beats("1 bar"), Some(4.0));
    }

    #[test]
    fn lfo_dot_moves_with_the_song() {
        let params = [
            ParamInfo::new(0, "LFO rate", 0.02, 16.0, 1.0),
            ParamInfo::new(1, "LFO amount", 0.0, 4.0, 4.0),
        ];
        let value = |p: &ParamInfo| p.default;
        let mut l = look("autofilter", &params, &value);
        l.time = Some(0.25);
        let dot = pictures(&l)[1].dot.unwrap();
        // A quarter of a 1 Hz sine is its top; the picture shows four seconds.
        assert!((dot[0] - 0.0625).abs() < 1e-4 && (dot[1] - 0.95).abs() < 1e-3);
        l.time = None;
        assert!(pictures(&l)[1].dot.is_none());
    }

    #[test]
    fn every_point_is_inside_the_picture() {
        let value = |p: &ParamInfo| p.max;
        for id in ["synth", "reverb", "utility", "transient", "ducker", "gate"] {
            let params = [
                ADSR.as_slice(),
                &[
                    ParamInfo::new(10, "Width", 0.0, 2.0, 1.0),
                    ParamInfo::new(11, "Balance", -1.0, 1.0, 0.0),
                    ParamInfo::new(12, "Mix", 0.0, 1.0, 1.0),
                ],
            ]
            .concat();
            for pic in pictures(&look(id, &params, &value)) {
                for p in pic.lines.iter().flat_map(|l| &l.points) {
                    assert!(
                        (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]),
                        "{id}"
                    );
                }
            }
        }
    }
}
