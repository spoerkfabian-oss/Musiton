//! The `generate_notes` assistant command: reads the generator settings sent over MCP
//! (plain JSON, by name) into [`GenParams`] and builds the one undo step that fills a MIDI
//! clip with generated notes.

use musiton_core::ids::ClipId;
use musiton_core::scale::{Scale, SCALES};
use musiton_core::{Tick, PPQ};
use musiton_project::generate::{
    self, Context, Contour, EuclidVoice, GenParams, Generator, Mode, StackRhythm, Voicing,
    PROGRESSIONS, SEED_LENGTHS,
};
use musiton_project::{Clip, Edit, Project};
use serde_json::{json, Map, Value};

use crate::ai::{find_track, parse_pitch, Pitch, TrackRef};

/// Everything `generate_notes` was sent.
pub struct Request {
    /// The track.
    pub track: TrackRef,
    /// Clip id.
    pub clip: u64,
    /// Generator name (case-insensitive).
    pub generator: String,
    /// Random seed.
    pub seed: u64,
    /// "replace" (default) or "add".
    pub mode: Option<String>,
    /// Range start in beats from the clip start (default 0).
    pub from_beat: Option<f64>,
    /// Range end in beats (default the clip end).
    pub to_beat: Option<f64>,
    /// Key root ("A", "F#", "Bb"; default C).
    pub key: Option<String>,
    /// Scale name (default "Major").
    pub scale: Option<String>,
    /// Grid step ("1/16" default, "1/8", "1/4" …).
    pub step: Option<String>,
    /// Follow the chord lane (default true).
    pub follow_chords: bool,
    /// The generator's own settings.
    pub params: Value,
}

/// Fields of `params` read so far; anything else is an error (a typo must not pass).
struct Fields<'a> {
    map: Option<&'a Map<String, Value>>,
    used: Vec<&'static str>,
}

impl<'a> Fields<'a> {
    fn get(&mut self, key: &'static str) -> Option<&'a Value> {
        self.used.push(key);
        self.map.and_then(|m| m.get(key))
    }

    fn num(&mut self, key: &'static str, lo: f64, hi: f64) -> Result<Option<f64>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => {
                let x = v
                    .as_f64()
                    .ok_or_else(|| format!("{key} must be a number"))?;
                if !(lo..=hi).contains(&x) {
                    return Err(format!("{key} must be {lo}–{hi}"));
                }
                Ok(Some(x))
            }
        }
    }

    fn unit(&mut self, key: &'static str, into: &mut f32) -> Result<(), String> {
        if let Some(x) = self.num(key, 0.0, 1.0)? {
            *into = x as f32;
        }
        Ok(())
    }

    fn int(&mut self, key: &'static str, lo: u8, hi: u8, into: &mut u8) -> Result<(), String> {
        if let Some(x) = self.num(key, f64::from(lo), f64::from(hi))? {
            *into = x.round() as u8;
        }
        Ok(())
    }

    fn pitch(&mut self, key: &'static str, into: &mut u8) -> Result<(), String> {
        if let Some(v) = self.get(key) {
            *into = pitch_of(v)?;
        }
        Ok(())
    }

    fn flag(&mut self, key: &'static str, into: &mut bool) -> Result<(), String> {
        if let Some(v) = self.get(key) {
            *into = v
                .as_bool()
                .ok_or_else(|| format!("{key} must be true or false"))?;
        }
        Ok(())
    }

    /// Index of the name in `names`: the exact spelling first (progressions such as
    /// "I-vi-IV-V" and "i-VI-iv-V" differ only in case), else ignoring case.
    fn name(&mut self, key: &'static str, names: &[&str], into: &mut usize) -> Result<(), String> {
        if let Some(v) = self.get(key) {
            let s = v.as_str().ok_or_else(|| format!("{key} must be a name"))?;
            *into = names
                .iter()
                .position(|n| *n == s)
                .or_else(|| names.iter().position(|n| n.eq_ignore_ascii_case(s)))
                .ok_or_else(|| format!("unknown {key} {s:?}; use one of {}", names.join(", ")))?;
        }
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        let Some(map) = self.map else {
            return Ok(());
        };
        match map.keys().find(|k| !self.used.contains(&k.as_str())) {
            Some(k) => Err(format!(
                "unknown setting {k:?}; this generator takes {}",
                self.used.join(", ")
            )),
            None => Ok(()),
        }
    }
}

