//! Every built-in device survives random settings (also ones outside their range), odd
//! sample rates, blocks of any size, notes at any time and jumps in the song: no panic, no
//! sample that is not a number, no endless growth. `MUSITON_ROUNDS` sets how long it tries.

use std::sync::Arc;

use musiton_core::{audio::AudioData, params::ParamInfo, MeterSegment, TempoMap};
use musiton_devices::{create_effect, create_instrument, EFFECTS, INSTRUMENTS};
use musiton_engine::node::{AudioIo, AudioNode, Event, EventKind, ProcessContext};

/// A small repeatable random number generator (xorshift).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn unit(&mut self) -> f32 {
        (self.next() % 10_001) as f32 / 10_000.0
    }
}

fn rounds() -> u64 {
    std::env::var("MUSITON_ROUNDS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(3)
}

fn turn(dice: &mut Dice, node: &mut dyn AudioNode, params: &[ParamInfo], log: &mut String) {
    let Some(p) = params.get(dice.below(params.len())) else {
        return;
    };
    let v = match dice.below(12) {
        0 => p.min,
        1 => p.max,
        2 => p.max * 10.0 + 1.0,
        3 => p.min - 1e6,
        4 => f32::NAN,
        5 => f32::INFINITY,
        _ => p.min + (p.max - p.min) * dice.unit(),
    };
    log.push_str(&format!(" {}={v}", p.name));
    node.set_param(p.id, v);
}

fn event(dice: &mut Dice, offset: usize) -> Event {
    let (ch, key) = (dice.below(2) as u8, dice.below(128) as u8);
    let kind = match dice.below(10) {
        0..=4 => EventKind::NoteOn {
            ch,
            key,
            vel: dice.unit(),
        },
        5 | 6 => EventKind::NoteOff { ch, key },
        7 => EventKind::Tune {
            ch,
            key,
            semis: dice.unit() * 96.0 - 48.0,
        },
        8 => EventKind::Cc {
            ch,
            cc: dice.below(130) as u8,
            val: dice.unit(),
        },
        _ => EventKind::AllNotesOff,
    };
    Event {
        offset: offset as u32,
        kind,
    }
}

fn play(
    name: &str,
    seed: u64,
    node: &mut dyn AudioNode,
    params: &[ParamInfo],
    notes: bool,
    loudest: f32,
) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut log = format!("{name} seed {seed}:");
    let rate = [8_000.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0][dice.below(5)];
    let most = [1, 16, 64, 255, 256, 1024][dice.below(6)];
    log.push_str(&format!(" {rate} Hz, {most}"));
    node.prepare(rate, most);
    let tempo = TempoMap::constant([20.0, 120.0, 400.0][dice.below(3)]);
    let mut pos = 0u64;
    for _ in 0..dice.below(6) {
        turn(&mut dice, node, params, &mut log);
    }
    let frames_in_all = 24_000;
    let mut done = 0;
    while done < frames_in_all {
        let n = 1 + dice.below(most);
        if dice.below(8) == 0 {
            turn(&mut dice, node, params, &mut log);
        }
        if dice.below(60) == 0 {
            pos = dice.next() % 50_000_000;
        }
        if dice.below(200) == 0 {
            node.reset();
        }
        let loud = [0.0, 0.5, 1.0, 4.0][dice.below(4)];
        let ins: Vec<Vec<f32>> = (0..node.num_inputs())
            .map(|_| {
                (0..most)
                    .map(|_| (dice.unit() * 2.0 - 1.0) * loud)
                    .collect()
            })
            .collect();
        let mut outs = vec![vec![0.0; most]; node.num_outputs()];
        let mut events = Vec::new();
        if notes && dice.below(6) == 0 {
            for _ in 0..dice.below(12) {
                let at = dice.below(n);
                events.push(event(&mut dice, at));
            }
            events.sort_by_key(|e| e.offset);
        }
        let ctx = ProcessContext {
            sample_rate: rate,
            frames: n,
            playing: dice.below(10) > 0,
            sample_pos: pos,
            tempo: &tempo,
            meter: MeterSegment::default(),
            key: None,
            metronome: None,
            inputs: &[],
            recording: false,
            punch: None,
            live_midi: &[],
        };
        let run = std::panic::AssertUnwindSafe(|| {
            node.process(&ctx, &mut AudioIo::new(&ins, &mut outs, n), &events);
        });
        assert!(std::panic::catch_unwind(run).is_ok(), "panic in {log}");
        let peak = outs.iter().flatten().fold(0.0_f32, |m, s| {
            assert!(s.is_finite(), "not a number in {log}");
            m.max(s.abs())
        });
        assert!(peak < loudest, "{peak} in {log}");
        pos += n as u64;
        done += n;
    }
}

#[test]
fn effects_survive_random_use() {
    for t in EFFECTS {
        for seed in 1..=rounds() {
            let (mut fx, _) = create_effect(t.type_id, &[]);
            // Eight bands at +24 dB on top of a loud input are loud, but not endless.
            play(t.type_id, seed, fx.as_mut(), t.params, false, 1e5);
        }
    }
}

#[test]
fn instruments_survive_random_use() {
    // Recordings as they come: ordinary, one frame long, empty.
    let sound = |frames: usize, channels: usize| {
        let wave = |i: usize| (i as f32 * 0.05).sin() * 0.5;
        Arc::new(AudioData {
            sample_rate: 44_100,
            channels: vec![(0..frames).map(wave).collect(); channels],
        })
    };
    let samples = [
        (36, sound(5_000, 2)),
        (37, sound(1, 1)),
        (38, sound(0, 1)),
        (60, sound(3_000, 1)),
    ];
    for t in INSTRUMENTS {
        for seed in 1..=rounds() {
            let samples = if seed % 2 == 0 { &samples[..] } else { &[] };
            let mut node = create_instrument(t.type_id, &[], samples);
            play(t.type_id, seed, node.as_mut(), t.params, true, 30.0);
        }
    }
}
