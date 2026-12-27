//! Transport, metronome, loop, tempo changes, graph hot-swap and GC — all offline.

mod common;

use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use common::{assert_golden, onsets, Const};
use musiton_core::scale::{KeyMark, SongKeys};
use musiton_core::{Meter, MeterChange, SamplePos, TempoMap, TempoPoint, Tick, TimeSig, PPQ};
use musiton_engine::graph::GraphBuilder;
use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};
use musiton_engine::nodes::Metronome;
use musiton_engine::rt::{no_alloc, AllocDisabler};
use musiton_engine::{create, render_offline, Engine, EngineCommand, EngineHandle};

#[global_allocator]
static ALLOC: AllocDisabler = AllocDisabler;

const SR: f32 = 48_000.0;
const BLOCK: usize = 256;

fn metronome_engine(bpm: f64) -> (EngineHandle, Engine) {
    let (mut h, mut e) = create(SR, BLOCK);
    let mut b = GraphBuilder::new();
    let m = b.add(Box::new(Metronome::new()));
    b.set_output(m);
    let g = b.build(SR, BLOCK).unwrap();
    h.send(EngineCommand::SwapGraph(Box::new(g)));
    // Let the graph fade-in finish while stopped (the transport doesn't move).
    render_offline(&mut e, 1_024, 2, BLOCK);
    h.send(EngineCommand::SetTempoMap(Box::new(TempoMap::constant(
        bpm,
    ))));
    h.send(EngineCommand::SetMetronome(true));
    h.send(EngineCommand::Play);
    (h, e)
}

fn left(stereo: &[f32]) -> Vec<f32> {
    stereo.chunks(2).map(|f| f[0]).collect()
}

/// Largest jump between neighbouring samples (a click/glitch shows up as a big jump).
fn max_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn golden_four_bars_at_120_bpm() {
    let (_h, mut e) = metronome_engine(120.0);
    let out = left(&render_offline(&mut e, 4 * 96_000, 2, BLOCK));
    let clicks = onsets(&out);
    let expected: Vec<usize> = (0..16).map(|k| k * 24_000).collect();
    assert_eq!(clicks, expected);
    assert_golden("metronome_4bars_120bpm", &out, SR as u32);
}

