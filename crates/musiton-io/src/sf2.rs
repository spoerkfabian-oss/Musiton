//! SoundFont 2 (`.sf2`) reader: the list of presets, and for one preset the zones to
//! play (key / velocity ranges, tuning, envelope, loop, level, pan) with their samples.
//! Only the samples a preset uses are read from the file, so a big General MIDI bank
//! loads one instrument at a time.
//!
//! Generators of the preset level are added to those of the instrument level, as the
//! SoundFont 2.01 specification says; modulators are not read (the player applies its own
//! velocity curve), nor are the filter and the modulation envelope and LFOs.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use musiton_core::audio::AudioData;
use thiserror::Error;

/// Reading a SoundFont failed.
#[derive(Debug, Error)]
pub enum Sf2Error {
    /// The file could not be read.
    #[error("cannot read the SoundFont: {0}")]
    Io(#[from] std::io::Error),
    /// The file is not a SoundFont 2 or is damaged.
    #[error("not a valid SoundFont 2 file ({0})")]
    Format(&'static str),
    /// The bank has no preset with this bank and program number.
    #[error("the SoundFont has no preset {bank}:{program}")]
    NoPreset {
        /// Bank (128 = drum kits).
        bank: u16,
        /// Program 0 … 127.
        program: u16,
    },
}

/// A preset (an instrument sound) of the bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetInfo {
    /// Name.
    pub name: String,
    /// Bank number (128 = drum kits in General MIDI banks).
    pub bank: u16,
    /// Program number 0 … 127.
    pub program: u16,
}

/// One playable zone of a preset.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// Index into the bank's samples.
    pub sample: usize,
    /// Keys (inclusive).
    pub keys: (u8, u8),
    /// Velocities (inclusive).
    pub vels: (u8, u8),
    /// Key at which the sample plays at its own pitch.
    pub root_key: u8,
    /// Fine tuning in cents (coarse, fine and the sample's correction).
    pub tune: f32,
    /// Cents per key (100 = normal).
    pub scale_tuning: f32,
    /// Attenuation in dB (≥ 0).
    pub attenuation_db: f32,
    /// −1 (left) … 1 (right).
    pub pan: f32,
    /// Volume envelope: delay + attack, hold, decay (s), sustain level (0 … 1), release (s).
    pub attack: f32,
    /// Hold (s).
    pub hold: f32,
    /// Decay (s).
    pub decay: f32,
    /// Sustain level (0 … 1).
    pub sustain: f32,
    /// Release (s).
    pub release: f32,
    /// 0 = no loop, 1 = loop, 3 = loop while held then play to the end.
    pub loop_mode: u8,
    /// First frame played, relative to the sample's start.
    pub start: u32,
    /// Frame after the last one played, relative to the sample's start.
    pub end: u32,
    /// Loop start and end (frames relative to the sample's start, end exclusive).
    pub loop_points: (u32, u32),
    /// Notes of the same class cut each other (e.g. open and closed hi-hat; 0 = none).
    pub exclusive_class: u16,
}

#[derive(Debug, Clone)]
struct SampleHeader {
    start: u32,
    end: u32,
    loop_start: u32,
    loop_end: u32,
    rate: u32,
    pitch: u8,
    correction: i8,
    kind: u16,
}

/// The preset and instrument data of a SoundFont (samples stay in the file).
#[derive(Debug, Clone)]
pub struct SoundFont {
    presets: Vec<(PresetInfo, usize)>,
    /// Preset bags: (first generator, …); the last entry ends the list.
    pbag: Vec<usize>,
    pgen: Vec<(u16, [u8; 2])>,
    /// Instruments: first bag.
    inst: Vec<usize>,
    ibag: Vec<usize>,
    igen: Vec<(u16, [u8; 2])>,
    samples: Vec<SampleHeader>,
    /// Where the 16-bit sample data starts in the file, and its length in samples.
    smpl: (u64, u64),
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    b.get(i..i + 2)
        .map_or(0, |x| u16::from_le_bytes([x[0], x[1]]))
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    b.get(i..i + 4)
        .map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

fn name_at(b: &[u8], i: usize) -> String {
    let raw = b.get(i..i + 20).unwrap_or(&[]);
    let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).trim().to_owned()
}

