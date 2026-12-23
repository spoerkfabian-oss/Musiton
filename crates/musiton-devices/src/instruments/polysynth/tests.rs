//! Polysynth tests.

use super::*;
use musiton_core::scale::{Scale, SCALES};
use musiton_core::{MeterSegment, TempoMap};

fn render(s: &mut Polysynth, events: &[Event], frames: usize) -> Vec<f32> {
    render_stereo(s, events, frames).swap_remove(0)
}

fn render_stereo(s: &mut Polysynth, events: &[Event], frames: usize) -> Vec<Vec<f32>> {
    render_in(s, None, events, frames)
}

/// In a song with the key `key`.
fn render_in(
    s: &mut Polysynth,
    key: Option<Scale>,
    events: &[Event],
    frames: usize,
) -> Vec<Vec<f32>> {
    let tempo = TempoMap::default();
    let mut outs = vec![vec![0.0; frames]; 2];
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
        frames,
        playing: true,
        sample_pos: 0,
        tempo: &tempo,
        meter: MeterSegment::default(),
        key,
        metronome: false,
        inputs: &[],
        recording: false,
        punch: None,
        live_midi: &[],
    };
    s.process(&ctx, &mut AudioIo::new(&[], &mut outs, frames), events);
    outs
}

fn synth(settings: &[(u64, f32)]) -> Polysynth {
    let mut s = Polysynth::new();
    for &(i, v) in settings {
        s.set_param(ParamId(i), v);
    }
    s.prepare(48_000.0, 48_000);
    s
}

fn on(offset: u32, key: u8) -> Event {
    Event {
        offset,
        kind: EventKind::NoteOn {
            ch: 0,
            key,
            vel: 1.0,
        },
    }
}

fn magnitude(x: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &s) in x.iter().enumerate() {
        let w = std::f64::consts::TAU * hz * n as f64 / 48_000.0;
        let win = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / x.len() as f64).cos();
        re += f64::from(s) * w.cos() * win;
        im -= f64::from(s) * w.sin() * win;
    }
    (re * re + im * im).sqrt()
}

fn ev(offset: u32, kind: EventKind) -> Event {
    Event { offset, kind }
}

