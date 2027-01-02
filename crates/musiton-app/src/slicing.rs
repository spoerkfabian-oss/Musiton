//! Slicing: an audio clip is cut at its hits into the pads of a drum rack or the keys of
//! a sampler, with a MIDI clip that plays it as before.

use std::path::Path;

use musiton_core::audio::AudioData;
use musiton_core::ids::{AssetId, ClipId, DeviceId, TrackId};
use musiton_core::{TempoMap, Tick};
use musiton_devices::drum_rack;
use musiton_dsp::analysis::onset::{Onsets, RATE};
use musiton_project::{
    Asset, AudioClip, Clip, DeviceKind, DeviceSlot, Edit, MidiClip, Note, SampleZone, Track,
    TrackKind,
};
use musiton_ui::SliceTo;

use super::clip_tools::{free_name, render};
use super::*;

/// First key of the slices (pad 1 of a drum rack).
const FIRST_KEY: u8 = drum_rack::FIRST_KEY;
/// Most slices of a sampler (up to key 99).
const MOST_KEYS: usize = 64;
/// Around the reported time of a hit (seconds) its attack is searched.
const AROUND: (f64, f64) = (0.012, 0.015);
/// Time between a cut and the attack after it (seconds): none of the attack is lost, and a
/// note set on the beat still sounds on it.
const LEAD: f64 = 0.0015;

impl App {
    /// Cuts the audio clip `clip` at its hits. The slices go onto a new track under
    /// `track`; the clip is muted. Returns the new track and the number of slices.
    pub(crate) fn slice_clip(
        &mut self,
        track: TrackId,
        clip: ClipId,
        to: SliceTo,
    ) -> Result<(TrackId, usize), String> {
        let p = &self.doc.project;
        let index = p.track_index(track).ok_or("The track is gone.")?;
        let source = p.track(track).ok_or("The track is gone.")?.clone();
        let Some(Clip::Audio(a)) = source.clips.iter().find(|c| c.id() == clip).cloned() else {
            return Err("Only audio clips can be sliced.".into());
        };
        let rate = self
            .output
            .as_ref()
            .map_or(p.sample_rate, |(_, e)| e.sample_rate() as u32);
        let player = engine_graph::player_clip(&a, &p.tempo, &self.assets, rate)
            .ok_or("Wait until the clip is loaded (and warped), then try again.")?;
        let end = Tick(a.start.0 + a.length.0);
        let audio = render(vec![player], &p.tempo, rate, a.start, end);
        let most = match to {
            SliceTo::DrumRack => drum_rack::PADS,
            SliceTo::Sampler => MOST_KEYS,
        };
        let cuts = cuts(&audio, &p.tempo, a.start, end, most);
        if cuts.is_empty() {
            return Err("The clip is silent: there is nothing to slice.".into());
        }
        let stem = p.assets.iter().find(|x| x.id == a.asset);
        let stem = stem.and_then(|x| Path::new(&x.file).file_stem());
        let stem = stem.map_or("Loop".to_owned(), |s| s.to_string_lossy().into_owned());
        let tempo = p.tempo.clone();
        let Some(dir) = self.audio_dir() else {
            return Err("The song must be saved first.".into());
        };

        let mut edits = Vec::new();
        let mut zones = Vec::new();
        let (mut files, mut sounds) = (Vec::new(), Vec::new());
        let first = tempo.tick_to_sample(a.start.0 as f64, f64::from(rate));
        let frame = |t: Tick| {
            let at = tempo.tick_to_sample(t.0 as f64, f64::from(rate));
            (at.round() - first.round()).max(0.0) as usize
        };
        for (i, &from) in cuts.iter().enumerate() {
            let till = cuts.get(i + 1).copied().unwrap_or(end);
            let part = part(&audio, frame(from), frame(till));
            let name = free_name(&dir, &format!("Slice {} {stem}", i + 1));
            let file = dir.join(&name);
            let written = musiton_io::file::write_wav(&part, &file);
            files.push(file);
            if let Err(e) = written {
                remove_files(&files);
                return Err(format!("Writing the slices failed: {e}"));
            }
            let asset = AssetId(self.doc.project.alloc_id());
            sounds.push((asset, part));
            zones.push(SampleZone::new(FIRST_KEY + i as u8, asset));
            edits.push(Edit::AddAsset(Some(Asset {
                id: asset,
                file: format!("audio/{name}"),
            })));
        }
        let p = &mut self.doc.project;
        let ids = [p.alloc_id(), p.alloc_id(), p.alloc_id()];
        let new = sliced_track(&source, &a, &cuts, zones, to, ids);
        let id = new.id;
        edits.push(Edit::AddTrack {
            index: index + 1,
            track: Some(new),
        });
        edits.push(Edit::ReplaceClip {
            track,
            clip: Clip::Audio(AudioClip { muted: true, ..a }),
        });
        if let Err(e) = self.doc.perform(Edit::Batch(edits), false) {
            remove_files(&files);
            return Err(format!("Slicing failed: {e}"));
        }
        for (asset, part) in sounds {
            self.assets.insert(asset, part);
        }
        self.arrange.selected = Some(id);
        self.set_status(format!(
            "Sliced into {} parts on a new track; the original clip is muted",
            cuts.len()
        ));
        Ok((id, cuts.len()))
    }
}

