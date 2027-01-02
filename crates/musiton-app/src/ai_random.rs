//! Random commands of the remote control (also senseless ones) on a whole song: each is
//! refused or works, the song then saves and opens without a repair, plays without a broken
//! sample, and undo leads back to the start. A song file with changed numbers opens repaired
//! and plays too. `MUSITON_ROUNDS` sets how long it tries.

use std::sync::atomic::AtomicBool;

use musiton_app::assets::AssetStore;
use musiton_app::export::render_project;
use musiton_core::audio::AudioData;
use musiton_core::ids::{AssetId, ClipId, TrackId};
use musiton_core::Tick;
use musiton_project::{Asset, AudioClip, Clip, Edit, Project, Track, TrackKind, UndoStack};
use serde_json::{json, Value};

use crate::ai::{edit_for, SongEdit};

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }

    /// A number that mostly makes sense for a bar, a beat, a level or a knob.
    fn number(&mut self) -> f64 {
        match self.below(40) {
            0 => -1e12,
            1 => 1e12,
            2 => 1e39,
            3 => f64::from(f32::MIN_POSITIVE),
            4 => -1.0,
            5..=12 => self.below(1_000) as f64 / 1_000.0,
            13..=16 => -(self.below(600) as f64) / 10.0,
            _ => 1.0 + self.below(160) as f64 / 8.0,
        }
    }
}

