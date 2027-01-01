//! Behaviour of the colour and dynamics effects: bit crusher, multiband dynamics, vintage
//! and loudness. (Golden renders: `effects_more.rs`; preset ranges, knobs, block
//! sizes and allocation: the tests that cover every effect.)

mod common;

use common::*;
use musiton_core::ids::ParamId;
use musiton_core::{MeterSegment, TempoMap};
use musiton_devices::create_effect;
use musiton_devices::effects::{bitcrusher, convolution, loudness, multiband, multidrive, vintage};
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};
use musiton_engine::nodes::FxSlot;

fn render(type_id: &str, params: &[(u64, f32)], input: &[Vec<f32>; 2]) -> [Vec<f32>; 2] {
    render_blocks(type_id, params, input, 256)
}

fn render_blocks(
    type_id: &str,
    params: &[(u64, f32)],
    input: &[Vec<f32>; 2],
    block: usize,
) -> [Vec<f32>; 2] {
    let mut fx = create_effect(type_id, params).0;
    run(fx.as_mut(), input, block, &[], &mut |_, _| {})
}

/// Largest difference between two signals.
fn worst(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0, |m, (x, y)| m.max((x - y).abs()))
}

/// Half a second of sound, two seconds of silence, sound again (long enough for `FxSlot`
/// to put the effect to sleep in between).
fn sound_silence_sound() -> [Vec<f32>; 2] {
    let hit = sine(330.0, 0.4, 12_000);
    hit.map(|h| {
        let mut x = h.clone();
        x.resize(12_000 + 96_000, 0.0);
        x.extend(h);
        x
    })
}

/// The effect in a track's slot sounds the same at 256 and 61 samples per block, also
/// when it falls asleep in a pause and wakes up again. Returns the render.
fn waking_ignores_the_block_size(type_id: &str, params: &[(u64, f32)]) -> [Vec<f32>; 2] {
    let input = sound_silence_sound();
    let [a, b] = [256, 61].map(|block| {
        let mut slot = FxSlot::new(create_effect(type_id, params).0, false);
        run(&mut slot, &input, block, &[], &mut |_, _| {})
    });
    for ch in 0..2 {
        let diff = worst(&a[ch], &b[ch]);
        assert!(diff <= 1e-6, "{type_id}: 256 and 61 differ by {diff}");
    }
    a
}

#[test]
fn a_bit_crusher_at_16_bits_and_full_rate_changes_nothing_audible() {
    let input = test_signal();
    let p = [
        (bitcrusher::id::BITS, 16.0),
        (bitcrusher::id::RATE, 48_000.0),
    ];
    let out = render("bitcrusher", &p, &input);
    for ch in 0..2 {
        assert!(worst(&out[ch], &input[ch]) < 1.0 / 32_768.0);
    }
}

#[test]
fn a_bit_crusher_makes_the_right_number_of_steps_and_holds() {
    let input = sine(220.0, 1.0, 48_000);
    // 3 bits: 4 steps up, 4 steps down and silence.
    let p = [
        (bitcrusher::id::BITS, 3.0),
        (bitcrusher::id::RATE, 48_000.0),
    ];
    let out = render("bitcrusher", &p, &input);
    let mut levels: Vec<i32> = out[0]
        .iter()
        .map(|v| (v * 1_000.0).round() as i32)
        .collect();
    levels.sort_unstable();
    levels.dedup();
    assert_eq!(levels, [-1000, -750, -500, -250, 0, 250, 500, 750, 1000]);
    // 6 kHz at 48 kHz: every eighth sample, held (from the first sound on, sample 1).
    let p = [
        (bitcrusher::id::BITS, 16.0),
        (bitcrusher::id::RATE, 6_000.0),
    ];
    let out = render("bitcrusher", &p, &input);
    for (n, held) in out[0][1..].chunks(8).enumerate() {
        assert!(held.iter().all(|v| *v == held[0]), "hold {n}");
        assert!((held[0] - input[0][1 + n * 8]).abs() < 1.0 / 32_768.0);
    }
    // Silence stays exactly silent, even at one bit.
    let silent = [vec![0.0; 9_600], vec![0.0; 9_600]];
    let out = render("bitcrusher", &[(bitcrusher::id::BITS, 1.0)], &silent);
    assert!(out.iter().flatten().all(|v| *v == 0.0));
}

