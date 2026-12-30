use super::*;
use musiton_core::scale::SCALES;
use proptest::prelude::*;

fn scale(root: u8, name: &str) -> Scale {
    let kind = SCALES.iter().copied().find(|k| k.name == name).unwrap();
    Scale { root, kind }
}

const FOUR_FOUR: TimeSig = TimeSig { num: 4, den: 4 };
const BAR: i64 = PPQ * 4;

fn cx(chords: &[ChordMark], bars: i64) -> Context<'_> {
    Context {
        scale: scale(0, "Major"),
        chords,
        clip_start: 0,
        bar_origin: 0,
        range: (0, BAR * bars),
        sig: FOUR_FOUR,
    }
}

fn params(generator: Generator, seed: u64) -> GenParams {
    GenParams {
        generator,
        seed,
        step: PPQ / 4,
        follow_chords: true,
    }
}

fn all_generators() -> Vec<Generator> {
    (0..Generator::NAMES.len())
        .map(|i| Generator::by_index(i).unwrap())
        .collect()
}

fn mark(bar: i64, root: u8, shape: &str) -> ChordMark {
    ChordMark {
        tick: Tick(bar * BAR),
        root,
        shape: shape.into(),
        bass: None,
    }
}

#[test]
fn euclid_spreads_hits_evenly() {
    let s = |v: Vec<bool>| {
        v.iter()
            .map(|h| if *h { 'x' } else { '.' })
            .collect::<String>()
    };
    assert_eq!(s(euclid(3, 8, 0)), "x..x..x.");
    assert_eq!(s(euclid(3, 8, 1)), ".x..x..x");
    assert_eq!(s(euclid(4, 16, 0)), "x...x...x...x...");
    assert_eq!(s(euclid(0, 4, 0)), "....");
    assert_eq!(s(euclid(9, 4, 0)), "xxxx");
    let five = euclid(5, 8, 0);
    assert_eq!(five.iter().filter(|h| **h).count(), 5);
    let hits: Vec<usize> = (0..8).filter(|&k| five[k]).collect();
    let gaps: Vec<usize> = hits.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().max().unwrap() - gaps.iter().min().unwrap() <= 1);
}

#[test]
fn euclid_default_is_a_four_on_the_floor_beat() {
    let notes = generate(
        &params(Generator::Euclid(EuclidParams::default()), 0),
        &cx(&[], 1),
    );
    let kicks: Vec<i64> = notes
        .iter()
        .filter(|n| n.pitch == 36)
        .map(|n| n.start.0)
        .collect();
    assert_eq!(kicks, vec![0, PPQ, 2 * PPQ, 3 * PPQ]);
    let snares: Vec<i64> = notes
        .iter()
        .filter(|n| n.pitch == 38)
        .map(|n| n.start.0)
        .collect();
    assert_eq!(snares, vec![PPQ, 3 * PPQ], "backbeat");
}

#[test]
fn the_same_seed_gives_the_same_notes() {
    let chords = [mark(0, 9, "m"), mark(1, 5, "")];
    for g in all_generators() {
        let a = generate(&params(g.clone(), 7), &cx(&chords, 4));
        let b = generate(&params(g.clone(), 7), &cx(&chords, 4));
        assert_eq!(a, b, "{}", g.name());
        assert!(!a.is_empty(), "{} made no notes", g.name());
    }
    let rhythm = Generator::Rhythm(RhythmParams {
        variation: 0.8,
        ..RhythmParams::default()
    });
    let seeds: Vec<_> = (0..4)
        .map(|s| generate(&params(rhythm.clone(), s), &cx(&[], 4)))
        .collect();
    assert!(
        seeds.windows(2).any(|w| w[0] != w[1]),
        "seeds change the rhythm"
    );
    let melody = Generator::Seed(SeedParams::default());
    assert_ne!(
        generate(&params(melody.clone(), 1), &cx(&[], 4)),
        generate(&params(melody, 2), &cx(&[], 4))
    );
}

#[test]
fn rhythm_density_runs_from_nothing_to_every_step() {
    let at = |density| {
        let g = Generator::Rhythm(RhythmParams {
            density,
            variation: 0.0,
            ..RhythmParams::default()
        });
        generate(&params(g, 3), &cx(&[], 1)).len()
    };
    assert_eq!(at(0.0), 0);
    assert_eq!(at(1.0), 16);
    assert!(at(0.3) < at(0.6));
    // Without variation the strongest positions come first.
    let g = Generator::Rhythm(RhythmParams {
        density: 0.3,
        variation: 0.0,
        ..RhythmParams::default()
    });
    let starts: Vec<i64> = generate(&params(g, 0), &cx(&[], 1))
        .iter()
        .map(|n| n.start.0)
        .collect();
    assert_eq!(starts, vec![0, PPQ, 2 * PPQ, 3 * PPQ]);
}

