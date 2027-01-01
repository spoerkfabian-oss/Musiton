//! Every built-in effect has a live picture that stays inside its frame at any knob
//! setting (the pictures find the effects' parameters by name).

use musiton_core::params::ParamInfo;
use musiton_ui::device_picture::{pictures, Look, Picture};

/// Effects that draw a view of their own instead.
const OWN_VIEW: [&str; 3] = ["eq", "analyzer", "timeshaper"];

#[test]
fn every_effect_draws_inside_its_picture() {
    type Pick = fn(&ParamInfo) -> f32;
    let picks: [Pick; 3] = [|p| p.min, |p| p.max, |p| p.default];
    for t in musiton_devices::EFFECTS {
        for (pick, beat) in picks.iter().flat_map(|p| [(p, None), (p, Some(7.9))]) {
            let look = Look {
                type_id: t.type_id,
                params: t.params,
                value: pick,
                bpm: 128.0,
                time: beat.map(|b| b * 60.0 / 128.0),
                beat,
                bar: 4.0,
                key: None,
            };
            let pics = pictures(&look);
            assert_eq!(
                pics.is_empty(),
                OWN_VIEW.contains(&t.type_id),
                "{}",
                t.type_id
            );
            for pic in pics {
                for p in pic.lines.iter().flat_map(|l| &l.points).chain(&pic.dot) {
                    assert!(
                        (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]),
                        "{} {}: {p:?}",
                        t.type_id,
                        pic.title
                    );
                }
            }
        }
    }
}

#[test]
fn the_picture_of_the_loudness_effect_shows_what_it_does() {
    use musiton_core::{MeterSegment, TempoMap};
    use musiton_engine::node::{AudioIo, ProcessContext};
    const FRAMES: usize = 48_000;
    let info = musiton_devices::EFFECTS
        .iter()
        .find(|t| t.type_id == "loudness")
        .unwrap();
    let tempo = TempoMap::constant(120.0);
    for (character, amount) in [(0.0, 0.5), (1.0, 1.0), (2.0, 0.7), (3.0, 1.0)] {
        let value = |p: &ParamInfo| {
            if p.name == "Amount" {
                amount
            } else {
                character
            }
        };
        let picture = &pictures(&Look {
            type_id: info.type_id,
            params: info.params,
            value: &value,
            bpm: 120.0,
            time: None,
            beat: None,
            bar: 4.0,
            key: None,
        })[0];
        let curve = &picture.lines.last().unwrap().points;
        for level in [-55.0_f32, -40.0, -25.0, -10.0] {
            let gain = 10.0_f32.powf(level / 20.0);
            let sine = |i| gain * (i as f32 * 1_000.0 / 48_000.0 * std::f32::consts::TAU).sin();
            let input = vec![(0..FRAMES).map(sine).collect::<Vec<f32>>(); 2];
            let mut out = vec![vec![0.0; FRAMES]; 2];
            let values = [(0, amount), (1, character)];
            let mut fx = musiton_devices::create_effect("loudness", &values).0;
            fx.prepare(48_000.0, FRAMES);
            let ctx = ProcessContext {
                sample_rate: 48_000.0,
                frames: FRAMES,
                playing: true,
                sample_pos: 0,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            fx.process(&ctx, &mut AudioIo::new(&input, &mut out, FRAMES), &[]);
            let peak = out[0][FRAMES / 2..]
                .iter()
                .fold(0.0_f32, |m, x| m.max(x.abs()));
            let heard = 20.0 * peak.log10();
            let at = ((level + 60.0) / 60.0 * (curve.len() - 1) as f32).round() as usize;
            let drawn = curve[at][1] * 60.0 - 60.0;
            assert!(
                (heard - drawn).abs() < 1.5,
                "character {character} at {level} dB: drawn {drawn}, heard {heard}"
            );
        }
    }
}

/// How far the lines of two sets of pictures are apart.
fn difference(a: &[Picture], b: &[Picture]) -> f32 {
    let lines = |p: &[Picture]| -> Vec<Vec<[f32; 2]>> {
        let all = p.iter().flat_map(|p| &p.lines);
        all.map(|l| l.points.clone()).collect()
    };
    let (a, b) = (lines(a), lines(b));
    let same_shape = a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| x.len() == y.len());
    if !same_shape {
        return 1.0;
    }
    let points = a.iter().flatten().zip(b.iter().flatten());
    points
        .map(|(p, q)| (p[0] - q[0]).abs().max((p[1] - q[1]).abs()))
        .fold(0.0, f32::max)
}

#[test]
fn every_knob_changes_the_picture() {
    use musiton_core::params::ParamKind;
    // What these do cannot be seen in a picture of the sound: who the effect listens to,
    // and when something happens.
    const NOT_DRAWN: [&str; 4] = ["Sidechain", "Noise plays", "Chance", "Seed"];
    for t in musiton_devices::EFFECTS {
        if OWN_VIEW.contains(&t.type_id) {
            continue;
        }
        for p in t.params.iter().filter(|p| !NOT_DRAWN.contains(&p.name)) {
            let values: Vec<f32> = match p.kind {
                ParamKind::Toggle => vec![0.0, 1.0],
                ParamKind::Choice(o) => (0..o.len()).map(|i| i as f32).collect(),
                _ => [0.2, 0.5, 0.8].map(|x| p.from_normalized(x)).to_vec(),
            };
            // Some knobs need others (the time only counts without tempo sync), so the
            // others stand in several places.
            let moved = [None, Some(0.3_f32), Some(0.45), Some(0.7)]
                .iter()
                .map(|others| {
                    let draw = |v: f32| {
                        let value = |x: &ParamInfo| match others {
                            _ if x.id == p.id => v,
                            Some(at) => match x.kind {
                                ParamKind::Toggle => at.round(),
                                ParamKind::Choice(o) => (at * (o.len() - 1) as f32).round(),
                                _ => x.from_normalized(*at),
                            },
                            None => x.default,
                        };
                        pictures(&Look {
                            type_id: t.type_id,
                            params: t.params,
                            value: &value,
                            bpm: 120.0,
                            time: None,
                            beat: None,
                            bar: 4.0,
                            key: None,
                        })
                    };
                    let first = draw(values[0]);
                    let others = values[1..].iter().map(|v| difference(&first, &draw(*v)));
                    others.fold(0.0, f32::max)
                });
            let moved = moved.fold(0.0, f32::max);
            assert!(moved > 0.01, "{}: {} ({moved})", t.type_id, p.name);
        }
    }
}
