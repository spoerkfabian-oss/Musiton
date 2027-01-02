//! Songs somebody prepared to do harm: every template with absurd numbers, doubled and
//! missing parts. Opening, playing and exporting them must neither crash nor hang, and must
//! give sound that is a number. `MUSITON_ROUNDS` sets how many songs of each template are
//! tried, `MUSITON_HOSTILE_DIR` keeps them (to open them in the window).

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use musiton_app::assets::{load_sfz_file, AssetStore};
use musiton_app::export::{render_project, song_end};
use musiton_app::{dawproject, musicxml, score_pdf, templates};
use musiton_core::audio::AudioData;
use musiton_core::ids::{AssetId, ClipId, DeviceId, TrackId};
use musiton_core::Tick;
use musiton_project::score::{Score, ScoreOptions};
use musiton_project::{
    Asset, AutoPoint, AutomationLane, Clip, DeviceKind, DeviceSlot, MidiClip, Note, ParamTarget,
    Project, SampleZone, Track, TrackKind,
};

/// Nothing may take longer for one song (the test computers are slow and busy).
const PATIENCE: Duration = Duration::from_secs(60);

/// A small repeatable random number generator (xorshift).
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

const ABSURD: [&str; 18] = [
    "0",
    "-1",
    "1",
    "2",
    "3",
    "15",
    "127",
    "255",
    "65535",
    "4294967295",
    "2147483647",
    "9223372036854775807",
    "-9223372036854775808",
    "18446744073709551615",
    "99999999999",
    "-7",
    "100",
    "961",
];
const ABSURD_FRACTIONS: [&str; 12] = [
    "0.0",
    "-1.0",
    "1.0",
    "1e30",
    "-1e30",
    "1e-40",
    "NaN",
    "inf",
    "-inf",
    "0.0000001",
    "1000000.0",
    "3.5",
];

/// The places of the numbers in `text`: (start, end).
fn numbers(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let part = |b: u8| b.is_ascii_digit() || matches!(b, b'.' | b'-');
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let free = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if free && part(bytes[i]) {
            let end = (i..bytes.len()).find(|&k| !part(bytes[k]));
            let end = end.unwrap_or(bytes.len());
            out.push((i, end));
            i = end;
        }
        i += 1;
    }
    out
}

/// `good` with many numbers changed and lines doubled or gone, as long as Musiton still
/// reads it: whoever wants to do harm tries until it does.
fn spoil(good: &str, d: &mut Dice) -> String {
    let mut text = good.to_owned();
    for _ in 0..2 + d.below(6) {
        // Several changes at once, or reading the song again takes most of the time.
        let mut next = text.clone();
        let places = numbers(&next);
        let mut picked: Vec<_> = (0..1 + d.below(6))
            .filter_map(|_| places.get(d.below(places.len())).copied())
            .collect();
        picked.sort_unstable();
        picked.dedup();
        for (a, b) in picked.into_iter().rev() {
            let new = if next[a..b].contains('.') {
                ABSURD_FRACTIONS[d.below(ABSURD_FRACTIONS.len())]
            } else {
                ABSURD[d.below(ABSURD.len())]
            };
            next.replace_range(a..b, new);
        }
        if d.below(6) == 0 {
            let mut lines: Vec<&str> = next.lines().collect();
            let at = d.below(lines.len());
            if d.below(2) == 0 {
                lines.insert(at, lines[at]);
            } else {
                lines.remove(at);
            }
            next = lines.join("\n");
        }
        if ron::from_str::<Project>(&next).is_ok() {
            text = next;
        }
    }
    text
}