#[test]
fn the_metronome_clicks_as_the_user_likes() {
    use musiton_engine::{Click, ClickSound, EnginePrefs};
    let play = |click: Click| {
        let (mut h, mut e) = metronome_engine(120.0);
        h.send(EngineCommand::SetPrefs(EnginePrefs {
            click,
            ..EnginePrefs::default()
        }));
        left(&render_offline(&mut e, 96_000, 2, BLOCK))
    };
    let peak = |x: &[f32], at: usize| {
        x[at..at + 2_000]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    let usual = play(Click::default());
    let quiet = play(Click {
        level: 0.5,
        ..Click::default()
    });
    for (a, b) in usual.iter().zip(&quiet) {
        assert!((a * 0.5 - b).abs() < 1e-6);
    }
    // Between the beats: quiet clicks, and no others anywhere.
    let half = play(Click {
        offbeats: true,
        ..Click::default()
    });
    assert_eq!(peak(&usual, 12_000), 0.0);
    let (on, off) = (peak(&half, 24_000), peak(&half, 12_000));
    assert!(off > 0.05 && off < 0.5 * on, "{on} {off}");
    assert_eq!(peak(&half, 6_000), 0.0);
    // Without the stress every beat is the same.
    let even = play(Click {
        accent: false,
        ..Click::default()
    });
    assert_eq!(even[..2_000], even[24_000..26_000]);
    assert!(peak(&usual, 0) > 1.2 * peak(&even, 0));
    for sound in [ClickSound::Tick, ClickSound::Wood] {
        let other = play(Click {
            sound,
            ..Click::default()
        });
        assert!(peak(&other, 24_000) > 0.1);
        assert_ne!(other[..2_000], usual[..2_000]);
    }
}

#[test]
fn accent_on_beat_one() {
    let (_h, mut e) = metronome_engine(120.0);
    let out = left(&render_offline(&mut e, 2 * 96_000, 2, BLOCK));
    let peak = |at: usize| {
        out[at..at + 2_400]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    assert!(peak(0) > peak(24_000) * 1.2);
    assert!(peak(96_000) > peak(120_000) * 1.2);
    assert!((peak(24_000) - peak(48_000)).abs() < 1e-3);
}

#[test]
fn any_bpm_and_block_size_gives_exact_beat_positions() {
    for (bpm, block) in [(60.0, 64), (97.3, 100), (140.0, 1), (200.0, 512)] {
        let (_h, mut e) = metronome_engine(bpm);
        let frames = 4 * 48_000;
        let out = left(&render_offline(&mut e, frames, 2, block));
        let beat = 60.0 / bpm * 48_000.0;
        let expected: Vec<usize> = (0..)
            .map(|k| (k as f64 * beat).round() as usize)
            .take_while(|&s| s + 1 < frames)
            .collect();
        assert_eq!(onsets(&out), expected, "bpm {bpm} block {block}");
    }
}

#[test]
fn odd_time_signature() {
    let (mut h, mut e) = metronome_engine(120.0);
    h.send(EngineCommand::SetMeter(Box::new(Meter::constant(
        TimeSig::new(6, 8),
    ))));
    // 6/8 at 120 quarter-BPM: eighth note = 0.25 s = 12 000 samples; bar = 6 eighths.
    let out = left(&render_offline(&mut e, 2 * 72_000, 2, BLOCK));
    let clicks = onsets(&out);
    assert_eq!(clicks.len(), 12);
    assert!(clicks.iter().enumerate().all(|(k, &s)| s == k * 12_000));
}

#[test]
fn metronome_follows_a_time_signature_change() {
    // One bar of 4/4 (quarter = 24 000 samples), then 6/8 (eighth = 12 000 samples).
    let (mut h, mut e) = metronome_engine(120.0);
    let meter = Meter::new(
        TimeSig::new(4, 4),
        &[MeterChange {
            bar: 2,
            sig: TimeSig::new(6, 8),
        }],
    );
    h.send(EngineCommand::SetMeter(Box::new(meter)));
    let out = left(&render_offline(&mut e, 96_000 + 72_000, 2, BLOCK));
    let expected: Vec<usize> = [0, 24_000, 48_000, 72_000]
        .into_iter()
        .chain((0..6).map(|k| 96_000 + k * 12_000))
        .collect();
    assert_eq!(onsets(&out), expected);
}

#[test]
fn count_in_clicks_then_starts_playing() {
    // Metronome off: only the count-in clicks sound. One 4/4 bar at 120 BPM.
    let (mut h, mut e) = metronome_engine(120.0);
    h.send(EngineCommand::SetMetronome(false));
    h.send(EngineCommand::CountIn {
        beats: 4,
        beat_samples: 24_000,
        beats_per_bar: 4,
    });
    let out = left(&render_offline(&mut e, 96_000 - 100, 2, BLOCK));
    assert_eq!(onsets(&out), [0, 24_000, 48_000, 72_000]);
    assert!(!h.shared().playing(), "still counting in");
    assert_eq!(h.shared().playhead(), 0, "the song stands still");
    let _ = render_offline(&mut e, 200, 2, BLOCK);
    assert!(h.shared().playing(), "plays after the count-in");
    assert_eq!(h.shared().playhead(), 100, "from where it stood");
}

#[test]
fn stopped_transport_is_silent_and_does_not_move() {
    let (mut h, mut e) = metronome_engine(120.0);
    h.send(EngineCommand::Stop);
    let out = render_offline(&mut e, 48_000, 2, BLOCK);
    assert!(out.iter().all(|&s| s == 0.0));
    assert_eq!(h.shared().playhead(), 0);
    assert!(!h.shared().playing());
}

#[test]
fn locate_moves_playhead() {
    let (mut h, mut e) = metronome_engine(120.0);
    h.send(EngineCommand::Locate(SamplePos(12_000)));
    let out = left(&render_offline(&mut e, 48_000, 2, BLOCK));
    // Next beat after 0.25 s is at 0.5 s → 12 000 samples into the render.
    assert_eq!(onsets(&out), vec![12_000, 36_000]);
    assert_eq!(h.shared().playhead(), 60_000);
}

#[test]
fn loop_wraps_sample_accurately() {
    let (mut h, mut e) = metronome_engine(120.0);
    // Loop bar 1 only (4 beats = 96 000 samples).
    h.send(EngineCommand::SetLoop(Some((Tick(0), Tick(4 * PPQ)))));
    let out = left(&render_offline(&mut e, 3 * 96_000, 2, 1000));
    let expected: Vec<usize> = (0..12).map(|k| k * 24_000).collect();
    assert_eq!(onsets(&out), expected);
    // Every bar starts with the accent again.
    let peak = |at: usize| {
        out[at..at + 2_400]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    assert!((peak(96_000) - peak(0)).abs() < 1e-4);
    assert!(h.shared().playhead() < 96_000);
}

#[test]
fn tempo_change_while_playing_keeps_musical_position() {
    let (mut h, mut e) = metronome_engine(120.0);
    // Play 1.25 beats at 120 BPM, then switch to 60 BPM.
    let mut out = left(&render_offline(&mut e, 30_000, 2, BLOCK));
    h.send(EngineCommand::SetTempoMap(Box::new(TempoMap::constant(
        60.0,
    ))));
    out.extend(left(&render_offline(&mut e, 150_000, 2, BLOCK)));
    // Beats at 0, 24 000; then position 1.25 beats → next beat (2) is 0.75 beat away = 36 000 samples.
    assert_eq!(onsets(&out), vec![0, 24_000, 66_000, 114_000, 162_000]);
    assert!(max_step(&out) < 0.25, "glitch: {}", max_step(&out));
}

#[test]
fn tempo_map_with_steps() {
    let (mut h, mut e) = metronome_engine(120.0);
    let map = TempoMap::from_points(vec![
        TempoPoint::step(Tick(0), 120.0),
        TempoPoint::step(Tick(2 * PPQ), 60.0),
    ]);
    h.send(EngineCommand::SetTempoMap(Box::new(map)));
    let out = left(&render_offline(&mut e, 4 * 48_000, 2, BLOCK));
    assert_eq!(onsets(&out), vec![0, 24_000, 48_000, 96_000, 144_000]);
}

#[test]
fn metronome_follows_a_tempo_ramp() {
    let (mut h, mut e) = metronome_engine(120.0);
    // 60 → 120 BPM over 4 beats, then steady 120.
    let map = TempoMap::from_points(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: 60.0,
            ramp: true,
        },
        TempoPoint::step(Tick(4 * PPQ), 120.0),
    ]);
    h.send(EngineCommand::SetTempoMap(Box::new(map)));
    let out = left(&render_offline(&mut e, 4 * 48_000, 2, BLOCK));
    // Beat k of the ramp starts at 4·ln(1 + k/4) seconds (∫ 60/bpm over the beats so far).
    let mut expected: Vec<f64> = (0..4).map(|k| 4.0 * (1.0 + k as f64 / 4.0).ln()).collect();
    let ramp_end = 4.0 * std::f64::consts::LN_2;
    expected.extend((0..3).map(|k| ramp_end + 0.5 * k as f64));
    let clicks = onsets(&out);
    assert_eq!(clicks.len(), expected.len(), "{clicks:?}");
    for (got, want) in clicks.iter().zip(&expected) {
        let want = want * 48_000.0;
        assert!(
            (*got as f64 - want).abs() <= 1.5,
            "click at {got}, expected {want:.1}"
        );
    }
    // The beats get closer together during the ramp.
    assert!(clicks[2] - clicks[1] < clicks[1] - clicks[0]);
}

#[test]
fn graph_swap_is_click_free() {
    let (mut h, mut e) = create(SR, BLOCK);
    let build = |v: f32| {
        let mut b = GraphBuilder::new();
        let n = b.add(Box::new(Const {
            value: v,
            channels: 2,
        }));
        b.set_output(n);
        b.build(SR, BLOCK).unwrap()
    };
    h.send(EngineCommand::SwapGraph(Box::new(build(0.5))));
    let mut out = left(&render_offline(&mut e, 4_800, 2, BLOCK));
    for v in [-0.5, 0.25, 0.0] {
        h.send(EngineCommand::SwapGraph(Box::new(build(v))));
        out.extend(left(&render_offline(&mut e, 4_800, 2, BLOCK)));
    }
    // 10 ms fade = 480 samples; biggest change is 1.0 → step ≤ 1/480.
    assert!(
        max_step(&out) <= 1.0 / 480.0 + 1e-6,
        "step {}",
        max_step(&out)
    );
    assert_eq!(*out.last().unwrap(), 0.0);
    // The first graph also fades in from silence.
    assert!(out[0] < 0.01);
}

/// Records which thread drops it.
struct DropProbe(Arc<Mutex<Option<ThreadId>>>);

impl AudioNode for DropProbe {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        1
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, _: &ProcessContext, io: &mut AudioIo, _: &[Event]) {
        io.output(0).fill(0.0);
    }
    fn reset(&mut self) {}
}

