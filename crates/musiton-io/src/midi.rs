//! MIDI keyboard input (midir) and Standard MIDI File import/export (midly).

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

use midly::num::{u15, u24, u28, u4, u7};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use musiton_core::{TempoMap, PPQ};
use musiton_engine::node::PITCH_BEND;

/// Capacity of the MIDI input ring (messages).
const MIDI_RING: usize = 1024;
/// Largest .mid file that is read (real ones have a few hundred kilobytes).
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// A MIDI input port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiPortInfo {
    /// Stable id (persist this).
    pub id: String,
    /// Display name.
    pub name: String,
}

/// Lists MIDI input ports.
pub fn list_midi_inputs() -> Vec<MidiPortInfo> {
    let Ok(midi) = midir::MidiInput::new("Musiton") else {
        return Vec::new();
    };
    midi.ports()
        .iter()
        .filter_map(|p| {
            Some(MidiPortInfo {
                id: p.id(),
                name: midi.port_name(p).ok()?,
            })
        })
        .collect()
}

/// An open MIDI input. Closing happens when this is dropped.
pub struct MidiInputStream {
    _conn: midir::MidiInputConnection<()>,
    /// Port name.
    pub name: String,
    /// Control changes for the window (MIDI-linked knobs): (channel, number, value).
    controls: rtrb::Consumer<[u8; 3]>,
}

impl MidiInputStream {
    /// Control changes received since the last call: (channel, number, value 0…127).
    pub fn controls(&mut self) -> Vec<(u8, u8, u8)> {
        let mut out = Vec::new();
        while let Ok([ch, cc, val]) = self.controls.pop() {
            out.push((ch, cc, val));
        }
        out
    }
}

/// Sends `message` to the engine. When it falls behind, the last places of the ring are for
/// note-offs; if even one of those is lost, every note ends as soon as there is room
/// (`lost` remembers that), so none sounds for ever.
fn pass_on(tx: &mut rtrb::Producer<[u8; 3]>, lost: &mut bool, message: [u8; 3]) {
    let [status, _, value] = message;
    let ends = status & 0xF0 == 0x80 || (status & 0xF0 == 0x90 && value == 0);
    if *lost && tx.push([0xB0, 123, 0]).is_ok() {
        *lost = false;
    }
    let keep = if ends { 0 } else { MIDI_RING / 4 };
    if tx.slots() > keep {
        let _ = tx.push(message);
    } else if ends {
        *lost = true;
    }
}

/// Opens the port `id` (or the first port) and returns the stream plus the ring the
/// engine reads from (`EngineCommand::SetMidiInput`).
pub fn start_midi_input(
    id: Option<&str>,
) -> Result<(MidiInputStream, rtrb::Consumer<[u8; 3]>), String> {
    let mut midi = midir::MidiInput::new("Musiton").map_err(|e| e.to_string())?;
    midi.ignore(midir::Ignore::All);
    let ports = midi.ports();
    let port = match id {
        Some(id) => midi
            .find_port_by_id(id)
            .ok_or("MIDI device not connected")?,
        None => ports.first().cloned().ok_or("no MIDI input device")?,
    };
    let name = midi.port_name(&port).unwrap_or_else(|_| "MIDI".into());
    let (mut tx, rx) = rtrb::RingBuffer::<[u8; 3]>::new(MIDI_RING);
    let (mut cc_tx, controls) = rtrb::RingBuffer::<[u8; 3]>::new(MIDI_RING);
    let mut lost = false;
    let conn = midi
        .connect(
            &port,
            "musiton-in",
            move |_, msg, _| {
                if let [status, rest @ ..] = msg {
                    if (0x80..0xF0).contains(status) {
                        let d1 = rest.first().copied().unwrap_or(0);
                        let d2 = rest.get(1).copied().unwrap_or(0);
                        pass_on(&mut tx, &mut lost, [*status, d1, d2]);
                        if status & 0xF0 == 0xB0 {
                            let _ = cc_tx.push([status & 0x0F, d1, d2]);
                        }
                    }
                }
            },
            (),
        )
        .map_err(|e| e.to_string())?;
    Ok((
        MidiInputStream {
            _conn: conn,
            name,
            controls,
        },
        rx,
    ))
}