/// A song with every instrument, every effect and every MIDI effect, each of them on a
/// track of its own with notes, an LFO and automation on its first knobs.
fn every_device() -> Project {
    let mut p = Project::default();
    let instruments = musiton_devices::INSTRUMENTS.iter();
    let effects = musiton_devices::EFFECTS.iter();
    let midi = musiton_devices::MIDI_EFFECTS.iter();
    // (instrument, effect, MIDI effect)
    let kinds: Vec<(&str, Option<&str>, Option<&str>)> = instruments
        .map(|i| (i.type_id, None, None))
        .chain(effects.map(|e| ("polysynth", Some(e.type_id), None)))
        .chain(midi.map(|m| ("polysynth", None, Some(m.type_id))))
        .collect();
    for (instrument, effect, midi) in kinds {
        let mut t = Track {
            id: TrackId(p.alloc_id()),
            kind: TrackKind::Instrument,
            ..Track::default()
        };
        let mut slot = |type_id: &str| {
            let mut slot = DeviceSlot::builtin(DeviceId(p.alloc_id()), type_id);
            // Every knob is written out, so that each can be changed.
            let infos = musiton_devices::instrument_type(type_id)
                .map(|i| i.params)
                .or_else(|| musiton_devices::effect_type(type_id).map(|e| e.params))
                .or_else(|| musiton_devices::midi_effect_type(type_id).map(|m| m.params));
            if let DeviceKind::Builtin { params, .. } = &mut slot.kind {
                params.extend(
                    infos
                        .unwrap_or_default()
                        .iter()
                        .map(|i| (i.id.0, i.default)),
                );
            }
            slot
        };
        t.devices.push(slot(instrument));
        t.devices.extend(effect.map(&mut slot));
        t.midi_effects.extend(midi.map(&mut slot));
        let last = DeviceId(0);
        let device = t.devices.last().map_or(last, |d| d.id);
        for param in 0..6 {
            t.automation.push(AutomationLane {
                target: ParamTarget::Device { device, param },
                points: vec![
                    AutoPoint {
                        tick: Tick(0),
                        value: 0.0,
                        curve: 0.5,
                    },
                    AutoPoint {
                        tick: Tick(480),
                        value: 1.0,
                        curve: -0.5,
                    },
                ],
                mode: Default::default(),
            });
        }
        let notes = (0..4)
            .map(|k| Note {
                start: Tick(k * 240),
                length: Tick(200),
                pitch: 48 + 5 * k as u8,
                velocity: 100,
                channel: 0,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            })
            .collect();
        t.clips.push(Clip::Midi(MidiClip {
            id: ClipId(p.alloc_id()),
            start: Tick(0),
            length: Tick(3840),
            notes,
            cc: Vec::new(),
            link: None,
            accompany: None,
        }));
        p.tracks.push(t);
    }
    p
}

