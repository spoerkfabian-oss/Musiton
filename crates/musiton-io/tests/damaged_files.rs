//! Files with random damage (changed bytes, cut off, parts doubled) give an error or what
//! can be read of them: no panic, no endless work. `MUSITON_ROUNDS` sets how long it tries.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use musiton_core::{audio::AudioData, TempoMap};
use musiton_io::{file, midi, sf2, sfz};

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

fn damaged(good: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut bytes = good.to_vec();
    for _ in 0..=dice.below(6) {
        let at = dice.below(bytes.len());
        match dice.below(6) {
            0 => bytes.truncate(at),
            1 => {
                let part: Vec<u8> = bytes.iter().skip(at).take(40).copied().collect();
                bytes.splice(at..at, part);
            }
            // Lengths and counts are where it hurts: four bytes at once.
            2 | 3 => {
                let value = [0, 0xFF, 0x7F, 0x80][dice.below(4)];
                bytes.iter_mut().skip(at).take(4).for_each(|b| *b = value);
            }
            _ => {
                if let Some(b) = bytes.get_mut(at) {
                    *b = dice.below(256) as u8;
                }
            }
        }
    }
    bytes
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("musiton-damaged-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Opens many damaged copies of `good` with `open`.
fn survives(name: &str, good: &[u8], open: impl Fn(&Path) -> bool) {
    let rounds = std::env::var("MUSITON_ROUNDS").ok();
    let rounds: u64 = rounds.and_then(|r| r.parse().ok()).unwrap_or(150);
    let dir = folder(name);
    let path = dir.join(name);
    std::fs::write(&path, good).unwrap();
    assert!(open(&path), "{name}: the undamaged file opens");
    for seed in 1..=rounds {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        std::fs::write(&path, damaged(good, &mut dice)).unwrap();
        let start = Instant::now();
        let run = std::panic::AssertUnwindSafe(|| {
            open(&path);
        });
        assert!(
            std::panic::catch_unwind(run).is_ok(),
            "{name}: panic with seed {seed}"
        );
        let took = start.elapsed();
        assert!(
            took < Duration::from_secs(5),
            "{name}: seed {seed} took {took:?}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

fn open_audio(path: &Path) -> bool {
    let _ = file::decoded_size(path);
    let _ = file::decode_start(path, 0.1);
    let Ok(audio) = file::decode_file(path) else {
        return false;
    };
    file::resample(audio, 48_000).is_ok()
}

fn data(name: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    std::fs::read(dir.join(name)).unwrap()
}

fn wav() -> Vec<u8> {
    let dir = folder("good-wav");
    let wave = |i: usize| (i as f32 * 0.05).sin() * 0.5;
    let audio = AudioData {
        sample_rate: 44_100,
        channels: vec![(0..3_000).map(wave).collect(); 2],
    };
    file::write_wav(&audio, &dir.join("a.wav")).unwrap();
    let bytes = std::fs::read(dir.join("a.wav")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    bytes
}

#[test]
fn damaged_audio_files() {
    survives("a.wav", &wav(), open_audio);
    for name in ["tone.aac", "tone_aac.m4a", "tone_alac.m4a"] {
        survives(name, &data(name), open_audio);
    }
}

#[test]
fn damaged_midi_files() {
    let note = |i: i64| midi::SmfNote {
        start: i * 240,
        length: 200,
        key: 60 + i as u8,
        velocity: 100,
        channel: (i % 2) as u8,
    };
    let track = midi::SmfTrack {
        name: "Lead".into(),
        notes: (0..16).map(note).collect(),
        cc: vec![midi::SmfCc {
            tick: 10,
            controller: 1,
            value: 64,
            channel: 0,
        }],
        lyrics: vec![(0, "la".into())],
    };
    let dir = folder("good-midi");
    let path = dir.join("a.mid");
    midi::write_smf(&path, &TempoMap::constant(128.0), &[track.clone(), track]).unwrap();
    let good = std::fs::read(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    survives("a.mid", &good, |p| midi::read_smf(p).is_ok());
}

#[test]
fn damaged_sfz_files() {
    let good = b"<control> default_path=samples/ note_offset=2 #define $K 60\n\
        <global> ampeg_release=0.3 volume=-3\n<group> lovel=1 hivel=90 seq_length=2\n\
        <region> sample=a.wav key=$K tune=12 offset=100 loop_mode=loop_continuous loop_start=1\n\
        <region> sample=b $K.wav lokey=c4 hikey=g#5 pitch_keycenter=e4 cutoff=900 group=1 off_by=2";
    survives("a.sfz", good, |p| sfz::read_sfz(p).is_ok());
}

#[test]
fn damaged_soundfonts() {
    survives("a.sf2", &soundfont(), |p| {
        let Ok(bank) = sf2::SoundFont::open(p) else {
            return false;
        };
        let mut played = false;
        for preset in bank.presets() {
            for zone in bank.zones(preset.bank, preset.program).unwrap_or_default() {
                let _ = bank.sample_frames(zone.sample);
                played |= bank.sample(p, zone.sample).is_ok();
            }
        }
        played
    });
}

/// One preset with one instrument and one looped recording.
fn soundfont() -> Vec<u8> {
    let chunk = |id: &[u8; 4], body: &[u8]| {
        let mut v = id.to_vec();
        v.extend((body.len() as u32).to_le_bytes());
        v.extend(body);
        v
    };
    let name = |n: &str| {
        let mut v = n.as_bytes().to_vec();
        v.resize(20, 0);
        v
    };
    let words = |w: &[u16]| w.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let list =
        |kind: &[u8; 4], parts: &[Vec<u8>]| chunk(b"LIST", &[&kind[..], &parts.concat()].concat());
    let phdr = [
        name("Test"),
        words(&[5, 0, 0]),
        vec![0; 12],
        name("EOP"),
        words(&[0, 0, 1]),
        vec![0; 12],
    ]
    .concat();
    let inst = [name("Inst"), words(&[0]), name("EOI"), words(&[1])].concat();
    let sample = |n: &str, at: [u32; 5]| {
        let places: Vec<u8> = at.iter().flat_map(|x| x.to_le_bytes()).collect();
        [name(n), places, vec![60, 0], words(&[0, 1])].concat()
    };
    let shdr = [
        sample("A", [0, 200, 20, 180, 22_050]),
        sample("EOS", [0; 5]),
    ]
    .concat();
    let sound = words(&(0..260).map(|i| i * 100).collect::<Vec<u16>>());
    let body = [
        b"sfbk".to_vec(),
        list(b"INFO", &[chunk(b"ifil", &[2, 0, 1, 0])]),
        list(b"sdta", &[chunk(b"smpl", &sound)]),
        list(
            b"pdta",
            &[
                chunk(b"phdr", &phdr),
                chunk(b"pbag", &words(&[0, 0, 1, 0])),
                chunk(b"pmod", &[0; 10]),
                // Operator 41: the instrument.
                chunk(b"pgen", &words(&[41, 0, 0, 0])),
                chunk(b"inst", &inst),
                chunk(b"ibag", &words(&[0, 0, 3, 0])),
                chunk(b"imod", &[0; 10]),
                // Looped (54), root key 72 (58), recording (53).
                chunk(b"igen", &words(&[54, 1, 58, 72, 53, 0, 0, 0])),
                chunk(b"shdr", &shdr),
            ],
        ),
    ];
    chunk(b"RIFF", &body.concat())
}