/// A note in a MIDI file, in Musiton ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmfNote {
    /// Start tick.
    pub start: i64,
    /// Length in ticks.
    pub length: i64,
    /// Key 0..127.
    pub key: u8,
    /// Velocity 1..127.
    pub velocity: u8,
    /// Channel 0..15.
    pub channel: u8,
}

/// A controller change in a MIDI file, in Musiton ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmfCc {
    /// Position.
    pub tick: i64,
    /// Controller number 0..127, or [`PITCH_BEND`] (value 0..127, centre 64).
    pub controller: u8,
    /// Value 0..127.
    pub value: u8,
    /// Channel 0..15.
    pub channel: u8,
}

/// One track of a MIDI file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SmfTrack {
    /// Track name (may be empty).
    pub name: String,
    /// Notes sorted by start.
    pub notes: Vec<SmfNote>,
    /// Controller changes sorted by position.
    pub cc: Vec<SmfCc>,
    /// Lyrics: position and syllable, sorted by position.
    pub lyrics: Vec<(i64, String)>,
}

/// Errors reading or writing MIDI files.
#[derive(Debug, thiserror::Error)]
pub enum MidiFileError {
    /// File system error.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Not a valid MIDI file.
    #[error("cannot read MIDI file: {0}")]
    Parse(String),
}

/// What a .mid file holds: its tracks, and the tempo changes as (tick, BPM).
pub type SmfContent = (Vec<SmfTrack>, Vec<(i64, f64)>);

/// Reads a .mid file.
pub fn read_smf(path: &Path) -> Result<SmfContent, MidiFileError> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(MidiFileError::Parse("the file is too large".into()));
    }
    let bytes = musiton_core::files::read(path, MAX_FILE)?;
    let smpte = || MidiFileError::Parse("SMPTE-timed files are not supported".into());
    // Checked before parsing: midly overflows on some damaged values of this kind.
    if bytes.starts_with(b"MThd") && bytes.get(12).is_some_and(|b| b & 0x80 != 0) {
        return Err(smpte());
    }
    let smf = Smf::parse(&bytes).map_err(|e| MidiFileError::Parse(e.to_string()))?;
    let Timing::Metrical(ppq) = smf.header.timing else {
        return Err(smpte());
    };
    let ppq = i64::from(ppq.as_int().max(1));
    let mut tempo: Vec<(i64, f64)> = Vec::new();
    let mut out: Vec<SmfTrack> = Vec::new();
    let mut words: Vec<Vec<(i64, String)>> = Vec::new();
    for track in &smf.tracks {
        let mut t = SmfTrack::default();
        let mut now = 0i64;
        // Start and velocity of the notes that still sound, by channel and key.
        let mut open: BTreeMap<(u8, u8), VecDeque<(i64, u8)>> = BTreeMap::new();
        for ev in track {
            now = now.saturating_add(i64::from(ev.delta.as_int()));
            let tick = now.saturating_mul(PPQ) / ppq;
            match ev.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => {
                    t.name = String::from_utf8_lossy(n).into_owned();
                }
                TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                    tempo.push((tick, 60_000_000.0 / f64::from(us.as_int().max(1))));
                }
                TrackEventKind::Meta(MetaMessage::Lyric(text)) => {
                    t.lyrics
                        .push((tick, String::from_utf8_lossy(text).into_owned()));
                }
                TrackEventKind::Midi { channel, message } => {
                    let ch = channel.as_int();
                    let (key, on_vel) = match message {
                        MidiMessage::NoteOn { key, vel } => (key.as_int(), vel.as_int()),
                        MidiMessage::NoteOff { key, .. } => (key.as_int(), 0),
                        MidiMessage::Controller { controller, value } => {
                            t.cc.push(SmfCc {
                                tick,
                                controller: controller.as_int(),
                                value: value.as_int(),
                                channel: ch,
                            });
                            continue;
                        }
                        MidiMessage::PitchBend { bend } => {
                            t.cc.push(SmfCc {
                                tick,
                                controller: PITCH_BEND,
                                value: (bend.0.as_int() >> 7) as u8,
                                channel: ch,
                            });
                            continue;
                        }
                        _ => continue,
                    };
                    if on_vel > 0 {
                        open.entry((ch, key)).or_default().push_back((tick, on_vel));
                    } else if let Some((start, velocity)) =
                        open.get_mut(&(ch, key)).and_then(VecDeque::pop_front)
                    {
                        t.notes.push(SmfNote {
                            start,
                            length: (tick - start).max(1),
                            key,
                            velocity,
                            channel: ch,
                        });
                    }
                }
                _ => {}
            }
        }
        // Notes that never end in the file last until the end of the track.
        let end = now * PPQ / ppq;
        for ((channel, key), notes) in open {
            t.notes
                .extend(notes.into_iter().map(|(start, velocity)| SmfNote {
                    start,
                    length: (end - start).max(1),
                    key,
                    velocity,
                    channel,
                }));
        }
        // Tracks with only controller changes (a pedal or mod-wheel track) are kept too.
        if !t.notes.is_empty() || !t.cc.is_empty() {
            t.notes.sort_by_key(|n| (n.start, n.key));
            t.cc.sort_by_key(|c| c.tick);
            out.push(t);
        } else if !t.lyrics.is_empty() {
            words.push(t.lyrics);
        }
    }
    for words in words {
        if let Some(t) = melody_of(&mut out, &words) {
            t.lyrics = words;
        }
    }
    tempo.sort_by_key(|t| t.0);
    Ok((out, tempo))
}