/// Splits RIFF sub-chunks: (id, start offset in `data`, length).
fn chunks(data: &[u8]) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 <= data.len() {
        let id = [data[i], data[i + 1], data[i + 2], data[i + 3]];
        let len = u32_at(data, i + 4) as usize;
        let start = i + 8;
        out.push((id, start, len.min(data.len().saturating_sub(start))));
        i = start + len + (len & 1);
    }
    out
}

/// Generator ids used here (SoundFont 2.01, section 8.1.2).
mod gen {
    pub const START_OFFSET: u16 = 0;
    pub const END_OFFSET: u16 = 1;
    pub const LOOP_START_OFFSET: u16 = 2;
    pub const LOOP_END_OFFSET: u16 = 3;
    pub const START_COARSE: u16 = 4;
    pub const END_COARSE: u16 = 12;
    pub const PAN: u16 = 17;
    pub const DELAY_VOL: u16 = 33;
    pub const ATTACK_VOL: u16 = 34;
    pub const HOLD_VOL: u16 = 35;
    pub const DECAY_VOL: u16 = 36;
    pub const SUSTAIN_VOL: u16 = 37;
    pub const RELEASE_VOL: u16 = 38;
    pub const INSTRUMENT: u16 = 41;
    pub const KEY_RANGE: u16 = 43;
    pub const VEL_RANGE: u16 = 44;
    pub const LOOP_START_COARSE: u16 = 45;
    pub const ATTENUATION: u16 = 48;
    pub const LOOP_END_COARSE: u16 = 50;
    pub const COARSE_TUNE: u16 = 51;
    pub const FINE_TUNE: u16 = 52;
    pub const SAMPLE: u16 = 53;
    pub const SAMPLE_MODES: u16 = 54;
    pub const SCALE_TUNING: u16 = 56;
    pub const EXCLUSIVE_CLASS: u16 = 57;
    pub const ROOT_KEY: u16 = 58;
}

/// Generator values of one zone (`None` = not set).
#[derive(Debug, Clone)]
struct Gens([Option<[u8; 2]>; 61]);

impl Gens {
    fn new(list: &[(u16, [u8; 2])]) -> Self {
        let mut g = Gens([None; 61]);
        g.apply(list);
        g
    }

    fn apply(&mut self, list: &[(u16, [u8; 2])]) {
        for &(op, amount) in list {
            if let Some(slot) = self.0.get_mut(op as usize) {
                *slot = Some(amount);
            }
        }
    }

    fn raw(&self, op: u16) -> Option<[u8; 2]> {
        self.0.get(op as usize).copied().flatten()
    }

    fn get(&self, op: u16) -> Option<i32> {
        self.raw(op).map(|a| i32::from(i16::from_le_bytes(a)))
    }

    fn range(&self, op: u16) -> Option<(u8, u8)> {
        self.raw(op).map(|a| (a[0], a[1]))
    }
}

/// Seconds of a time in timecents (default −12000 ≈ 1 ms).
fn seconds(tc: Option<i32>) -> f32 {
    2.0_f32.powf(tc.unwrap_or(-12_000).clamp(-12_000, 8_000) as f32 / 1200.0)
}

fn intersect(a: Option<(u8, u8)>, b: Option<(u8, u8)>) -> (u8, u8) {
    let a = a.unwrap_or((0, 127));
    let b = b.unwrap_or((0, 127));
    (a.0.max(b.0), a.1.min(b.1))
}

