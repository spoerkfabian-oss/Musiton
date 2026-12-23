use super::*;
use musiton_core::{MeterSegment, TempoMap};

fn render(node: &mut dyn AudioNode, events: &[Event], frames: usize) -> Vec<f32> {
    node.prepare(48_000.0, frames);
    block(node, events, frames)
}

/// Processes one block without preparing; returns both channels one after the other.
fn block(node: &mut dyn AudioNode, events: &[Event], frames: usize) -> Vec<f32> {
    let tempo = TempoMap::default();
    let mut outs = vec![vec![0.0; frames]; 2];
    let ctx = ProcessContext {
        sample_rate: 48_000.0,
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
    node.process(&ctx, &mut AudioIo::new(&[], &mut outs, frames), events);
    outs.concat()
}

fn chord() -> Vec<Event> {
    [48u8, 55, 60]
        .iter()
        .map(|&key| Event {
            offset: 0,
            kind: EventKind::NoteOn {
                ch: 0,
                key,
                vel: 0.8,
            },
        })
        .collect()
}

fn preset(name: &str) -> &'static [(u64, f32)] {
    wavetable::PRESETS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
        .unwrap()
}

#[test]
fn at_a_and_at_b_it_is_exactly_the_wavetable_synth() {
    let mut plain = Wavetable::default();
    let mut morph = Morph::default();
    assert_eq!(
        render(&mut plain, &chord(), 9_600),
        render(&mut morph, &chord(), 9_600),
        "Init at Morph 0"
    );

    let mut plain = Wavetable::default();
    let mut morph = Morph::default();
    for &(i, v) in preset("Pulse bass") {
        plain.set_param(ParamId(i), v);
        morph.set_param(ParamId(id::b(i)), v);
    }
    morph.set_param(ParamId(id::MORPH), 1.0);
    assert_eq!(
        render(&mut plain, &chord(), 9_600),
        render(&mut morph, &chord(), 9_600),
        "B at Morph 1"
    );
}

#[test]
fn the_middle_blends_in_knob_space_and_steps_switch_halfway() {
    let mut values = PARAMS.map(|p| p.default);
    let cut = wavetable::id::CUTOFF as usize;
    let table = wavetable::id::TABLE as usize;
    values[cut] = 100.0;
    values[cut + LAYER] = 10_000.0;
    values[table + LAYER] = 3.0;
    values[id::MORPH as usize] = 0.5;
    assert!(
        (blend(&values, cut) - 1_000.0).abs() < 1.0,
        "geometric middle"
    );
    assert_eq!(blend(&values, table), 3.0);
    values[id::MORPH as usize] = 0.49;
    assert_eq!(blend(&values, table), 0.0);
    values[id::VOLUME as usize] = 0.5;
    let level = blend(&values, wavetable::id::VOLUME as usize);
    assert!((level - 0.35).abs() < 1e-6, "level × volume");
}

#[test]
fn layers_mirror_the_wavetable_parameters() {
    let mut names: Vec<&str> = PARAMS.iter().map(|p| p.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), COUNT, "unique names");
    for (i, w) in wavetable::PARAMS.iter().enumerate() {
        for (layer, prefix) in [(0, "A "), (1, "B ")] {
            let p = PARAMS[layer * LAYER + i];
            assert_eq!(
                (p.min, p.max, p.default, p.kind),
                (w.min, w.max, w.default, w.kind)
            );
            assert!(p.name.starts_with(prefix), "{}", p.name);
        }
    }
}

#[test]
fn a_morph_event_inside_a_block_changes_the_sound_there() {
    let mut a = Morph::default();
    a.set_param(ParamId(id::b(wavetable::id::CUTOFF)), 300.0);
    let mut events = chord();
    let x = render(&mut a, &events, 9_600);
    let mut b = Morph::default();
    b.set_param(ParamId(id::b(wavetable::id::CUTOFF)), 300.0);
    events.push(Event {
        offset: 4_800,
        kind: EventKind::Param {
            id: ParamId(id::MORPH),
            val: 1.0,
        },
    });
    let y = render(&mut b, &events, 9_600);
    assert_eq!(x[..4_800], y[..4_800]);
    assert_ne!(x[5_000..9_600], y[5_000..9_600]);
}

/// `rounds` changes of every parameter spread over a 256-frame block (the last round sets
/// `last`), then `notes` at its end.
fn flood(rounds: usize, last: &[f32; COUNT], notes: &[EventKind]) -> Vec<Event> {
    let total = rounds * COUNT;
    let mut out: Vec<Event> = (0..total)
        .map(|k| {
            let (round, i) = (k / COUNT, k % COUNT);
            let p = PARAMS[i];
            let val = if round + 1 == rounds {
                last[i]
            } else {
                p.min + (p.max - p.min) * ((round * 5 + i) % 11) as f32 / 10.0
            };
            Event {
                offset: (k * 250 / total) as u32,
                kind: EventKind::Param { id: p.id, val },
            }
        })
        .collect();
    out.extend(notes.iter().map(|&kind| Event { offset: 255, kind }));
    out
}

#[test]
fn a_flood_of_changes_loses_no_setting_and_no_note() {
    let mut m = Morph::default();
    m.prepare(48_000.0, 256);
    let mut last = PARAMS.map(|p| p.default);
    last[id::MORPH as usize] = 0.6;
    let keys = [48_u8, 55, 60];
    let ons = keys.map(|key| EventKind::NoteOn {
        ch: 0,
        key,
        vel: 0.8,
    });
    let offs = keys.map(|key| EventKind::NoteOff { ch: 0, key });
    let applied = |m: &Morph| (0..LAYER).all(|i| m.sent[i] == blend(&m.values, i));

    // More changes than the inner synth's event buffer holds, then a chord.
    block(&mut m, &flood(24, &last, &ons), 256);
    assert_ne!(m.pending, 0, "the flood overflows the buffer");
    let x = block(&mut m, &[], 256);
    assert_eq!(m.pending, 0);
    assert!(
        applied(&m),
        "every setting reaches the inner synth a block later"
    );
    assert!(x.iter().any(|s| s.abs() > 1e-4), "the chord plays");

    // Another flood that ends the chord: the note-offs get through too.
    block(&mut m, &flood(24, &last, &offs), 256);
    for _ in 0..300 {
        block(&mut m, &[], 256);
    }
    assert!(applied(&m));
    let x = block(&mut m, &[], 256);
    assert!(x.iter().all(|s| s.abs() < 1e-5), "the chord ended");
}