impl Drop for DropProbe {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = Some(std::thread::current().id());
    }
}

#[test]
fn replaced_graph_is_freed_on_gc_thread_and_processing_never_allocates() {
    let (mut h, mut e) = create(SR, BLOCK);
    let dropped = Arc::new(Mutex::new(None));
    let mut b = GraphBuilder::new();
    let n = b.add(Box::new(DropProbe(dropped.clone())));
    b.set_output(n);
    h.send(EngineCommand::SwapGraph(Box::new(
        b.build(SR, BLOCK).unwrap(),
    )));
    let mut b = GraphBuilder::new();
    let m = b.add(Box::new(Metronome::new()));
    b.set_output(m);
    let next = b.build(SR, BLOCK).unwrap();
    let mut buf = vec![0.0_f32; 2 * BLOCK];
    no_alloc(|| e.process(&mut buf, 2));
    h.send(EngineCommand::SwapGraph(Box::new(next)));
    h.send(EngineCommand::SetTempoMap(Box::new(TempoMap::constant(
        90.0,
    ))));
    h.send(EngineCommand::Play);
    h.send(EngineCommand::SetMetronome(true));
    no_alloc(|| {
        for _ in 0..200 {
            e.process(&mut buf, 2);
        }
    });
    for _ in 0..100 {
        if dropped.lock().unwrap().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let id = dropped.lock().unwrap().expect("old graph was never freed");
    assert_ne!(id, std::thread::current().id());
}

/// Silent stereo node that counts the parameter values it receives.
struct CountParams(Arc<std::sync::atomic::AtomicUsize>);

impl AudioNode for CountParams {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, _: &ProcessContext, io: &mut AudioIo, _: &[Event]) {
        for ch in 0..2 {
            io.output(ch).fill(0.0);
        }
    }
    fn reset(&mut self) {}
    fn set_param(&mut self, _: musiton_core::ids::ParamId, _: f32) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

fn counting_graph(
    count: &Arc<std::sync::atomic::AtomicUsize>,
) -> (
    musiton_engine::graph::CompiledGraph,
    musiton_engine::graph::NodeIdx,
) {
    let mut b = GraphBuilder::new();
    let n = b.add(Box::new(CountParams(count.clone())));
    b.set_output(n);
    (b.build(SR, BLOCK).unwrap(), n)
}

/// Runs one device callback of one block.
fn block(e: &mut Engine) {
    let mut out = vec![0.0; BLOCK * 2];
    e.process(&mut out, 2);
}

fn params(h: &mut EngineHandle, node: musiton_engine::graph::NodeIdx, n: u64) {
    for i in 0..n {
        h.send(EngineCommand::SetParam {
            node,
            id: musiton_core::ids::ParamId(i),
            val: 0.5,
        });
    }
}

#[test]
fn play_is_not_held_up_by_thousands_of_knob_values_and_none_are_lost() {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (mut h, mut e) = create(SR, BLOCK);
    let (g, node) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g)));
    block(&mut e);
    // More values than the engine's queue holds: the rest waits on the window's side.
    params(&mut h, node, 20_000);
    assert!(h.backlog().0 > 0);
    h.send(EngineCommand::Play);
    block(&mut e);
    assert!(h.shared().playing(), "Play waited behind the knob values");
    for _ in 0..1_000 {
        h.flush();
        block(&mut e);
        if h.backlog() == (0, 0) {
            break;
        }
    }
    assert_eq!(h.backlog(), (0, 0));
    assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 20_000);
}

