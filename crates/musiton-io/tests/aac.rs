//! M4A and AAC files: they decode, and the sound sits where it was before encoding.

use std::path::{Path, PathBuf};

use musiton_io::file::{decode_file, decode_start, is_audio_file};

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

/// First and last frame louder than a tenth, and the number of frames.
fn tone(name: &str) -> (f64, f64, usize) {
    let path = data(name);
    assert!(is_audio_file(&path), "{name}");
    let audio = decode_file(&path).unwrap();
    assert_eq!(
        (audio.sample_rate, audio.num_channels()),
        (44_100, 2),
        "{name}"
    );
    let left = &audio.channels[0];
    let loud = |s: &f32| s.abs() > 0.1;
    let first = left.iter().position(loud).unwrap() as f64 / 44_100.0;
    let last = left.iter().rposition(loud).unwrap() as f64 / 44_100.0;
    (first, last, audio.frames())
}

#[test]
fn m4a_files_start_on_the_sample() {
    for name in ["tone_alac.m4a", "tone_aac.m4a"] {
        let (first, last, frames) = tone(name);
        assert!((first - 0.2).abs() < 0.0005, "{name}: {first}");
        assert!((last - 0.3).abs() < 0.0005, "{name}: {last}");
        assert_eq!(frames, 22_050, "{name}");
    }
    // The first 0.25 seconds are the same sound.
    let path = data("tone_aac.m4a");
    let (start, all) = decode_start(&path, 0.25).unwrap();
    assert!(!all);
    let whole = decode_file(&path).unwrap();
    assert_eq!(start.channels[0], whole.channels[0][..11_025]);
}

#[test]
fn bare_aac_streams_decode() {
    // They do not say how much silence the encoder added: 1024 samples here.
    let (first, _, _) = tone("tone.aac");
    assert!((first - 0.2 - 1024.0 / 44_100.0).abs() < 0.0005, "{first}");
    assert!(is_audio_file(Path::new("Song.M4A")));
}
