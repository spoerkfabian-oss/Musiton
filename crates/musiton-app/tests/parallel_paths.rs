//! Parallel effect paths in the audio graph: what goes in, what comes out, and when.

use musiton_app::assets::AssetStore;
use musiton_app::engine_graph::{automation_targets, build, structure, PluginNodes};
use musiton_core::audio::AudioData;
use musiton_core::ids::{AssetId, ClipId, DeviceId, TrackId};
use musiton_core::parallel::id;
use musiton_core::{SamplePos, Tick, PPQ};
use musiton_engine::{create, render_offline, EngineCommand};
use musiton_project::{
    AudioClip, AutoMode, AutoPoint, AutomationLane, Clip, DeviceSlot, ParamTarget, PathRef,
    Project, Track,
};

const SR: f32 = 48_000.0;
const GROUP: DeviceId = DeviceId(10);

/// A tone with a click in it, for hearing both a wrong sound and a wrong time.
fn sound() -> Vec<f32> {
    let tone = |i: usize, hz: f32| (i as f32 * hz / SR * std::f32::consts::TAU).sin();
    let mut x: Vec<f32> = (0..24_000)
        .map(|i| 0.1 * tone(i, 80.0) + 0.1 * tone(i, 700.0) + 0.1 * tone(i, 7_000.0))
        .collect();
    x[6_000] += 0.3;
    x
}

fn song(devices: Vec<DeviceSlot>) -> Project {
    let clip = AudioClip {
        id: ClipId(1),
        asset: AssetId(1),
        start: Tick(0),
        length: Tick(PPQ),
        source_offset: SamplePos(0),
        gain_db: 0.0,
        fade_in: Tick(0),
        fade_out: Tick(0),
        decay: Tick(0),
        sustain_db: 0.0,
        muted: false,
        warp: None,
        link: None,
    };
    let mut p = Project {
        metronome: false,
        ..Project::default()
    };
    p.tracks.push(Track {
        id: TrackId(1),
        clips: vec![Clip::Audio(clip)],
        devices,
        ..Track::default()
    });
    p
}

/// The left channel of the song and how late it is.
fn render(p: &Project, block: usize) -> (Vec<f32>, usize) {
    let mut assets = AssetStore::default();
    let audio = AudioData {
        sample_rate: SR as u32,
        channels: vec![sound()],
    };
    assets.insert(AssetId(1), audio);
    let g = build(p, &assets, &PluginNodes::default(), SR, block, 0).unwrap();
    let (late, automation) = (g.latency as usize, g.info.automation(p, &[]));
    let (mut h, mut e) = create(SR, block);
    h.send(EngineCommand::SwapGraph(Box::new(g.graph)));
    h.send(EngineCommand::SetAutomation(Some(Box::new(automation))));
    render_offline(&mut e, 1_024, 2, block);
    h.send(EngineCommand::Play);
    let out = render_offline(&mut e, 20_480, 2, block);
    (out.chunks_exact(2).map(|f| f[0]).collect(), late)
}

/// Largest difference of two renders once their own latency is taken off.
fn apart(a: &(Vec<f32>, usize), b: &(Vec<f32>, usize)) -> f32 {
    let (a, b) = (&a.0[a.1..], &b.0[b.1..]);
    let pairs = a.iter().zip(b).skip(1_000);
    pairs.fold(0.0, |m, (x, y)| m.max((x - y).abs()))
}

fn inside(slot: u8, id: u64, type_id: &str) -> DeviceSlot {
    DeviceSlot {
        path: Some(PathRef {
            device: GROUP,
            slot,
        }),
        ..DeviceSlot::builtin(DeviceId(id), type_id)
    }
}

/// A limiter far above the sound: it only makes it late.
fn late_only(slot: u8, id: u64) -> DeviceSlot {
    inside(slot, id, "limiter")
}

#[test]
fn a_new_parallel_device_changes_nothing() {
    let plain = render(&song(Vec::new()), 256);
    let with = render(&song(vec![DeviceSlot::parallel(GROUP)]), 256);
    assert!(plain.0.iter().any(|x| x.abs() > 0.05));
    assert_eq!(plain, with);
}

