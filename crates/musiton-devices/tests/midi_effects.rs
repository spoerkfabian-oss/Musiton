//! The built-in MIDI effects, offline: exact output events, the same result at any block
//! size, and no note left sounding (knob changes, bypass, stop and jumps included).

use musiton_core::ids::ParamId;
use musiton_core::scale::{Scale, SCALES};
use musiton_core::{MeterSegment, TempoMap, TempoPoint, Tick};
use musiton_devices::{create_midi_effect, midi_effect_type, MIDI_EFFECTS};
use musiton_engine::midi_fx::{Clock, EventBuf, MidiEffect};
use musiton_engine::node::{Event, EventKind, ProcessContext};
use proptest::prelude::*;

/// An event at an absolute sample position.
type Timed = (u64, EventKind);

fn on(pos: u64, key: u8) -> Timed {
    (
        pos,
        EventKind::NoteOn {
            ch: 0,
            key,
            vel: 0.8,
        },
    )
}

fn off(pos: u64, key: u8) -> Timed {
    (pos, EventKind::NoteOff { ch: 0, key })
}

/// How a render runs.
struct Setup {
    tempo: TempoMap,
    /// Transport running (song clock) or stopped (free clock).
    playing: bool,
    /// First sample rendered.
    start: u64,
    /// Samples rendered.
    len: u64,
    /// Key changes: from this sample on, this key.
    keys: Vec<(u64, Scale)>,
}

impl Setup {
    fn playing(len: u64) -> Self {
        Self {
            tempo: TempoMap::constant(120.0),
            playing: true,
            start: 0,
            len,
            keys: Vec::new(),
        }
    }

    fn key(&self, pos: u64) -> Option<Scale> {
        let before = self.keys.iter().rev().find(|(p, _)| *p <= pos);
        before.map(|(_, k)| *k)
    }
}

/// Runs `events` (sorted, absolute positions) through `fx` in blocks of `block`.
fn render(fx: &mut dyn MidiEffect, events: &[Timed], setup: &Setup, block: usize) -> Vec<Timed> {
    fx.prepare(48_000.0);
    let mut out = EventBuf::default();
    let mut got = Vec::new();
    let mut input = Vec::new();
    let mut pos = setup.start;
    let end = setup.start + setup.len;
    while pos < end {
        // Like the engine: no block spans a key change.
        let change = setup.keys.iter().map(|(p, _)| *p).find(|p| *p > pos);
        let n = (block as u64).min(change.unwrap_or(end).min(end) - pos);
        input.clear();
        input.extend(
            events
                .iter()
                .filter(|(p, _)| (pos..pos + n).contains(p))
                .map(|&(p, kind)| Event {
                    offset: (p - pos) as u32,
                    kind,
                }),
        );
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames: n as usize,
            playing: setup.playing,
            sample_pos: if setup.playing { pos } else { 0 },
            tempo: &setup.tempo,
            meter: MeterSegment::default(),
            key: setup.key(pos),
            metronome: false,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        out.clear();
        fx.process(
            &ctx,
            Clock {
                pos,
                synced: setup.playing,
            },
            &input,
            &mut out,
        );
        let mut prev = 0;
        for e in out.as_slice() {
            assert!(e.offset < n as u32, "inside the block");
            assert!(e.offset >= prev, "sorted");
            prev = e.offset;
            got.push((pos + u64::from(e.offset), e.kind));
        }
        pos += n;
    }
    got
}

/// A new effect of `type_id` with `params`.
fn fx(type_id: &str, params: &[(u64, f32)]) -> Box<dyn MidiEffect> {
    create_midi_effect(type_id, params).expect("known type")
}

/// Renders at block sizes 256, 61 and 1 and checks they agree.
fn render_any(type_id: &str, params: &[(u64, f32)], events: &[Timed], setup: &Setup) -> Vec<Timed> {
    let a = render(&mut *fx(type_id, params), events, setup, 256);
    for block in [61, 1] {
        let b = render(&mut *fx(type_id, params), events, setup, block);
        assert_eq!(a, b, "{type_id} at block {block}");
    }
    a
}

