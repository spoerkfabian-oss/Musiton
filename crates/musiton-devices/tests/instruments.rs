//! Behaviour every built-in synth shares (sound, pitch, level, release) and golden renders
//! of every factory preset.

mod common;

use common::*;
use musiton_devices::{create_instrument, InstrumentType, INSTRUMENTS};
use musiton_engine::node::{Event, EventKind};

/// Instruments that make their own sound (the sampler needs a sample).
fn synths() -> impl Iterator<Item = InstrumentType> {
    INSTRUMENTS.into_iter().filter(|t| !t.uses_samples)
}

fn is_drums(t: &InstrumentType) -> bool {
    t.type_id == "drums" || t.type_id == "drumrack"
}

fn note(at: usize, key: u8, on: bool) -> (usize, Event) {
    let kind = if on {
        EventKind::NoteOn {
            ch: 0,
            key,
            vel: 0.8,
        }
    } else {
        EventKind::NoteOff { ch: 0, key }
    };
    (at, Event { offset: 0, kind })
}

fn play(
    t: &InstrumentType,
    preset: &[(u64, f32)],
    events: &[(usize, Event)],
    frames: usize,
) -> [Vec<f32>; 2] {
    let mut n = create_instrument(t.type_id, preset, &[]);
    let silence = [vec![0.0; frames], vec![0.0; frames]];
    run(n.as_mut(), &silence, 256, events, &mut |_, _| {})
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn magnitude(x: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in x.iter().enumerate() {
        let w = std::f64::consts::TAU * hz * n as f64 / f64::from(SR);
        let win = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / x.len() as f64).cos();
        re += f64::from(s) * w.cos() * win;
        im -= f64::from(s) * w.sin() * win;
    }
    (re * re + im * im).sqrt()
}

/// A chord (or drum pattern) held for half a second, then released.
fn phrase(t: &InstrumentType) -> Vec<(usize, Event)> {
    let keys: &[u8] = if is_drums(t) {
        &[36, 38, 42, 46, 39, 45, 37, 56, 49]
    } else {
        &[48, 55, 60, 64]
    };
    let mut ev = Vec::new();
    for (i, &k) in keys.iter().enumerate() {
        let at = if is_drums(t) { i * 4_800 } else { i * 120 };
        ev.push(note(at, k, true));
        ev.push(note(24_000 + at, k, false));
    }
    ev
}

#[test]
fn every_preset_sounds_without_overload_and_dies_away() {
    for t in synths() {
        for (name, preset) in t.presets {
            let out = play(&t, preset, &phrase(&t), 4 * 48_000);
            let label = format!("{} / {name}", t.name);
            for ch in &out {
                assert!(ch.iter().all(|s| s.is_finite()), "{label}: not finite");
                let peak = ch.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
                assert!(peak < 1.0, "{label}: peak {peak}");
                assert!(rms(&ch[..48_000]) > 0.005, "{label}: too quiet");
            }
            let tail = rms(&out[0][3 * 48_000 + 24_000..]).max(rms(&out[1][3 * 48_000 + 24_000..]));
            assert!(
                tail < 0.003,
                "{label}: still sounds 3 s after release ({tail})"
            );
        }
    }
}

#[test]
fn notes_play_at_their_pitch() {
    for t in synths().filter(|t| !is_drums(t)) {
        let out = play(&t, &[], &[note(0, 69, true)], 48_000);
        let x = &out[0][9_600..38_400];
        let at = magnitude(x, 440.0);
        for off in [415.3, 466.2, 220.0, 880.0] {
            assert!(
                magnitude(x, off) < at,
                "{}: more energy at {off} Hz than at 440 Hz",
                t.name
            );
        }
    }
}

#[test]
fn golden_renders() {
    for t in synths() {
        for (name, preset) in t.presets.iter().take(2) {
            let out = play(&t, preset, &phrase(&t), 48_000);
            let file = format!("{}-{}", t.type_id, name.to_lowercase().replace(' ', "-"));
            assert_golden(&file, &out);
        }
    }
}

