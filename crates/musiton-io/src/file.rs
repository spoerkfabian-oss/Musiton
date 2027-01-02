//! Audio files: decode (WAV, AIFF, FLAC, MP3, OGG, AAC via symphonia), resample (rubato), write WAV.

use std::path::{Path, PathBuf};

use musiton_core::audio::AudioData;
use rubato::Resampler;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// File extensions offered for import.
pub const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "flac", "mp3", "ogg", "aif", "aiff", "m4a", "aac"];

/// Errors reading, converting or writing audio files.
#[derive(Debug, thiserror::Error)]
pub enum AudioFileError {
    /// File system error.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The file could not be decoded.
    #[error("cannot read audio file: {0}")]
    Decode(String),
    /// Resampling failed.
    #[error("sample rate conversion failed: {0}")]
    Resample(String),
    /// Writing the WAV file failed.
    #[error("cannot write audio file: {0}")]
    Write(String),
}

/// `true` if `path` has an importable audio extension.
pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Runs `read`. The libraries that read the formats stumble over some damaged files; that is
/// an error like any other and must not end the thread that reads.
fn guarded<T>(read: impl FnOnce() -> Result<T, AudioFileError>) -> Result<T, AudioFileError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err(AudioFileError::Decode("the file is damaged".into())))
}

/// Decodes a whole audio file into memory.
pub fn decode_file(path: &Path) -> Result<AudioData, AudioFileError> {
    guarded(|| decode(path, None)).map(|(audio, _)| audio)
}

/// Bytes of memory the decoded file takes, from its header alone (`None`: it does not say).
pub fn decoded_size(path: &Path) -> Option<u64> {
    guarded(|| Ok(size_in_header(path))).ok()?
}

fn size_in_header(path: &Path) -> Option<u64> {
    let file = musiton_core::files::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(path.extension()?.to_str()?);
    let format = symphonia::default::get_probe()
        .probe(&hint, mss, Default::default(), Default::default())
        .ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let channels = track.codec_params.as_ref()?.audio()?.channels.as_ref()?;
    let frame = channels.count() as u64 * size_of::<f32>() as u64;
    track.num_frames?.checked_mul(frame)
}

/// Largest sample of a file that is believed (+60 dB).
const LOUDEST: f32 = 1_000.0;
/// Sample rates of real files. Damaged ones claim others, and converting from billions of
/// samples a second takes minutes.
const RATES: std::ops::RangeInclusive<u32> = 1_000..=1_000_000;

/// Decodes only the first `seconds` of a file; also says whether that is all of it.
pub fn decode_start(path: &Path, seconds: f64) -> Result<(AudioData, bool), AudioFileError> {
    guarded(|| decode(path, Some(seconds)))
}

fn decode(path: &Path, seconds: Option<f64>) -> Result<(AudioData, bool), AudioFileError> {
    let file = musiton_core::files::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let dec = |e: SymError| AudioFileError::Decode(e.to_string());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(dec)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioFileError::Decode("no audio track".into()))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| AudioFileError::Decode("no audio parameters".into()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(dec)?;
    let track_id = track.id;
    let span = crate::mp4::sound_span(path);

    let mut out = AudioData::default();
    let mut interleaved: Vec<f32> = Vec::new();
    // Frames wanted, and frames to decode for them.
    let (mut wanted, mut limit) = (usize::MAX, usize::MAX);
    loop {
        if out.frames() > limit {
            cut_to_span(&mut out, span);
            for c in &mut out.channels {
                c.truncate(wanted);
            }
            return Ok((out, false));
        }
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // Some formats (e.g. FLAC) report the end of the file as an I/O error.
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(dec(e)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(dec(e)),
        };
        let spec = buf.spec();
        let ch = spec.channels().count().max(1);
        if out.channels.is_empty() {
            if !RATES.contains(&spec.rate()) {
                let text = format!("impossible sample rate {} Hz", spec.rate());
                return Err(AudioFileError::Decode(text));
            }
            out.sample_rate = spec.rate();
            out.channels = vec![Vec::new(); ch];
            if let Some(s) = seconds {
                wanted = (s * f64::from(spec.rate())) as usize;
                limit = wanted.saturating_add(span.map_or(0, |s| s.frames(spec.rate()).0));
            }
        }
        interleaved.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut interleaved);
        if !fits(out.frames(), ch) {
            return Err(AudioFileError::Decode(
                "it is longer than Musiton can hold in memory (about 3 hours)".into(),
            ));
        }
        for frame in interleaved.chunks_exact(ch) {
            for (dst, &s) in out.channels.iter_mut().zip(frame) {
                dst.push(sane(s));
            }
        }
    }
    cut_to_span(&mut out, span);
    if out.frames() == 0 {
        return Err(AudioFileError::Decode("file contains no audio".into()));
    }
    Ok((out, true))
}