/// One command for `p`.
fn command(d: &mut Dice, p: &Project) -> Value {
    let track = match p.tracks.len() {
        0 => 999,
        n => p.tracks[d.below(n)].id.0,
    };
    let clips = p.tracks.iter().find(|t| t.id.0 == track).map(|t| &t.clips);
    let clip = clips
        .filter(|c| !c.is_empty())
        .map_or(999, |c| c[d.below(c.len())].id().0);
    let to = match d.below(6) {
        0 => json!("master"),
        1 => json!("none"),
        _ => json!(p.tracks.get(d.below(p.tracks.len())).map_or(0, |t| t.id.0)),
    };
    let device = d.below(4);
    let midi = d.below(4) == 0;
    let effects = musiton_devices::EFFECTS;
    let effect = effects[d.below(effects.len())].type_id;
    let instruments = musiton_devices::INSTRUMENTS;
    let instrument = instruments[d.below(instruments.len())].type_id;
    let midi_effects = musiton_devices::MIDI_EFFECTS;
    let midi_effect = midi_effects[d.below(midi_effects.len())].type_id;
    // A parameter the device has, mostly.
    let slot = p.tracks.iter().find(|t| t.id.0 == track).and_then(|t| {
        let list = if midi { &t.midi_effects } else { &t.devices };
        list.get(device)
    });
    let infos = slot.and_then(|s| match &s.kind {
        musiton_project::DeviceKind::Builtin { type_id, .. } => {
            musiton_devices::effect_type(type_id)
                .map(|t| t.params)
                .or(musiton_devices::instrument_type(type_id).map(|t| t.params))
                .or(musiton_devices::midi_effect_type(type_id).map(|t| t.params))
        }
        _ => None,
    });
    let param = infos
        .filter(|i| !i.is_empty())
        .map_or("volume", |i| i[d.below(i.len())].name);
    let notes: Vec<Value> = (0..d.below(8))
        .map(|_| {
            json!({"pitch": d.below(130), "beat": d.number(), "length": d.number(),
                "velocity": d.below(140), "chance": d.below(120),
                "bend": [[d.number(), d.number()], [d.number(), d.number()]],
                "lyric": "la"})
        })
        .collect();
    let points: Vec<Value> = (0..d.below(5))
        .map(|_| json!({"bar": d.number(), "beat": d.number(), "value": d.number()}))
        .collect();
    let (a, b, c) = (d.number(), d.number(), d.number());
    let on = d.below(2) == 0;
    let generator = d.of(&["rhythm", "euclid", "seed", "stacks", "shape"]);
    match d.below(46) {
        0 | 1 => json!({"action": "add_track", "name": "T", "instrument": instrument}),
        2 => json!({"action": "add_track", "name": "A"}),
        3 => json!({"action": "remove_track", "track": track}),
        4 => json!({"action": "set_instrument", "track": track, "instrument": instrument}),
        5 | 6 => json!({"action": "add_effect", "track": track, "effect": effect}),
        7 => json!({"action": "add_parallel", "track": track, "bands": on}),
        8 => json!({"action": "add_path", "track": track, "device": device, "name": "P"}),
        9 => json!({"action": "remove_path", "track": track,
            "path": {"device": device, "path": "1"}}),
        10 => json!({"action": "add_effect", "track": track, "effect": effect,
            "path": {"device": device, "path": "1"}}),
        11 | 12 => json!({"action": "add_midi_effect", "track": track, "effect": midi_effect}),
        13 => json!({"action": "remove_device", "track": track, "device": device, "midi": midi}),
        14 | 15 => json!({"action": "set_param", "track": track, "device": device,
            "param": param, "value": a, "midi": midi}),
        16 => json!({"action": "set_mix", "track": track, "volume_db": a, "pan": b,
            "mute": on, "solo": !on}),
        17 | 18 => json!({"action": "move_clip", "track": track, "clip": clip, "to_bar": a,
            "to_track": to}),
        19 | 20 => json!({"action": "duplicate_clip", "track": track, "clip": clip,
            "to_bar": a, "linked": on}),
        21 => json!({"action": "unlink_clip", "track": track, "clip": clip}),
        22 | 23 => json!({"action": "set_automation", "track": track, "device": device,
            "param": param, "points": points, "midi": midi}),
        24 => json!({"action": "set_automation", "track": track, "param": "volume",
            "points": points}),
        25 | 26 => json!({"action": "add_clip", "track": track, "bar": a, "bars": b,
            "notes": notes}),
        27 => json!({"action": "set_notes", "track": track, "clip": clip, "notes": notes}),
        28 => json!({"action": "chop_notes", "track": track, "clip": clip, "from_beat": a,
            "to_beat": b}),
        29 => json!({"action": "stretch_notes", "track": track, "clip": clip, "factor": a,
            "from_beat": b, "to_beat": c}),
        30 => json!({"action": "generate_notes", "track": track, "clip": clip,
            "generator": generator, "seed": d.below(99), "from_beat": a, "to_beat": b}),
        31 => json!({"action": "set_chords", "chords": [{"bar": a, "chord": "Am7"},
            {"bar": b, "beat": c, "chord": "C/E"}]}),
        32 => json!({"action": "accompany", "track": track, "clip": clip, "part": "Bass"}),
        33 => json!({"action": "remove_clip", "track": track, "clip": clip}),
        34 => json!({"action": "set_key", "key": "F#", "bar": a as i64, "move_notes": on}),
        35 => json!({"action": "set_tempo", "bpm": a * 10.0, "bar": b, "ramp": on}),
        36 => json!({"action": "edit_track", "track": track, "position": d.below(9),
            "folder": to}),
        37 => json!({"action": "add_folder", "name": "F"}),
        38 => json!({"action": "edit_device", "track": track, "device": device, "on": on,
            "to": d.below(4), "midi": midi}),
        39 => json!({"action": "edit_clip", "track": track, "clip": clip, "bars": a,
            "gain_db": b, "fade_in": c, "fade_out": a}),
        40 => json!({"action": "edit_clip", "track": track, "clip": clip, "split_at": a}),
        41 => json!({"action": "set_loop", "bar": a, "bars": b}),
        42 => json!({"action": "set_time_signature", "beats": d.below(14), "unit": 4,
            "bar": a as i64}),
        43 => json!({"action": "set_modulator", "track": track,
            "kind": d.of(&["lfo", "envelope", "macro"]), "hz": a, "attack": b, "value": c,
            "targets": [{"device": device, "midi": midi, "param": param, "amount": c}]}),
        44 => json!({"action": "add_bus", "name": "B"}),
        _ => match d.below(3) {
            0 => json!({"action": "set_output", "track": track, "output": to}),
            1 => json!({"action": "set_sidechain", "track": track, "device": device,
                "source": to}),
            _ => json!({"action": "add_send", "track": track, "bus": to, "level_db": a}),
        },
    }
}

/// A song with a recording on an audio track.
fn start() -> (Project, AssetStore) {
    let mut p = Project::default();
    let asset = AssetId(p.alloc_id());
    let mut assets = AssetStore::default();
    let wave = |i: usize| (i as f32 * 0.05).sin() * 0.5;
    assets.insert(
        asset,
        AudioData {
            sample_rate: 48_000,
            channels: vec![(0..96_000).map(wave).collect(); 2],
        },
    );
    let clip = AudioClip {
        id: ClipId(p.alloc_id()),
        asset,
        start: Tick(0),
        length: Tick(3_840),
        ..AudioClip::default()
    };
    let track = Track {
        id: TrackId(p.alloc_id()),
        name: "Recording".into(),
        kind: TrackKind::Audio,
        clips: vec![Clip::Audio(clip)],
        ..Track::default()
    };
    let asset = Asset {
        id: asset,
        file: "audio/a.wav".into(),
    };
    for mut edit in [
        Edit::AddAsset(Some(asset)),
        Edit::AddTrack {
            index: 0,
            track: Some(track),
        },
    ] {
        edit.apply(&mut p).unwrap();
    }
    (p, assets)
}