#[test]
fn melodies_stay_in_the_scale_and_range_and_hit_chord_tones_on_beats() {
    let chords = [
        mark(0, 9, "m"),
        mark(1, 5, ""),
        mark(2, 0, ""),
        mark(3, 7, ""),
    ];
    for seed in 0..20 {
        let g = Generator::Seed(SeedParams {
            low: 55,
            high: 72,
            ..SeedParams::default()
        });
        let c = cx(&chords, 4);
        for n in generate(&params(g, seed), &c) {
            assert!(
                c.scale.contains(n.pitch),
                "seed {seed}: {} not in C major",
                n.pitch
            );
            assert!((55..=72).contains(&n.pitch));
            if n.start.0 % PPQ == 0 {
                let classes = chord_at(&chords, Tick(n.start.0)).unwrap().pitch_classes();
                assert!(classes.contains(&(n.pitch % 12)), "seed {seed}: {n:?}");
            }
        }
    }
}

#[test]
fn a_motif_repeats_its_rhythm() {
    let g = Generator::Seed(SeedParams {
        motif_bars: 1,
        density: 1.0,
        ..SeedParams::default()
    });
    let notes = generate(&params(g, 5), &cx(&[], 2));
    let bar = |b: i64| -> Vec<i64> {
        notes
            .iter()
            .filter(|n| n.start.0 / BAR == b)
            .map(|n| n.start.0 % BAR)
            .collect()
    };
    assert_eq!(bar(0), bar(1));
}

#[test]
fn stacks_play_the_progression_and_the_chord_lane() {
    let g = Generator::Stacks(StacksParams::default());
    let notes = generate(&params(g.clone(), 0), &cx(&[], 4));
    let roots: Vec<u8> = (0..4)
        .map(|b| {
            let chord: Vec<u8> = notes
                .iter()
                .filter(|n| n.start.0 == b * BAR)
                .map(|n| n.pitch % 12)
                .collect();
            assert_eq!(chord.len(), 3, "bar {b}");
            ChordMark::detect(Tick(0), &chord).unwrap().root
        })
        .collect();
    assert_eq!(roots, vec![0, 7, 9, 5], "C G Am F");

    let chords = [mark(0, 2, "m7"), mark(2, 7, "7")];
    let notes = generate(&params(g, 0), &cx(&chords, 4));
    for n in &notes {
        let classes = chord_at(&chords, Tick(n.start.0)).unwrap().pitch_classes();
        assert!(classes.contains(&(n.pitch % 12)), "{n:?}");
    }
    assert_eq!(notes.iter().filter(|n| n.start.0 == 0).count(), 3);
    assert_eq!(notes.iter().filter(|n| n.start.0 == 2 * BAR).count(), 3);
}

#[test]
fn voice_leading_keeps_chords_close() {
    let total = |voice_leading| {
        let g = Generator::Stacks(StacksParams {
            voice_leading,
            ..StacksParams::default()
        });
        let notes = generate(&params(g, 0), &cx(&[], 4));
        let chords: Vec<Vec<u8>> = (0..4)
            .map(|b| {
                notes
                    .iter()
                    .filter(|n| n.start.0 == b * BAR)
                    .map(|n| n.pitch)
                    .collect()
            })
            .collect();
        chords
            .windows(2)
            .map(|w| movement(&w[0], &w[1]))
            .sum::<u32>()
    };
    assert!(total(true) <= total(false));
    // Three changes, each moving the voices only a few semitones in all.
    assert!(total(true) <= 3 * 8, "{}", total(true));
}