/// The track that `words` (from a track without notes, as karaoke files have it) belong to:
/// the one without words whose notes start where the syllables are, with few others.
fn melody_of<'a>(tracks: &'a mut [SmfTrack], words: &[(i64, String)]) -> Option<&'a mut SmfTrack> {
    const NEAR: i64 = 30;
    let fit = |t: &SmfTrack| {
        let starts = |tick: i64| {
            let i = t.notes.partition_point(|n| n.start < tick - NEAR);
            t.notes.get(i).is_some_and(|n| n.start <= tick + NEAR)
        };
        let hits = words.iter().filter(|(tick, _)| starts(*tick)).count();
        hits as f64 / t.notes.len().max(words.len()) as f64
    };
    let (best, i) = tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.lyrics.is_empty())
        .map(|(i, t)| (fit(t), i))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    tracks.get_mut(i).filter(|_| best >= 0.5)
}

/// The tempo changes of a song as (tick, BPM). A MIDI file only knows steps: a ramp becomes
/// one per half beat, each with the average speed of its part, so the time stays exact.
fn tempo_steps(tempo: &TempoMap) -> Vec<(i64, f64)> {
    let points = tempo.points();
    let mut out = Vec::new();
    for (i, p) in points.iter().enumerate() {
        let Some(next) = points.get(i + 1).filter(|_| p.ramp) else {
            out.push((p.tick.0, p.bpm));
            continue;
        };
        let mut from = p.tick.0;
        while from < next.tick.0 {
            let to = (from + PPQ / 2).min(next.tick.0);
            let secs = tempo.tick_to_seconds(to as f64) - tempo.tick_to_seconds(from as f64);
            out.push((from, (to - from) as f64 / PPQ as f64 * 60.0 / secs));
            from = to;
        }
    }
    out
}

