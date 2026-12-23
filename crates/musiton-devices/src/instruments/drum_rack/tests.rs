use super::*;
use musiton_core::{MeterSegment, TempoMap};

const SR: f32 = 48_000.0;

fn sine(hz: f32, secs: f32) -> Arc<AudioData> {
    let n = (SR * secs) as usize;
    Arc::new(AudioData {
        sample_rate: 48_000,
        channels: vec![(0..n)
            .map(|i| (std::f32::consts::TAU * hz * i as f32 / SR).sin() * 0.5)
            .collect()],
    })
}

fn rack(samples: &[(u8, Arc<AudioData>)], settings: &[(u64, f32)]) -> DrumRack {
    let mut r = DrumRack::new(samples);
    for &(i, v) in settings {
        r.set_param(ParamId(i), v);
    }
    r.prepare(SR, 96_000);
    r
}

fn hit(offset: u32, key: u8) -> Event {
    Event {
        offset,
        kind: EventKind::NoteOn {
            ch: 0,
            key,
            vel: 1.0,
        },
    }
}

/// Renders one block; returns the left channel.
fn render(r: &mut DrumRack, events: &[Event], frames: usize) -> Vec<f32> {
    let tempo = TempoMap::default();
    let mut outs = vec![vec![0.0; frames]; 2];
    let ctx = ProcessContext {
        sample_rate: SR,
        frames,
        playing: true,
        sample_pos: 0,
        tempo: &tempo,
        meter: MeterSegment::default(),
        key: None,
        metronome: false,
        inputs: &[],
        recording: false,
        punch: None,
        live_midi: &[],
    };
    r.process(&ctx, &mut AudioIo::new(&[], &mut outs, frames), events);
    outs.swap_remove(0)
}

fn energy(x: &[f32]) -> f32 {
    x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32
}

fn max_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

fn magnitude(x: &[f32], hz: f32) -> f32 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in x.iter().enumerate() {
        let w = std::f32::consts::TAU * hz * n as f32 / SR;
        re += s * w.cos();
        im -= s * w.sin();
    }
    (re * re + im * im).sqrt()
}

#[test]
fn a_closed_hat_chokes_the_open_hat() {
    let play = |choke: f32| {
        let mut r = rack(
            &[],
            &[
                (id::pad(6, id::CHOKE), choke),
                (id::pad(10, id::CHOKE), choke),
            ],
        );
        render(&mut r, &[hit(0, 46), hit(4_800, 42)], 14_400)
    };
    let (choked, free) = (play(1.0), play(0.0));
    let after = 9_600..14_400;
    let ratio = energy(&choked[after.clone()]) / energy(&free[after]);
    let db = 10.0 * ratio.log10();
    assert!(
        db < -40.0,
        "open hat still rings after the cut ({db:.1} dB)"
    );
    assert_eq!(choked[..4_800], free[..4_800], "same until the cut");
}

#[test]
fn a_choke_and_a_retrigger_fade_without_a_click() {
    // A low tom cut by a silent pad of its group, and a tom hit twice.
    let mut cut = rack(
        &[],
        &[
            (id::pad(5, id::CHOKE), 2.0),
            (id::pad(12, id::CHOKE), 2.0),
            (id::pad(12, id::SOUND), f32::from(sound::OFF)),
        ],
    );
    let out = render(&mut cut, &[hit(0, 41), hit(2_400, 48)], 4_800);
    let before = max_step(&out[1_000..2_400]);
    let during = max_step(&out[2_399..2_800]);
    assert!(
        during <= before * 1.2,
        "choke clicks ({during} vs {before})"
    );
    assert!(energy(&out[2_700..]) < 1e-9, "cut off after the fade");

    let mut again = rack(&[], &[]);
    let out = render(&mut again, &[hit(0, 41), hit(2_400, 41)], 4_800);
    // Compared with the first hit's own attack.
    let before = max_step(&out[..400]);
    let during = max_step(&out[2_399..2_800]);
    assert!(
        during <= before * 1.5,
        "retrigger clicks ({during} vs {before})"
    );
}