#[test]
fn the_engine_holds_play_until_it_runs_the_graph_sent_before_it() {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (mut h, mut e) = create(SR, BLOCK);
    let (g, node) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g)));
    block(&mut e);
    // 1000 values before the new graph: the engine takes 256 per block.
    params(&mut h, node, 1_000);
    let (g2, _) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g2)));
    h.send(EngineCommand::SetRecording(true));
    h.send(EngineCommand::Play);
    block(&mut e);
    assert!(!h.shared().playing() && !h.shared().recording());
    let mut blocks = 1;
    while !h.shared().playing() && blocks < 20 {
        block(&mut e);
        blocks += 1;
    }
    assert!(h.shared().playing() && h.shared().recording());
    assert_eq!(blocks, 4, "graph after 1000 values at 256 per block");
}

#[test]
fn a_stop_behind_a_held_play_cancels_it() {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (mut h, mut e) = create(SR, BLOCK);
    let (g, node) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g)));
    block(&mut e);
    params(&mut h, node, 1_000);
    let (g2, _) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g2)));
    h.send(EngineCommand::Play);
    h.send(EngineCommand::Stop);
    for _ in 0..10 {
        block(&mut e);
        assert!(!h.shared().playing());
    }
    assert_eq!(h.backlog(), (0, 0));
}