/// Notes still sounding after `events` (counted per key like the chain's ledger; stray
/// note-offs do nothing).
fn hanging(events: &[Timed]) -> Vec<u8> {
    let mut count = [[0u32; 128]; 16];
    for (_, kind) in events {
        match *kind {
            EventKind::NoteOn { ch, key, .. } => count[usize::from(ch)][usize::from(key)] += 1,
            EventKind::NoteOff { ch, key } => {
                let c = &mut count[usize::from(ch)][usize::from(key)];
                *c = c.saturating_sub(1);
            }
            EventKind::AllNotesOff => count = [[0; 128]; 16],
            _ => {}
        }
    }
    (0..128u8)
        .filter(|&k| count.iter().any(|c| c[usize::from(k)] > 0))
        .collect()
}

fn ons(events: &[Timed]) -> Vec<(u64, u8)> {
    events
        .iter()
        .filter_map(|(p, k)| match k {
            EventKind::NoteOn { key, .. } => Some((*p, *key)),
            _ => None,
        })
        .collect()
}

fn offs(events: &[Timed]) -> Vec<(u64, u8)> {
    events
        .iter()
        .filter_map(|(p, k)| match k {
            EventKind::NoteOff { key, .. } => Some((*p, *key)),
            _ => None,
        })
        .collect()
}

