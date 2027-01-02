//! Makes a project that was read from a damaged (or wrongly edited) file safe to use: the
//! rest of the program relies on unique ids, finite numbers, places within reach and a
//! signal flow without circles. A project Musiton wrote itself comes out unchanged.

use std::collections::{BTreeMap, HashSet};

use musiton_core::ids::{ClipId, DeviceId, MarkerId, TrackId};
use musiton_core::{MeterChange, TempoMap, Tick, TimeSig, PPQ};

use crate::{
    ChannelStrip, Clip, DeviceKind, MidiClip, ModKind, OutputRoute, Project, Track, TrackKind, Warp,
};

/// Highest bar of a song: far beyond any real one, and far from any overflow.
const LAST_BAR: i64 = 100_000;
/// Farthest place, and longest length.
const LAST_TICK: i64 = LAST_BAR * 4 * PPQ;
/// Levels beyond this in either direction (dB) are damage.
const LOUDEST_DB: f32 = 200.0;

/// What was repaired: a description, and how often.
#[derive(Default)]
struct Report(BTreeMap<&'static str, usize>);

impl Report {
    fn add(&mut self, what: &'static str) {
        *self.0.entry(what).or_default() += 1;
    }

    /// Keeps `tick` within `low` and the last tick.
    fn tick(&mut self, tick: &mut Tick, low: i64) {
        let inside = tick.0.clamp(low, LAST_TICK);
        if inside != tick.0 {
            tick.0 = inside;
            self.add("places or lengths out of reach");
        }
    }

    /// Replaces a value that is no number with `default`.
    fn number(&mut self, value: &mut f32, default: f32) {
        if !value.is_finite() {
            *value = default;
            self.add(NO_NUMBER);
        }
    }

    /// Keeps a level (dB) within what can be calculated with.
    fn level(&mut self, value: &mut f32, default: f32) {
        self.number(value, default);
        let inside = value.clamp(-LOUDEST_DB, LOUDEST_DB);
        if inside != *value {
            *value = inside;
            self.add("levels out of reach");
        }
    }

    /// Keeps a MIDI value within `highest`.
    fn midi(&mut self, value: &mut u8, highest: u8) {
        if *value > highest {
            *value = highest;
            self.add("notes with impossible values");
        }
    }

    fn sig(&mut self, sig: &mut TimeSig) {
        let valid = TimeSig::new(sig.num, sig.den);
        if valid != *sig {
            *sig = valid;
            self.add("impossible time signatures");
        }
    }
}

const NO_NUMBER: &str = "settings without a valid number";
const SAME_ID: &str = "parts with the same internal number";

/// What opening `p` again would repair (empty: nothing).
pub fn damage(p: &Project) -> Vec<String> {
    repair(&mut p.clone())
}

/// Brings what the rest of the program could not work with into reach, in a song from a file
/// of ours or of another program; returns a line for each kind of damage (empty: nothing was wrong).
pub fn repair(p: &mut Project) -> Vec<String> {
    let mut report = Report::default();
    ids(p, &mut report);
    song(p, &mut report);
    strip(&mut p.master, &mut report);
    for t in &mut p.tracks {
        track(t, &mut report);
    }
    circles(p, &mut report);
    folders(p, &mut report);
    let lines = report.0.into_iter();
    lines.map(|(what, n)| format!("{n} × {what}")).collect()
}

/// Every id once, and `next_id` above all of them.
fn ids(p: &mut Project, report: &mut Report) {
    // Older versions forgot to count some clips on: no damage worth a message.
    p.count_ids();
    let mut next = p.next_id;
    let mut fresh = || {
        report.add(SAME_ID);
        next += 1;
        next - 1
    };
    let (mut tracks, mut clips) = (HashSet::new(), HashSet::new());
    let (mut devices, mut markers) = (HashSet::new(), HashSet::new());
    for t in &mut p.tracks {
        if !tracks.insert(t.id) {
            t.id = TrackId(fresh());
        }
        for c in &mut t.clips {
            if !clips.insert(c.id()) {
                let link = c.link();
                c.set_id(ClipId(fresh()));
                c.set_link(link);
            }
        }
        let mut here = HashSet::new();
        let mut changed = Vec::new();
        for d in t.devices.iter_mut().chain(&mut t.midi_effects) {
            let old = d.id;
            if !devices.insert(old) {
                d.id = DeviceId(fresh());
                // The automation of this track means its own device.
                if !here.contains(&old) {
                    changed.push((old, d.id));
                }
            }
            here.insert(old);
        }
        t.retarget(&changed);
    }
    for m in &mut p.markers {
        if !markers.insert(m.id) {
            m.id = MarkerId(fresh());
        }
    }
    p.next_id = next;
}

/// What belongs to the whole song.
fn song(p: &mut Project, report: &mut Report) {
    if !(8_000..=768_000).contains(&p.sample_rate) {
        p.sample_rate = Project::default().sample_rate;
        report.add("impossible sample rate");
    }
    report.sig(&mut p.time_sig);
    let reachable = |c: &MeterChange| c.bar <= LAST_BAR;
    if !p.meter_changes.iter().all(reachable) {
        p.meter_changes.retain(reachable);
        report.add("time signature changes out of reach");
    }
    for c in &mut p.meter_changes {
        report.sig(&mut c.sig);
    }
    let mut points = p.tempo.points().to_vec();
    points.retain(|t| t.tick.0 <= LAST_TICK);
    if points.len() != p.tempo.points().len() {
        p.tempo = TempoMap::from_points(points);
        report.add("tempo changes out of reach");
    }
    for range in [&mut p.loop_range, &mut p.punch_range] {
        let reach = 0..=LAST_TICK;
        if range.is_some_and(|(a, b)| !reach.contains(&a.0) || !reach.contains(&b.0)) {
            *range = None;
            report.add("places or lengths out of reach");
        }
    }
    for m in &mut p.markers {
        report.tick(&mut m.tick, 0);
    }
    for c in &mut p.chords {
        report.tick(&mut c.tick, 0);
    }
    for pad in p.pads.iter_mut().flatten() {
        report.tick(&mut pad.length, 0);
        notes(&mut pad.notes, report);
    }
}

fn strip(s: &mut ChannelStrip, report: &mut Report) {
    report.level(&mut s.gain_db, 0.0);
    report.number(&mut s.pan, 0.0);
    for send in &mut s.sends {
        report.level(&mut send.level_db, -6.0);
    }
}

fn track(t: &mut Track, report: &mut Report) {
    strip(&mut t.strip, report);
    for c in &mut t.clips {
        match c {
            Clip::Midi(MidiClip {
                start,
                length,
                notes: n,
                cc,
                ..
            }) => {
                report.tick(start, 0);
                report.tick(length, 0);
                notes(n, report);
                for c in cc {
                    report.tick(&mut c.tick, -LAST_TICK);
                }
            }
            Clip::Audio(a) => {
                report.tick(&mut a.start, 0);
                for length in [&mut a.length, &mut a.fade_in, &mut a.fade_out, &mut a.decay] {
                    report.tick(length, 0);
                }
                report.level(&mut a.gain_db, 0.0);
                report.level(&mut a.sustain_db, 0.0);
                if let Some(w) = &mut a.warp {
                    warp(w, report);
                }
            }
        }
    }
    for lane in &mut t.automation {
        let n = lane.points.len();
        lane.points
            .retain(|p| p.value.is_finite() && p.curve.is_finite());
        if lane.points.len() != n {
            report.add(NO_NUMBER);
        }
        for p in &mut lane.points {
            report.tick(&mut p.tick, -LAST_TICK);
        }
        if !lane.points.is_sorted_by_key(|p| p.tick) {
            lane.points.sort_by_key(|p| p.tick);
            report.add("automation out of order");
        }
    }
    for m in &mut t.modulators {
        if let ModKind::Macro { value } = &mut m.kind {
            report.number(value, 0.0);
        }
        for x in &mut m.targets {
            report.number(&mut x.amount, 0.0);
        }
    }
    for d in t.devices.iter_mut().chain(&mut t.midi_effects) {
        if let DeviceKind::Builtin {
            params, samples, ..
        } = &mut d.kind
        {
            let n = params.len();
            params.retain(|(_, v)| v.is_finite());
            if params.len() != n {
                report.add(NO_NUMBER);
            }
            for z in samples {
                report.number(&mut z.tune, 0.0);
            }
        }
    }
}

fn notes(notes: &mut [crate::Note], report: &mut Report) {
    for n in notes {
        report.tick(&mut n.start, -LAST_TICK);
        report.tick(&mut n.length, 0);
        report.midi(&mut n.pitch, 127);
        report.midi(&mut n.velocity, 127);
        report.midi(&mut n.channel, 15);
    }
}

/// Markers rise in the file and in the song, those before the clip's start in both.
fn warp(w: &mut Warp, report: &mut Report) {
    if !w.bpm.is_finite() || w.bpm <= 0.0 {
        w.bpm = 120.0;
        report.add(NO_NUMBER);
    }
    let n = w.markers.len();
    let sorted = w.markers.is_sorted_by(|a, b| a.secs <= b.secs);
    w.markers.retain(|m| {
        let same_side = m.secs != 0.0 && (m.secs > 0.0) == (m.tick.0 > 0);
        m.secs.is_finite() && m.tick.0 != 0 && same_side && m.tick.0.abs() <= LAST_TICK
    });
    w.markers.sort_by(|a, b| a.secs.total_cmp(&b.secs));
    let mut last = Tick(i64::MIN);
    w.markers.retain(|m| {
        let rises = m.tick >= last;
        if rises {
            last = m.tick;
        }
        rises
    });
    if !sorted || w.markers.len() != n {
        report.add("warped clips with impossible markers");
    }
}

/// Outputs and sends that lead back to where they start would silence the whole song.
fn circles(p: &mut Project, report: &mut Report) {
    for i in 0..p.tracks.len() {
        let Some(id) = p.tracks.get(i).map(|t| t.id) else {
            return;
        };
        let returns = |p: &Project, to: TrackId| {
            p.track(to).is_some_and(|t| t.kind == TrackKind::Bus) && p.feeds(to, id)
        };
        let output = p.tracks.get(i).map(|t| t.output);
        if matches!(output, Some(OutputRoute::Bus(b)) if returns(p, b)) {
            if let Some(t) = p.tracks.get_mut(i) {
                t.output = OutputRoute::Master;
                report.add(CIRCLE);
            }
        }
        let sends = p.tracks.get(i).map_or(Vec::new(), |t| {
            t.strip.sends.iter().map(|s| s.target).collect::<Vec<_>>()
        });
        for to in sends {
            if !returns(p, to) {
                continue;
            }
            if let Some(t) = p.tracks.get_mut(i) {
                t.strip.sends.retain(|s| s.target != to);
                report.add(CIRCLE);
            }
        }
    }
}

/// Every track lies in a folder that is there and not inside itself.
fn folders(p: &mut Project, report: &mut Report) {
    for i in 0..p.tracks.len() {
        let Some((id, Some(parent))) = p.tracks.get(i).map(|t| (t.id, t.parent)) else {
            continue;
        };
        match p.track(parent).map(|t| t.kind) {
            Some(TrackKind::Folder) if !p.ancestors(id).any(|a| a == id) => continue,
            Some(_) => {
                report.add("tracks in impossible folders");
            }
            // Older versions left tracks behind when their folder was deleted: no damage
            // worth a message.
            None => {}
        }
        if let Some(t) = p.tracks.get_mut(i) {
            t.parent = None;
        }
    }
}

const CIRCLE: &str = "buses that fed themselves";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Asset, AudioClip, AutoPoint, AutomationLane, DeviceSlot, Marker, Note, ParamTarget,
        SendRoute, WarpMarker,
    };
    use musiton_core::ids::AssetId;

    fn bus(id: u64, output: OutputRoute) -> Track {
        Track {
            id: TrackId(id),
            kind: TrackKind::Bus,
            output,
            ..Track::default()
        }
    }

    #[test]
    fn folders_that_hold_themselves_are_opened() {
        let inside = |id, kind, parent: Option<u64>| Track {
            id: TrackId(id),
            kind,
            parent: parent.map(TrackId),
            ..Track::default()
        };
        let mut p = Project {
            next_id: 10,
            tracks: vec![
                inside(1, TrackKind::Folder, Some(2)),
                inside(2, TrackKind::Folder, Some(1)),
                inside(3, TrackKind::Audio, Some(2)),
                inside(4, TrackKind::Audio, Some(3)),
                inside(5, TrackKind::Audio, Some(99)),
            ],
            ..Project::default()
        };
        assert_eq!(repair(&mut p), ["2 × tracks in impossible folders"]);
        let parents: Vec<_> = p.tracks.iter().map(|t| t.parent.map(|x| x.0)).collect();
        assert_eq!(parents, [None, Some(1), Some(2), None, None]);
    }

    #[test]
    fn a_healthy_project_stays_as_it_is() {
        let mut p = Project {
            next_id: 10,
            tracks: vec![
                bus(1, OutputRoute::Bus(TrackId(2))),
                bus(2, OutputRoute::Master),
            ],
            ..Project::default()
        };
        let mut w = Warp::new(97.0);
        w.put(-1.0, Tick(-1500));
        w.put(1.0, Tick(1700));
        p.tracks[0].clips.push(Clip::Audio(AudioClip {
            id: ClipId(3),
            warp: Some(w),
            ..AudioClip::default()
        }));
        let before = p.clone();
        assert_eq!(repair(&mut p), Vec::<String>::new());
        assert_eq!(p, before);
        // A counter that is behind is moved on without a word.
        p.next_id = 2;
        assert_eq!(repair(&mut p), Vec::<String>::new());
        assert_eq!(p.next_id, 4);
        assert!(repair(&mut Project::default()).is_empty());
    }

    #[test]
    fn same_ids_become_different_ones_and_keep_their_automation() {
        let with_device = |id| {
            let mut t = bus(id, OutputRoute::Master);
            t.devices.push(DeviceSlot::builtin(DeviceId(7), "eq"));
            t.automation.push(AutomationLane {
                target: ParamTarget::Device {
                    device: DeviceId(7),
                    param: 1,
                },
                points: Vec::new(),
                mode: Default::default(),
            });
            t
        };
        let mut p = Project {
            next_id: 3,
            tracks: vec![with_device(1), with_device(1)],
            assets: vec![Asset {
                id: AssetId(40),
                file: String::new(),
            }],
            ..Project::default()
        };
        assert!(!repair(&mut p).is_empty());
        let (a, b) = (&p.tracks[0], &p.tracks[1]);
        assert_ne!(a.id, b.id);
        assert_eq!(a.devices[0].id, DeviceId(7));
        assert!(b.devices[0].id.0 > 40);
        for t in [a, b] {
            let own = matches!(t.automation[0].target,
                ParamTarget::Device { device, .. } if device == t.devices[0].id);
            assert!(own);
        }
        assert!(p.next_id > b.devices[0].id.0);
        assert!(repair(&mut p).is_empty(), "once is enough");
    }

    #[test]
    fn impossible_values_and_circles_are_gone_afterwards() {
        let mut p = Project {
            next_id: 50,
            time_sig: TimeSig { num: 0, den: 0 },
            tracks: vec![
                bus(1, OutputRoute::Bus(TrackId(2))),
                bus(2, OutputRoute::Bus(TrackId(1))),
            ],
            markers: vec![Marker {
                id: MarkerId(3),
                tick: Tick(i64::MAX),
                name: String::new(),
            }],
            meter_changes: vec![MeterChange {
                bar: i64::MAX,
                sig: TimeSig::default(),
            }],
            ..Project::default()
        };
        let marker = |secs, tick| WarpMarker {
            secs,
            tick: Tick(tick),
        };
        p.master.gain_db = f32::NAN;
        p.master.pan = f32::INFINITY;
        let t = &mut p.tracks[0];
        t.strip.gain_db = 1e30;
        t.strip.sends.push(SendRoute {
            target: TrackId(2),
            ..SendRoute::default()
        });
        t.clips.push(Clip::Audio(AudioClip {
            id: ClipId(4),
            start: Tick(i64::MAX),
            length: Tick(i64::MAX),
            warp: Some(Warp {
                bpm: f64::NAN,
                markers: vec![
                    marker(2.0, 3000),
                    marker(1.0, 2000),
                    marker(3.0, 2500),
                    marker(f64::NAN, 9000),
                ],
            }),
            ..AudioClip::default()
        }));
        t.clips.push(Clip::Midi(MidiClip {
            id: ClipId(5),
            notes: vec![Note {
                pitch: 200,
                velocity: 100,
                start: Tick(0),
                length: Tick(1),
                channel: 99,
                lyric: Default::default(),
                bend: Default::default(),
                skip: 0,
                shade: Default::default(),
            }],
            ..MidiClip::default()
        }));
        let point = |tick, value| AutoPoint {
            tick: Tick(tick),
            value,
            curve: 0.0,
        };
        t.automation.push(AutomationLane {
            target: ParamTarget::Volume,
            points: vec![point(900, 1.0), point(i64::MIN, 0.5), point(0, f32::NAN)],
            mode: Default::default(),
        });
        assert!(!repair(&mut p).is_empty());
        assert!(!p.feeds(TrackId(1), TrackId(2)) || !p.feeds(TrackId(2), TrackId(1)));
        assert_eq!(p.time_sig.num, 1);
        // Nothing of this overflows any more.
        p.meter().bar_tick(LAST_BAR);
        let t = &p.tracks[0];
        assert!(t.clips[0].end() > t.clips[0].start());
        let Clip::Audio(a) = &t.clips[0] else {
            unreachable!()
        };
        let ticks: Vec<i64> = a
            .warp
            .iter()
            .flat_map(|w| &w.markers)
            .map(|m| m.tick.0)
            .collect();
        assert_eq!(ticks, [2000, 3000]);
        assert_eq!(
            t.automation[0].value_at(0.0).map(f32::is_finite),
            Some(true)
        );
        assert!(repair(&mut p).is_empty(), "once is enough");
    }
}