#[test]
fn locate_after_a_tempo_change_lands_where_it_was_sent() {
    let (mut h, mut e) = create(SR, BLOCK);
    h.send(EngineCommand::SetTempoMap(Box::new(TempoMap::constant(
        60.0,
    ))));
    h.send(EngineCommand::Locate(SamplePos(768_000)));
    musiton_engine::deliver(&mut h, &mut e);
    render_offline(&mut e, BLOCK, 2, BLOCK);
    assert_eq!(h.shared().playhead(), 768_000);
}

#[test]
fn a_stop_does_not_cancel_a_held_live_input_switch() {
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (mut h, mut e) = create(SR, BLOCK);
    let (g, node) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g)));
    block(&mut e);
    params(&mut h, node, 1_000);
    let (g2, node2) = counting_graph(&count);
    h.send(EngineCommand::SwapGraph(Box::new(g2)));
    h.send(EngineCommand::SetParam {
        node: node2,
        id: musiton_engine::nodes::MIDI_TRACK_LIVE,
        val: 1.0,
    });
    h.send(EngineCommand::Stop);
    for _ in 0..10 {
        block(&mut e);
    }
    // 1000 values for the first graph plus the switch for the second.
    assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 1_001);
}

/// Stereo node that outputs its parameter 0 as a constant and counts its passes and the
/// values it receives.
struct ParamOut {
    value: f32,
    passes: Arc<std::sync::atomic::AtomicUsize>,
    sets: Arc<std::sync::atomic::AtomicUsize>,
}

impl AudioNode for ParamOut {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        2
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, _: &ProcessContext, io: &mut AudioIo, _: &[Event]) {
        self.passes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for ch in 0..2 {
            io.output(ch).fill(self.value);
        }
    }
    fn reset(&mut self) {}
    fn set_param(&mut self, _: musiton_core::ids::ParamId, v: f32) {
        self.sets.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.value = v;
    }
}