/// Whether a decoded file of `frames` still fits into memory (4 GB, three hours of stereo).
/// A small file can hold days of silence, and a full memory ends the whole program.
fn fits(frames: usize, channels: usize) -> bool {
    frames.saturating_mul(channels) < 1 << 30
}

/// A sample as it may be played. Damaged files hold some that are no number or beyond
/// anything a recording has; one of them would silence effects and stop the resampler.
fn sane(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-LOUDEST, LOUDEST)
    } else {
        0.0
    }
}

/// Cuts off what an encoder added around the sound.
fn cut_to_span(audio: &mut AudioData, span: Option<crate::mp4::Span>) {
    let Some((start, length)) = span.map(|s| s.frames(audio.sample_rate)) else {
        return;
    };
    for c in &mut audio.channels {
        c.drain(..start.min(c.len()));
        c.truncate(length);
    }
}

/// Converts `audio` to `target_rate` (high-quality FFT resampler). No-op if equal.
pub fn resample(audio: AudioData, target_rate: u32) -> Result<AudioData, AudioFileError> {
    if audio.sample_rate == target_rate || audio.frames() == 0 {
        return Ok(audio);
    }
    let err = |e: &dyn std::fmt::Display| AudioFileError::Resample(e.to_string());
    let channels = audio.num_channels();
    let frames = audio.frames();
    let mut rs = rubato::Fft::<f32>::new(
        audio.sample_rate as usize,
        target_rate as usize,
        1024,
        channels,
        rubato::FixedSync::Both,
    )
    .map_err(|e| err(&e))?;
    let out_len = rs.process_all_needed_output_len(frames);
    let mut out = vec![vec![0.0_f32; out_len]; channels];
    let input =
        audioadapter_buffers::direct::SequentialSliceOfVecs::new(&audio.channels, channels, frames)
            .map_err(|e| err(&e))?;
    let mut output =
        audioadapter_buffers::direct::SequentialSliceOfVecs::new_mut(&mut out, channels, out_len)
            .map_err(|e| err(&e))?;
    let (_, produced) = rs
        .process_all_into_buffer(&input, &mut output, frames, None)
        .map_err(|e| err(&e))?;
    for ch in &mut out {
        ch.truncate(produced);
    }
    Ok(AudioData {
        sample_rate: target_rate,
        channels: out,
    })
}