fn pitch_of(v: &Value) -> Result<u8, String> {
    let p: Pitch = serde_json::from_value(v.clone()).map_err(|_| format!("not a key: {v}"))?;
    parse_pitch(&p)
}

/// Note length as ticks from "1/16", "1/8", "1/8T" (triplet) …
pub fn length_of(s: &str) -> Result<i64, String> {
    let bad = || format!("not a note length: {s:?} (use 1/4, 1/8, 1/16, 1/8T …)");
    let name = s.trim();
    let straight = name.strip_suffix(['T', 't']);
    let (n, d) = straight.unwrap_or(name).split_once('/').ok_or_else(bad)?;
    let (n, d): (i64, i64) = (n.parse().map_err(|_| bad())?, d.parse().map_err(|_| bad())?);
    if !(1..=64).contains(&n) || !matches!(d, 1 | 2 | 4 | 8 | 16 | 32 | 64) {
        return Err(bad());
    }
    let ticks = PPQ * 4 * n / d;
    Ok(if straight.is_some() {
        ticks * 2 / 3
    } else {
        ticks
    })
}

/// The generator `name` with the settings in `params` over its defaults.
pub fn generator_of(name: &str, params: &Value) -> Result<Generator, String> {
    let index = Generator::NAMES
        .iter()
        .position(|n| n.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            format!(
                "unknown generator {name:?}; use one of {}",
                Generator::NAMES.join(", ")
            )
        })?;
    let mut g = Generator::by_index(index).ok_or("unknown generator")?;
    let map = match params {
        Value::Null => None,
        Value::Object(m) => Some(m),
        _ => return Err("params must be an object".into()),
    };
    let mut f = Fields {
        map,
        used: Vec::new(),
    };
    match &mut g {
        Generator::Rhythm(r) => {
            f.pitch("pitch", &mut r.pitch)?;
            f.unit("density", &mut r.density)?;
            f.unit("accent", &mut r.accent)?;
            f.unit("variation", &mut r.variation)?;
            f.unit("gate", &mut r.gate)?;
        }
        Generator::Euclid(e) => {
            if let Some(v) = f.get("voices") {
                let list = v.as_array().ok_or("voices must be a list")?;
                if list.len() > e.voices.len() {
                    return Err(format!("at most {} voices", e.voices.len()));
                }
                let defaults = e.voices;
                for (i, slot) in e.voices.iter_mut().enumerate() {
                    *slot = match list.get(i) {
                        None => EuclidVoice {
                            on: false,
                            ..defaults[i]
                        },
                        Some(v) => {
                            let mut voice = EuclidVoice {
                                on: true,
                                ..defaults[i]
                            };
                            let mut vf = Fields {
                                map: Some(v.as_object().ok_or("each voice must be an object")?),
                                used: Vec::new(),
                            };
                            vf.pitch("pitch", &mut voice.pitch)?;
                            vf.int("hits", 0, 32, &mut voice.hits)?;
                            vf.int("steps", 1, 32, &mut voice.steps)?;
                            vf.int("rotation", 0, 31, &mut voice.rotation)?;
                            vf.int("velocity", 1, 127, &mut voice.velocity)?;
                            vf.finish()?;
                            voice
                        }
                    };
                }
            }
        }
        Generator::Seed(s) => {
            f.pitch("low", &mut s.low)?;
            f.pitch("high", &mut s.high)?;
            f.unit("density", &mut s.density)?;
            f.unit("leap", &mut s.leap)?;
            f.int("motif_bars", 0, 8, &mut s.motif_bars)?;
            f.int("vel_low", 1, 127, &mut s.vel_low)?;
            f.int("vel_high", 1, 127, &mut s.vel_high)?;
            if let Some(v) = f.get("lengths") {
                let list = v
                    .as_array()
                    .ok_or("lengths must be a list like [\"1/8\"]")?;
                s.lengths = [false; 4];
                for l in list {
                    let name = l.as_str().unwrap_or_default();
                    let i = SEED_LENGTHS
                        .iter()
                        .position(|(_, n)| *n == name)
                        .ok_or_else(|| format!("lengths: use 1/16, 1/8, 1/4 or 1/2, not {l}"))?;
                    s.lengths[i] = true;
                }
            }
            if s.low > s.high {
                return Err("low is above high".into());
            }
        }
        Generator::Stacks(s) => {
            let names: Vec<&str> = PROGRESSIONS.iter().map(|p| p.0).collect();
            f.name("progression", &names, &mut s.progression)?;
            f.int("bars_per_chord", 1, 4, &mut s.bars_per_chord)?;
            f.int("size", 3, 5, &mut s.size)?;
            f.pitch("center", &mut s.center)?;
            f.flag("voice_leading", &mut s.voice_leading)?;
            let mut i = Voicing::ALL
                .iter()
                .position(|v| *v == s.voicing)
                .unwrap_or(0);
            f.name("voicing", &Voicing::NAMES, &mut i)?;
            s.voicing = Voicing::ALL[i];
            let mut i = StackRhythm::ALL
                .iter()
                .position(|r| *r == s.rhythm)
                .unwrap_or(0);
            f.name("rhythm", &StackRhythm::NAMES, &mut i)?;
            s.rhythm = StackRhythm::ALL[i];
        }
        Generator::Shape(s) => {
            let mut i = Contour::ALL
                .iter()
                .position(|c| *c == s.contour)
                .unwrap_or(0);
            f.name("contour", &Contour::NAMES, &mut i)?;
            s.contour = Contour::ALL[i];
            f.pitch("low", &mut s.low)?;
            f.pitch("high", &mut s.high)?;
            if let Some(x) = f.num("cycles", 0.25, 64.0)? {
                s.cycles = x as f32;
            }
            f.unit("jitter", &mut s.jitter)?;
            f.flag("tie_repeats", &mut s.tie_repeats)?;
            if s.low > s.high {
                return Err("low is above high".into());
            }
        }
    }
    f.finish()?;
    Ok(g)
}