/// Plays `blocks` device blocks of the given sizes (cycled) with one automation lane of
/// `points` (tick, normalized value, curve) on a [`ParamOut`] node; returns the left channel and
/// how many graph passes and parameter values there were.
fn automated(
    points: Vec<(f64, f32, f32)>,
    sizes: &[usize],
    frames: usize,
) -> (Vec<f32>, usize, usize) {
    use musiton_engine::automation::{AutoLane, Automation};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let passes = Arc::new(AtomicUsize::new(0));
    let sets = Arc::new(AtomicUsize::new(0));
    let (mut h, mut e) = create(SR, 1024);
    let mut b = GraphBuilder::new();
    let n = b.add(Box::new(ParamOut {
        value: 0.0,
        passes: passes.clone(),
        sets: sets.clone(),
    }));
    b.set_output(n);
    h.send(EngineCommand::SwapGraph(Box::new(
        b.build(SR, 1024).unwrap(),
    )));
    h.send(EngineCommand::SetAutomation(Some(Box::new(Automation {
        lanes: vec![AutoLane {
            node: n,
            param: musiton_core::ids::ParamId(0),
            info: musiton_core::params::ParamInfo::new(0, "Value", 0.0, 1.0, 0.0),
            db_to_gain: false,
            points,
        }],
        ..Automation::default()
    }))));
    h.send(EngineCommand::Play);
    let mut out = Vec::new();
    let mut i = 0;
    while out.len() < frames {
        let size = sizes[i % sizes.len()].min(frames - out.len());
        let mut buf = vec![0.0_f32; size * 2];
        e.process(&mut buf, 2);
        out.extend(buf.iter().step_by(2));
        i += 1;
    }
    (
        out,
        passes.load(Ordering::Relaxed),
        sets.load(Ordering::Relaxed),
    )
}

#[test]
fn flat_automation_runs_the_graph_once_per_block() {
    // One point: the value never changes.
    let (out, passes, sets) = automated(vec![(0.0, 0.25, 0.0)], &[BLOCK], 40 * BLOCK);
    assert!(passes <= 41, "{passes} graph passes for 40 blocks");
    assert_eq!(sets, 1, "the unchanged value was sent again");
    assert!((out[out.len() - 1] - 0.25).abs() < 1e-6);
}

#[test]
fn ramping_automation_is_the_same_at_any_buffer_size() {
    // 0 → 1 over one beat at 120 BPM (24 000 samples), then flat.
    let ramp = vec![(0.0, 0.0, 0.0), (PPQ as f64, 1.0, 0.0)];
    let frames = 30_000;
    let (a, passes, _) = automated(ramp.clone(), &[BLOCK], frames);
    let (b, _, _) = automated(ramp.clone(), &[37, 512, 100, 1024], frames);
    let (c, _, _) = automated(ramp, &[1024], frames);
    assert_eq!(a, b);
    assert_eq!(a, c);
    // Steps of 32 samples while it ramps, one pass per block after it.
    let ramp_steps = 24_000 / 32;
    let flat_blocks = (frames - 24_000) / BLOCK + 1;
    assert!(passes <= ramp_steps + flat_blocks + 2, "{passes} passes");
    // The value moves in steps of 32 samples aligned to the song position.
    assert_eq!(a[31], a[0]);
    assert!(a[32] > a[31]);
}