/// Writes `audio` as a 32-bit float WAV file.
pub fn write_wav(audio: &AudioData, path: &Path) -> Result<(), AudioFileError> {
    let err = |e: hound::Error| AudioFileError::Write(e.to_string());
    let spec = hound::WavSpec {
        channels: audio.num_channels() as u16,
        sample_rate: audio.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(err)?;
    for i in 0..audio.frames() {
        for ch in &audio.channels {
            w.write_sample(ch.get(i).copied().unwrap_or(0.0))
                .map_err(err)?;
        }
    }
    w.finalize().map_err(err)
}

/// An audio file copied into a project.
#[derive(Debug)]
pub struct Imported {
    /// Path relative to the project folder, e.g. `audio/kick.wav`.
    pub rel_path: String,
    /// The audio at the project rate.
    pub audio: AudioData,
}

/// Decodes `src`, converts it to `project_rate` and stores it as WAV in `<project_dir>/audio/`
/// (a free file name is chosen if the name is taken).
pub fn import_audio(
    src: &Path,
    project_dir: &Path,
    project_rate: u32,
) -> Result<Imported, AudioFileError> {
    let stem = src
        .file_stem()
        .map_or("audio".to_owned(), |s| s.to_string_lossy().into_owned());
    store_audio(decode_file(src)?, &stem, project_dir, project_rate)
}

/// Converts `audio` to `project_rate` and stores it as `<project_dir>/audio/<stem>.wav`
/// (a free file name is chosen if the name is taken).
pub fn store_audio(
    audio: AudioData,
    stem: &str,
    project_dir: &Path,
    project_rate: u32,
) -> Result<Imported, AudioFileError> {
    let audio = resample(audio, project_rate)?;
    let dir = project_dir.join("audio");
    std::fs::create_dir_all(&dir)?;
    let target = reserve_name(&dir, stem)?;
    if let Err(e) = write_wav(&audio, &target) {
        let _ = std::fs::remove_file(&target);
        return Err(e);
    }
    let file = target
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok(Imported {
        rel_path: format!("audio/{file}"),
        audio,
    })
}

/// Creates an empty file `<stem>.wav` (or `<stem>-2.wav`, … if the name is taken), so that
/// two imports or recordings at the same time never get the same one.
pub(crate) fn reserve_name(dir: &Path, stem: &str) -> std::io::Result<PathBuf> {
    // The name comes from a track or a file somebody else made.
    let stem = musiton_core::files::name_for(stem);
    let mut path = dir.join(format!("{stem}.wav"));
    let mut next = 2u32;
    loop {
        match std::fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            // Windows says "access denied" for a folder or a file about to be deleted.
            Err(_) if path.exists() => {}
            Err(e) => return Err(e),
        }
        path = dir.join(format!("{stem}-{next}.wav"));
        next += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("musiton-io-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_track_name_never_leads_out_of_the_song() {
        let base = std::env::temp_dir().join(format!("musiton-names-{}", std::process::id()));
        let song = base.join("a/song");
        let audio = || AudioData {
            sample_rate: 48_000,
            channels: vec![vec![0.1; 64]],
        };
        for name in ["../../out", "Kick/Snare", "/tmp/x", &"x".repeat(400)] {
            let done = store_audio(audio(), name, &song, 48_000).unwrap();
            assert!(song.join(&done.rel_path).is_file());
        }
        assert_eq!(std::fs::read_dir(song.join("audio")).unwrap().count(), 4);
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn three_hours_of_stereo_fit_and_days_do_not() {
        let hour = 48_000 * 3600;
        assert!(fits(3 * hour, 2));
        assert!(!fits(48 * hour, 1) && !fits(usize::MAX, 8));
    }

    #[test]
    fn imports_at_the_same_time_get_their_own_files() {
        let dir = tmp("same-name");
        let stored: Vec<String> = std::thread::scope(|s| {
            let jobs: Vec<_> = (1..=8)
                .map(|i| {
                    let dir = &dir;
                    s.spawn(move || {
                        let audio = AudioData {
                            sample_rate: 48_000,
                            channels: vec![vec![i as f32 / 10.0; 1000]],
                        };
                        store_audio(audio, "kick", dir, 48_000).unwrap()
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|j| {
                    let done = j.join().unwrap();
                    let back = decode_file(&dir.join(&done.rel_path)).unwrap();
                    assert_eq!(back.channels, done.audio.channels);
                    done.rel_path
                })
                .collect()
        });
        let mut names = stored;
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sine(rate: u32, secs: f32, hz: f32) -> AudioData {
        let n = (rate as f32 * secs) as usize;
        let s: Vec<f32> = (0..n)
            .map(|i| 0.5 * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin())
            .collect();
        AudioData {
            sample_rate: rate,
            channels: vec![s.clone(), s],
        }
    }

    fn crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn i16_wav_decodes() {
        let dir = tmp("i16");
        let path = dir.join("t.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..1000 {
            w.write_sample(if i < 500 { 16_384i16 } else { -16_384 })
                .unwrap();
        }
        w.finalize().unwrap();
        let a = decode_file(&path).unwrap();
        assert_eq!(
            (a.sample_rate, a.num_channels(), a.frames()),
            (44_100, 1, 1000)
        );
        assert!((a.channel(0)[10] - 0.5).abs() < 1e-3);
        assert!((a.channel(0)[900] + 0.5).abs() < 1e-3);
    }

    #[test]
    fn import_resamples_and_copies_into_project() {
        let dir = tmp("import");
        let src = dir.join("tone.wav");
        write_wav(&sine(44_100, 1.0, 441.0), &src).unwrap();
        let project = dir.join("Song");
        let a = import_audio(&src, &project, 48_000).unwrap();
        assert_eq!(a.rel_path, "audio/tone.wav");
        assert_eq!(a.audio.sample_rate, 48_000);
        assert!(
            (a.audio.frames() as i64 - 48_000).abs() <= 2,
            "{}",
            a.audio.frames()
        );
        assert!((439..=442).contains(&crossings(a.audio.channel(0))));
        let peak = a.audio.channel(1)[1000..47_000]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.01, "peak {peak}");
        let back = decode_file(&project.join(&a.rel_path)).unwrap();
        assert_eq!(back, a.audio);
        // Same name again gets a new file.
        assert_eq!(
            import_audio(&src, &project, 48_000).unwrap().rel_path,
            "audio/tone-2.wav"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_start_of_a_file_can_be_decoded() {
        let dir = tmp("start");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        write_wav(&sine(48_000, 1.0, 440.0), &path).unwrap();
        let all = decode_file(&path).unwrap();
        let (start, whole) = decode_start(&path, 0.25).unwrap();
        assert_eq!((start.frames(), whole), (12_000, false));
        assert_eq!(start.channels[0], all.channels[0][..12_000]);
        let (rest, whole) = decode_start(&path, 5.0).unwrap();
        assert_eq!((rest.frames(), whole), (48_000, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let dir = tmp("garbage");
        let path = dir.join("x.wav");
        std::fs::write(&path, b"definitely not audio").unwrap();
        assert!(decode_file(&path).is_err());
        assert!(is_audio_file(Path::new("a/B.FLAC")));
        assert!(!is_audio_file(Path::new("a/b.txt")));
    }
}