fn vels(events: &[Timed]) -> Vec<f32> {
    events
        .iter()
        .filter_map(|(_, k)| match k {
            EventKind::NoteOn { vel, .. } => Some(*vel),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------- registry and presets

#[test]
fn every_midi_effect_has_valid_presets() {
    assert_eq!(MIDI_EFFECTS.len(), 6);
    for t in MIDI_EFFECTS {
        assert!((4..=10).contains(&t.presets.len()), "{}", t.type_id);
        assert_eq!(t.presets[0].0, "Init", "{}", t.type_id);
        let mut names: Vec<&str> = t.presets.iter().map(|p| p.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), t.presets.len(), "{}: unique names", t.type_id);
        for (name, values) in t.presets {
            for &(id, v) in *values {
                let p = t
                    .params
                    .get(id as usize)
                    .unwrap_or_else(|| panic!("{name}"));
                assert!(
                    (p.min.min(p.max)..=p.max.max(p.min)).contains(&v),
                    "{} {name}: {} = {v}",
                    t.type_id,
                    p.name
                );
            }
        }
    }
    assert_eq!(midi_effect_type("arp").map(|t| t.name), Some("Arpeggiator"));
}

/// No preset is another one under a different name (as "A minor" was C major).
#[test]
fn every_preset_plays_differently() {
    // Every key from C2 to C6, half a beat each, at changing velocities.
    let mut events = Vec::new();
    for (i, key) in (36..=84_u8).enumerate() {
        let at = i as u64 * 12_000;
        let mut e = on(at, key);
        if let EventKind::NoteOn { vel, .. } = &mut e.1 {
            *vel = [0.3, 0.8, 0.5, 1.0][i % 4];
        }
        events.push(e);
        events.push(off(at + 11_000, key));
    }
    // Then a chord held for two beats, not played in pitch order (for the arpeggiator).
    events.extend([67, 60, 64].map(|key| on(600_000, key)));
    events.extend([67, 60, 64].map(|key| off(648_000, key)));
    for t in MIDI_EFFECTS {
        let played: Vec<_> = t
            .presets
            .iter()
            .map(|(name, v)| {
                (
                    name,
                    render_any(t.type_id, v, &events, &Setup::playing(720_000)),
                )
            })
            .collect();
        for (i, (a, x)) in played.iter().enumerate() {
            for (b, y) in &played[..i] {
                assert!(x != y, "{}: \"{a}\" plays the same as \"{b}\"", t.type_id);
            }
        }
    }
}

#[test]
fn every_preset_of_every_effect_ends_its_notes() {
    let events = [
        on(0, 60),
        on(0, 64),
        on(100, 67),
        off(30_000, 64),
        off(40_000, 60),
        off(40_000, 67),
    ];
    for t in MIDI_EFFECTS {
        for (name, values) in t.presets {
            let got = render_any(t.type_id, values, &events, &Setup::playing(96_000));
            assert!(hanging(&got).is_empty(), "{} {name}: {got:?}", t.type_id);
            assert!(!ons(&got).is_empty() || t.type_id == "random", "{name}");
        }
    }
}

// ---------------------------------------------------------------- velocity

#[test]
fn velocity_curve_range_and_fixed_value() {
    let ev = [on(0, 60), off(100, 60)];
    let v =
        |params: &[(u64, f32)]| vels(&render_any("velocity", params, &ev, &Setup::playing(200)))[0];
    assert!((v(&[]) - 0.8).abs() < 0.005, "Init keeps the velocity");
    assert!(v(&[(0, 50.0)]) > 0.85, "positive curve plays louder");
    assert!(v(&[(0, -50.0)]) < 0.7, "negative curve plays softer");
    assert!(
        (v(&[(1, 100.0), (2, 110.0)]) - 108.0 / 127.0).abs() < 0.005,
        "into 100..110"
    );
    assert_eq!(v(&[(3, 1.0), (4, 100.0)]), 100.0 / 127.0);
    let got = render_any("velocity", &[], &ev, &Setup::playing(200));
    assert_eq!(offs(&got), vec![(100, 60)]);
}

// ---------------------------------------------------------------- note length

#[test]
fn note_length_synced_time_and_stretch() {
    let ev = [on(0, 60), off(30_000, 60), on(48_000, 62), off(50_000, 62)];
    let s = Setup::playing(96_000);
    // 1/16 at 120 bpm = 6000 samples; the second note is played shorter than that.
    let got = render_any("notelength", &[], &ev, &s);
    assert_eq!(offs(&got), vec![(6_000, 60), (50_000, 62)]);
    // 100 ms.
    let got = render_any("notelength", &[(0, 1.0), (2, 100.0)], &ev, &s);
    assert_eq!(offs(&got), vec![(4_800, 60), (50_000, 62)]);
    // 200 %: twice as long as played.
    let got = render_any("notelength", &[(0, 2.0), (3, 200.0)], &ev, &s);
    assert_eq!(offs(&got), vec![(52_000, 62), (60_000, 60)]);
    assert!(hanging(&got).is_empty());
}

#[test]
fn note_length_stop_ends_the_note_and_swallows_its_release() {
    let mut nl = fx("notelength", &[(0, 2.0)]);
    let s = Setup::playing(1_000);
    let mut got = render(&mut *nl, &[on(0, 60), off(500, 60)], &s, 64);
    let mut out = EventBuf::default();
    nl.stop_output(&mut out, 0);
    got.extend(out.as_slice().iter().map(|e| (1_000, e.kind)));
    assert_eq!(offs(&got), vec![(1_000, 60)]);
    nl.forget();
    let later = render(
        &mut *nl,
        &[off(1_200, 60)],
        &Setup { start: 1_000, ..s },
        64,
    );
    assert_eq!(
        later,
        vec![(1_200, EventKind::NoteOff { ch: 0, key: 60 })],
        "unknown: passes"
    );
}

// ---------------------------------------------------------------- scale

#[test]
fn scale_moves_notes_into_the_key() {
    let s = Setup::playing(1_000);
    let map = |params: &[(u64, f32)], key: u8| {
        let got = render_any("scale", params, &[on(0, key), off(500, key)], &s);
        assert!(hanging(&got).is_empty());
        ons(&got).first().map(|o| o.1)
    };
    assert_eq!(map(&[], 61), Some(60), "C# -> C (tie: down)");
    assert_eq!(map(&[(3, 2.0)], 61), Some(62), "Up");
    assert_eq!(map(&[(3, 3.0)], 61), None, "Remove");
    assert_eq!(map(&[(0, 9.0), (1, 1.0)], 65), Some(65), "F is in A minor");
    assert_eq!(
        map(&[(0, 9.0), (1, 1.0)], 66),
        Some(65),
        "F# -> F in A minor"
    );
    assert_eq!(
        map(&[(2, 2.0)], 60),
        Some(62),
        "transpose, then into the scale"
    );
    assert_eq!(
        map(&[(4, 48.0), (5, 59.0)], 72),
        Some(48),
        "folded into the range"
    );
    assert_eq!(
        map(&[(4, 48.0), (5, 59.0), (6, 0.0)], 72),
        None,
        "no fold: removed"
    );
    // A removed note's note-off is swallowed too.
    let got = render_any("scale", &[(3, 3.0)], &[on(0, 61), off(500, 61)], &s);
    assert!(got.is_empty());
}

#[test]
fn scale_knob_change_while_held_ends_the_sent_note() {
    let mut sc = fx("scale", &[]);
    let s = Setup::playing(256);
    let mut got = render(&mut *sc, &[on(0, 61)], &s, 64);
    sc.set_param(ParamId(3), 2.0);
    got.extend(render(
        &mut *sc,
        &[off(300, 61)],
        &Setup { start: 256, ..s },
        64,
    ));
    assert_eq!(ons(&got), vec![(0, 60)]);
    assert_eq!(offs(&got), vec![(300, 60)]);
}

// ---------------------------------------------------------------- chord

#[test]
fn chord_intervals_and_scale_chords() {
    let s = Setup::playing(1_000);
    let chord = |params: &[(u64, f32)], key: u8| {
        let got = render_any("chord", params, &[on(0, key), off(500, key)], &s);
        assert!(hanging(&got).is_empty(), "{got:?}");
        let mut keys: Vec<u8> = ons(&got).iter().map(|o| o.1).collect();
        keys.sort_unstable();
        keys
    };
    assert_eq!(chord(&[], 60), vec![60, 64, 67], "Init: major");
    assert_eq!(
        chord(&[(1, 3.0), (2, 7.0), (3, 10.0)], 57),
        vec![57, 60, 64, 67]
    );
    assert_eq!(chord(&[(1, 0.0), (2, 0.0)], 60), vec![60], "all shifts off");
    assert_eq!(chord(&[(1, -12.0)], 60), vec![48, 60, 67]);
    let scale = [(0, 1.0)];
    assert_eq!(chord(&scale, 62), vec![62, 65, 69], "D minor in C major");
    assert_eq!(chord(&scale, 71), vec![71, 74, 77], "B diminished");
    assert_eq!(chord(&[(0, 1.0), (10, 1.0)], 62), vec![62, 65, 69, 72]);
    assert_eq!(chord(&[(0, 1.0), (10, 4.0)], 60), vec![60, 65, 67], "sus4");
    assert_eq!(chord(&[(0, 1.0), (10, 5.0)], 60), vec![60, 67, 72], "power");
    assert_eq!(
        chord(&[(0, 1.0), (11, 1.0)], 60),
        vec![64, 67, 72],
        "1st inversion"
    );
    // Added notes are softer when asked.
    let got = render_any("chord", &[(7, 50.0)], &[on(0, 60), off(500, 60)], &s);
    assert_eq!(vels(&got), vec![0.8, 0.4, 0.4]);
}

#[test]
fn chord_knob_change_while_held_ends_exactly_the_sent_notes() {
    let mut ch = fx("chord", &[]);
    let s = Setup::playing(256);
    let mut got = render(&mut *ch, &[on(0, 60)], &s, 64);
    ch.set_param(ParamId(1), 3.0);
    ch.set_param(ParamId(0), 1.0);
    got.extend(render(
        &mut *ch,
        &[off(300, 60)],
        &Setup { start: 256, ..s },
        64,
    ));
    let mut ended: Vec<u8> = offs(&got).iter().map(|o| o.1).collect();
    ended.sort_unstable();
    assert_eq!(ended, vec![60, 64, 67]);
}

// ---------------------------------------------------------------- random

fn humanized_part() -> Vec<Timed> {
    let mut ev = Vec::new();
    for i in 0..16u64 {
        let key = 60 + (i % 5) as u8;
        ev.push(on(i * 6_000, key));
        ev.push(off(i * 6_000 + 4_000, key));
    }
    ev.sort_by_key(|e| e.0);
    ev
}

#[test]
fn random_is_repeatable_at_any_block_size_and_start() {
    let params = [(0, 70.0), (1, 12.0), (3, 30.0), (4, 20.0), (5, 7.0)];
    let ev = humanized_part();
    let s = Setup::playing(110_000);
    let a = render_any("random", &params, &ev, &s);
    assert_eq!(a, render_any("random", &params, &ev, &s), "same twice");
    assert!(hanging(&a).is_empty());
    let played = ons(&a).len();
    assert!(played > 4 && played < 16, "about 70 % play: {played}");
    // Starting later (as after a locate) gives the same notes from there on.
    let late = render_any(
        "random",
        &params,
        &ev,
        &Setup {
            start: 48_000,
            len: 62_000,
            ..Setup::playing(0)
        },
    );
    let tail: Vec<Timed> = a.iter().copied().filter(|e| e.0 >= 48_000).collect();
    assert_eq!(late, tail);
    // Another seed, other dice.
    let other = render_any(
        "random",
        &[(0, 70.0), (1, 12.0), (3, 30.0), (4, 20.0), (5, 8.0)],
        &ev,
        &s,
    );
    assert_ne!(a, other);
}

#[test]
fn random_delay_keeps_the_note_length() {
    let ev = humanized_part();
    let got = render_any(
        "random",
        &[(4, 50.0), (5, 3.0)],
        &ev,
        &Setup::playing(110_000),
    );
    let (on, off) = (ons(&got), offs(&got));
    assert_eq!(on.len(), 16);
    assert!(on.iter().any(|o| o.0 % 6_000 != 0), "some notes are late");
    for (o, (start, key)) in on
        .iter()
        .zip(ev.iter().step_by(2).map(|e| e.0))
        .map(|(o, s)| (o, (s, o.1)))
    {
        assert!(o.0 >= start && o.0 <= start + 2_400, "at most 50 ms late");
        let end = off.iter().find(|f| f.1 == key && f.0 > o.0).unwrap();
        assert_eq!(end.0 - o.0, 4_000, "same length");
    }
}

#[test]
fn random_chance_zero_drops_notes_and_their_releases() {
    let got = render_any(
        "random",
        &[(0, 0.0)],
        &humanized_part(),
        &Setup::playing(110_000),
    );
    assert!(got.is_empty());
}

// ---------------------------------------------------------------- arpeggiator

/// C-E-G pressed at `at` (in that order) and held for `len`.
fn ceg(at: u64, len: u64) -> Vec<Timed> {
    vec![
        on(at, 60),
        on(at, 64),
        on(at, 67),
        off(at + len, 60),
        off(at + len, 64),
        off(at + len, 67),
    ]
}

fn arp_keys(params: &[(u64, f32)], ev: &[Timed], len: u64) -> Vec<(u64, u8)> {
    let got = render_any("arp", params, ev, &Setup::playing(len));
    assert!(hanging(&got).is_empty(), "{got:?}");
    ons(&got)
}

fn keys(o: &[(u64, u8)]) -> Vec<u8> {
    o.iter().map(|o| o.1).collect()
}

#[test]
fn arp_modes_play_the_notes_in_order() {
    let ev = ceg(0, 24_000); // one beat: four sixteenths
    let k = |mode: f32, extra: &[(u64, f32)]| {
        let mut p = vec![(0, mode)];
        p.extend_from_slice(extra);
        let ev: Vec<Timed> = if mode == 5.0 {
            // As played: E, C, G.
            vec![
                on(0, 64),
                on(0, 60),
                on(0, 67),
                off(24_000, 64),
                off(24_000, 60),
                off(24_000, 67),
            ]
        } else {
            ev.clone()
        };
        keys(&arp_keys(&p, &ev, 30_000))
    };
    assert_eq!(k(0.0, &[]), vec![60, 64, 67, 60]);
    assert_eq!(k(1.0, &[]), vec![67, 64, 60, 67]);
    assert_eq!(k(2.0, &[(1, 6.0)]), vec![60, 64, 67, 64, 60, 64, 67, 64]);
    assert_eq!(k(3.0, &[(1, 6.0)]), vec![67, 64, 60, 64, 67, 64, 60, 64]);
    assert_eq!(k(5.0, &[]), vec![64, 60, 67, 64]);
    assert_eq!(k(6.0, &[]), [60, 64, 67].repeat(4), "chord: all at once");
    assert_eq!(
        k(0.0, &[(2, 2.0), (1, 6.0)]),
        vec![60, 64, 67, 72, 76, 79, 60, 64],
        "two octaves"
    );
    let random = k(4.0, &[(1, 6.0)]);
    assert_eq!(random.len(), 8);
    assert!(random.iter().all(|k| [60, 64, 67].contains(k)));
    assert_eq!(random, k(4.0, &[(1, 6.0)]), "repeatable");
}

#[test]
fn arp_steps_sit_on_exact_samples() {
    let o = arp_keys(&[], &ceg(0, 24_000), 30_000);
    assert_eq!(
        o.iter().map(|o| o.0).collect::<Vec<_>>(),
        vec![0, 6_000, 12_000, 18_000]
    );
    // Eighth triplets: 320 ticks = 8000 samples.
    let o = arp_keys(&[(1, 3.0)], &ceg(0, 24_000), 30_000);
    assert_eq!(
        o.iter().map(|o| o.0).collect::<Vec<_>>(),
        vec![0, 8_000, 16_000]
    );
    // A key between two steps waits for the next one.
    let o = arp_keys(&[], &ceg(1_000, 12_000), 30_000);
    assert_eq!(
        o.iter().map(|o| o.0).collect::<Vec<_>>(),
        vec![6_000, 12_000]
    );
    // A chord on a step's sample is complete in that step (lowest note first).
    let ev = vec![
        on(6_000, 67),
        on(6_000, 60),
        on(6_000, 64),
        off(9_000, 60),
        off(9_000, 64),
        off(9_000, 67),
    ];
    assert_eq!(arp_keys(&[], &ev, 12_000), vec![(6_000, 60)]);
}

#[test]
fn arp_follows_a_tempo_ramp() {
    let tempo = TempoMap::from_points(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: 100.0,
            ramp: true,
        },
        TempoPoint::step(Tick(4 * 960), 160.0),
    ]);
    let ev = ceg(0, 200_000);
    let s = Setup {
        tempo: tempo.clone(),
        playing: true,
        start: 0,
        len: 200_000,
        keys: Vec::new(),
    };
    let got = render_any("arp", &[], &ev, &s);
    let o = ons(&got);
    assert!(o.len() > 20);
    for (k, (pos, _)) in o.iter().enumerate() {
        let expected = tempo.tick_to_sample(k as f64 * 240.0, 48_000.0).round() as u64;
        assert_eq!(*pos, expected, "step {k}");
    }
}