#[test]
fn shapes_follow_their_contour() {
    let pitches = |contour| {
        let g = Generator::Shape(ShapeParams {
            contour,
            tie_repeats: false,
            jitter: 0.0,
            ..ShapeParams::default()
        });
        let notes = generate(&params(g, 0), &cx(&[], 2));
        assert!(notes.iter().all(|n| scale(0, "Major").contains(n.pitch)));
        notes.iter().map(|n| n.pitch).collect::<Vec<u8>>()
    };
    let rise = pitches(Contour::Rise);
    assert!(rise.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(rise[0], 60);
    assert!(*rise.last().unwrap() >= 69 && rise.iter().all(|p| *p <= 74));
    let fall = pitches(Contour::Fall);
    assert!(fall.windows(2).all(|w| w[0] >= w[1]));
    // Ties merge repeated keys into longer notes.
    let tied = generate(
        &params(Generator::Shape(ShapeParams::default()), 0),
        &cx(&[], 2),
    );
    assert!(tied.len() < pitches(Contour::Arch).len());
    assert!(
        tied.iter().all(|n| n.start.0 % PPQ + n.length.0 <= PPQ),
        "a tie never crosses a beat"
    );
}

#[test]
fn melody_notes_never_overlap_on_the_same_key() {
    for seed in 0..100 {
        let notes = generate(
            &params(Generator::Seed(SeedParams::default()), seed),
            &cx(&[], 8),
        );
        for (i, a) in notes.iter().enumerate() {
            for b in notes.iter().skip(i + 1).filter(|b| b.pitch == a.pitch) {
                assert!(
                    a.start.0 + a.length.0 <= b.start.0,
                    "seed {seed}: {a:?} {b:?}"
                );
            }
        }
    }
}

#[test]
fn bars_count_from_the_bar_line_not_from_the_song_start() {
    // 4/4 bar, then 3/4: the clip starts on the first 3/4 bar line (tick 3840).
    let c = Context {
        sig: TimeSig { num: 3, den: 4 },
        clip_start: BAR,
        bar_origin: BAR,
        ..cx(&[], 2)
    };
    let notes = generate(&params(Generator::Euclid(EuclidParams::default()), 0), &c);
    assert!(notes.iter().any(|n| n.pitch == 36 && n.start.0 == 0));
    // A range starting mid-bar keeps the pattern on the bar grid.
    let mid = Context {
        range: (PPQ, 2 * BAR),
        ..cx(&[], 2)
    };
    let kicks: Vec<i64> = generate(&params(Generator::Euclid(EuclidParams::default()), 0), &mid)
        .iter()
        .filter(|n| n.pitch == 36)
        .map(|n| n.start.0)
        .collect();
    assert!(kicks.iter().all(|t| t % PPQ == 0) && kicks.first() == Some(&PPQ));
}

#[test]
fn the_open_hat_cuts_the_closed_hat() {
    let mut e = EuclidParams::default();
    e.voices[3].on = true;
    let notes = generate(&params(Generator::Euclid(e), 0), &cx(&[], 1));
    for open in notes.iter().filter(|n| n.pitch == 46) {
        assert!(!notes.iter().any(|n| n.pitch == 42 && n.start == open.start));
    }
    assert_eq!(notes.iter().filter(|n| n.pitch == 46).count(), 4);
}

#[test]
fn lane_chords_keep_their_third_and_seventh() {
    let classes = |root, shape: &str| mark(0, root, shape).pitch_classes();
    assert_eq!(chord_tones(&classes(0, "maj9"), 3), vec![0, 4, 11]);
    assert_eq!(chord_tones(&classes(0, "add9"), 3), vec![0, 4, 7]);
    assert_eq!(chord_tones(&classes(0, "m9"), 3), vec![0, 3, 10]);
    assert_eq!(chord_tones(&classes(2, "m7"), 4), vec![2, 5, 9, 0]);
    assert_eq!(chord_tones(&classes(7, "sus4"), 3), vec![7, 0, 2]);
}

#[test]
fn progressions_avoid_diminished_chords_and_lead_home_in_minor() {
    let a_minor = scale(9, "Minor");
    // ii-V-I in A minor: B dim becomes G (VII), E minor before A minor becomes E major.
    assert_eq!(degree_chord(a_minor, 1, 4, 3), vec![7, 11, 2]);
    assert_eq!(degree_chord(a_minor, 4, 0, 3), vec![4, 8, 11]);
    assert_eq!(
        degree_chord(a_minor, 4, 5, 3),
        vec![4, 7, 11],
        "only before i"
    );
    // Harmonic minor: ii and vii are both diminished, so ii becomes V.
    assert_eq!(
        degree_chord(scale(0, "Harmonic minor"), 1, 4, 3),
        vec![7, 11, 2]
    );
    // Pentatonic scales take the chords of their parent scale.
    let pent = scale(0, "Major pentatonic");
    assert_eq!(degree_chord(pent, 4, 5, 3), vec![7, 11, 2]);
    // No rubbing 9th a semitone above the root (E minor 9 in C major takes the 11th).
    assert_eq!(
        degree_chord(scale(0, "Major"), 2, 0, 5),
        vec![4, 7, 11, 2, 9]
    );
}

#[test]
fn merging_replaces_or_adds() {
    let n = |pitch, start| Note {
        pitch,
        velocity: 100,
        start: Tick(start),
        length: Tick(100),
        channel: 0,
        lyric: Default::default(),
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    };
    let old = [n(60, 0), n(62, 500), n(64, 1000)];
    let new = [n(60, 0), n(70, 600)];
    let replaced = merge_into(&old, &new, Mode::Replace, (400, 900));
    assert_eq!(replaced, vec![n(60, 0), n(60, 0), n(70, 600), n(64, 1000)]);
    let added = merge_into(&old, &new, Mode::Add, (0, 2000));
    assert_eq!(added, vec![n(60, 0), n(62, 500), n(70, 600), n(64, 1000)]);
}

#[test]
fn an_empty_or_tiny_range_gives_nothing() {
    for g in all_generators() {
        let mut c = cx(&[], 1);
        c.range = (100, 105);
        assert!(generate(&params(g, 0), &c).is_empty());
    }
}

proptest! {
    #[test]
    fn notes_always_stay_inside_the_range(
        gen in 0usize..5,
        seed in any::<u64>(),
        from in 0i64..4000,
        len in 0i64..20000,
        step in 1i64..4000,
        clip_start in 0i64..10000,
        root in 0u8..12,
        num in 1u8..8,
    ) {
        let chords = [mark(0, 9, "m"), mark(2, 5, "maj7")];
        let c = Context {
            scale: scale(root, "Minor"),
            chords: &chords,
            clip_start,
            bar_origin: clip_start - clip_start % 3840,
            range: (from, from + len),
            sig: TimeSig { num, den: 4 },
        };
        let p = GenParams { generator: Generator::by_index(gen).unwrap(), seed, step, follow_chords: true };
        let notes = generate(&p, &c);
        prop_assert!(notes.len() <= MAX_NOTES);
        for n in notes {
            prop_assert!(n.start.0 >= from && n.start.0 + n.length.0 <= from + len, "{n:?}");
            prop_assert!(n.length.0 >= MIN_NOTE);
            prop_assert!(n.pitch <= 127 && (1..=127).contains(&n.velocity));
        }
    }
}

#[test]
fn melodies_start_on_the_bar_grid() {
    let c = Context {
        clip_start: 1234,
        bar_origin: 0,
        ..cx(&[], 4)
    };
    for seed in 0..10 {
        let notes = generate(&params(Generator::Seed(SeedParams::default()), seed), &c);
        assert!(!notes.is_empty());
        assert!(
            notes.iter().all(|n| (1234 + n.start.0) % (PPQ / 2) == 0),
            "seed {seed}"
        );
    }
}

#[test]
fn stacks_fill_the_bars_before_the_first_lane_chord_from_the_progression() {
    let g = Generator::Stacks(StacksParams::default());
    let chords = [mark(2, 2, "m")];
    let notes = generate(&params(g, 0), &cx(&chords, 4));
    let root_at = |b: i64| {
        let chord: Vec<u8> = notes
            .iter()
            .filter(|n| n.start.0 == b * BAR)
            .map(|n| n.pitch % 12)
            .collect();
        assert_eq!(chord.len(), 3, "bar {b}");
        ChordMark::detect(Tick(0), &chord).unwrap().root
    };
    // Bars 1–2 from I-V-vi-IV (C, G), bars 3–4 the lane's D minor.
    assert_eq!(root_at(0), 0);
    assert_eq!(root_at(1), 7);
    assert_eq!(root_at(2), 2);
    assert!(notes.iter().filter(|n| n.start.0 >= 2 * BAR).all(|n| {
        let pc = n.pitch % 12;
        [2, 5, 9].contains(&pc)
    }));
}

#[test]
fn stacks_keep_every_chord_at_either_end_of_the_keyboard() {
    for center in [0u8, 5, 120, 127] {
        let g = Generator::Stacks(StacksParams {
            center,
            ..StacksParams::default()
        });
        let c = Context {
            scale: scale(7, "Major"),
            ..cx(&[], 4)
        };
        let notes = generate(&params(g, 0), &c);
        assert_eq!(notes.len(), 12, "center {center}");
        assert!(notes.iter().all(|n| n.pitch <= 127));
    }
}