#[test]
fn a_bit_crusher_never_goes_above_full_scale() {
    // Also between whole bits, where full scale is not on a step.
    let input = sine(100.0, 1.0, 4_800);
    for bits in [1.0, 1.6, 2.35, 3.2, 8.0] {
        let p = [
            (bitcrusher::id::BITS, bits),
            (bitcrusher::id::RATE, 48_000.0),
        ];
        let [y, _] = render("bitcrusher", &p, &input);
        assert!(peak(&y) <= 1.0, "{bits} bits: {}", peak(&y));
    }
}

#[test]
fn a_bit_crusher_wakes_up_the_same_at_every_block_size() {
    let p = [
        (bitcrusher::id::JITTER, 1.0),
        (bitcrusher::id::RATE, 3_100.0),
    ];
    let out = waking_ignores_the_block_size("bitcrusher", &p);
    // The second hit starts afresh, exactly like the first one.
    assert_eq!(out[0][..12_000], out[0][108_000..]);
}

/// Level change (dB) of a sine of `hz` through the multiband effect, after it settled.
fn multiband_level(params: &[(u64, f32)], hz: f32, amp: f32) -> f32 {
    let input = sine(hz, amp, 48_000);
    let out = render("multiband", params, &input);
    20.0 * (rms(&out[0][24_000..]) / rms(&input[0][24_000..])).log10()
}

/// Every band neutral.
fn flat() -> Vec<(u64, f32)> {
    (0..3).map(|b| (multiband::id::ratio(b), 1.0)).collect()
}

#[test]
fn multiband_bands_add_up_flat() {
    use multiband::id::*;
    for (low, high) in [
        (120.0, 2_500.0),
        (40.0, 1_000.0),
        (800.0, 1_000.0),
        (300.0, 12_000.0),
    ] {
        let mut p = flat();
        p.extend([(LOW_SPLIT, low), (HIGH_SPLIT, high)]);
        for k in 0..20 {
            // 25 Hz … 18 kHz.
            let hz = 25.0 * 1.414_f32.powi(k);
            let db = multiband_level(&p, hz, 0.5);
            assert!(db.abs() < 0.05, "splits {low} / {high}: {db} dB at {hz} Hz");
        }
    }
}

#[test]
fn a_loud_band_leaves_the_others_alone() {
    use multiband::id::*;
    // Strong compression in the lows only.
    let mut p = flat();
    p.extend([(threshold(LOW), -40.0), (ratio(LOW), 10.0)]);
    let (bass, treble) = (sine(30.0, 0.5, 48_000), sine(6_000.0, 0.1, 48_000));
    let both = [0, 1].map(|ch| {
        let mix = bass[ch].iter().zip(&treble[ch]).map(|(a, b)| a + b);
        mix.collect::<Vec<f32>>()
    });
    let with_bass = render("multiband", &p, &both);
    let bass_alone = render("multiband", &p, &bass);
    let rest: Vec<f32> = with_bass[0]
        .iter()
        .zip(&bass_alone[0])
        .skip(24_000)
        .map(|(a, b)| a - b)
        .collect();
    let ratio = rms(&rest) / rms(&treble[0][24_000..]);
    assert!((ratio - 1.0).abs() < 0.01, "treble changed by {ratio}");
    // The bass is 34 dB over the threshold: about a tenth of that is left.
    let db = 20.0 * (rms(&bass_alone[0][24_000..]) / rms(&bass[0][24_000..])).log10();
    assert!((db + 30.0).abs() < 1.5, "{db}");
}

#[test]
fn the_lift_raises_quiet_sound_but_never_silence() {
    use multiband::id::*;
    let mut p = flat();
    p.extend([(lift_below(MID), -30.0), (lift_ratio(MID), 10.0)]);
    let db = |level: f32| 10.0_f32.powf(level / 20.0);
    // −40 dB is lifted by 9 dB, −59 dB by the limit of 24 dB, loud sound not at all.
    assert!((multiband_level(&p, 700.0, db(-40.0)) - 9.0).abs() < 0.5);
    let most = multiband_level(&p, 700.0, db(-59.0));
    assert!((23.0..=24.1).contains(&most), "{most}");
    assert!(multiband_level(&p, 700.0, db(-10.0)).abs() < 0.05);
    // Noise at −75 dB stays where it is, silence stays silent.
    assert!(multiband_level(&p, 700.0, db(-75.0)).abs() < 0.05);
    let silent = [vec![0.0; 24_000], vec![0.0; 24_000]];
    let out = render("multiband", &p, &silent);
    assert!(out.iter().flatten().all(|v| *v == 0.0));
    // A pause after a loud sound is not pumped up either.
    let out = waking_ignores_the_block_size("multiband", &p);
    assert!(peak(&out[0][13_000..108_000]) < 1e-3);
}