#[test]
fn arp_gate_swing_and_velocity() {
    let s = Setup::playing(30_000);
    let got = render_any("arp", &[(3, 50.0)], &ceg(0, 24_000), &s);
    assert_eq!(offs(&got)[0], (3_000, 60), "half a step");
    let got = render_any("arp", &[(3, 150.0)], &ceg(0, 24_000), &s);
    assert_eq!(offs(&got)[0], (9_000, 60), "legato: overlaps the next step");
    assert!(hanging(&got).is_empty());
    let got = render_any("arp", &[(4, 50.0)], &ceg(0, 24_000), &s);
    let pos: Vec<u64> = ons(&got).iter().map(|o| o.0).collect();
    assert_eq!(pos, vec![0, 8_000, 12_000, 20_000], "triplet shuffle");
    let got = render_any("arp", &[(5, 1.0), (6, 127.0)], &ceg(0, 24_000), &s);
    assert!(vels(&got).iter().all(|v| *v == 1.0));
}

#[test]
fn arp_hold_keeps_playing_until_new_keys() {
    let mut ev = ceg(0, 3_000);
    ev.extend([on(30_000, 50), off(31_000, 50)]);
    ev.sort_by_key(|e| e.0);
    let mut arp = fx("arp", &[(7, 1.0)]);
    let got = render(&mut *arp, &ev, &Setup::playing(48_000), 128);
    let k = keys(&ons(&got));
    assert_eq!(
        &k[..5],
        &[60, 64, 67, 60, 64],
        "goes on after the keys are up"
    );
    assert!(
        ons(&got)
            .iter()
            .filter(|o| o.0 >= 30_000)
            .all(|o| o.1 == 50),
        "replaced"
    );
    // Hold off: the released keys stop; nothing hangs.
    arp.set_param(ParamId(7), 0.0);
    let rest = render(
        &mut *arp,
        &[],
        &Setup {
            start: 48_000,
            ..Setup::playing(12_000)
        },
        128,
    );
    assert!(ons(&rest).is_empty());
    let mut all = got;
    all.extend(rest);
    assert!(hanging(&all).is_empty());
}