/// Writes a type-1 .mid file (PPQ 960) with a tempo track and one track per entry.
pub fn write_smf(path: &Path, tempo: &TempoMap, tracks: &[SmfTrack]) -> Result<(), MidiFileError> {
    let mut smf = Smf::new(Header::new(
        Format::Parallel,
        Timing::Metrical(u15::new(PPQ as u16)),
    ));
    let mut last = 0;
    let mut track = Vec::new();
    for (tick, bpm) in tempo_steps(tempo) {
        // 24 bits: the slowest tempo a file can hold is 3.6 BPM.
        let us = (60_000_000.0 / bpm).round().clamp(1.0, 16_777_215.0) as u32;
        track.push(TrackEvent {
            delta: u28::new((tick - last).clamp(0, 0x0FFF_FFFF) as u32),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(us))),
        });
        last = tick.max(last);
    }
    track.push(TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    smf.tracks.push(track);
    for t in tracks {
        // (tick, order at the same tick: note-offs, controllers, lyrics, note-ons, event)
        let mut evs: Vec<(i64, u8, TrackEventKind)> = Vec::new();
        let midi = |channel: u8, message| TrackEventKind::Midi {
            channel: u4::new(channel.min(15)),
            message,
        };
        for n in &t.notes {
            let key = u7::new(n.key.min(127));
            let vel = u7::new(n.velocity.clamp(1, 127));
            let on = MidiMessage::NoteOn { key, vel };
            evs.push((n.start.max(0), 3, midi(n.channel, on)));
            let off = MidiMessage::NoteOff {
                key,
                vel: u7::new(0),
            };
            evs.push((n.start.max(0) + n.length.max(1), 0, midi(n.channel, off)));
        }
        for (tick, text) in &t.lyrics {
            let lyric = MetaMessage::Lyric(text.as_bytes());
            evs.push(((*tick).max(0), 2, TrackEventKind::Meta(lyric)));
        }
        for c in &t.cc {
            let message = if c.controller == PITCH_BEND {
                let v = u16::from(c.value.min(127));
                // 64 → 8192 (centre); 127 → the top.
                let bend = (v << 7 | (v.saturating_sub(64) * 127 / 63)).min(16_383);
                MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::new(bend)),
                }
            } else if c.controller > 127 {
                continue;
            } else {
                MidiMessage::Controller {
                    controller: u7::new(c.controller),
                    value: u7::new(c.value.min(127)),
                }
            };
            evs.push((c.tick.max(0), 1, midi(c.channel, message)));
        }
        evs.sort_by_key(|(t, order, _)| (*t, *order));
        let mut track = vec![TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::TrackName(t.name.as_bytes())),
        }];
        let mut last = 0i64;
        for (tick, _, kind) in evs {
            let delta = u28::new((tick - last).clamp(0, 0x0FFF_FFFF) as u32);
            last = tick;
            track.push(TrackEvent { delta, kind });
        }
        track.push(TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });
        smf.tracks.push(track);
    }
    smf.save(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::{TempoPoint, Tick};

    #[test]
    fn export_then_import_round_trips() {
        let dir = std::env::temp_dir().join(format!("musiton-midi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.mid");
        let tracks = vec![
            SmfTrack {
                name: "Piano".into(),
                notes: vec![
                    SmfNote {
                        start: 0,
                        length: 480,
                        key: 60,
                        velocity: 100,
                        channel: 0,
                    },
                    SmfNote {
                        start: 0,
                        length: 960,
                        key: 64,
                        velocity: 90,
                        channel: 0,
                    },
                    SmfNote {
                        start: 960,
                        length: 240,
                        key: 60,
                        velocity: 1,
                        channel: 2,
                    },
                ],
                cc: vec![
                    SmfCc {
                        tick: 0,
                        controller: 64,
                        value: 127,
                        channel: 0,
                    },
                    SmfCc {
                        tick: 480,
                        controller: 1,
                        value: 33,
                        channel: 0,
                    },
                    SmfCc {
                        tick: 600,
                        controller: PITCH_BEND,
                        value: 100,
                        channel: 0,
                    },
                ],
                lyrics: Default::default(),
            },
            SmfTrack {
                name: "Bass".into(),
                notes: vec![SmfNote {
                    start: 3840,
                    length: 3840,
                    key: 36,
                    velocity: 127,
                    channel: 1,
                }],
                cc: Vec::new(),
                lyrics: vec![(3840, "Bäm".into())],
            },
        ];
        write_smf(&path, &TempoMap::constant(97.0), &tracks).unwrap();
        let (back, tempo) = read_smf(&path).unwrap();
        assert_eq!(back, tracks);
        assert_eq!(tempo.len(), 1);
        assert!((tempo[0].1 - 97.0).abs() < 0.01);
        std::fs::write(&path, b"MThd nonsense").unwrap();
        assert!(read_smf(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn words_on_their_own_track_go_to_the_melody() {
        let dir = std::env::temp_dir().join(format!("musiton-midiwords-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("words.mid");
        let track = |starts: &[i64], words: &[(i64, &str)]| SmfTrack {
            notes: (starts.iter())
                .map(|s| SmfNote {
                    start: *s,
                    length: 100,
                    key: 60,
                    velocity: 100,
                    channel: 0,
                })
                .collect(),
            lyrics: words.iter().map(|(t, w)| (*t, (*w).to_owned())).collect(),
            ..SmfTrack::default()
        };
        let hats: Vec<i64> = (0..32).map(|k| k * 240).collect();
        let words = [(0, "la"), (960, "li"), (1920, "lu")];
        let tracks = [
            track(&[], &words),
            track(&hats, &[]),
            track(&[0, 960, 1920], &[]),
        ];
        write_smf(&path, &TempoMap::constant(120.0), &tracks).unwrap();
        let (back, _) = read_smf(&path).unwrap();
        assert_eq!(back.len(), 2);
        assert!(back[0].lyrics.is_empty());
        assert_eq!(back[1].lyrics, tracks[0].lyrics);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tempo_changes_and_ramps_keep_their_time() {
        let path = std::env::temp_dir().join(format!("musiton-tempo-{}.mid", std::process::id()));
        let point = |beat: i64, bpm: f64, ramp: bool| TempoPoint {
            tick: Tick(beat * PPQ),
            bpm,
            ramp,
        };
        let map = TempoMap::from_points(vec![
            point(0, 100.0, false),
            point(8, 140.0, true),
            point(16, 70.0, false),
        ]);
        write_smf(&path, &map, &[]).unwrap();
        let (_, tempo) = read_smf(&path).unwrap();
        let points = tempo.iter().map(|&(t, b)| TempoPoint::step(Tick(t), b));
        let back = TempoMap::from_points(points.collect());
        for beat in [4, 8, 12, 16, 40] {
            let tick = (beat * PPQ) as f64;
            let off = back.tick_to_seconds(tick) - map.tick_to_seconds(tick);
            assert!(off.abs() < 1e-3, "beat {beat}: {off} s");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_note_without_an_end_lasts_until_the_track_ends() {
        let path = std::env::temp_dir().join(format!("musiton-open-{}.mid", std::process::id()));
        // One beat (96 ticks) after the second note-on of the same key the track ends.
        let track = [
            0, 0x90, 60, 100, 48, 0x90, 60, 90, 48, 0x80, 60, 0, 48, 0xFF, 0x2F, 0,
        ];
        let mut file = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0".to_vec();
        file.push(track.len() as u8);
        file.extend(track);
        std::fs::write(&path, file).unwrap();
        let (tracks, _) = read_smf(&path).unwrap();
        let notes: Vec<_> = (tracks[0].notes.iter())
            .map(|n| (n.start, n.length, n.velocity))
            .collect();
        assert_eq!(notes, [(0, 960, 100), (480, 960, 90)]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_full_input_ring_ends_every_note() {
        let (mut tx, mut rx) = rtrb::RingBuffer::new(MIDI_RING);
        let mut lost = false;
        for _ in 0..MIDI_RING {
            pass_on(&mut tx, &mut lost, [0xB0, 1, 5]);
        }
        assert_eq!(tx.slots(), MIDI_RING / 4, "room for note-offs");
        for _ in 0..=MIDI_RING / 4 {
            pass_on(&mut tx, &mut lost, [0x80, 60, 0]);
        }
        assert!(lost);
        while rx.pop().is_ok() {}
        pass_on(&mut tx, &mut lost, [0x90, 62, 90]);
        assert_eq!(rx.pop(), Ok([0xB0, 123, 0]));
        assert_eq!(rx.pop(), Ok([0x90, 62, 90]));
        assert!(!lost);
    }

    #[test]
    fn files_at_another_resolution_and_controller_tracks_import() {
        let dir = std::env::temp_dir().join(format!("musiton-midi480-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("480.mid");
        let ev = |delta: u32, kind| TrackEvent {
            delta: u28::new(delta),
            kind,
        };
        let midi = |message| TrackEventKind::Midi {
            channel: u4::new(0),
            message,
        };
        let mut smf = Smf::new(Header::new(
            Format::Parallel,
            Timing::Metrical(u15::new(480)),
        ));
        smf.tracks.push(vec![
            ev(
                480,
                midi(MidiMessage::NoteOn {
                    key: u7::new(60),
                    vel: u7::new(100),
                }),
            ),
            ev(
                240,
                midi(MidiMessage::NoteOff {
                    key: u7::new(60),
                    vel: u7::new(0),
                }),
            ),
            ev(0, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ]);
        smf.tracks.push(vec![
            ev(
                960,
                midi(MidiMessage::Controller {
                    controller: u7::new(64),
                    value: u7::new(127),
                }),
            ),
            ev(0, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
        ]);
        smf.save(&path).unwrap();
        let (tracks, _) = read_smf(&path).unwrap();
        assert_eq!(tracks.len(), 2, "the controller-only track is kept");
        // 480 ticks at PPQ 480 are one beat: 960 ticks in Musiton.
        assert_eq!(
            (tracks[0].notes[0].start, tracks[0].notes[0].length),
            (960, 480)
        );
        assert_eq!(tracks[1].cc[0].tick, 1920);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