#[test]
fn the_multiband_sidechain_only_ducks_the_chosen_band() {
    use multiband::id::*;
    let mut p = flat();
    p.extend([
        (SIDECHAIN, 1.0),
        (threshold(LOW), -40.0),
        (ratio(LOW), 10.0),
    ]);
    let measure = |hz: f32, side: [Vec<f32>; 2]| {
        let input = sine(hz, 0.3, 48_000);
        let mut fx = create_effect("multiband", &p).0;
        let out = run_sidechained(fx.as_mut(), &input, &side);
        20.0 * (rms(&out[0][24_000..]) / rms(&input[0][24_000..])).log10()
    };
    let silence = || [vec![0.0; 48_000], vec![0.0; 48_000]];
    // A kick in the sidechain ducks the bass, not the treble …
    assert!(measure(30.0, sine(50.0, 0.8, 48_000)) < -25.0);
    assert!(measure(6_000.0, sine(50.0, 0.8, 48_000)).abs() < 0.05);
    // … a hi-hat or nothing in the sidechain ducks neither.
    assert!(measure(30.0, sine(8_000.0, 0.8, 48_000)).abs() < 0.1);
    assert!(measure(30.0, silence()).abs() < 0.05);
}

/// Renders a 4-input effect with `side` on its sidechain inputs.
fn run_sidechained(
    fx: &mut dyn AudioNode,
    input: &[Vec<f32>; 2],
    side: &[Vec<f32>; 2],
) -> [Vec<f32>; 2] {
    let mut both = Joined { fx, side, at: 0 };
    run(&mut both, input, 256, &[], &mut |_, _| {})
}

/// Feeds `side` to inputs 2 and 3 of `fx` (the shared `run` leaves them silent).
struct Joined<'a> {
    fx: &'a mut dyn AudioNode,
    side: &'a [Vec<f32>; 2],
    at: usize,
}

impl AudioNode for Joined<'_> {
    fn num_inputs(&self) -> usize {
        2
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, sample_rate: f32, max_block: usize) {
        self.fx.prepare(sample_rate, max_block);
    }
    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, events: &[Event]) {
        let n = io.frames();
        let mut ins = vec![io.input(0).to_vec(), io.input(1).to_vec()];
        ins.extend(self.side.iter().map(|s| s[self.at..self.at + n].to_vec()));
        self.at += n;
        let mut outs = vec![vec![0.0; n]; 2];
        self.fx
            .process(ctx, &mut AudioIo::new(&ins, &mut outs, n), events);
        for (to, from) in io.outputs().zip(&outs) {
            to.copy_from_slice(from);
        }
    }
    fn reset(&mut self) {}
}

/// Vintage without wobble, drive, cuts or noise.
fn still() -> Vec<(u64, f32)> {
    use vintage::id::*;
    vec![
        (DRIVE, 0.0),
        (WOW, 0.0),
        (FLUTTER, 0.0),
        (HIGH_CUT, 20_000.0),
    ]
}

#[test]
fn vintage_delays_wet_and_dry_by_the_reported_latency() {
    use vintage::id::*;
    let latency = {
        let mut fx = create_effect("vintage", &[]).0;
        fx.prepare(SR, 256);
        fx.latency() as usize
    };
    assert_eq!(latency, 240);
    let mut input = [vec![0.0; 4_800], vec![0.0; 4_800]];
    input[0][1_000] = 0.5;
    for mix in [0.0, 0.5, 1.0] {
        let mut p = still();
        p.push((MIX, mix));
        let out = render("vintage", &p, &input);
        assert!(peak(&out[0][..1_000 + latency]) < 1e-6);
        assert!((out[0][1_000 + latency] - 0.5).abs() < 0.01, "mix {mix}");
        assert!(peak(&out[1]) < 1e-6);
    }
    // With saturation it is still there: the shaper spreads it over two samples.
    let mut p = still();
    p.push((DRIVE, 6.0));
    let out = render("vintage", &p, &input);
    let at = |i: usize| out[0][1_000 + latency + i].abs();
    assert!(at(0) > 0.1 && at(1) > 0.1 && at(3) < 0.01);
}