#[test]
fn wavetable_high_notes_do_not_alias() {
    use musiton_devices::wavetable::id;
    let t = musiton_devices::instrument_type("wavetable").unwrap();
    // The saw frame of the basic table; key 120 ≈ 8372 Hz. Aliases of a naive saw would
    // fall at ≈2.2 and 6.1 kHz.
    let out = play(
        t,
        &[(id::POSITION, 2.0 / 3.0), (id::CUTOFF, 20_000.0)],
        &[note(0, 120, true)],
        24_000,
    );
    let x = &out[0][4_800..14_400];
    let fund = magnitude(x, 8_372.0);
    for alias in [2_163.0, 6_118.0] {
        let db = 20.0 * (magnitude(x, alias) / fund).log10();
        assert!(db < -30.0, "alias at {alias} Hz: {db:.1} dB");
    }
}

/// Every instrument sounds the same whatever block size the device asks for (R-5).
#[test]
fn every_instrument_is_independent_of_the_block_size() {
    let mut failed = Vec::new();
    for t in synths() {
        let preset = t.presets.first().map_or(&[][..], |p| p.1);
        let mut events = phrase(&t);
        // Tone and cutoff knobs turned mid-render, off the 8-sample grid of filter updates.
        for info in t.params.iter().filter(|p| {
            let name = p.name.to_ascii_lowercase();
            name.contains("tone") || name.contains("cutoff")
        }) {
            let val = info.min + 0.37 * (info.max - info.min);
            let kind = EventKind::Param { id: info.id, val };
            events.push((10_003, Event { offset: 0, kind }));
        }
        events.sort_by_key(|e| e.0);
        let silence = [vec![0.0; 48_000], vec![0.0; 48_000]];
        let render = |block| {
            let mut n = create_instrument(t.type_id, preset, &[]);
            run(n.as_mut(), &silence, block, &events, &mut |_, _| {})
        };
        let (a, b) = (render(256), render(61));
        for ch in 0..2 {
            let diff = a[ch]
                .iter()
                .zip(&b[ch])
                .fold(0.0_f32, |m, (x, y)| m.max((x - y).abs()));
            // (Practically) exact: every instrument counts its own samples, never the block index.
            if diff > 1e-6 {
                failed.push(format!("{} ({diff})", t.type_id));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "block size changes the sound: {failed:?}"
    );
}

/// The wavetable synth playing note 45 with the table changes `changes` (sample, table).
fn table_changes(changes: &[(usize, f32)]) -> Vec<f32> {
    use musiton_devices::wavetable::id;
    let t = musiton_devices::instrument_type("wavetable").unwrap();
    let mut ev = vec![note(0, 45, true)];
    for &(at, to) in changes {
        let kind = EventKind::Param {
            id: musiton_core::ids::ParamId(id::TABLE),
            val: to,
        };
        ev.push((at, Event { offset: 0, kind }));
    }
    let [left, _] = play(t, &[(id::CUTOFF, 20_000.0)], &ev, 20_000);
    left
}

/// The largest sample step of a held note on table 0 (sine) and on table 1 (square):
/// whatever a crossfade between them plays, it is a blend of these two.
fn table_calm() -> f32 {
    let on = |table| max_step(&table_changes(&[(0, table)])[5_000..20_000]);
    on(0.0).max(on(1.0))
}

/// Switching the wavetable's table while a note sounds fades instead of clicking. Sine
/// and square, not a busy table: the "Digital" table's own steps are as big as a click.
/// Without the fade this jumps about 0.039 (calm: about 0.019).
#[test]
fn a_table_change_does_not_click() {
    let calm = table_calm();
    let at = max_step(&table_changes(&[(10_003, 1.0)])[9_900..10_400]);
    assert!(at <= calm * 1.2, "table change clicks ({at} vs {calm})");
}

/// Switching back to the old table while the fade still runs turns the fade around from
/// where it is instead of jumping back to the full old table.
#[test]
fn a_table_switched_back_during_its_fade_does_not_click() {
    let calm = table_calm();
    let one = max_step(&table_changes(&[(10_003, 1.0)])[9_900..10_400]);
    for back in [10_123, 10_200] {
        let x = table_changes(&[(10_003, 1.0), (back, 0.0)]);
        let at = max_step(&x[9_900..10_600]);
        assert!(
            at <= calm * 1.2 && at <= one * 1.2,
            "switch back at {back} clicks ({at} vs {one} for one change)"
        );
    }
    // And on to a third table during the fade.
    let x = table_changes(&[(10_003, 1.0), (10_123, 3.0)]);
    let at = max_step(&x[9_900..10_600]);
    assert!(at <= calm * 1.2, "third table clicks ({at} vs {calm})");
}

fn tune(at: usize, key: u8, semis: f32) -> (usize, Event) {
    let kind = EventKind::Tune { ch: 0, key, semis };
    (at, Event { offset: 0, kind })
}

/// Which of a voice's detuned oscillators is loudest changes with their beating (cents).
const DETUNED: i32 = 40;

/// Cents between `x` and A4, from the strongest frequency within three semitones.
fn cents_from_a4(x: &[f32]) -> i32 {
    let level = |c: &i32| magnitude(x, 440.0 * (f64::from(*c) / 1_200.0).exp2());
    let coarse = (-300..=300).step_by(10);
    let best = coarse.max_by(|a, b| level(a).total_cmp(&level(b)));
    best.unwrap_or_default()
}

#[test]
fn every_instrument_with_keys_follows_the_pitch_of_a_note() {
    for t in synths().filter(|t| !is_drums(t)) {
        let sound = |events: &[(usize, Event)]| play(&t, &[], events, 48_000)[0].clone();
        let part = |x: &[f32]| cents_from_a4(&x[24_000..36_000]);
        let plain = part(&sound(&[note(0, 69, true)]));
        for semis in [2.0, -1.5] {
            let bent = part(&sound(&[note(0, 69, true), tune(0, 69, semis)]));
            let cents = (semis * 100.0) as i32;
            assert!(
                (bent - plain - cents).abs() <= DETUNED,
                "{}: {bent}",
                t.name
            );
            // Later, while the note sounds.
            let later = part(&sound(&[note(0, 69, true), tune(12_000, 69, semis)]));
            assert!(
                (later - plain - cents).abs() <= DETUNED,
                "{}: {later}",
                t.name
            );
        }
        // Only the note it is for, and only until that note ends.
        let other = sound(&[note(0, 69, true), tune(0, 70, 2.0)]);
        assert_eq!(part(&other), plain, "{}: another key's pitch", t.name);
        let again = [
            note(0, 69, true),
            tune(0, 69, 2.0),
            note(6_000, 69, false),
            note(12_000, 69, true),
        ];
        let again = cents_from_a4(&sound(&again)[34_000..46_000]);
        assert!((again - plain).abs() <= DETUNED, "{}: {again}", t.name);
    }
}

fn shade(at: usize, key: u8, pan: i8, tone: i8) -> (usize, Event) {
    let shade = musiton_core::shade::NoteShade { pan, tone };
    let kind = EventKind::Shade { ch: 0, key, shade };
    (at, Event { offset: 0, kind })
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v).powi(2)).sum()
}