#[test]
fn a_sample_pad_plays_its_file_and_follows_tune() {
    let sound = (id::pad(2, id::SOUND), f32::from(sound::SAMPLE));
    let samples = [(38, sine(440.0, 1.0))];
    let mut r = rack(&samples, &[sound]);
    let x = render(&mut r, &[hit(0, 38)], 9_600);
    assert!(magnitude(&x[2_400..], 440.0) > 10.0 * magnitude(&x[2_400..], 880.0));
    let mut up = rack(&samples, &[sound, (id::pad(2, id::TUNE), 12.0)]);
    let y = render(&mut up, &[hit(0, 38)], 9_600);
    assert!(magnitude(&y[2_400..], 880.0) > 10.0 * magnitude(&y[2_400..], 440.0));
    // It ends with the file (half a second at double speed).
    assert!(energy(&y[..2_400]) > 1e-3);
    let mut up = rack(&samples, &[sound, (id::pad(2, id::TUNE), 12.0)]);
    let z = render(&mut up, &[hit(0, 38)], 30_000);
    assert_eq!(energy(&z[24_100..]), 0.0);
}

#[test]
fn off_pads_empty_sample_pads_and_other_keys_are_silent() {
    let mut r = rack(
        &[(60, sine(440.0, 0.2))],
        &[
            (id::pad(0, id::SOUND), f32::from(sound::OFF)),
            (id::pad(1, id::SOUND), f32::from(sound::SAMPLE)),
        ],
    );
    let x = render(
        &mut r,
        &[hit(0, 36), hit(0, 37), hit(0, 60), hit(0, 52)],
        4_800,
    );
    assert!(x.iter().all(|s| *s == 0.0));
}

#[test]
fn every_sound_plays_and_dies_away() {
    for (s, name) in SOUNDS.iter().enumerate().skip(2) {
        let mut r = rack(&[], &[(id::pad(0, id::SOUND), s as f32)]);
        let x = render(&mut r, &[hit(0, 36)], 4 * 48_000);
        assert!(x.iter().all(|v| v.is_finite()), "{name}");
        let peak = x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.02 && peak < 1.0, "{name}: peak {peak}");
        assert!(energy(&x[3 * 48_000..]) < 1e-8, "{name} still sounds");
    }
}

#[test]
fn param_names_follow_the_pads() {
    assert_eq!(PARAMS[0].name, "Pad 1 sound");
    assert_eq!(PARAMS[id::pad(15, id::CHOKE) as usize].name, "Pad 16 choke");
    assert_eq!(PARAMS[id::VOLUME as usize].name, "Volume");
    assert_eq!(pad_of(35), None);
    assert_eq!(pad_of(51), Some(15));
    assert_eq!(pad_of(52), None);
}

#[test]
fn kits_are_about_equally_loud() {
    let pattern: Vec<Event> = [36, 42, 38, 42, 36, 46, 39, 44]
        .iter()
        .enumerate()
        .map(|(i, &k)| hit(i as u32 * 6_000, k))
        .collect();
    let loudness = |values: &[(u64, f32)]| {
        let mut r = rack(&[], values);
        10.0 * energy(&render(&mut r, &pattern, 48_000)).log10()
    };
    let init = loudness(&[]);
    for (name, values) in PRESETS {
        assert_eq!(values.len(), PADS * 6, "{name} sets every pad");
        let db = loudness(values) - init;
        assert!(db.abs() < 3.0, "{name}: {db:.1} dB against Init");
    }
}

#[test]
fn a_fast_roll_and_a_sample_end_do_not_click() {
    let roll = |hits: u32, gap: u32| {
        let mut r = rack(&[], &[]);
        let events: Vec<Event> = (0..hits).map(|n| hit(n * gap, 41)).collect();
        max_step(&render(&mut r, &events, 2_400))
    };
    let single = roll(1, 0);
    let three = roll(3, 60);
    assert!(three <= single * 1.5, "roll clicks ({three} vs {single})");
    // Six hits inside one re-hit fade: more than the pad has voices, so newer hits take
    // over voices that still sound. No bigger step than three overlapping hits (whose
    // attacks add up a little), not a click of a cut-off voice.
    for gap in [60, 40, 20] {
        let (three, six) = (roll(3, gap), roll(6, gap));
        assert!(
            six <= three * 1.2,
            "six hits {gap} samples apart click ({six} vs {three} for three)"
        );
    }

    let dc = Arc::new(AudioData {
        sample_rate: 48_000,
        channels: vec![vec![0.5; 2_000]],
    });
    let mut r = rack(
        &[(38, dc)],
        &[(id::pad(2, id::SOUND), f32::from(sound::SAMPLE))],
    );
    let out = render(&mut r, &[hit(0, 38)], 4_000);
    assert!(max_step(&out[100..]) < 0.01, "the end of the file clicks");
    assert!(out[2_100..].iter().all(|s| *s == 0.0));
}