fn cc(offset: u32, cc: u8, val: f32) -> Event {
    ev(offset, EventKind::Cc { ch: 0, cc, val })
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

#[test]
fn sustain_pedal_holds_notes_until_it_is_released() {
    let settings = [(id::AMP_S, 1.0), (id::AMP_R, 0.01)];
    let off = |offset| ev(offset, EventKind::NoteOff { ch: 0, key: 60 });
    // Without the pedal the note is gone shortly after the key is released.
    let mut s = synth(&settings);
    let out = render(&mut s, &[on(0, 60), off(4_800)], 24_000);
    assert!(rms(&out[12_000..14_400]) < 1e-4);
    // With the pedal down it keeps sounding until the pedal comes up.
    let mut s = synth(&settings);
    let events = [
        on(0, 60),
        cc(2_400, crate::controllers::cc::SUSTAIN, 1.0),
        off(4_800),
        cc(16_800, crate::controllers::cc::SUSTAIN, 0.0),
    ];
    let out = render(&mut s, &events, 24_000);
    assert!(rms(&out[12_000..14_400]) > 0.01, "note not held");
    assert!(rms(&out[21_600..24_000]) < 1e-4, "note not released");
}

#[test]
fn volume_controller_scales_the_level_and_mod_wheel_adds_vibrato() {
    let settings = [
        (id::OSC1_WAVE, 3.0),
        (id::CUTOFF, 20_000.0),
        (id::FILTER_ENV, 0.0),
        (id::AMP_S, 1.0),
        (id::LFO_RATE, 6.0),
    ];
    let mut s = synth(&settings);
    let full = rms(&render(&mut s, &[on(0, 69)], 24_000)[12_000..]);
    let mut s = synth(&settings);
    let events = [cc(0, crate::controllers::cc::VOLUME, 0.5), on(0, 69)];
    let half = rms(&render(&mut s, &events, 24_000)[12_000..]);
    // Volume is squared: 0.5 → a quarter of the level.
    assert!((half / full - 0.25).abs() < 0.01, "{}", half / full);

    // Vibrato: the period between zero crossings starts to vary.
    let spread = |out: &[f32]| {
        let zc: Vec<usize> = (1..out.len())
            .filter(|&i| out[i - 1] < 0.0 && out[i] >= 0.0)
            .collect();
        let periods: Vec<usize> = zc.windows(2).map(|w| w[1] - w[0]).collect();
        periods.iter().max().unwrap() - periods.iter().min().unwrap()
    };
    let mut s = synth(&settings);
    let steady = spread(&render(&mut s, &[on(0, 69)], 48_000)[4_800..]);
    let mut s = synth(&settings);
    let events = [cc(0, crate::controllers::cc::MOD_WHEEL, 1.0), on(0, 69)];
    let wobble = spread(&render(&mut s, &events, 48_000)[4_800..]);
    assert!(steady <= 1, "steady {steady}");
    assert!(wobble >= 3, "wobble {wobble}");
}

#[test]
fn plays_the_right_pitch() {
    let mut s = synth(&[
        (id::OSC1_WAVE, 3.0),
        (id::CUTOFF, 20_000.0),
        (id::FILTER_ENV, 0.0),
    ]);
    let out = render(&mut s, &[on(0, 69)], 48_000);
    let crossings = out[4_800..43_200]
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    assert!((351..=353).contains(&crossings), "{crossings}");
}

#[test]
fn high_notes_do_not_alias() {
    // Key 120 ≈ 8372 Hz. Aliases of a naive saw would appear at ≈2.2 and 6.1 kHz.
    let mut s = synth(&[
        (id::CUTOFF, 20_000.0),
        (id::FILTER_ENV, 0.0),
        (id::RESONANCE, 0.0),
    ]);
    let out = render(&mut s, &[on(0, 120)], 24_000);
    let x = &out[4_800..14_400];
    let fund = magnitude(x, 8_372.0);
    for alias in [2_163.0, 6_118.0] {
        let db = 20.0 * (magnitude(x, alias) / fund).log10();
        assert!(db < -30.0, "alias at {alias} Hz: {db:.1} dB");
    }
}

#[test]
fn retriggers_steals_and_releases_without_clicks() {
    // Sine oscillator so any jump in the output is a click.
    let mut s = synth(&[
        (id::OSC1_WAVE, 3.0),
        (id::CUTOFF, 20_000.0),
        (id::FILTER_ENV, 0.0),
        (id::AMP_R, 0.05),
    ]);
    let mut events: Vec<Event> = (0..24).map(|k| on(k * 500, 48 + (k % 5) as u8)).collect();
    events.extend((0..24).map(|k| Event {
        offset: 20_000 + k * 7,
        kind: EventKind::NoteOff {
            ch: 0,
            key: 48 + (k % 5) as u8,
        },
    }));
    let out = render(&mut s, &events, 48_000);
    let worst = out
        .windows(2)
        .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(worst < 0.02, "click of {worst}");
    assert!(out[47_000..].iter().all(|x| x.abs() < 1e-3));
}

#[test]
fn unison_detunes_and_spreads_the_copies() {
    let base = [
        (id::CUTOFF, 20_000.0),
        (id::FILTER_ENV, 0.0),
        (id::AMP_S, 1.0),
    ];
    let stereo =
        |settings: &[(u64, f32)]| render_stereo(&mut synth(settings), &[on(0, 57)], 48_000);
    // One copy: both sides are the same.
    let one = stereo(&base);
    assert_eq!(one[0], one[1]);
    // Seven copies 50 cents apart and fully spread: the sides differ, the level
    // stays close to a single copy and energy appears next to the fundamental.
    let mut wide = base.to_vec();
    wide.extend([
        (id::UNISON, 7.0),
        (id::UNISON_DETUNE, 50.0),
        (id::UNISON_SPREAD, 1.0),
    ]);
    let seven = stereo(&wide);
    let diff = rms(&seven[0]
        .iter()
        .zip(&seven[1])
        .map(|(l, r)| l - r)
        .collect::<Vec<_>>());
    assert!(diff > 0.01, "sides too alike: {diff}");
    let ratio = rms(&seven[0][4_800..]) / rms(&one[0][4_800..]);
    assert!((0.5..1.5).contains(&ratio), "level ratio {ratio}");
    // 220 Hz ± 50 cents ≈ 213.7 … 226.5 Hz.
    let side = |x: &[f32]| magnitude(&x[4_800..43_200], 213.7);
    assert!(side(&seven[0]) > side(&one[0]) * 10.0);
}

#[test]
fn the_pure_quick_setting_removes_beating() {
    let base = [
        (id::OSC2_LEVEL, 0.7),
        (id::OSC2_DETUNE, 12.0),
        (id::UNISON, 3.0),
        (id::DRIFT, 0.5),
        (id::AMP_A, 0.002),
        (id::AMP_S, 1.0),
    ];
    // Loudness swing of a held C major chord after the attack, in windows of four
    // periods of the pure chord (4:5:6 over C3 / 4 = 32.7 Hz).
    let swing = |settings: &[(u64, f32)]| {
        let mut s = synth(settings);
        let out = render(&mut s, &[on(0, 48), on(0, 52), on(0, 55)], 72_000);
        let w: Vec<f32> = out[12_000..].chunks_exact(5_871).map(rms).collect();
        let (lo, hi) = w
            .iter()
            .fold((f32::MAX, 0.0_f32), |(l, h), &x| (l.min(x), h.max(x)));
        (hi - lo) / hi
    };
    let pure: Vec<(u64, f32)> = base.iter().chain(QUICK[0].2).copied().collect();
    let (before, after) = (swing(&base), swing(&pure));
    assert!(before > 0.2, "{before}");
    assert!(after < 0.01, "{after}");
}

#[test]
fn just_offsets_are_pure_intervals() {
    assert!(just_offset(0, false).abs() < 1e-6);
    assert!((just_offset(7, false) - 0.019_55).abs() < 1e-4, "fifth");
    assert!(
        (just_offset(4, false) + 0.136_86).abs() < 1e-4,
        "major third"
    );
    assert!(
        (just_offset(19, false) - just_offset(7, false)).abs() < 1e-6,
        "octaves"
    );
    assert!(
        (just_offset(-5, false) - just_offset(7, false)).abs() < 1e-6,
        "below the root"
    );
}

#[test]
fn just_intonation_retunes_the_chord() {
    // C5 + E5: equal-tempered E5 is 659.26 Hz, the just major third 654.06 Hz.
    let play = |just: f32| {
        render(
            &mut synth(&[
                (id::OSC1_WAVE, 3.0),
                (id::CUTOFF, 20_000.0),
                (id::FILTER_ENV, 0.0),
                (id::DRIFT, 0.0),
                (id::JUST, just),
            ]),
            &[on(0, 72), on(0, 76)],
            48_000,
        )
    };
    let (et, ji) = (play(0.0), play(1.0));
    let m = |x: &[f32], hz| magnitude(&x[9_600..48_000], hz);
    assert!(m(&ji, 654.06) > 4.0 * m(&ji, 659.26));
    assert!(m(&et, 659.26) > 4.0 * m(&et, 654.06));
    // The root stays where it is.
    assert!(m(&ji, 523.25) > 4.0 * m(&ji, 528.0));
}

/// A pure sine synth with just intonation and no drift or filter.
fn sine_just(extra: &[(u64, f32)]) -> Polysynth {
    let mut settings = vec![
        (id::OSC1_WAVE, 3.0),
        (id::CUTOFF, 20_000.0),
        (id::FILTER_ENV, 0.0),
        (id::DRIFT, 0.0),
        (id::JUST, 1.0),
    ];
    settings.extend_from_slice(extra);
    synth(&settings)
}

fn just_of(s: &Polysynth, key: u8) -> (f32, f32) {
    s.voices
        .iter()
        .find(|v| v.key == Some(key))
        .map_or((f32::NAN, f32::NAN), |v| (v.just, v.just_now))
}

#[test]
fn a_chord_is_in_tune_at_once_whatever_order_its_notes_arrive() {
    let mut s = sine_just(&[]);
    // Third and fifth before the root, at the same moment.
    render(&mut s, &[on(0, 64), on(0, 67), on(0, 60)], 64);
    let (want, now) = just_of(&s, 64);
    assert!((want + 0.136_86).abs() < 1e-4, "E over C: {want}");
    assert!(
        (now - want).abs() < 1e-4,
        "no slide at the chord start: {now}"
    );
    // A later note slides into the new tuning instead of jumping.
    render(&mut s, &[], 4_800);
    render(&mut s, &[on(0, 57)], 1);
    let (want, now) = just_of(&s, 64);
    assert!((now - want).abs() > 1e-3, "slides after the chord started");
}

#[test]
fn the_root_can_stay_while_few_keys_are_held_or_follow_the_most_played_note() {
    let note_off = |key| ev(0, EventKind::NoteOff { ch: 0, key });
    // Retune only from 3 keys: a melody note after the chord keeps the chord's root.
    let mut s = sine_just(&[(id::JUST_KEYS, 3.0)]);
    render(&mut s, &[on(0, 48), on(0, 52), on(0, 55)], 64);
    render(
        &mut s,
        &[note_off(48), note_off(52), note_off(55), on(1, 57)],
        64,
    );
    let (a, _) = just_of(&s, 57);
    assert!((a + 0.156_4).abs() < 1e-3, "A tuned as 5:3 over C: {a}");
    // Most played: G played often is the root of a C–G dyad.
    let mut s = sine_just(&[(id::JUST_ROOT, 1.0)]);
    for _ in 0..3 {
        render(&mut s, &[on(0, 55)], 64);
        render(&mut s, &[note_off(55)], 64);
    }
    render(&mut s, &[on(0, 48), on(0, 55)], 64);
    let (g, _) = just_of(&s, 55);
    let (c, _) = just_of(&s, 48);
    assert!(g.abs() < 1e-6, "G is the root: {g}");
    assert!((c + 0.019_55).abs() < 1e-4, "C a pure fourth below: {c}");
}

#[test]
fn overtone_tuning_uses_the_harmonic_series() {
    assert!((just_offset(10, true) + 0.311_7).abs() < 1e-3, "7:4");
    assert!((just_offset(6, true) + 0.486_8).abs() < 1e-3, "11:8");
    assert!((just_offset(8, true) - 0.405_2).abs() < 1e-3, "13:8");
}

#[test]
fn pitch_bend_moves_the_chord_or_one_note_of_it() {
    let bend_up = cc(0, crate::controllers::cc::PITCH_BEND, 1.0);
    // C4 + G4, the second note bent up a whole tone to A4.
    let mut s = sine_just(&[(id::BEND_NOTE, 2.0), (id::BEND_RANGE, 2.0)]);
    let x = render(&mut s, &[bend_up, on(0, 60), on(0, 67)], 24_000);
    let m = |hz| magnitude(&x[4_800..], hz);
    assert!(m(441.0) > 10.0 * m(392.4), "G bent to A");
    assert!(m(261.6) > 10.0 * m(293.7), "C stays");
    // Bend note 0: the whole chord moves.
    let mut s = sine_just(&[(id::BEND_RANGE, 2.0)]);
    let x = render(&mut s, &[bend_up, on(0, 60)], 24_000);
    assert!(magnitude(&x[4_800..], 293.7) > 10.0 * magnitude(&x[4_800..], 261.6));
}

#[test]
fn a_single_note_bend_stays_on_its_note_between_re_struck_chords() {
    let bend_up = cc(0, crate::controllers::cc::PITCH_BEND, 1.0);
    let mut s = sine_just(&[
        (id::BEND_NOTE, 1.0),
        (id::BEND_FROM, 1.0),
        (id::BEND_RANGE, 2.0),
        (id::AMP_R, 0.2),
    ]);
    // C4 + G4 held, then released: in the release the G stays bent, the C does not.
    let off = |key| ev(12_000, EventKind::NoteOff { ch: 0, key });
    let x = render(
        &mut s,
        &[bend_up, on(0, 60), on(0, 67), off(60), off(67)],
        18_000,
    );
    let m = |hz| magnitude(&x[12_500..], hz);
    assert!(m(441.0) > 10.0 * m(392.4), "G stays bent to A");
    assert!(m(261.6) > 10.0 * m(293.7), "C is not bent");
}

#[test]
fn the_bend_note_can_count_from_the_top() {
    let bend_up = cc(0, crate::controllers::cc::PITCH_BEND, 1.0);
    // C4 + E4 + G4, the top note bent up a whole tone to A4.
    let mut s = sine_just(&[
        (id::BEND_NOTE, 1.0),
        (id::BEND_FROM, 1.0),
        (id::BEND_RANGE, 2.0),
    ]);
    let x = render(&mut s, &[bend_up, on(0, 60), on(0, 64), on(0, 67)], 24_000);
    let m = |hz| magnitude(&x[4_800..], hz);
    assert!(m(441.0) > 10.0 * m(392.4), "G bent to A");
    assert!(m(261.6) > 10.0 * m(293.7), "C stays");
}

#[test]
fn a_fixed_root_key_turns_dynamic_retuning_off() {
    // Root D: C is a minor seventh above it (7/4), E a major second (9/8).
    let mut s = sine_just(&[(id::JUST_ROOT, 2.0), (id::JUST_KEY, 2.0)]);
    render(&mut s, &[on(0, 60), on(0, 64)], 64);
    let cents = |r: f32, semis: f32| 12.0 * r.log2() - semis;
    assert!((just_of(&s, 60).0 - cents(7.0 / 4.0, 10.0)).abs() < 1e-4);
    assert!((just_of(&s, 64).0 - cents(9.0 / 8.0, 2.0)).abs() < 1e-4);
}

#[test]
fn automation_of_the_just_root_in_old_songs_keeps_its_meaning() {
    // Lanes store 0..1: another number of options would move their points.
    let info = &PARAMS[id::JUST_ROOT as usize];
    let options = [0.0, 0.5, 1.0].map(|v| info.from_normalized(v).round());
    assert_eq!(options, [0.0, 1.0, 2.0]);
}

#[test]
fn the_root_can_be_the_song_key() {
    let mut s = sine_just(&[
        (id::SONG_ROOT, 1.0),
        (id::JUST_ROOT, 2.0),
        (id::JUST_KEY, 0.0),
    ]);
    let key = |root| Scale {
        root,
        kind: SCALES[0],
    };
    let cents = |r: f32, semis: f32| 12.0 * r.log2() - semis;
    // In D: E is a major second (9/8) above the root.
    render_in(&mut s, Some(key(2)), &[on(0, 64)], 64);
    assert!((just_of(&s, 64).0 - cents(9.0 / 8.0, 2.0)).abs() < 1e-4);
    // The held note follows a change to C (5/4), and a song without a key uses the fixed
    // one (C as well).
    render_in(&mut s, Some(key(0)), &[], 64);
    assert!((just_of(&s, 64).0 - cents(5.0 / 4.0, 4.0)).abs() < 1e-4);
    render_in(&mut s, Some(key(7)), &[], 64);
    assert!((just_of(&s, 64).0 - cents(5.0 / 4.0, 4.0)).abs() > 1e-3);
    render_in(&mut s, None, &[], 64);
    assert!((just_of(&s, 64).0 - cents(5.0 / 4.0, 4.0)).abs() < 1e-4);
}

#[test]
fn each_interval_can_take_its_own_ratio() {
    // A3 + C4: the minor third as 19/16 instead of 6/5.
    let mut s = sine_just(&[(id::INTERVAL_M2 + 2, 2.0)]);
    render(&mut s, &[on(0, 57), on(0, 60)], 64);
    let want = 12.0 * (19.0_f32 / 16.0).log2() - 3.0;
    assert!((just_of(&s, 60).0 - want).abs() < 1e-4);
    assert!(just_of(&s, 57).0.abs() < 1e-6, "the root stays");
    // "Table" keeps the tuning table's ratio.
    let mut s = sine_just(&[]);
    render(&mut s, &[on(0, 57), on(0, 60)], 64);
    assert!((just_of(&s, 60).0 - just_offset(3, false)).abs() < 1e-6);
    assert_eq!(
        INTERVAL_NAMES.map(|n| n.len()),
        INTERVAL_RATIOS.map(|r| r.len() + 1)
    );
}

#[test]
fn high_width_is_mono_compatible_and_leaves_the_bass_centred() {
    let play = |width: f32| {
        render_stereo(
            &mut synth(&[(id::CUTOFF, 20_000.0), (id::DRIFT, 0.0), (id::WIDTH, width)]),
            &[on(0, 48)],
            24_000,
        )
    };
    let (narrow, wide) = (play(0.0), play(1.0));
    let side =
        |x: &[Vec<f32>]| -> Vec<f32> { x[0].iter().zip(&x[1]).map(|(l, r)| l - r).collect() };
    let sum = |x: &[Vec<f32>]| -> Vec<f32> { x[0].iter().zip(&x[1]).map(|(l, r)| l + r).collect() };
    assert!(rms(&side(&narrow)) < 1e-6);
    assert!(
        rms(&side(&wide)[4_800..]) > 0.05 * rms(&sum(&wide)[4_800..]),
        "wider"
    );
    let diff: Vec<f32> = sum(&wide)
        .iter()
        .zip(sum(&narrow))
        .map(|(a, b)| a - b)
        .collect();
    assert!(rms(&diff) < 1e-5, "the mono sum is unchanged");
    let s = side(&wide);
    let mid_bass = magnitude(&sum(&wide)[4_800..], 130.8);
    let side_bass = magnitude(&s[4_800..], 130.8);
    assert!(
        side_bass < 0.01 * mid_bass,
        "bass centred: {}",
        side_bass / mid_bass
    );
}

#[test]
fn just_intonation_starts_every_stab_the_same() {
    let note_off = |key| ev(0, EventKind::NoteOff { ch: 0, key });
    let mut s = synth(&[(id::JUST, 1.0), (id::DRIFT, 0.0), (id::AMP_R, 0.01)]);
    let first = render(&mut s, &[on(0, 48), on(0, 55)], 4_800);
    render(&mut s, &[note_off(48), note_off(55)], 9_600);
    let second = render(&mut s, &[on(0, 48), on(0, 55)], 4_800);
    let diff = first
        .iter()
        .zip(&second)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(diff < 0.02, "{diff}");
}

#[test]
fn osc_3_sub_and_the_24_db_slope() {
    let sine = |extra: &[(u64, f32)]| {
        let mut settings = vec![
            (id::OSC1_WAVE, 3.0),
            (id::CUTOFF, 20_000.0),
            (id::FILTER_ENV, 0.0),
            (id::DRIFT, 0.0),
        ];
        settings.extend_from_slice(extra);
        render(&mut synth(&settings), &[on(0, 57)], 24_000)
    };
    // A3 = 220 Hz; osc 3 at +19 st = 659.3 Hz; the sub at 110 Hz.
    let x = sine(&[(id::OSC3_LEVEL, 1.0), (id::SUB, 1.0)]);
    let m = |hz| magnitude(&x[4_800..], hz);
    assert!(m(659.3) > 0.5 * m(220.0), "osc 3");
    assert!(m(110.0) > 0.5 * m(220.0), "sub");
    let plain = sine(&[]);
    assert!(magnitude(&plain[4_800..], 110.0) < 0.01 * magnitude(&plain[4_800..], 220.0));
    // A saw through a low-pass at 500 Hz: the 24 dB slope takes 2 kHz much further down.
    let saw = |slope: f32| {
        render(
            &mut synth(&[
                (id::CUTOFF, 500.0),
                (id::RESONANCE, 0.0),
                (id::FILTER_ENV, 0.0),
                (id::DRIFT, 0.0),
                (id::FILTER_SLOPE, slope),
            ]),
            &[on(0, 45)],
            24_000,
        )
    };
    let ratio = |x: &[f32]| magnitude(&x[4_800..], 1_980.0) / magnitude(&x[4_800..], 110.0);
    let (gentle, steep) = (ratio(&saw(0.0)), ratio(&saw(1.0)));
    assert!(steep < 0.3 * gentle, "24 dB: {steep} vs 12 dB: {gentle}");
}

#[test]
fn pitch_envelope_starts_high_and_falls() {
    let x = render(
        &mut synth(&[
            (id::OSC1_WAVE, 3.0),
            (id::CUTOFF, 20_000.0),
            (id::DRIFT, 0.0),
            (id::PITCH_ENV, 12.0),
            (id::PITCH_DECAY, 0.02),
        ]),
        &[on(0, 57)],
        24_000,
    );
    // Zero crossings per 10 ms: about twice as many at the start as later.
    let crossings = |a: usize| {
        x[a..a + 480]
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count()
    };
    assert!(crossings(48) >= 3, "starts an octave up: {}", crossings(48));
    assert!(
        (2..=3).contains(&crossings(12_000)),
        "ends at 220 Hz: {}",
        crossings(12_000)
    );
}

#[test]
fn each_voice_glide_slides_the_chord_into_the_next() {
    let off = |key| ev(0, EventKind::NoteOff { ch: 0, key });
    let mut s = synth(&[
        (id::OSC1_WAVE, 3.0),
        (id::DRIFT, 0.0),
        (id::GLIDE, 0.3),
        (id::GLIDE_MODE, 1.0),
        (id::AMP_R, 1.0),
    ]);
    render(&mut s, &[on(0, 60), on(0, 64)], 9_600);
    // C+E → D+G: the lower voice slides from C, the upper from E (not both from E).
    render(&mut s, &[off(60), off(64), on(0, 62), on(0, 67)], 480);
    let mut pitches: Vec<f32> = s
        .voices
        .iter()
        .filter(|v| v.key.is_some())
        .map(|v| v.pitch)
        .collect();
    pitches.sort_by(f32::total_cmp);
    assert_eq!(pitches.len(), 2);
    assert!(
        pitches[0] < 61.5 && pitches[0] > 60.0,
        "from C: {}",
        pitches[0]
    );
    assert!(
        pitches[1] < 66.5 && pitches[1] > 64.0,
        "from E: {}",
        pitches[1]
    );
}

#[test]
fn drive_adds_harmonics() {
    let play = |drive: f32| {
        render(
            &mut synth(&[
                (id::OSC1_WAVE, 3.0),
                (id::CUTOFF, 20_000.0),
                (id::FILTER_ENV, 0.0),
                (id::DRIVE, drive),
            ]),
            &[on(0, 45)],
            24_000,
        )
    };
    let (clean, driven) = (play(0.0), play(0.8));
    let third =
        |x: &[f32]| magnitude(&x[4_800..24_000], 330.0) / magnitude(&x[4_800..24_000], 110.0);
    assert!(third(&clean) < 0.01, "clean {}", third(&clean));
    assert!(third(&driven) > 0.1, "driven {}", third(&driven));
    let peak = driven.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(peak < 1.0, "peak {peak}");
}

#[test]
fn low_cutoff_removes_highs() {
    let bright = render(
        &mut synth(&[(id::CUTOFF, 20_000.0), (id::FILTER_ENV, 0.0)]),
        &[on(0, 45)],
        24_000,
    );
    let dark = render(
        &mut synth(&[(id::CUTOFF, 300.0), (id::FILTER_ENV, 0.0)]),
        &[on(0, 45)],
        24_000,
    );
    let h = |x: &[f32]| magnitude(&x[4_800..14_400], 3_520.0);
    assert!(h(&dark) < h(&bright) * 0.01);
}