#[test]
fn arp_runs_on_the_free_clock_while_stopped() {
    let s = Setup {
        playing: false,
        start: 10_000,
        ..Setup::playing(30_000)
    };
    let got = render_any("arp", &[], &ceg(11_000, 13_000), &s);
    assert_eq!(
        ons(&got),
        vec![(11_000, 60), (17_000, 64), (23_000, 67)],
        "starts at the key"
    );
    assert!(hanging(&got).is_empty());
}

#[test]
fn arp_survives_a_crowd_of_notes() {
    // Six notes, four octaves, 1/32 triplets, chord mode, long gate, small blocks.
    let mut ev = Vec::new();
    for k in 0..6u8 {
        ev.push(on(0, 40 + k * 3));
        ev.push(off(40_000, 40 + k * 3));
    }
    ev.sort_by_key(|e| e.0);
    for mode in [0.0, 6.0] {
        let got = render_any(
            "arp",
            &[(0, mode), (1, 7.0), (2, 4.0), (3, 200.0)],
            &ev,
            &Setup::playing(60_000),
        );
        assert!(!got.is_empty());
        assert!(hanging(&got).is_empty());
    }
}

// ---------------------------------------------------------------- every effect, fuzzed

#[derive(Debug, Clone)]
enum Action {
    /// Press or release key 48 + n (whichever it is not).
    Key(u8),
    /// Set parameter `index % len` to `x` (0..1 of its range).
    Knob(usize, f32),
    /// Toggle bypass (on: the effect ends its notes and gets no input; off: it forgets).
    Bypass,
    /// Transport start/stop: the effect ends its notes.
    Stop,
    /// Loop jump: all notes off.
    Jump,
    /// Let time pass.
    Wait,
}

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        6 => (0u8..12).prop_map(Action::Key),
        2 => (0usize..16, 0.0f32..=1.0).prop_map(|(i, x)| Action::Knob(i, x)),
        1 => Just(Action::Bypass),
        1 => Just(Action::Stop),
        1 => Just(Action::Jump),
        3 => Just(Action::Wait),
    ]
}