#[test]
fn every_instrument_gives_single_notes_their_pan_and_filter() {
    for t in synths() {
        let key = if is_drums(&t) { 38 } else { 57 };
        let sound = |events: &[(usize, Event)]| play(&t, &[], events, 24_000);
        let plain = sound(&[note(0, key, true)]);
        let sides = |x: &[Vec<f32>]| (energy(&x[0]), energy(&x[1]));
        let (l, r) = sides(&plain);
        // All notes of the organ go through one rotary speaker. The polysynth keeps its
        // lows in the middle.
        if t.name != "Organ" {
            let left = sides(&sound(&[note(0, key, true), shade(0, key, -100, 0)]));
            let right = sides(&sound(&[note(0, key, true), shade(0, key, 100, 0)]));
            assert!(left.1 < 0.1 * r && left.0 > 0.5 * l, "{}: {left:?}", t.name);
            assert!(
                right.0 < 0.1 * l && right.1 > 0.5 * r,
                "{}: {right:?}",
                t.name
            );
        }
        // Highs: the energy of the differences between samples, against all of it.
        let highs = |x: &[Vec<f32>]| {
            let steps: Vec<f32> = x[0].windows(2).map(|w| w[1] - w[0]).collect();
            energy(&steps) / energy(&x[0]).max(1e-12)
        };
        let dark = highs(&sound(&[note(0, key, true), shade(0, key, 0, -70)]));
        let thin = highs(&sound(&[note(0, key, true), shade(0, key, 0, 70)]));
        let normal = highs(&plain);
        assert!(
            dark < normal && normal < thin,
            "{}: {dark} {normal} {thin}",
            t.name
        );
        // Another note stays as it is, and so does the next one of the same key.
        let other = sound(&[note(0, key, true), shade(0, key + 1, -100, -100)]);
        assert_eq!(other, plain, "{}", t.name);
        let zero = sound(&[note(0, key, true), shade(0, key, 0, 0)]);
        assert_eq!(zero, plain, "{}", t.name);
    }
}

