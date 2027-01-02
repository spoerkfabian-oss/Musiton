//! Songs somebody prepared to do harm: every template with absurd numbers, doubled and
//! missing parts. Opening, playing and exporting them must neither crash nor hang, and must
//! give sound that is a number. `MUSITON_ROUNDS` sets how many songs of each template are
//! tried, `MUSITON_HOSTILE_DIR` keeps them (to open them in the window).

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use musiton_app::assets::AssetStore;
use musiton_app::export::{render_project, song_end};
use musiton_app::{dawproject, musicxml, score_pdf, templates};
use musiton_project::score::{Score, ScoreOptions};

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

const ABSURD: [&str; 20] = [
    "0",
    "-1",
    "1",
    "2",
    "127",
    "255",
    "65535",
    "4294967295",
    "2147483647",
    "9223372036854775807",
    "-9223372036854775808",
    "18446744073709551615",
    "1e30",
    "-1e30",
    "1e-40",
    "NaN",
    "inf",
    "-inf",
    "None",
    "99999999999",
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

/// `good` with some numbers changed, and lines doubled or gone.
fn spoil(good: &str, places: &[(usize, usize)], d: &mut Dice) -> String {
    let mut text = good.to_owned();
    let mut picked: Vec<_> = (0..1 + d.below(12))
        .filter_map(|_| places.get(d.below(places.len())).copied())
        .collect();
    picked.sort_unstable();
    picked.dedup();
    for (a, b) in picked.into_iter().rev() {
        text.replace_range(a..b, ABSURD[d.below(ABSURD.len())]);
    }
    if d.below(4) == 0 {
        let mut lines: Vec<&str> = text.lines().collect();
        let at = d.below(lines.len());
        if d.below(2) == 0 {
            lines.insert(at, lines[at]);
        } else {
            lines.remove(at);
        }
        text = lines.join("\n");
    }
    text
}

/// Everything that happens to a song somebody opens, plays and passes on.
fn use_song(path: &Path) -> Result<bool, String> {
    let Ok((p, _)) = musiton_project::load_repaired(path) else {
        return Ok(false);
    };
    let sr = f64::from(p.sample_rate.max(1));
    let end = p.tempo.tick_to_sample(song_end(&p).0 as f64, sr);
    for from in [0, (end / 2.0) as u64] {
        let sound = render_project(
            &p,
            &AssetStore::default(),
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
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(t) = templates::TEMPLATES.get(n) else {
                    return;
                };
                let base = dir.join(format!("{n}.musiton"));
                musiton_project::save(&(t.build)(), &base).unwrap();
                let good = std::fs::read_to_string(&base).unwrap();
                let places = numbers(&good);
                for round in 0..rounds {
                    let mut d = Dice(((n * 100_003 + round) as u64 + 1) * 0x9E37_79B9_7F4A_7C15);
                    let path = dir.join(format!("{n}-{round}.musiton"));
                    std::fs::write(&path, spoil(&good, &places, &mut d)).unwrap();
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
    assert!(opened.into_inner() > templates::TEMPLATES.len() / 2);
    if keep.is_none() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