impl SoundFont {
    /// Reads the preset and instrument data of the SoundFont at `path`.
    pub fn open(path: &Path) -> Result<Self, Sf2Error> {
        let mut f = musiton_core::files::open(path)?;
        let mut head = [0u8; 12];
        f.read_exact(&mut head)?;
        if &head[0..4] != b"RIFF" || &head[8..12] != b"sfbk" {
            return Err(Sf2Error::Format("no sfbk header"));
        }
        let mut smpl = None;
        let mut pdta = None;
        // Walk the top-level LIST chunks; read only "pdta" into memory.
        let mut pos = 12_u64;
        let file_len = f.metadata()?.len();
        while pos + 12 <= file_len {
            f.seek(SeekFrom::Start(pos))?;
            let mut h = [0u8; 12];
            f.read_exact(&mut h)?;
            let len = u64::from(u32_at(&h, 4));
            if &h[0..4] == b"LIST" {
                match &h[8..12] {
                    b"sdta" => {
                        let mut sub_pos = pos + 12;
                        let end = (pos + 8 + len).min(file_len);
                        while sub_pos + 8 <= end {
                            f.seek(SeekFrom::Start(sub_pos))?;
                            let mut sh = [0u8; 8];
                            f.read_exact(&mut sh)?;
                            let sub_len = u64::from(u32_at(&sh, 4));
                            if &sh[0..4] == b"smpl" {
                                // Never more samples than the file holds.
                                let room = file_len.saturating_sub(sub_pos + 8);
                                smpl = Some((sub_pos + 8, sub_len.min(room) / 2));
                            }
                            sub_pos += 8 + sub_len + (sub_len & 1);
                        }
                    }
                    b"pdta" => {
                        // The size comes from the file: never read past its end.
                        let room = file_len.saturating_sub(pos + 12);
                        let mut data = vec![0u8; len.saturating_sub(4).min(room) as usize];
                        f.read_exact(&mut data)?;
                        pdta = Some(data);
                    }
                    _ => {}
                }
            }
            pos += 8 + len + (len & 1);
        }
        let smpl = smpl.ok_or(Sf2Error::Format("no sample data"))?;
        let pdta = pdta.ok_or(Sf2Error::Format("no preset data"))?;
        let mut parts: std::collections::HashMap<[u8; 4], &[u8]> = Default::default();
        for (id, start, len) in chunks(&pdta) {
            parts.insert(id, &pdta[start..start + len]);
        }
        let part = |id: &[u8; 4]| {
            parts
                .get(id)
                .copied()
                .ok_or(Sf2Error::Format("missing part"))
        };
        let records = |b: &[u8], size: usize| b.len() / size;

        let phdr = part(b"phdr")?;
        let mut presets = Vec::new();
        for i in 0..records(phdr, 38).saturating_sub(1) {
            let o = i * 38;
            presets.push((
                PresetInfo {
                    name: name_at(phdr, o),
                    program: u16_at(phdr, o + 20),
                    bank: u16_at(phdr, o + 22),
                },
                usize::from(u16_at(phdr, o + 24)),
            ));
        }
        // The terminal record's bag index ends the last preset.
        let p_end = usize::from(u16_at(phdr, records(phdr, 38).saturating_sub(1) * 38 + 24));
        presets.push((
            PresetInfo {
                name: String::new(),
                bank: u16::MAX,
                program: u16::MAX,
            },
            p_end,
        ));
        let bags = |b: &[u8]| -> Vec<usize> {
            (0..records(b, 4))
                .map(|i| usize::from(u16_at(b, i * 4)))
                .collect()
        };
        let gens = |b: &[u8]| -> Vec<(u16, [u8; 2])> {
            (0..records(b, 4))
                .map(|i| (u16_at(b, i * 4), [b[i * 4 + 2], b[i * 4 + 3]]))
                .collect()
        };
        let inst_part = part(b"inst")?;
        let inst = (0..records(inst_part, 22))
            .map(|i| usize::from(u16_at(inst_part, i * 22 + 20)))
            .collect();
        let shdr = part(b"shdr")?;
        let samples = (0..records(shdr, 46))
            .map(|i| {
                let o = i * 46;
                SampleHeader {
                    start: u32_at(shdr, o + 20),
                    end: u32_at(shdr, o + 24),
                    loop_start: u32_at(shdr, o + 28),
                    loop_end: u32_at(shdr, o + 32),
                    rate: u32_at(shdr, o + 36),
                    pitch: shdr.get(o + 40).copied().unwrap_or(60),
                    correction: shdr.get(o + 41).map_or(0, |&c| c as i8),
                    kind: u16_at(shdr, o + 44),
                }
            })
            .collect();
        Ok(Self {
            presets,
            pbag: bags(part(b"pbag")?),
            pgen: gens(part(b"pgen")?),
            inst,
            ibag: bags(part(b"ibag")?),
            igen: gens(part(b"igen")?),
            samples,
            smpl,
        })
    }

    /// The presets, sorted by bank and program.
    pub fn presets(&self) -> Vec<PresetInfo> {
        let mut out: Vec<PresetInfo> = self
            .presets
            .iter()
            .take(self.presets.len().saturating_sub(1))
            .map(|(p, _)| p.clone())
            .collect();
        out.sort_by_key(|p| (p.bank, p.program));
        out
    }