/// Seconds from a zero crossing of a slow pilot tone to the same one in the output, at
/// every crossing: how far the delay swings.
fn pitch_cents(out: &[f32], hz: f32) -> Vec<f32> {
    let crossings: Vec<f32> = out
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, w)| i as f32 - w[0] / (w[1] - w[0]))
        .collect();
    // Over 20 cycles each, so the crossings' rounding does not matter.
    crossings
        .windows(21)
        .map(|w| 1_200.0 * (20.0 * SR / (w[20] - w[0]) / hz).log2())
        .collect()
}

#[test]
fn full_wow_bends_the_pitch_by_about_a_quarter_tone_at_most() {
    use vintage::id::*;
    let input = sine(1_000.0, 0.3, 4 * 48_000);
    for style in 0..3 {
        let mut p = still();
        p.extend([(STYLE, style as f32), (WOW, 1.0)]);
        let out = render("vintage", &p, &input);
        let cents = pitch_cents(&out[0][4_800..], 1_000.0);
        let (low, high) = cents
            .iter()
            .fold((0.0_f32, 0.0_f32), |(l, h), c| (l.min(*c), h.max(*c)));
        assert!((-27.0..-19.0).contains(&low), "style {style}: {low}");
        assert!((19.0..27.0).contains(&high), "style {style}: {high}");
        // Without wow and flutter the pitch stays.
        let out = render("vintage", &still(), &input);
        let steady = pitch_cents(&out[0][4_800..], 1_000.0);
        assert!(steady.iter().all(|c| c.abs() < 0.5));
    }
}

#[test]
fn vintage_noise_follows_the_sound_and_ends_in_exact_silence() {
    use vintage::id::*;
    let mut p = still();
    p.extend([(NOISE, 0.6), (CRACKLE, 1.0)]);
    let out = waking_ignores_the_block_size("vintage", &p);
    // Heard 0.2 s after the sound stopped, gone after another second.
    assert!(rms(&out[0][20_000..22_000]) > 1e-4);
    assert!(out
        .iter()
        .all(|c| c[70_000..108_000].iter().all(|v| *v == 0.0)));
    // Both channels hiss on their own.
    assert!(worst(&out[0][20_000..22_000], &out[1][20_000..22_000]) > 1e-4);
    // No input, no noise.
    let silent = || [vec![0.0; 48_000], vec![0.0; 48_000]];
    let out = render("vintage", &p, &silent());
    assert!(out.iter().flatten().all(|v| *v == 0.0));
    // "Always" plays without any.
    p.push((NOISE_PLAYS, 2.0));
    let out = render("vintage", &p, &silent());
    assert!(rms(&out[0][24_000..]) > 1e-4);
}