/// Gives the sample instruments of `p` something to play: files in `dir`.
fn add_samples(p: &mut Project, dir: &Path) {
    let id = AssetId(p.alloc_id());
    p.assets.push(Asset {
        id,
        file: "audio/tone.wav".into(),
    });
    let sfz = dir.join("tone.sfz").display().to_string();
    for d in p.tracks.iter_mut().flat_map(|t| &mut t.devices) {
        if let DeviceKind::Builtin {
            type_id,
            samples,
            sfz: file,
            ..
        } = &mut d.kind
        {
            match type_id.as_str() {
                musiton_devices::SFZ => *file = Some(sfz.clone()),
                musiton_devices::SAMPLER | musiton_devices::DRUM_RACK => {
                    for key in [48, 53, 58] {
                        let mut zone = SampleZone::new(key, id);
                        zone.root_key = Some(60);
                        zone.lo_key = Some(key);
                        zone.hi_key = Some(key + 4);
                        zone.lo_vel = Some(1);
                        zone.hi_vel = Some(127);
                        samples.push(zone);
                    }
                }
                musiton_devices::GRANULAR | musiton_devices::CONVOLUTION => {
                    samples.push(SampleZone::new(60, id));
                }
                _ => {}
            }
        }
    }
    let wave: Vec<f32> = (0..9_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    let audio = AudioData {
        sample_rate: 44_100,
        channels: vec![wave.clone(), wave],
    };
    std::fs::create_dir_all(dir.join("audio")).unwrap();
    musiton_io::file::write_wav(&audio, &dir.join("audio/tone.wav")).unwrap();
}

/// An instrument file with absurd values for everything.
fn spoiled_sfz(d: &mut Dice) -> String {
    const NAMES: [&str; 34] = [
        "lokey",
        "hikey",
        "pitch_keycenter",
        "lovel",
        "hivel",
        "offset",
        "end",
        "loop_start",
        "loop_end",
        "seq_length",
        "seq_position",
        "group",
        "off_by",
        "lorand",
        "hirand",
        "rt_decay",
        "tune",
        "transpose",
        "volume",
        "pan",
        "amp_veltrack",
        "ampeg_attack",
        "ampeg_hold",
        "ampeg_decay",
        "ampeg_sustain",
        "ampeg_release",
        "pitch_keytrack",
        "cutoff",
        "resonance",
        "fil_veltrack",
        "sw_last",
        "sw_lokey",
        "sw_hikey",
        "key",
    ];
    let mut text = String::from("<control> set_cc1=99999\n<global> ampeg_release=0.1\n");
    for _ in 0..1 + d.below(6) {
        text.push_str("<region> sample=audio/tone.wav loop_mode=");
        text.push_str(["loop_continuous", "loop_sustain", "one_shot", "no_loop"][d.below(4)]);
        for _ in 0..d.below(6) {
            let value = if d.below(2) == 0 {
                ABSURD[d.below(ABSURD.len())]
            } else {
                ABSURD_FRACTIONS[d.below(ABSURD_FRACTIONS.len())]
            };
            text.push_str(&format!(" {}={value}", NAMES[d.below(NAMES.len())]));
        }
        text.push('\n');
    }
    text
}

/// Everything that happens to a song somebody opens, plays and passes on.
fn use_song(path: &Path) -> Result<bool, String> {
    let Ok((p, _)) = musiton_project::load_repaired(path) else {
        return Ok(false);
    };
    let mut assets = AssetStore::default();
    assets.load_project(&p, path.parent());
    for file in assets.missing_sfz(&p) {
        // The song may name any file; the one it had comes with each song.
        if let Ok(loaded) = load_sfz_file(&path.with_extension("sfz"), false) {
            assets.insert_sfz(file, loaded);
        }
    }
    let sr = f64::from(p.sample_rate.max(1));
    let end = p.tempo.tick_to_sample(song_end(&p).0 as f64, sr);
    for from in [0, (end / 2.0) as u64] {
        let sound = render_project(
            &p,
            &assets,
            &Default::default(),
            from,
            4_000,
            &|_| (),
            &AtomicBool::new(false),
        )
        .ok_or("does not play")?;
        if !sound.iter().flatten().all(|s| s.is_finite()) {
            return Err("a sample that is no number".into());
        }
    }
    for t in &p.tracks {
        if let Some(score) = Score::of(&p, t.id, &ScoreOptions::default()) {
            let _ = score_pdf::pdf(&score, "x");
            let _ = musicxml::musicxml(&score, "x");
        }
    }
    let out = path.with_extension("dawproject");
    dawproject::export(&p, path.parent(), "x", &out)?;
    let back = path.with_extension("back");
    dawproject::import(&out, &back, 48_000)?;
    let _ = std::fs::remove_dir_all(&back);
    let _ = std::fs::remove_file(&out);
    Ok(true)
}

#[test]
fn the_song_with_every_device_really_plays_its_samples() {
    let dir = std::env::temp_dir().join(format!("musiton-every-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut p = every_device();
    add_samples(&mut p, &dir);
    let mut assets = AssetStore::default();
    assert!(assets.load_project(&p, Some(&dir)).is_empty());
    let sfz = dir.join("tone.sfz");
    std::fs::write(&sfz, "<region> sample=audio/tone.wav").unwrap();
    for file in assets.missing_sfz(&p) {
        assets.insert_sfz(file, load_sfz_file(&sfz, false).unwrap());
    }
    for t in p.tracks.iter().take(musiton_devices::INSTRUMENTS.len()) {
        let mut solo = p.clone();
        solo.tracks.retain(|x| x.id == t.id);
        let go = AtomicBool::new(false);
        let sound = render_project(&solo, &assets, &Default::default(), 0, 24_000, &|_| (), &go);
        let peak = sound
            .unwrap()
            .iter()
            .flatten()
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.001, "{:?} is silent", t.devices[0].kind);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn prepared_songs_neither_crash_nor_hang() {
    let rounds = std::env::var("MUSITON_ROUNDS").ok();
    let rounds: usize = rounds.and_then(|r| r.parse().ok()).unwrap_or(2);
    let keep = std::env::var_os("MUSITON_HOSTILE_DIR").map(std::path::PathBuf::from);
    let own = std::env::temp_dir().join(format!("musiton-hostile-{}", std::process::id()));
    let dir = keep.clone().unwrap_or(own);
    std::fs::create_dir_all(&dir).unwrap();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::new());
    let opened = std::sync::atomic::AtomicUsize::new(0);
    let mut songs: Vec<Project> = templates::TEMPLATES.iter().map(|t| (t.build)()).collect();
    let mut devices = every_device();
    add_samples(&mut devices, &dir);
    songs.push(devices);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(song) = songs.get(n) else {
                    return;
                };
                let base = dir.join(format!("{n}.musiton"));
                musiton_project::save(song, &base).unwrap();
                let good = std::fs::read_to_string(&base).unwrap();
                for round in 0..rounds {
                    let mut d = Dice(
                        ((n * 100_003 + round) as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15),
                    );
                    let path = dir.join(format!("{n}-{round}.musiton"));
                    std::fs::write(&path, spoil(&good, &mut d)).unwrap();
                    std::fs::write(path.with_extension("sfz"), spoiled_sfz(&mut d)).unwrap();
                    let (tx, rx) = mpsc::channel();
                    let file = path.clone();
                    std::thread::spawn(move || {
                        let done = std::panic::catch_unwind(|| use_song(&file));
                        let _ = tx.send(done.unwrap_or_else(|_| Err("crash".into())));
                    });
                    match rx.recv_timeout(PATIENCE) {
                        Ok(Ok(true)) => {
                            opened.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        Ok(Ok(false)) => {}
                        Ok(Err(e)) => bad.lock().unwrap().push((path, e)),
                        Err(_) => bad.lock().unwrap().push((path, "hangs".into())),
                    }
                }
            });
        }
    });
    let bad = bad.into_inner().unwrap();
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(opened.into_inner() > songs.len() / 2);
    if keep.is_none() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