    /// Generator lists of the bags `from..to` of `bags` / `gens`.
    fn zone_gens<'a>(
        bags: &[usize],
        gens: &'a [(u16, [u8; 2])],
        from: usize,
        to: usize,
    ) -> Vec<&'a [(u16, [u8; 2])]> {
        (from..to)
            .filter_map(|b| {
                let (a, z) = (*bags.get(b)?, *bags.get(b + 1)?);
                gens.get(a..z)
            })
            .collect()
    }

    /// The zones of preset `bank`:`program`.
    pub fn zones(&self, bank: u16, program: u16) -> Result<Vec<Zone>, Sf2Error> {
        let i = self
            .presets
            .iter()
            .position(|(p, _)| p.bank == bank && p.program == program)
            .ok_or(Sf2Error::NoPreset { bank, program })?;
        let (from, to) = (
            self.presets[i].1,
            self.presets.get(i + 1).map_or(0, |p| p.1),
        );
        let pzones = Self::zone_gens(&self.pbag, &self.pgen, from, to);
        // A first zone without an instrument is the preset's global zone.
        let (pglobal, pzones) = match pzones.split_first() {
            Some((g, rest)) if !g.iter().any(|(op, _)| *op == gen::INSTRUMENT) => {
                (Gens::new(g), rest.to_vec())
            }
            _ => (Gens::new(&[]), pzones),
        };
        let mut out = Vec::new();
        for pz in pzones {
            let mut pg = pglobal.clone();
            pg.apply(pz);
            let Some(inst) = pg.get(gen::INSTRUMENT).map(|v| v as u16 as usize) else {
                continue;
            };
            let (Some(&ifrom), Some(&ito)) = (self.inst.get(inst), self.inst.get(inst + 1)) else {
                continue;
            };
            let izones = Self::zone_gens(&self.ibag, &self.igen, ifrom, ito);
            let (iglobal, izones) = match izones.split_first() {
                Some((g, rest)) if !g.iter().any(|(op, _)| *op == gen::SAMPLE) => {
                    (Gens::new(g), rest.to_vec())
                }
                _ => (Gens::new(&[]), izones),
            };
            for iz in izones {
                let mut ig = iglobal.clone();
                ig.apply(iz);
                if let Some(z) = self.zone(&pg, &ig) {
                    out.push(z);
                }
            }
        }
        Ok(out)
    }

    /// A zone from the preset generators `p` and the instrument generators `i`.
    fn zone(&self, p: &Gens, i: &Gens) -> Option<Zone> {
        let sample = i.get(gen::SAMPLE)? as u16 as usize;
        let s = self.samples.get(sample)?;
        // ROM samples (bit 15) are not in the file.
        if s.kind & 0x8000 != 0 || s.end <= s.start {
            return None;
        }
        // Preset values add to the instrument's (except ranges, which narrow).
        let sum = |op: u16, default: i32| i.get(op).unwrap_or(default) + p.get(op).unwrap_or(0);
        let keys = intersect(i.range(gen::KEY_RANGE), p.range(gen::KEY_RANGE));
        let vels = intersect(i.range(gen::VEL_RANGE), p.range(gen::VEL_RANGE));
        if keys.0 > keys.1 || vels.0 > vels.1 {
            return None;
        }
        let len = s.end - s.start;
        let offset = |fine: u16, coarse: u16| sum(fine, 0) + sum(coarse, 0) * 32_768;
        let clamp = |v: i64| v.clamp(0, i64::from(len)) as u32;
        let start = clamp(i64::from(offset(gen::START_OFFSET, gen::START_COARSE)));
        let end = clamp(i64::from(len) + i64::from(offset(gen::END_OFFSET, gen::END_COARSE)));
        let loop_start = clamp(
            i64::from(s.loop_start) - i64::from(s.start)
                + i64::from(offset(gen::LOOP_START_OFFSET, gen::LOOP_START_COARSE)),
        );
        let loop_end = clamp(
            i64::from(s.loop_end) - i64::from(s.start)
                + i64::from(offset(gen::LOOP_END_OFFSET, gen::LOOP_END_COARSE)),
        );
        let root = i
            .get(gen::ROOT_KEY)
            .filter(|k| (0..=127).contains(k))
            .map_or(s.pitch.min(127), |k| k as u8);
        let time = |op: u16| seconds(Some(sum(op, -12_000)));
        Some(Zone {
            sample,
            keys,
            vels,
            root_key: root,
            tune: (sum(gen::COARSE_TUNE, 0) * 100 + sum(gen::FINE_TUNE, 0)) as f32
                + f32::from(s.correction),
            scale_tuning: sum(gen::SCALE_TUNING, 100) as f32,
            attenuation_db: (sum(gen::ATTENUATION, 0).clamp(0, 1440) as f32) / 10.0,
            pan: (sum(gen::PAN, 0).clamp(-500, 500) as f32) / 500.0,
            attack: time(gen::DELAY_VOL) + time(gen::ATTACK_VOL),
            hold: time(gen::HOLD_VOL),
            decay: time(gen::DECAY_VOL),
            sustain: 10.0_f32.powf(-(sum(gen::SUSTAIN_VOL, 0).clamp(0, 1440) as f32) / 200.0),
            release: time(gen::RELEASE_VOL),
            loop_mode: (i.get(gen::SAMPLE_MODES).unwrap_or(0) & 3) as u8,
            start,
            end: end.max(start),
            loop_points: (loop_start, loop_end.max(loop_start)),
            exclusive_class: i.get(gen::EXCLUSIVE_CLASS).unwrap_or(0).clamp(0, 127) as u16,
        })
    }

    /// Number of frames sample `index` has.
    pub fn sample_frames(&self, index: usize) -> u64 {
        let s = self.samples.get(index);
        s.map_or(0, |s| u64::from(s.end.saturating_sub(s.start)))
    }

    /// Reads sample `index` from the file at `path` (mono, at its own rate).
    pub fn sample(&self, path: &Path, index: usize) -> Result<AudioData, Sf2Error> {
        let s = self
            .samples
            .get(index)
            .ok_or(Sf2Error::Format("sample index"))?;
        let (offset, count) = self.smpl;
        let end = u64::from(s.end).min(count);
        let start = u64::from(s.start).min(end);
        let mut f = musiton_core::files::open(path)?;
        f.seek(SeekFrom::Start(offset + start * 2))?;
        let mut raw = vec![0u8; ((end - start) * 2) as usize];
        f.read_exact(&mut raw)?;
        let data = raw
            .chunks_exact(2)
            .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0)
            .collect();
        Ok(AudioData {
            sample_rate: s.rate.max(1),
            channels: vec![data],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend((body.len() as u32).to_le_bytes());
        v.extend(body);
        if body.len() % 2 == 1 {
            v.push(0);
        }
        v
    }

    fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
        let mut body = kind.to_vec();
        for p in parts {
            body.extend(p);
        }
        chunk(b"LIST", &body)
    }

    fn name(n: &str) -> Vec<u8> {
        let mut v = n.as_bytes().to_vec();
        v.resize(20, 0);
        v
    }

    fn gens(list: &[(u16, i16)]) -> Vec<u8> {
        let mut v = Vec::new();
        for &(op, amount) in list {
            v.extend(op.to_le_bytes());
            v.extend(amount.to_le_bytes());
        }
        v.extend([0; 4]); // terminal
        v
    }

    fn range(lo: u8, hi: u8) -> i16 {
        i16::from_le_bytes([lo, hi])
    }

    /// A bank with one preset ("Test", 0:5) → one instrument with a global zone and two
    /// zones (keys 0–59 on sample 0, 60–127 on sample 1, the second looped).
    fn bank() -> Vec<u8> {
        let samples: Vec<i16> = (0..200).map(|i| (i * 100) as i16).collect();
        let smpl: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut phdr = name("Test");
        phdr.extend(5u16.to_le_bytes()); // program
        phdr.extend(0u16.to_le_bytes()); // bank
        phdr.extend(0u16.to_le_bytes()); // bag
        phdr.extend([0; 12]);
        phdr.extend(name("EOP"));
        phdr.extend([0; 4]);
        phdr.extend(1u16.to_le_bytes());
        phdr.extend([0; 12]);
        // pbag: one zone (gens 0..2), terminal.
        let pbag: Vec<u8> = [0u16, 0, 2, 0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let pgen = gens(&[(gen::ATTENUATION, 60), (gen::INSTRUMENT, 0)]);
        let mut inst = name("Inst");
        inst.extend(0u16.to_le_bytes());
        inst.extend(name("EOI"));
        inst.extend(3u16.to_le_bytes());
        // ibag: global (gens 0..1), zone A (1..4), zone B (4..8), terminal.
        let ibag: Vec<u8> = [0u16, 0, 1, 0, 4, 0, 8, 0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let igen = gens(&[
            (gen::RELEASE_VOL, 0), // global: release 1 s
            (gen::KEY_RANGE, range(0, 59)),
            (gen::ATTENUATION, 40),
            (gen::SAMPLE, 0),
            (gen::KEY_RANGE, range(60, 127)),
            (gen::ROOT_KEY, 72),
            (gen::SAMPLE_MODES, 1),
            (gen::SAMPLE, 1),
        ]);
        let shdr_rec = |n: &str, start: u32, end: u32, ls: u32, le: u32| {
            let mut v = name(n);
            for x in [start, end, ls, le, 22_050] {
                v.extend(x.to_le_bytes());
            }
            v.extend([60, 0]);
            v.extend(0u16.to_le_bytes());
            v.extend(1u16.to_le_bytes());
            v
        };
        let mut shdr = shdr_rec("A", 0, 100, 10, 90);
        shdr.extend(shdr_rec("B", 100, 200, 120, 180));
        shdr.extend(shdr_rec("EOS", 0, 0, 0, 0));
        let mut body = b"sfbk".to_vec();
        body.extend(list(b"INFO", &[chunk(b"ifil", &[2, 0, 1, 0])]));
        body.extend(list(b"sdta", &[chunk(b"smpl", &smpl)]));
        body.extend(list(
            b"pdta",
            &[
                chunk(b"phdr", &phdr),
                chunk(b"pbag", &pbag),
                chunk(b"pmod", &[0; 10]),
                chunk(b"pgen", &pgen),
                chunk(b"inst", &inst),
                chunk(b"ibag", &ibag),
                chunk(b"imod", &[0; 10]),
                chunk(b"igen", &igen),
                chunk(b"shdr", &shdr),
            ],
        ));
        chunk(b"RIFF", &body)
    }

    #[test]
    fn reads_presets_zones_and_samples() {
        let path = std::env::temp_dir().join(format!("musiton-sf2-{}.sf2", std::process::id()));
        std::fs::write(&path, bank()).unwrap();
        let sf = SoundFont::open(&path).unwrap();
        assert_eq!(
            sf.presets(),
            vec![PresetInfo {
                name: "Test".into(),
                bank: 0,
                program: 5
            }]
        );
        assert!(matches!(sf.zones(0, 6), Err(Sf2Error::NoPreset { .. })));
        let z = sf.zones(0, 5).unwrap();
        assert_eq!(z.len(), 2);
        assert_eq!((z[0].keys, z[0].root_key, z[0].sample), ((0, 59), 60, 0));
        // Instrument 4 dB plus preset 6 dB.
        assert!((z[0].attenuation_db - 10.0).abs() < 1e-4);
        assert!((z[0].release - 1.0).abs() < 1e-4, "global zone applies");
        assert_eq!(
            (z[1].keys, z[1].root_key, z[1].loop_mode),
            ((60, 127), 72, 1)
        );
        assert_eq!(z[1].loop_points, (20, 80));
        assert_eq!((z[1].start, z[1].end), (0, 100));
        let a = sf.sample(&path, 1).unwrap();
        assert_eq!((a.sample_rate, a.frames()), (22_050, 100));
        assert!((a.channels[0][1] - 10_100.0 / 32_768.0).abs() < 1e-6);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_other_files() {
        let path = std::env::temp_dir().join(format!("musiton-sf2-bad-{}.sf2", std::process::id()));
        std::fs::write(&path, b"RIFF\x04\x00\x00\x00WAVE").unwrap();
        assert!(matches!(SoundFont::open(&path), Err(Sf2Error::Format(_))));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_lying_chunk_size_does_not_allocate_gigabytes() {
        let path =
            std::env::temp_dir().join(format!("musiton-sf2-huge-{}.sf2", std::process::id()));
        let mut f = b"RIFF\x00\x00\x00\x00sfbk".to_vec();
        // A "pdta" list that claims 4 GiB but holds 8 bytes.
        f.extend_from_slice(b"LIST");
        f.extend_from_slice(&u32::MAX.to_le_bytes());
        f.extend_from_slice(b"pdta");
        f.extend_from_slice(&[0u8; 8]);
        std::fs::write(&path, &f).unwrap();
        // It fails cleanly (no sample data) instead of reserving 4 GiB first.
        assert!(SoundFont::open(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