#[test]
fn vintage_noise_while_playing_stops_with_the_song() {
    use vintage::id::*;
    let mut p = still();
    p.extend([(NOISE, 0.6), (NOISE_PLAYS, 1.0)]);
    let mut fx = create_effect("vintage", &p).0;
    fx.prepare(SR, 480);
    let tempo = TempoMap::constant(120.0);
    let mut render = |playing: bool, blocks: usize| {
        let ins = vec![vec![0.0; 480]; 2];
        let mut out = Vec::new();
        for _ in 0..blocks {
            let mut outs = vec![vec![0.0; 480]; 2];
            let ctx = ProcessContext {
                sample_rate: SR,
                frames: 480,
                playing,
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
            fx.process(&ctx, &mut AudioIo::new(&ins, &mut outs, 480), &[]);
            out.extend_from_slice(&outs[0]);
        }
        out
    };
    assert!(render(false, 50).iter().all(|v| *v == 0.0));
    assert!(rms(&render(true, 50)[4_800..]) > 1e-4);
    // 50 ms fade, then silence.
    let stopped = render(false, 50);
    assert!(stopped[..480].iter().any(|v| *v != 0.0));
    assert!(stopped[4_800..].iter().all(|v| v.abs() < 1e-6));
    assert!(stopped.last() == Some(&0.0));
}

#[test]
fn changing_the_vintage_style_does_not_click() {
    use vintage::id::*;
    let input = sine(220.0, 0.4, 48_000);
    let mut fx = create_effect("vintage", &[(DRIVE, 12.0), (WOW, 1.0)]).0;
    let out = run(fx.as_mut(), &input, 256, &[], &mut |k, fx| {
        if k >= 20 && k % 8 == 0 {
            fx.set_param(ParamId(STYLE), (k / 8 % 3) as f32);
        }
    });
    let steady = render(
        "vintage",
        &[(DRIVE, 12.0), (WOW, 1.0), (STYLE, 2.0)],
        &input,
    );
    let (worst, still) = (max_step(&out[0][4_800..]), max_step(&steady[0][4_800..]));
    assert!(worst < 1.3 * still, "{worst} vs {still}");
}

/// A song rendered at 96 kHz hisses as loudly as at 48 kHz.
#[test]
fn vintage_hiss_is_as_loud_at_every_sample_rate() {
    let hiss = |rate: f32| {
        let p = [
            (vintage::id::NOISE, 1.0),
            (vintage::id::NOISE_PLAYS, 2.0),
            (vintage::id::STYLE, 1.0),
        ];
        let mut fx = create_effect("vintage", &p).0;
        fx.prepare(rate, 512);
        let tempo = TempoMap::constant(120.0);
        let ins = vec![vec![0.0; 512]; 2];
        let mut outs = vec![vec![0.0; 512]; 2];
        let mut all = Vec::new();
        for k in 0..(rate as u64 / 512) {
            let ctx = ProcessContext {
                sample_rate: rate,
                frames: 512,
                playing: true,
                sample_pos: k * 512,
                tempo: &tempo,
                meter: MeterSegment::default(),
                key: None,
                metronome: None,
                inputs: &[],
                recording: false,
                punch: None,
                live_midi: &[],
            };
            fx.process(&ctx, &mut AudioIo::new(&ins, &mut outs, 512), &[]);
            all.extend_from_slice(&outs[0]);
        }
        rms(&all[all.len() / 4..])
    };
    let base = hiss(48_000.0);
    assert!(base > 1e-3);
    for rate in [44_100.0, 96_000.0, 192_000.0] {
        let change = 20.0 * (hiss(rate) / base).log10();
        assert!(change.abs() < 1.0, "{rate} Hz: {change} dB");
    }
}

/// Two seconds like a small song: a kick on every half beat, a bass, a chord and hiss.
fn small_song() -> [Vec<f32>; 2] {
    let mut noise = 1_u32;
    let x: Vec<f32> = (0..96_000)
        .map(|i| {
            let t = i as f32 / SR;
            let tone = |hz: f32| (std::f32::consts::TAU * hz * t).sin();
            let beat = (t * 4.0).fract() / 4.0;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = noise as f32 / u32::MAX as f32 - 0.5;
            0.4 * (-beat * 20.0).exp() * (330.0 * beat).sin()
                + 0.1 * tone(55.0)
                + 0.03 * (tone(440.0) + tone(554.4) + tone(659.3))
                + 0.05 * (-beat * 40.0).exp() * hiss
        })
        .collect();
    [x.clone(), x]
}

fn lufs(x: &[Vec<f32>; 2]) -> f64 {
    let measured = musiton_dsp::loudness::measure(x, f64::from(SR));
    measured.integrated.expect("not silent")
}

#[test]
fn loudness_grows_with_the_knob_and_never_clips() {
    let input = small_song();
    let before = lufs(&input);
    for character in 0..4 {
        let mut last = before - 0.5;
        for amount in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let p = [
                (loudness::id::AMOUNT, amount),
                (loudness::id::CHARACTER, character as f32),
            ];
            let out = render("loudness", &p, &input);
            let now = lufs(&out);
            println!("{character} {amount}: {:.1} dB", now - before);
            assert!(now > last, "character {character} at {amount}");
            assert!(peak(&out[0]) <= 0.967, "ceiling of -0.3 dB");
            last = now;
        }
        assert!(
            (8.0..16.0).contains(&(last - before)),
            "{character}: {last}"
        );
    }
}

#[test]
fn loudness_at_zero_only_delays_by_the_reported_latency() {
    let mut fx = create_effect("loudness", &[(loudness::id::AMOUNT, 0.0)]).0;
    let out = run(
        fx.as_mut(),
        &sine(1_000.0, 0.3, 48_000),
        256,
        &[],
        &mut |_, _| {},
    );
    assert!((rms(&out[0][24_000..]) - 0.3 / 2.0_f32.sqrt()).abs() < 0.002);
    let mut impulse = [vec![0.0; 9_600], vec![0.0; 9_600]];
    impulse.iter_mut().for_each(|x| x[4_800] = 0.3);
    let out = render("loudness", &[(loudness::id::AMOUNT, 0.0)], &impulse);
    let top = out[0].iter().map(|x| x.abs()).enumerate();
    let at = top.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0;
    assert!(at.abs_diff(4_800 + fx.latency() as usize) <= 1, "{at}");
}