/// Fails with the first places where the songs differ.
fn same(a: &Project, b: &Project, what: &str, log: &str) {
    if a != b {
        let (a, b) = (format!("{a:#?}"), format!("{b:#?}"));
        let lines = a.lines().zip(b.lines()).enumerate();
        let differ: Vec<_> = lines.filter(|(_, (a, b))| a != b).take(4).collect();
        panic!("{what}: {differ:?} in {log}");
    }
}

/// Plays a piece of the song.
fn plays(d: &mut Dice, p: &Project, assets: &AssetStore, log: &str) {
    let run = std::panic::AssertUnwindSafe(|| {
        let from = d.below(4) as u64 * 90_000;
        let go = AtomicBool::new(false);
        render_project(p, assets, &Default::default(), from, 24_000, &|_| (), &go)
    });
    let Ok(sound) = std::panic::catch_unwind(run) else {
        panic!("panic while playing {log}")
    };
    let sound = sound.unwrap_or_else(|| panic!("does not play: {log}"));
    let fine = sound.iter().flatten().all(|s| s.is_finite());
    assert!(fine, "a sample that is no number: {log}");
}

/// Changes numbers in the song file; whatever still opens must be repaired for good and play.
fn damaged_song(d: &mut Dice, p: &Project, assets: &AssetStore, log: &str) {
    let dir = std::env::temp_dir().join(format!("musiton-damaged-song-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("song.musiton");
    musiton_project::save(p, &path).unwrap();
    let good = std::fs::read_to_string(&path).unwrap();
    for _ in 0..4 {
        let mut lines: Vec<String> = good.lines().map(str::to_owned).collect();
        let mut changed = String::from(log);
        for _ in 0..=d.below(5) {
            let i = d.below(lines.len());
            let Some((name, _)) = lines[i].split_once(": ") else {
                continue;
            };
            let value = d.of(&[
                "0",
                "1",
                "-1",
                "255",
                "-5",
                "1e30",
                "NaN",
                "inf",
                "0.0",
                "99999999999",
                "3",
                "9223372036854775807",
                "-9223372036854775808",
                "18446744073709551615",
            ]);
            changed.push_str(&format!("\n  line {i}: {} -> {value}", lines[i].trim()));
            lines[i] = format!("{name}: {value},");
        }
        std::fs::write(&path, lines.join("\n")).unwrap();
        let Ok(opened) = std::panic::catch_unwind(|| musiton_project::load_repaired(&path)) else {
            panic!("panic while opening {changed}")
        };
        let Ok((song, _)) = opened else {
            continue;
        };
        musiton_project::save(&song, &path).unwrap();
        let (again, left) = musiton_project::load_repaired(&path).unwrap();
        assert!(left.is_empty(), "repaired twice: {left:?} in {changed}");
        same(&song, &again, "opens as another song", &changed);
        plays(d, &song, assets, &changed);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

fn round(seed: u64) {
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (mut p, assets) = start();
    let original = p.clone();
    let mut undo = UndoStack::new();
    let mut log = format!("seed {seed}");
    for _ in 0..60 {
        let json = command(&mut d, &p);
        let Ok(edit) = serde_json::from_value::<SongEdit>(json.clone()) else {
            continue;
        };
        let run = std::panic::AssertUnwindSafe(|| {
            let mut copy = p.clone();
            let Ok((edit, _)) = edit_for(&mut copy, edit) else {
                return false;
            };
            p.next_id = p.next_id.max(copy.next_id);
            undo.perform(&mut p, edit, false).is_ok()
        });
        match std::panic::catch_unwind(run) {
            Ok(true) => log.push_str(&format!("\n  {json}")),
            Ok(false) => {}
            Err(_) => panic!("panic at {json} after {log}"),
        }
    }
    let dir = std::env::temp_dir().join(format!("musiton-random-{}-{seed}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("song.musiton");
    musiton_project::save(&p, &path).unwrap();
    let (loaded, repaired) = musiton_project::load_repaired(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(repaired.is_empty(), "{repaired:?} in {log}");
    same(&p, &loaded, "opens as another song", &log);

    plays(&mut d, &p, &assets, &log);

    damaged_song(&mut d, &p, &assets, &log);

    while undo.undo(&mut p).unwrap().is_some() {}
    p.next_id = original.next_id;
    same(&original, &p, "undo does not lead back", &log);
}

#[test]
fn random_commands_never_break_a_song() {
    let rounds = std::env::var("MUSITON_ROUNDS").ok();
    for seed in 1..=rounds.and_then(|r| r.parse().ok()).unwrap_or(25) {
        round(seed);
    }
}