/// Removes the parts of a slicing that failed (their names were new).
fn remove_files(files: &[std::path::PathBuf]) {
    for file in files {
        if let Err(e) = std::fs::remove_file(file) {
            tracing::warn!("cannot remove {}: {e}", file.display());
        }
    }
}

/// Where the slices of `audio`, which plays from `start` to `end`, begin: the start of
/// the clip and its hits (at most `most` in all, the strongest). Cuts lie on ticks, so the
/// notes start exactly where the slices were taken. Empty for silence.
fn cuts(audio: &AudioData, tempo: &TempoMap, start: Tick, end: Tick, most: usize) -> Vec<Tick> {
    let sr = f64::from(audio.sample_rate.max(1));
    let mono = mono(audio);
    let hits = Onsets::find(&mono, sr as f32);
    if hits.strength.is_empty() {
        return Vec::new();
    }
    let first = tempo.tick_to_sample(start.0 as f64, sr);
    let mut found: Vec<(Tick, f32)> = Vec::new();
    for &t in &hits.times {
        let at = attack(&mono, f64::from(t), sr) - LEAD * sr;
        let best = tempo.sample_to_tick(first + at.max(0.0), sr) as i64;
        // A hit right at the start belongs to the first slice.
        if f64::from(t) > 0.03 && best > start.0 && best < end.0 {
            let strength = hits.strength.get((t * RATE) as usize).copied();
            found.push((Tick(best), strength.unwrap_or(0.0)));
        }
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.truncate(most.saturating_sub(1));
    let mut out: Vec<Tick> = found.into_iter().map(|(t, _)| t).collect();
    out.push(start);
    out.sort_unstable();
    out.dedup();
    out
}

/// `audio` in one channel.
pub(crate) fn mono(audio: &AudioData) -> Vec<f32> {
    let n = audio.channels.len().max(1) as f32;
    let channels = &audio.channels;
    (0..audio.frames())
        .map(|i| channels.iter().filter_map(|c| c.get(i)).sum::<f32>() / n)
        .collect()
}

/// The times (seconds, in order) at which the hits of `audio` begin.
pub(crate) fn hits(audio: &AudioData) -> Vec<f64> {
    let sr = f64::from(audio.sample_rate.max(1));
    let mono = mono(audio);
    let found = Onsets::find(&mono, sr as f32).times;
    let mut out: Vec<f64> = found
        .iter()
        .map(|t| attack(&mono, f64::from(*t), sr) / sr)
        .collect();
    out.sort_by(f64::total_cmp);
    // Two reports of the same attack.
    out.dedup_by(|b, a| *b - *a < 0.01);
    out
}

/// The frame where the hit reported at `t` seconds begins to be loud.
fn attack(x: &[f32], t: f64, sr: f64) -> f64 {
    let frame = |secs: f64| (secs.max(0.0) * sr) as usize;
    let from = frame(t - AROUND.0);
    let near = x.get(from..frame(t + AROUND.1).min(x.len()));
    let near = near.unwrap_or(&[]);
    let peak = |x: &[f32]| x.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    // Louder than what still sounds from before, and a part of the hit's own level.
    let ringing = peak(near.get(..frame(0.003)).unwrap_or(&[]));
    let level = (0.15 * peak(near)).max(1.2 * ringing);
    let i = near.iter().position(|v| v.abs() > level);
    i.map_or(t * sr, |i| (from + i) as f64)
}

/// Frames `from` to `to` of `audio`.
fn part(audio: &AudioData, from: usize, to: usize) -> AudioData {
    let to = to.min(audio.frames());
    let cut = |c: &Vec<f32>| c.get(from.min(to)..to).unwrap_or(&[]).to_vec();
    AudioData {
        sample_rate: audio.sample_rate,
        channels: audio.channels.iter().map(cut).collect(),
    }
}

/// The track that plays the slices `zones`, which start at `cuts`, like the clip `a` of
/// `source` did. `ids`: of the track, its device and its clip.
fn sliced_track(
    source: &Track,
    a: &AudioClip,
    cuts: &[Tick],
    zones: Vec<SampleZone>,
    to: SliceTo,
    ids: [u64; 3],
) -> Track {
    let end = a.start.0 + a.length.0;
    let next = cuts.iter().skip(1).map(|t| t.0).chain([end]);
    let notes = zones.iter().zip(cuts.iter().zip(next));
    let notes = notes.map(|(z, (from, till))| Note {
        pitch: z.key,
        velocity: 127,
        start: Tick(from.0 - a.start.0),
        length: Tick((till - from.0).max(1)),
        channel: 0,
        lyric: Default::default(),
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    });
    let notes = notes.collect();
    let mut strip = source.strip.clone();
    let (type_id, params) = match to {
        SliceTo::DrumRack => {
            // The rack plays a full pad 6 dB quieter than its file.
            strip.gain_db = (strip.gain_db + 20.0 * 2.0_f32.log10()).min(6.0);
            (musiton_devices::DRUM_RACK, rack_params(zones.len()))
        }
        SliceTo::Sampler => {
            use musiton_devices::sampler::id;
            let params = vec![(id::VELOCITY, 1.0), (id::VOLUME, 1.0), (id::DRUM, 1.0)];
            (musiton_devices::SAMPLER, params)
        }
    };
    let device = DeviceSlot {
        kind: DeviceKind::Builtin {
            type_id: type_id.to_owned(),
            params,
            samples: zones,
            sfz: None,
        },
        ..DeviceSlot::builtin(DeviceId(ids[1]), type_id)
    };
    Track {
        id: TrackId(ids[0]),
        name: format!("{} slices", source.name),
        kind: TrackKind::Instrument,
        color: source.color,
        strip,
        output: source.output,
        parent: source.parent,
        devices: vec![device],
        clips: vec![Clip::Midi(MidiClip {
            id: ClipId(ids[2]),
            start: a.start,
            length: a.length,
            notes,
            cc: Vec::new(),
            link: None,
            accompany: None,
        })],
        ..Track::default()
    }
}

/// A rack whose first `used` pads play their files unchanged and cut each other off, like
/// the parts of one loop do; the others are off.
fn rack_params(used: usize) -> Vec<(u64, f32)> {
    use drum_rack::{id, kit, sound, Pad, PADS};
    let mut pads = [Pad {
        sound: sound::OFF,
        level: 1.0,
        pan: 0.0,
        tune: 0.0,
        decay: 1.0,
        choke: 1,
    }; PADS];
    for pad in pads.iter_mut().take(used) {
        pad.sound = sound::SAMPLE;
    }
    let mut params = kit(pads).to_vec();
    params.push((id::VOLUME, 1.0));
    params
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_app::assets::AssetStore;
    use musiton_project::Project;
    use std::sync::atomic::AtomicBool;

    const RATE_HZ: u32 = 48_000;

    /// Two bars at 120 BPM: a decaying tone on every eighth, every other one softer.
    fn beat() -> AudioData {
        let mut x = vec![0.0_f32; 4 * RATE_HZ as usize];
        for hit in 0..16 {
            let at = hit * RATE_HZ as usize / 4 + 480;
            let (gain, hz) = if hit % 2 == 0 {
                (0.8, 90.0)
            } else {
                (0.3, 900.0)
            };
            for (i, v) in x.iter_mut().skip(at).take(11_000).enumerate() {
                let t = i as f32 / RATE_HZ as f32;
                *v += gain * (-t * 30.0).exp() * (t * hz * std::f32::consts::TAU).sin();
            }
        }
        AudioData {
            sample_rate: RATE_HZ,
            channels: vec![x.clone(), x],
        }
    }

    fn song() -> (Project, AudioClip) {
        let clip = AudioClip {
            id: ClipId(3),
            asset: AssetId(2),
            start: Tick(3840),
            length: Tick(8 * 960),
            ..AudioClip::default()
        };
        let mut p = Project {
            sample_rate: RATE_HZ,
            metronome: false,
            next_id: 50,
            ..Project::default()
        };
        p.tempo = TempoMap::constant(120.0);
        p.tracks.push(Track {
            id: TrackId(1),
            name: "Beat".into(),
            clips: vec![Clip::Audio(clip.clone())],
            ..Track::default()
        });
        (p, clip)
    }

    #[test]
    fn every_hit_starts_a_slice_and_the_strongest_stay() {
        let tempo = TempoMap::constant(120.0);
        let (start, end) = (Tick(3840), Tick(3840 + 8 * 960));
        let all = cuts(&beat(), &tempo, start, end, 64);
        assert_eq!(all.len(), 16, "{all:?}");
        for (i, t) in all.iter().enumerate().skip(1) {
            // Hits lie 10 ms (19 ticks) after the eighths; a cut comes just before.
            let late = t.0 - start.0 - i as i64 * 480;
            assert!((14..=19).contains(&late), "cut {i}: {late}");
        }
        let few = cuts(&beat(), &tempo, start, end, 4);
        assert_eq!(few.len(), 4);
        assert!(few.iter().all(|t| all.contains(t)) && few[0] == start);
        let silence = AudioData {
            sample_rate: RATE_HZ,
            channels: vec![vec![0.0; 48_000]],
        };
        assert!(cuts(&silence, &tempo, start, end, 16).is_empty());
    }

    #[test]
    fn the_slices_play_like_the_loop() {
        let (mut p, clip) = song();
        let audio = beat();
        let mut assets = AssetStore::default();
        assets.insert(AssetId(2), audio.clone());
        let go = AtomicBool::new(false);
        let plugins = engine_graph::PluginNodes::default();
        let play = |p: &Project, assets: &AssetStore| {
            let (from, frames) = (2 * RATE_HZ as u64, 4 * RATE_HZ as usize);
            export::render_project(p, assets, &plugins, from, frames, &|_| (), &go).unwrap()
        };
        let before = play(&p, &assets);
        let end = Tick(clip.start.0 + clip.length.0);
        let cuts = cuts(&audio, &p.tempo, clip.start, end, 16);
        let frame = |t: Tick| ((t.0 - clip.start.0) * 25) as usize;
        let mut zones = Vec::new();
        for (i, from) in cuts.iter().enumerate() {
            let till = cuts.get(i + 1).copied().unwrap_or(end);
            let asset = AssetId(10 + i as u64);
            assets.insert(asset, part(&audio, frame(*from), frame(till)));
            zones.push(SampleZone::new(FIRST_KEY + i as u8, asset));
        }
        let source = p.tracks[0].clone();
        for to in [SliceTo::DrumRack, SliceTo::Sampler] {
            let ids = [70, 71, 72];
            p.tracks = vec![sliced_track(&source, &clip, &cuts, zones.clone(), to, ids)];
            let after = play(&p, &assets);
            let pairs = before[0].iter().zip(&after[0]);
            let worst = pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            let peak = before[0].iter().fold(0.0_f32, |m, v| m.max(v.abs()));
            assert!(
                peak > 0.2 && worst < 0.03 * peak,
                "{to:?}: {worst} of {peak}"
            );
        }
    }
}