#[test]
fn loudness_wakes_up_the_same_at_every_block_size() {
    waking_ignores_the_block_size("loudness", &[(loudness::id::AMOUNT, 1.0)]);
}

#[test]
fn a_room_wakes_up_the_same_at_every_block_size() {
    for room in [0.0, 7.0, 9.0] {
        waking_ignores_the_block_size("convolution", &[(convolution::id::ROOM, room)]);
    }
}

#[test]
fn a_recording_replaces_the_room() {
    // A click and its echo after 0.1 s, half as loud.
    let mut room = vec![0.0; 9_600];
    room[0] = 0.8;
    room[4_800] = 0.4;
    let room = std::sync::Arc::new(musiton_core::audio::AudioData {
        sample_rate: SR as u32,
        channels: vec![room],
    });
    let values = [(convolution::id::MIX, 1.0), (convolution::id::ROOM, 5.0)];
    let mut fx = musiton_devices::create_effect_with("convolution", &values, Some(room)).0;
    let mut click = vec![0.0; 24_000];
    click[1_000] = 0.5;
    let out = run(
        fx.as_mut(),
        &[click.clone(), click],
        256,
        &[],
        &mut |_, _| {},
    );
    let top = |r: std::ops::Range<usize>| {
        let all = out[0][r.clone()].iter().map(|x| x.abs()).enumerate();
        let (i, x) = all.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        (r.start + i, x)
    };
    let (first, second) = (top(0..5_000), top(5_000..24_000));
    assert_eq!((first.0, second.0), (1_000, 5_800));
    assert!(
        (second.1 / first.1 - 0.5).abs() < 0.01,
        "{first:?} {second:?}"
    );
}

/// Clean in all three bands.
fn all_clean() -> Vec<(u64, f32)> {
    let clean = multidrive::kind::CLEAN;
    (0..3)
        .map(|b| (multidrive::id::character(b), clean))
        .collect()
}

#[test]
fn a_clean_multiband_distortion_adds_up_flat_at_every_mix() {
    use multidrive::id;
    for hz in [60.0, 150.0, 600.0, 2_500.0, 6_000.0] {
        for mix in [0.0, 0.5, 1.0] {
            let mut p = all_clean();
            p.extend([(id::MIX, mix), (id::TONE, 20_000.0)]);
            let input = sine(hz, 0.5, 48_000);
            let out = render("multidrive", &p, &input);
            let change = 20.0 * (rms(&out[0][24_000..]) / rms(&input[0][24_000..])).log10();
            // The tone knob at its end still takes a little off the top.
            let room = if hz > 5_000.0 { 0.5 } else { 0.1 };
            assert!(change.abs() < room, "{hz} Hz, mix {mix}: {change} dB");
        }
    }
}

#[test]
fn a_band_of_the_multiband_distortion_only_distorts_its_own_part() {
    use multidrive::{id, kind};
    let clean = all_clean();
    let mut dirty = clean.clone();
    dirty[1].1 = kind::HARD;
    dirty.push((id::drive(id::MID), 30.0));
    let differs = |hz: f32| {
        let input = sine(hz, 0.5, 24_000);
        let a = render("multidrive", &clean, &input);
        let b = render("multidrive", &dirty, &input);
        worst(&a[0][12_000..], &b[0][12_000..])
    };
    // 40 Hz is almost two octaves below the split at 150 Hz.
    assert!(differs(700.0) > 0.1, "{}", differs(700.0));
    assert!(differs(40.0) < 0.1, "{}", differs(40.0));
}

#[test]
fn octave_up_doubles_the_pitch() {
    use multidrive::{id, kind};
    let mut p = all_clean();
    p[1].1 = kind::OCTAVE;
    p.push((id::drive(id::MID), 0.0));
    let out = render("multidrive", &p, &sine(500.0, 0.5, 48_000));
    let tail = &out[0][24_000..];
    // How much of a pure tone of `hz` is in there.
    let level = |hz: f32| {
        let turn = |i: usize| i as f32 * hz / SR * std::f32::consts::TAU;
        let sum = |f: fn(f32) -> f32| -> f32 {
            let parts = tail.iter().enumerate().map(|(i, x)| x * f(turn(i)));
            parts.sum::<f32>()
        };
        sum(f32::sin).hypot(sum(f32::cos))
    };
    assert!(level(1_000.0) > 20.0 * level(500.0));
}

#[test]
fn a_multiband_distortion_wakes_up_the_same_at_every_block_size() {
    waking_ignores_the_block_size("multidrive", &[]);
}