#[test]
fn a_free_running_lfo_while_stopped_does_not_depend_on_the_buffer_size() {
    use musiton_core::modulation::{LfoRate, LfoShape};
    use musiton_engine::automation::{Automation, ModRoute, ModSource};
    use std::sync::atomic::AtomicUsize;
    let render = |size: usize| {
        let (mut h, mut e) = create(SR, 1024);
        let mut b = GraphBuilder::new();
        let n = b.add(Box::new(ParamOut {
            value: 0.0,
            passes: Arc::new(AtomicUsize::new(0)),
            sets: Arc::new(AtomicUsize::new(0)),
        }));
        b.set_output(n);
        h.send(EngineCommand::SwapGraph(Box::new(
            b.build(SR, 1024).unwrap(),
        )));
        h.send(EngineCommand::SetAutomation(Some(Box::new(Automation {
            sources: vec![ModSource::Lfo {
                shape: LfoShape::SawUp,
                rate: LfoRate::Hz(1.0),
                phase: 0.0,
            }],
            routes: vec![ModRoute {
                node: n,
                param: musiton_core::ids::ParamId(0),
                info: musiton_core::params::ParamInfo::new(0, "Value", 0.0, 1.0, 0.0),
                db_to_gain: false,
                base: 0.0,
                lane: None,
                sources: vec![(0, 1.0)],
            }],
            ..Automation::default()
        }))));
        // Stopped: the LFO follows free time.
        let mut out = Vec::new();
        while out.len() < 8_192 {
            let mut buf = vec![0.0_f32; size * 2];
            e.process(&mut buf, 2);
            out.extend(buf.iter().step_by(2));
        }
        out
    };
    let (a, b) = (render(32), render(1024));
    let worst = a
        .iter()
        .zip(&b)
        .fold(0.0_f32, |m, (x, y): (&f32, &f32)| m.max((x - y).abs()));
    assert!(worst < 1e-6, "32- and 1024-frame buffers differ by {worst}");
}

/// Writes the root of the song's key (−1 = none) to its output.
struct KeyRoot;

impl AudioNode for KeyRoot {
    fn num_inputs(&self) -> usize {
        0
    }
    fn num_outputs(&self) -> usize {
        1
    }
    fn prepare(&mut self, _: f32, _: usize) {}
    fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _: &[Event]) {
        let root = ctx.key.map_or(-1.0, |k| f32::from(k.root));
        for ch in io.outputs() {
            ch.fill(root);
        }
    }
    fn reset(&mut self) {}
}

#[test]
fn the_key_changes_on_the_exact_sample() {
    // An odd tempo: the second bar starts between two block boundaries.
    let tempo = TempoMap::constant(133.7);
    let bar = tempo
        .tick_to_sample(4.0 * PPQ as f64, f64::from(SR))
        .round() as usize;
    let mark = |tick, root| KeyMark {
        tick: Tick(tick),
        root,
        scale: 0,
    };
    let keys = SongKeys::from(vec![mark(0, 9), mark(4 * PPQ, 2)]);
    for block in [64, 256] {
        let (mut h, mut e) = create(SR, block);
        let mut b = GraphBuilder::new();
        let n = b.add(Box::new(KeyRoot));
        b.set_output(n);
        let g = b.build(SR, block).unwrap();
        h.send(EngineCommand::SwapGraph(Box::new(g)));
        h.send(EngineCommand::SetTempoMap(Box::new(tempo.clone())));
        let out = left(&render_offline(&mut e, 2_048, 2, block));
        assert_eq!(out.last(), Some(&-1.0), "no key yet");
        h.send(EngineCommand::SetKeys(Box::new(keys.clone())));
        h.send(EngineCommand::SetLoop(Some((Tick(0), Tick(8 * PPQ)))));
        h.send(EngineCommand::Play);
        let mut buf = vec![0.0; 2 * (2 * bar + bar / 2)];
        for part in buf.chunks_mut(2 * block) {
            no_alloc(|| e.process(part, 2));
        }
        let out = left(&buf);
        assert!(out[..bar].iter().all(|v| *v == 9.0));
        assert!(out[bar..2 * bar - 1].iter().all(|v| *v == 2.0));
        // Back at the loop start the first key counts again.
        assert!(out[2 * bar + 1..].iter().all(|v| *v == 9.0));
        // Stopped: the key at the playhead.
        h.send(EngineCommand::Stop);
        h.send(EngineCommand::Locate(SamplePos(bar as u64)));
        let out = left(&render_offline(&mut e, 512, 2, block));
        assert_eq!(out.last(), Some(&2.0));
    }
}