/// The scale from a key name and a scale name (C major by default).
pub fn scale_of(key: Option<&str>, scale: Option<&str>) -> Result<Scale, String> {
    let root = match key {
        None => 0,
        Some(k) => parse_pitch(&Pitch::Name(format!("{}4", k.trim())))? % 12,
    };
    let name = scale.unwrap_or("Major");
    let kind = SCALES
        .iter()
        .copied()
        .find(|s| s.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let names: Vec<&str> = SCALES.iter().map(|s| s.name).collect();
            format!("unknown scale {name:?}; use one of {}", names.join(", "))
        })?;
    Ok(Scale { root, kind })
}

/// The undo step that fills the clip, and what to tell the caller.
pub fn generate_edit(p: &Project, r: Request) -> Result<(Edit, Value), String> {
    let id = find_track(p, &r.track)?;
    let t = p.track(id).ok_or("no track")?;
    let Some(Clip::Midi(old)) = t.clips.iter().find(|c| c.id() == ClipId(r.clip)) else {
        return Err(format!("{} has no MIDI clip {}", t.name, r.clip));
    };
    let beats = |b: f64| (b * PPQ as f64).round() as i64;
    let from = r.from_beat.map_or(0, beats);
    let to = r.to_beat.map_or(old.length.0, beats).min(old.length.0);
    if from < 0 || from >= to {
        return Err("the beat range is empty or outside the clip".into());
    }
    let mode = match r.mode.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None | Some("replace") => Mode::Replace,
        Some("add") => Mode::Add,
        Some(m) => return Err(format!("mode must be replace or add, not {m:?}")),
    };
    let params = GenParams {
        generator: generator_of(&r.generator, &r.params)?,
        seed: r.seed,
        step: length_of(r.step.as_deref().unwrap_or("1/16"))?,
        follow_chords: r.follow_chords,
    };
    let cx = Context {
        scale: match p.keys.at(Tick(old.start.0 + from)) {
            Some(song) if r.key.is_none() && r.scale.is_none() => song,
            _ => scale_of(r.key.as_deref(), r.scale.as_deref())?,
        },
        chords: &p.chords,
        clip_start: old.start.0,
        bar_origin: p.meter().bar_start(Tick(old.start.0)).0,
        range: (from, to),
        sig: p.meter().sig_at(Tick(old.start.0)),
    };
    let made = generate::generate(&params, &cx);
    let mut new = old.clone();
    new.notes = generate::merge_into(&old.notes, &made, mode, (from, to));
    // In "add" mode notes on an old note's key and start were skipped.
    let count = match mode {
        Mode::Replace => made.len(),
        Mode::Add => new.notes.len() - old.notes.len(),
    };
    Ok((
        Edit::ReplaceClip {
            track: id,
            clip: Clip::Midi(new),
        },
        json!({"notes": count, "seed": r.seed}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_read_by_name_and_typos_are_refused() {
        let g = generator_of(
            "euclid",
            &json!({"voices": [{"pitch": "C1", "hits": 3, "steps": 8}]}),
        )
        .unwrap();
        let Generator::Euclid(e) = g else { panic!() };
        assert_eq!(
            (e.voices[0].pitch, e.voices[0].hits, e.voices[0].steps),
            (24, 3, 8)
        );
        assert!(e.voices[1..].iter().all(|v| !v.on));
        let g = generator_of(
            "Stacks",
            &json!({"progression": "vi-iv-i-v", "rhythm": "offbeats"}),
        )
        .unwrap();
        let Generator::Stacks(s) = g else { panic!() };
        assert_eq!((s.progression, s.rhythm), (1, StackRhythm::Offbeats));
        assert!(generator_of("seed", &json!({"densty": 0.5}))
            .unwrap_err()
            .contains("densty"));
        assert!(generator_of("seed", &json!({"low": "C5", "high": "C4"})).is_err());
        assert!(generator_of("rhythm", &json!({"density": 2})).is_err());
        assert!(generator_of("arp", &Value::Null).is_err());
        let Generator::Seed(s) = generator_of("seed", &json!({"lengths": ["1/8", "1/2"]})).unwrap()
        else {
            panic!()
        };
        assert_eq!(s.lengths, [false, true, false, true]);
    }

    #[test]
    fn every_progression_name_picks_its_own_progression() {
        for (i, (name, _)) in PROGRESSIONS.iter().enumerate() {
            let Generator::Stacks(s) =
                generator_of("stacks", &json!({ "progression": name })).unwrap()
            else {
                panic!()
            };
            assert_eq!(s.progression, i, "{name}");
        }
    }

    #[test]
    fn keys_scales_and_lengths() {
        let s = scale_of(Some("Bb"), Some("minor")).unwrap();
        assert_eq!((s.root, s.kind.name), (10, "Minor"));
        assert_eq!(scale_of(None, None).unwrap().kind.name, "Major");
        assert!(scale_of(Some("H"), None).is_err());
        assert!(scale_of(None, Some("Klingon")).is_err());
        assert_eq!(length_of("1/16").unwrap(), PPQ / 4);
        assert_eq!(length_of("3/8").unwrap(), PPQ * 3 / 2);
        assert_eq!(length_of("1/8T").unwrap(), PPQ / 3);
        assert!(length_of("1/3").is_err());
    }
}