/// Runs `actions` (one per block of 61 samples) on a new `type_id` effect; then releases
/// every key, ends hold and bypass and lets it run out. Returns the effect's output.
fn fuzz(type_id: &str, actions: &[Action]) -> Vec<Timed> {
    let ty = midi_effect_type(type_id).unwrap();
    let mut fx = fx(type_id, &[]);
    fx.prepare(48_000.0);
    let tempo = TempoMap::constant(140.0);
    let mut got = Vec::new();
    let mut down = [false; 12];
    let mut bypass = false;
    let mut out = EventBuf::default();
    let mut input = Vec::new();
    let mut pos = 0u64;
    let finish = (0..12u8).map(Action::Key);
    let tail = std::iter::repeat_n(Action::Wait, 400);
    let mut ending = false;
    for (i, a) in actions
        .iter()
        .cloned()
        .chain(finish)
        .chain(tail)
        .enumerate()
    {
        if i == actions.len() {
            ending = true;
            if bypass {
                bypass = false;
                fx.forget();
            }
            if type_id == "arp" {
                fx.set_param(ParamId(7), 0.0); // hold off
            }
        }
        input.clear();
        out.clear();
        match a {
            Action::Key(k) => {
                let key = 48 + k;
                let was = down[usize::from(k)];
                if ending && !was {
                    // Only releases at the end.
                } else {
                    down[usize::from(k)] = !was;
                    let kind = if was {
                        EventKind::NoteOff { ch: 0, key }
                    } else {
                        EventKind::NoteOn {
                            ch: 0,
                            key,
                            vel: 0.7,
                        }
                    };
                    input.push(Event { offset: 13, kind });
                }
            }
            Action::Knob(i, x) => {
                let p = ty.params[i % ty.params.len()];
                fx.set_param(p.id, p.from_normalized(x));
            }
            Action::Bypass => {
                bypass = !bypass;
                if bypass {
                    fx.stop_output(&mut out, 0);
                } else {
                    fx.forget();
                }
            }
            Action::Stop => fx.stop_output(&mut out, 0),
            Action::Jump => {
                input.push(Event {
                    offset: 0,
                    kind: EventKind::AllNotesOff,
                });
                down = [false; 12];
            }
            Action::Wait => {}
        }
        let ctx = ProcessContext {
            sample_rate: 48_000.0,
            frames: 61,
            playing: true,
            sample_pos: pos,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: false,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        if bypass {
            // Bypassed: the input passes by the effect.
            for e in &input {
                out.push(*e);
            }
        } else {
            fx.process(&ctx, Clock { pos, synced: true }, &input, &mut out);
        }
        got.extend(
            out.as_slice()
                .iter()
                .map(|e| (pos + u64::from(e.offset), e.kind)),
        );
        pos += 61;
    }
    got
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn no_effect_leaves_a_note_hanging(actions in prop::collection::vec(action(), 1..120)) {
        for t in MIDI_EFFECTS {
            let got = fuzz(t.type_id, &actions);
            prop_assert!(hanging(&got).is_empty(), "{}: {:?}", t.type_id, hanging(&got));
        }
    }
}

#[test]
fn scale_and_chord_follow_the_song_key_on_the_exact_sample() {
    let key = |root, kind: usize| Scale {
        root,
        kind: SCALES[kind],
    };
    let mut s = Setup::playing(4_000);
    s.keys = vec![(0, key(9, 1)), (1_000, key(0, 1))];
    // E is in A minor; in C minor it goes down to D sharp.
    let events = [on(0, 64), off(999, 64), on(1_000, 64), off(3_000, 64)];
    let keys = |out: &[Timed]| -> Vec<(u64, u8)> {
        out.iter()
            .filter_map(|(p, k)| match k {
                EventKind::NoteOn { key, .. } => Some((*p, *key)),
                _ => None,
            })
            .collect()
    };
    let follow = [(7, 1.0)];
    let out = render_any("scale", &follow, &events, &s);
    assert_eq!(keys(&out), [(0, 64), (1_000, 63)]);
    assert!(hanging(&out).is_empty());
    // Not following: its own C major.
    let out = render_any("scale", &[], &events, &s);
    assert_eq!(keys(&out), [(0, 64), (1_000, 64)]);
    // Following a song without a key: its own (C minor).
    let none = Setup::playing(4_000);
    let out = render_any("scale", &[(7, 1.0), (1, 1.0)], &events, &none);
    assert_eq!(keys(&out), [(0, 63), (1_000, 63)]);
    // A held note that began before the change ends properly after it.
    let held = [on(0, 64), off(3_000, 64)];
    assert!(hanging(&render_any("scale", &follow, &held, &s)).is_empty());
    // Triads of the song's key: A minor on A, then C minor on C.
    let events = [on(0, 57), off(999, 57), on(1_000, 60), off(3_000, 60)];
    let out = render_any("chord", &[(0, 1.0), (12, 1.0)], &events, &s);
    let chords: Vec<u8> = keys(&out).iter().map(|k| k.1).collect();
    assert_eq!(chords, [57, 60, 64, 60, 63, 67]);
}

// ---------------------------------------------------------------- the pitch of single notes

fn tune(pos: u64, key: u8, semis: f32) -> Timed {
    (pos, EventKind::Tune { ch: 0, key, semis })
}

fn tunes(events: &[Timed]) -> Vec<(u64, u8, f32)> {
    let tune = |(p, k): &Timed| match k {
        EventKind::Tune { key, semis, .. } => Some((*p, *key, *semis)),
        _ => None,
    };
    events.iter().filter_map(tune).collect()
}

#[test]
fn the_pitch_of_a_note_moves_what_the_effects_make_of_it() {
    let input = [on(0, 60), tune(64, 60, 1.5), off(9_600, 60)];
    for t in MIDI_EFFECTS {
        for (name, preset) in t.presets {
            let label = format!("{} / {name}", t.type_id);
            let out = render_any(t.type_id, preset, &input, &Setup::playing(20_000));
            let tuned = tunes(&out);
            if t.type_id == "arp" {
                // Its notes are new ones.
                assert!(tuned.is_empty(), "{label}: {tuned:?}");
                continue;
            }
            assert!(tuned.iter().all(|t| t.2 == 1.5), "{label}: {tuned:?}");
            let mut keys: Vec<u8> = tuned.iter().map(|t| t.1).collect();
            let mut played: Vec<u8> = ons(&out).iter().map(|o| o.1).collect();
            for list in [&mut keys, &mut played] {
                list.sort_unstable();
                list.dedup();
            }
            assert_eq!(keys, played, "{label}: every note it plays, and no other");
        }
    }
}

#[test]
fn delayed_bent_notes_of_a_chord_keep_their_whole_pitch() {
    let keys = [48, 52, 55, 60, 64, 67, 72, 76];
    let mut input: Vec<Timed> = keys.iter().map(|&k| on(0, k)).collect();
    for step in 0..200 {
        input.extend(
            keys.iter()
                .map(|&k| tune(step * 64, k, step as f32 / 100.0)),
        );
    }
    input.extend(keys.iter().map(|&k| off(12_800, k)));
    // No other changes, up to 50 ms late.
    let params = [(0, 100.0), (1, 0.0), (3, 0.0), (4, 50.0)];
    let mut late = fx("random", &params);
    let out = render(&mut *late, &input, &Setup::playing(20_000), 256);
    assert!(ons(&out).iter().any(|o| o.0 > 1_000), "nothing is late");
    assert_eq!(tunes(&out).len(), 8 * 200);
}
