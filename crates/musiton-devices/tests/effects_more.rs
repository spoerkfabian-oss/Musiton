//! Behaviour and golden renders of the phase 18 effects (chorus, flanger, phaser, auto
//! filter, gate, transient shaper).

mod common;

use common::*;
use musiton_core::ids::ParamId;
use musiton_devices::create_effect;
use musiton_devices::effects::{autofilter, beatrepeat, gate, phaser, timeshaper, transient};
use musiton_engine::node::AudioNode;

fn render(type_id: &str, params: &[(u64, f32)], input: &[Vec<f32>; 2]) -> [Vec<f32>; 2] {
    let mut fx = create_effect(type_id, params).0;
    run(fx.as_mut(), input, 256, &[], &mut |_, _| {})
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

#[test]
fn golden_renders() {
    let input = test_signal();
    for name in [
        "chorus",
        "flanger",
        "phaser",
        "autofilter",
        "gate",
        "transient",
        "ducker",
        "tremolo",
        "bitcrusher",
        "multiband",
        "loudness",
        "vintage",
        "convolution",
        "multidrive",
    ] {
        let out = render(name, &[], &input);
        assert!(out.iter().flatten().all(|s| s.is_finite()), "{name}");
        assert_golden(name, &out);
    }
}

/// The default beat repeat waits for beat 4; this one repeats inside the test signal.
#[test]
fn golden_beat_repeat() {
    let p = [
        (beatrepeat::id::EVERY, 0.0),
        (beatrepeat::id::LENGTH, 0.0),
        (beatrepeat::id::GRID, 3.0),
    ];
    let out = render("beatrepeat", &p, &test_signal());
    assert!(out.iter().flatten().all(|s| s.is_finite()));
    assert_golden("beatrepeat", &out);
}

/// Repeats, a stop and a gap in the half second of the test signal.
#[test]
fn golden_time_shaper() {
    let p = [
        (timeshaper::id::STEP, 0.0),
        (timeshaper::id::STEPS, 8.0),
        (timeshaper::id::ACTION + 1, 4.0),
        (timeshaper::id::ACTION + 2, 4.0),
        (timeshaper::id::ACTION + 4, 5.0),
        (timeshaper::id::ACTION + 5, 5.0),
        (timeshaper::id::ACTION + 6, 7.0),
        (timeshaper::id::LEVEL + 7, 0.0),
    ];
    let out = render("timeshaper", &p, &test_signal());
    assert!(out.iter().flatten().all(|s| s.is_finite()));
    assert_golden("timeshaper", &out);
}

/// The time shaper with one action on some of its sixteenths (6 000 samples each).
fn shaped(action: f32, steps: std::ops::Range<u64>, input: &[Vec<f32>; 2]) -> Vec<f32> {
    let p: Vec<_> = steps
        .map(|k| (timeshaper::id::ACTION + k, action))
        .collect();
    let [left, _] = render("timeshaper", &p, input);
    left
}

#[test]
fn the_time_shaper_repeats_reverses_and_slows_down() {
    // Every sample is another value, slow enough for exact interpolation.
    let ramp: Vec<f32> = (0..30_000).map(|i| i as f32 / 30_000.0).collect();
    let input = [ramp.clone(), ramp];
    let near = |x: f32, sample: f32| (x * 30_000.0 - sample).abs() < 0.1;
    assert_eq!(
        shaped(0.0, 0..16, &input),
        input[0],
        "\"Play\" is untouched"
    );
    // Steps 2 to 4 repeat the first of them, exactly on the grid.
    let x = shaped(2.0, 1..4, &input);
    assert!(near(x[7_000], 7_000.0) && near(x[12_000], 6_000.0) && near(x[19_000], 7_000.0));
    assert!(near(x[24_000], 24_000.0));
    let x = shaped(7.0, 2..4, &input);
    assert!(near(x[13_000], 11_000.0) && near(x[20_000], 4_000.0));
    let x = shaped(8.0, 2..4, &input);
    assert!(near(x[20_000], 16_000.0));
    // A stop over 12 000 samples is 6 000 behind at its end (just before the fade).
    let x = shaped(5.0, 2..4, &input);
    let t = 23_800.0 - 12_000.0;
    assert!(near(x[23_800], 23_800.0 - t * t / 24_000.0));
    let x = shaped(6.0, 2..4, &input);
    assert!(near(x[18_000], 15_000.0));
}

#[test]
fn the_time_shaper_does_not_click_and_ignores_the_block_size() {
    let input = sine(110.0, 0.5, 96_000);
    for (name, values) in timeshaper::PRESETS {
        let render = |block| {
            let mut fx = create_effect("timeshaper", values).0;
            run(fx.as_mut(), &input, block, &[], &mut |_, _| {})
        };
        let a = render(256);
        assert_eq!(a, render(61), "{name}");
        // The sine itself moves by 0.007, twice as fast by 0.015.
        assert!(max_step(&a[0]) < 0.04, "{name}: {}", max_step(&a[0]));
    }
    // Painting while it plays.
    let mut fx = create_effect("timeshaper", &[]).0;
    let out = run(fx.as_mut(), &input, 256, &[], &mut |k, fx| {
        if k % 7 == 0 {
            let id = timeshaper::id::ACTION + (k as u64 / 3) % 16;
            fx.set_param(ParamId(id), ((k / 7) % 10) as f32);
        }
    });
    assert!(max_step(&out[0]) < 0.04, "{}", max_step(&out[0]));
}

#[test]
fn modulation_effects_keep_the_level_and_widen_the_sound() {
    let input = sine(220.0, 0.4, 48_000);
    for name in ["chorus", "flanger", "phaser"] {
        let out = render(name, &[], &input);
        let ratio = rms(&out[0][4_800..]) / rms(&input[0][4_800..]);
        assert!((0.4..1.6).contains(&ratio), "{name}: level ratio {ratio}");
        let side: Vec<f32> = out[0].iter().zip(&out[1]).map(|(l, r)| l - r).collect();
        assert!(rms(&side[4_800..]) > 0.001, "{name}: no stereo movement");
    }
    // Mix 0 leaves the phaser transparent.
    let dry = render("phaser", &[(phaser::id::MIX, 0.0)], &input);
    let err = dry[0]
        .iter()
        .zip(&input[0])
        .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(err < 1e-4, "{err}");
}

#[test]
fn auto_filter_with_a_low_cutoff_removes_highs() {
    let input = test_signal();
    let out = render(
        "autofilter",
        &[
            (autofilter::id::CUTOFF, 200.0),
            (autofilter::id::LFO_AMOUNT, 0.0),
            (autofilter::id::RESONANCE, 0.0),
        ],
        &input,
    );
    // The 3 kHz part of the test signal is mostly gone, the 100 Hz part stays.
    let hp = |x: &[f32]| -> Vec<f32> { x.windows(2).map(|w| w[1] - w[0]).collect() };
    assert!(rms(&hp(&out[0][..12_000])) < 0.2 * rms(&hp(&input[0][..12_000])));
    assert!(rms(&out[0][..12_000]) > 0.5 * rms(&input[0][..12_000]) * 0.6);
}

#[test]
fn gate_closes_on_the_quiet_tail_and_passes_loud_parts() {
    let input = test_signal();
    let out = render(
        "gate",
        &[(gate::id::THRESHOLD, -20.0), (gate::id::RELEASE, 0.02)],
        &input,
    );
    // Loud start passes, the quiet tail (−26 dB) is gated away.
    assert!(rms(&out[0][..2_400]) > 0.9 * rms(&input[0][..2_400]));
    assert!(rms(&out[0][21_000..24_000]) < 0.01 * rms(&input[0][21_000..24_000]));
}

#[test]
fn transient_shaper_attack_boosts_hits() {
    let input = test_signal();
    let plain = render("transient", &[], &input);
    let punchy = render("transient", &[(transient::id::ATTACK, 1.0)], &input);
    let soft = render("transient", &[(transient::id::ATTACK, -1.0)], &input);
    let start = |x: &[Vec<f32>; 2]| rms(&x[0][..480]);
    assert!(start(&punchy) > 1.3 * start(&plain));
    assert!(start(&soft) < 0.8 * start(&plain));
    // Later, steady parts stay about the same.
    let steady = |x: &[Vec<f32>; 2]| rms(&x[0][6_000..9_000]);
    assert!((steady(&punchy) / steady(&plain) - 1.0).abs() < 0.3);
}

#[test]
fn the_analyzer_passes_every_sample_through_untouched() {
    let input = test_signal();
    let mut slot = musiton_engine::nodes::FxSlot::new(create_effect("analyzer", &[]).0, false);
    assert_eq!(slot.latency(), 0);
    assert_eq!(run(&mut slot, &input, 61, &[], &mut |_, _| {}), input);
}

/// It sleeps only after its display has nothing but silence left.
#[test]
fn a_sleeping_analyzer_shows_silence() {
    let (fx, analyzer) = create_effect("analyzer", &[]);
    let analyzer = analyzer.expect("its own analyzer");
    let mut slot = musiton_engine::nodes::FxSlot::new(fx, false);
    let n = 3 * SR as usize;
    let mut x = vec![0.0; n];
    x[..4_800].fill(0.5);
    run(&mut slot, &[x.clone(), x], 256, &[], &mut |_, _| {});
    assert!(slot.is_asleep());
    let ([l, r], written) = analyzer.latest_stereo(usize::MAX);
    assert!(written < n, "it did sleep");
    assert!(l.iter().chain(&r).all(|x| *x == 0.0));
}