#[test]
fn a_shaded_note_does_not_depend_on_the_block_size() {
    let events = [
        note(0, 38, true),
        shade(0, 38, -60, -50),
        shade(5_000, 38, 80, 40),
        note(9_000, 38, false),
        note(10_000, 38, true),
    ];
    let silence = [vec![0.0; 16_000], vec![0.0; 16_000]];
    for t in synths() {
        let render = |block| {
            let mut n = create_instrument(t.type_id, &[], &[]);
            run(n.as_mut(), &silence, block, &events, &mut |_, _| {})
        };
        let (a, b) = (render(256), render(61));
        for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!((x - y).abs() < 1e-5, "{}", t.name);
        }
    }
}

#[test]
fn a_moving_pitch_is_smooth_and_independent_of_the_block_size() {
    // Two semitones up within 0.25 s, sent every 64 samples.
    let mut events = vec![note(0, 57, true)];
    events.extend((0..=188).map(|k| tune(k * 64, 57, k as f32 / 94.0)));
    events.push(note(20_000, 57, false));
    let frames = 24_000;
    let silence = [vec![0.0; frames], vec![0.0; frames]];
    for t in synths() {
        let render = |block| {
            let mut n = create_instrument(t.type_id, &[], &[]);
            run(n.as_mut(), &silence, block, &events, &mut |_, _| {})
        };
        let a = render(256);
        assert!(a.iter().flatten().all(|s| s.is_finite()), "{}", t.name);
        for block in [61, 512] {
            let b = render(block);
            let pairs = a.iter().zip(&b).flat_map(|(a, b)| a.iter().zip(b));
            let worst = pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-4, "{} at block {block}: {worst}", t.name);
        }
    }
}

#[test]
fn the_acid_bass_goes_back_to_the_pan_of_a_held_note() {
    let acid = synths().find(|t| t.type_id == "acid").unwrap();
    let events = [
        note(0, 45, true),
        shade(0, 45, -100, 0),
        note(4_800, 57, true),
        note(9_600, 57, false),
    ];
    let out = play(&acid, &[], &events, 24_000);
    let right = |from: usize, to: usize| energy(&out[1][from..to]);
    assert!(
        right(5_000, 9_000) > 0.1,
        "the second note is in the middle"
    );
    assert!(right(9_700, 24_000) < 1e-9, "the first one is left again");
}

#[test]
fn a_bent_note_of_the_acid_bass_stays_when_an_older_one_ends() {
    let acid = synths().find(|t| t.type_id == "acid").unwrap();
    let render = |old_ends: &[(usize, Event)]| {
        let mut events = vec![note(0, 57, true), note(4_800, 69, true)];
        events.extend((0..500).map(|k| tune(4_800 + k * 64, 69, 2.0)));
        events.extend_from_slice(old_ends);
        events.sort_by_key(|e| e.0);
        play(&acid, &[], &events, 36_000)[0].clone()
    };
    assert_eq!(render(&[]), render(&[note(20_000, 57, false)]));
}