#[test]
fn a_slow_path_does_not_shift_the_others() {
    // Original and a limiter path at 0 dB: twice the sound, without any comb filter.
    let mut group = DeviceSlot::parallel(GROUP);
    let slot = group.add_path("Late").unwrap();
    group.set_param(id::level(slot), Some(0.0));
    let p = song(vec![group, late_only(slot, 11)]);
    let (plain, both) = (render(&song(Vec::new()), 256), render(&p, 256));
    assert!(both.1 > 0);
    let doubled = (plain.0.iter().map(|x| 2.0 * x).collect(), 0);
    let diff = apart(&doubled, &both);
    assert!(diff < 1e-4, "{diff}");
    // Any block size gives the same.
    assert!(apart(&both, &render(&p, 61)) < 1e-6);
}

#[test]
fn a_bypassed_device_plays_the_sound_from_before_on_time() {
    let mut group = DeviceSlot::parallel(GROUP);
    let slot = group.add_path("Late").unwrap();
    group.bypass = true;
    let p = song(vec![
        group,
        late_only(slot, 11),
        inside(slot, 12, "bitcrusher"),
    ]);
    let (plain, off) = (render(&song(Vec::new()), 256), render(&p, 256));
    assert!(off.1 > 0);
    assert!(apart(&plain, &off) < 1e-6);
}

#[test]
fn bands_add_up_and_a_path_changes_only_its_own() {
    let level = |x: &(Vec<f32>, usize), hz: f32| {
        let x = &x.0[9_600..19_200];
        let sum = |f: fn(f32) -> f32| -> f32 {
            let step = hz / SR * std::f32::consts::TAU;
            x.iter()
                .enumerate()
                .map(|(i, x)| x * f(i as f32 * step))
                .sum()
        };
        sum(f32::sin).hypot(sum(f32::cos))
    };
    let plain = render(&song(Vec::new()), 256);
    let mut group = DeviceSlot::parallel_bands(GROUP);
    let all = render(&song(vec![group.clone()]), 256);
    group.set_param(id::mute(1), Some(1.0));
    let no_mids = render(&song(vec![group]), 256);
    for hz in [80.0, 700.0, 7_000.0] {
        let same = level(&all, hz) / level(&plain, hz);
        assert!((same - 1.0).abs() < 0.01, "{hz} Hz: {same}");
        let left = level(&no_mids, hz) / level(&plain, hz);
        if hz == 700.0 {
            assert!(left < 0.02, "{left}");
        } else {
            assert!((left - 1.0).abs() < 0.1, "{hz} Hz: {left}");
        }
    }
}

#[test]
fn a_path_can_be_automated_and_knobs_need_no_new_graph() {
    let mut group = DeviceSlot::parallel(GROUP);
    let dirty = group.add_path("Dirty").unwrap();
    let mut p = song(vec![group]);
    let params = PluginNodes::default().params;
    let named: Vec<String> = automation_targets(&p.tracks[0], &params)
        .into_iter()
        .map(|(_, name, _)| name)
        .collect();
    for name in ["Parallel: Original level", "Parallel: Dirty pan"] {
        assert!(named.iter().any(|n| n == name), "{name} not in {named:?}");
    }
    assert!(!named
        .iter()
        .any(|n| n.contains("Path 3") || n.contains("hears")));

    let before = structure(&p, 0);
    p.tracks[0].devices[0].set_param(id::level(dirty), Some(3.0));
    p.tracks[0].devices[0].set_param(id::LOW_SPLIT, Some(300.0));
    p.tracks[0].devices[0].paths[1].name = "Filth".into();
    assert!(structure(&p, 0) == before);
    let mut wired = p.clone();
    wired.tracks[0].devices[0].set_param(id::hears(dirty), Some(2.0));
    assert!(structure(&wired, 0) != before);

    // Automated to silence: only the original is left.
    p.tracks[0].automation.push(AutomationLane {
        target: ParamTarget::Device {
            device: GROUP,
            param: id::level(dirty),
        },
        points: vec![AutoPoint {
            tick: Tick(0),
            value: 0.0,
            curve: 0.0,
        }],
        mode: AutoMode::Read,
    });
    let plain = render(&song(Vec::new()), 256);
    let diff = apart(&plain, &render(&p, 256));
    assert!(diff < 1e-5, "{diff}");
}
