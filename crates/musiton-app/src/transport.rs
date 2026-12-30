//! Transport bar: play/stop, position, tempo, time signature, metronome, loop.

use eframe::egui;
use musiton_core::scale::SongKeys;
use musiton_core::{Meter, MeterChange, SamplePos, TempoMap, Tick, TimeSig};
use musiton_engine::{EngineCommand, EngineHandle, EnginePrefs};

use crate::settings::OnStop;
use musiton_project::{Edit, Project};
use musiton_ui::icons::{Icon, IconButton};
use musiton_ui::key_edit::KeyPopup;
use musiton_ui::keymap::{self, Command};

/// Keeps the engine's transport settings in step with the project (sends only changes).
#[derive(Default)]
pub struct EngineSync {
    tempo: Option<TempoMap>,
    meter: Option<Meter>,
    keys: Option<SongKeys>,
    loop_range: Option<Option<(Tick, Tick)>>,
    metronome: Option<bool>,
    punch: Option<Option<(Tick, Tick)>>,
    prefs: Option<EnginePrefs>,
}

impl EngineSync {
    /// Forgets what was sent (call after starting a new engine).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Sends the user's wishes if they changed since the last call.
    pub fn sync_prefs(&mut self, prefs: EnginePrefs, engine: &mut EngineHandle) {
        if self.prefs != Some(prefs) {
            self.prefs = Some(prefs);
            engine.send(EngineCommand::SetPrefs(prefs));
        }
    }

    /// Sends whatever changed in `project` since the last call.
    pub fn sync(&mut self, project: &Project, engine: &mut EngineHandle) {
        if self.tempo.as_ref() != Some(&project.tempo) {
            self.tempo = Some(project.tempo.clone());
            engine.send(EngineCommand::SetTempoMap(Box::new(project.tempo.clone())));
        }
        let meter = project.meter();
        if self.meter.as_ref() != Some(&meter) {
            engine.send(EngineCommand::SetMeter(Box::new(meter.clone())));
            self.meter = Some(meter);
        }
        if self.keys.as_ref() != Some(&project.keys) {
            self.keys = Some(project.keys.clone());
            engine.send(EngineCommand::SetKeys(Box::new(project.keys.clone())));
        }
        let range = project.loop_range.filter(|_| project.loop_enabled);
        if self.loop_range != Some(range) {
            self.loop_range = Some(range);
            engine.send(EngineCommand::SetLoop(range));
        }
        if self.metronome != Some(project.metronome) {
            self.metronome = Some(project.metronome);
            engine.send(EngineCommand::SetMetronome(project.metronome));
        }
        let punch = project.punch_range.filter(|_| project.punch_enabled);
        if self.punch != Some(punch) {
            self.punch = Some(punch);
            engine.send(EngineCommand::SetPunch(punch));
        }
    }
}

/// Bar-based range editor ("from bar N, length M bars"). Returns the new range and
/// whether it comes from an ongoing drag.
fn bar_range(
    ui: &mut egui::Ui,
    range: Option<(Tick, Tick)>,
    meter: &Meter,
) -> Option<((Tick, Tick), bool)> {
    let (start, end) = range.unwrap_or((Tick(0), meter.bar_tick(4)));
    let mut start_bar = meter.bar_index(start) + 1;
    let mut len_bars = (meter.bar_index(Tick(end.0 - 1)) + 1 - (start_bar - 1)).max(1);
    ui.label("from bar");
    let r1 = ui.add(egui::DragValue::new(&mut start_bar).range(1..=999));
    ui.label("length");
    let r2 = ui.add(
        egui::DragValue::new(&mut len_bars)
            .range(1..=64)
            .suffix(" bars"),
    );
    if !(r1.changed() || r2.changed()) {
        return None;
    }
    let merge = (r1.dragged() && !r1.drag_started()) || (r2.dragged() && !r2.drag_started());
    Some((
        (
            meter.bar_tick(start_bar - 1),
            meter.bar_tick(start_bar - 1 + len_bars),
        ),
        merge,
    ))
}

/// What the transport bar wants the app to do.
#[derive(Default)]
pub struct TransportOutput {
    /// Undoable project edits, with "merge with previous" flag (true while dragging).
    pub edits: Vec<(Edit, bool)>,
    /// Non-undoable project setting changed (loop on/off, metronome).
    pub settings_changed: bool,
    /// "Retry" was pressed: discard the takes being recorded and record again from this
    /// song position (samples).
    pub retry: Option<u64>,
    /// The count-in length was changed (bars).
    pub count_in_changed: Option<u8>,
    /// "Capture" was pressed.
    pub capture: bool,
    /// The song's key was changed.
    pub keys: Option<SongKeys>,
}

/// Transport bar UI state.
#[derive(Default)]
pub struct Transport {
    /// Play a quiet 440 Hz sine to check the audio output (Options menu).
    pub test_tone: bool,
    /// MIDI recording adds to existing notes (true) or replaces them (false).
    pub overdub: bool,
    /// Start or stop playback on the next frame, like the Play button (remote control).
    pub toggle_play: bool,
    /// There is something for "Capture" to keep.
    pub can_capture: bool,
    /// List every instrument and preset, not only those of the song's genre.
    pub show_all: bool,
    /// Bars counted in before recording starts from a standing song (0 = none).
    pub count_in_bars: u8,
    /// Where the "Stop" button puts the song.
    pub on_stop: OnStop,
    /// Where the current recording started (samples), for "Retry".
    rec_start: Option<u64>,
    /// Where the last playback started (samples): "Stop" goes back there.
    play_start: Option<u64>,
    tap: TapTempo,
    key_popup: KeyPopup,
}

impl Transport {
    /// A transport bar that counts in `bars` bars before recording.
    pub fn with_count_in(bars: u8) -> Self {
        Self {
            count_in_bars: bars,
            ..Self::default()
        }
    }
}

/// The engine commands that start recording at `pos` (samples): with a count-in of
/// `bars` bars when the song stands still.
pub fn record_commands(
    project: &Project,
    pos: u64,
    sample_rate: f64,
    playing: bool,
    bars: u8,
) -> Vec<EngineCommand> {
    let mut cmds = vec![EngineCommand::SetRecording(true)];
    if playing {
        return cmds;
    }
    let tick = project.tempo.sample_to_tick(pos as f64, sample_rate);
    let sig = project.meter().sig_at(Tick(tick.round() as i64));
    let beat_secs = 60.0 / project.tempo.bpm_at(tick).max(1.0) * 4.0 / f64::from(sig.den.max(1));
    let beats = u32::from(bars) * u32::from(sig.num);
    if beats == 0 {
        cmds.push(EngineCommand::Play);
    } else {
        cmds.push(EngineCommand::CountIn {
            beats,
            beat_samples: (beat_secs * sample_rate).round() as u64,
            beats_per_bar: u32::from(sig.num),
        });
    }
    cmds
}

/// Tap tempo: the tempo of the last few taps.
#[derive(Default)]
struct TapTempo {
    taps: Vec<std::time::Instant>,
}

impl TapTempo {
    /// Taps more than this far apart start a new count.
    const RESET: std::time::Duration = std::time::Duration::from_secs(2);
    /// Taps averaged.
    const KEEP: usize = 6;

    /// Registers a tap at `now`. Returns the tempo from the second tap on, and whether
    /// this tap continues a count (its tempo change joins the previous undo step).
    fn tap(&mut self, now: std::time::Instant) -> Option<(f64, bool)> {
        if self
            .taps
            .last()
            .is_some_and(|t| now.duration_since(*t) > Self::RESET)
        {
            self.taps.clear();
        }
        self.taps.push(now);
        if self.taps.len() > Self::KEEP {
            self.taps.remove(0);
        }
        let first = *self.taps.first()?;
        let gaps = self.taps.len().checked_sub(1).filter(|n| *n > 0)?;
        let beat = now.duration_since(first).as_secs_f64() / gaps as f64;
        let bpm = (60.0 / beat.max(1e-3)).clamp(20.0, 300.0);
        Some(((bpm * 10.0).round() / 10.0, self.taps.len() > 2))
    }
}

impl Transport {
    /// Draws the bar. Play/stop/locate go straight to the engine; project changes are
    /// returned as edits.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        project: &mut Project,
        engine: Option<&mut EngineHandle>,
    ) -> TransportOutput {
        let mut out = TransportOutput::default();
        let playing = engine.as_ref().is_some_and(|e| e.shared().playing());
        let recording = engine.as_ref().is_some_and(|e| e.shared().recording());
        let playhead_tick = engine.as_ref().map_or(0.0, |e| {
            project
                .tempo
                .sample_to_tick(e.shared().playhead() as f64, f64::from(e.sample_rate()))
        });
        let mut cmds = Vec::new();

        // Used up here so a focused button doesn't also react to the same key press.
        let ctx = ui.ctx().clone();
        let key = |command| keymap::pressed(&ctx, command);
        let play_key = key(Command::Play) || std::mem::take(&mut self.toggle_play);
        let home = key(Command::ToStart);
        let rec_key = key(Command::Record);
        let tap_key = key(Command::TapTempo);
        if key(Command::Loop) {
            project.loop_enabled = !project.loop_enabled;
            out.settings_changed = true;
        }
        ui.horizontal(|ui| {
            if ui
                .add(IconButton::new(Icon::ToStart, "Return to start"))
                .on_hover_text(keymap::hint(&ctx, "Return to start", Command::ToStart))
                .clicked()
                || home
            {
                cmds.push(EngineCommand::Locate(SamplePos(0)));
            }
            let counting = engine.as_ref().map_or(0, |e| e.shared().count_in()) > 0;
            let playhead_samples = engine.as_ref().map_or(0, |e| e.shared().playhead());
            let sample_rate = engine
                .as_ref()
                .map_or(48_000.0, |e| f64::from(e.sample_rate()));
            let busy = playing || counting;
            let (icon, name) = if busy {
                (Icon::Pause, "Pause")
            } else {
                (Icon::Play, "Play")
            };
            if ui
                .add(IconButton::new(icon, name))
                .on_hover_text(keymap::hint(
                    &ctx,
                    "Play / pause where it is",
                    Command::Play,
                ))
                .clicked()
                || play_key
            {
                if busy {
                    cmds.push(EngineCommand::Stop);
                    cmds.push(EngineCommand::SetRecording(false));
                } else {
                    self.play_start = Some(playhead_samples);
                    cmds.push(EngineCommand::Play);
                }
            }
            if ui
                .add_enabled(
                    busy || self.play_start.is_some(),
                    IconButton::new(Icon::Stop, "Stop"),
                )
                .on_hover_text(match self.on_stop {
                    OnStop::Back => "Stop and go back to where playing started",
                    OnStop::Stay => "Stop here",
                    OnStop::SongStart => "Stop and go to the start of the song",
                })
                .clicked()
            {
                cmds.push(EngineCommand::Stop);
                cmds.push(EngineCommand::SetRecording(false));
                let began = self.play_start.take();
                let to = match self.on_stop {
                    OnStop::Back => began,
                    OnStop::Stay => None,
                    OnStop::SongStart => Some(0),
                };
                if let Some(p) = to {
                    cmds.push(EngineCommand::Locate(SamplePos(p)));
                }
            }
            let red = if recording {
                egui::Color32::from_rgb(255, 70, 70)
            } else {
                egui::Color32::from_rgb(205, 80, 80)
            };
            let record = IconButton::new(Icon::Record, "Record");
            if ui
                .add(record.selected(recording).color(red))
                .on_hover_text(keymap::hint(
                    &ctx,
                    "Record on armed tracks",
                    Command::Record,
                ))
                .clicked()
                || rec_key
            {
                if recording {
                    cmds.push(EngineCommand::SetRecording(false));
                } else {
                    if !busy {
                        self.play_start = Some(playhead_samples);
                    }
                    self.rec_start = Some(playhead_samples);
                    cmds.extend(record_commands(
                        project,
                        playhead_samples,
                        sample_rate,
                        busy,
                        self.count_in_bars,
                    ));
                }
            }
            if recording
                && ui
                    .button("Retry")
                    .on_hover_text("Throw away this take and record again from where it started")
                    .clicked()
            {
                cmds.push(EngineCommand::Stop);
                cmds.push(EngineCommand::SetRecording(false));
                out.retry = self.rec_start.or(Some(playhead_samples));
            }
            let before = self.count_in_bars;
            ui.menu_button("Recording", |ui| {
                ui.weak("Count-in when the song stands still");
                for (b, name) in [(0u8, "No count-in"), (1, "1 bar"), (2, "2 bars")] {
                    ui.radio_value(&mut self.count_in_bars, b, name);
                }
                ui.separator();
                ui.checkbox(&mut self.overdub, "Overdub").on_hover_text(
                    "MIDI recording: add to existing notes instead of replacing them",
                );
                if ui
                    .checkbox(&mut project.punch_enabled, "Punch in/out")
                    .on_hover_text("Record only inside the punch range (set next to Loop)")
                    .changed()
                {
                    out.settings_changed = true;
                }
            })
            .response
            .on_hover_text("Count-in, overdub and punch in/out");
            let capture = egui::Button::new("Capture");
            out.capture = ui
                .add_enabled(self.can_capture, capture)
                .on_hover_text(keymap::hint(
                    &ctx,
                    "Make a clip of what you just played on the MIDI keyboard, although \
                     nothing was recorded",
                    Command::Capture,
                ))
                .on_disabled_hover_text("Play something on your MIDI keyboard first")
                .clicked()
                || key(Command::Capture);
            if self.count_in_bars != before {
                out.count_in_changed = Some(self.count_in_bars);
            }
            // The song position.
            if let Some(e) = engine.as_ref() {
                let pos = e.shared().playhead() as f64;
                let tick = project.tempo.sample_to_tick(pos, sample_rate);
                // Rounded: a sample position maps back to a tick a hair early.
                let bbt = project.meter().bbt(Tick(tick.round() as i64));
                let secs = pos / sample_rate;
                let left = e.shared().count_in();
                let text = if left > 0 {
                    format!("Count-in {left}")
                } else {
                    format!("{bbt}  {:02}:{:06.3}", (secs / 60.0).floor(), secs % 60.0)
                };
                musiton_ui::look::display(ui, text);
                if left > 0 {
                    ui.ctx().request_repaint();
                }
            }
            ui.separator();

            self.tempo_ui(ui, project, playhead_tick, tap_key, &mut out);

            let meter = project.meter();
            time_sig_ui(ui, project, &meter, playhead_tick, &mut out);
            self.key_ui(ui, project, &meter, playhead_tick, &mut out);
            ui.separator();

            loop_punch_ui(ui, project, &meter, &mut out);
        });

        if let Some(e) = engine {
            for cmd in cmds {
                e.send(cmd);
            }
            e.shared().set_test_tone(self.test_tone);
        }
        out
    }

    /// Tempo at the playhead and tap tempo.
    fn tempo_ui(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        playhead_tick: f64,
        tap_key: bool,
        out: &mut TransportOutput,
    ) {
        ui.label("BPM");
        let mut bpm = project.tempo.bpm_at(playhead_tick);
        let r = ui
            .add(
                egui::DragValue::new(&mut bpm)
                    .range(crate::settings::NewSong::TEMPOS)
                    .speed(0.2)
                    .fixed_decimals(1),
            )
            .on_hover_text(
                "Tempo at the playhead. With tempo changes, this edits the section the \
                 playhead is in (see the Tempo lane).",
            );
        if r.changed() {
            let merge = r.dragged() && !r.drag_started();
            let tempo = project.tempo.with_bpm_at(playhead_tick, bpm);
            out.edits.push((Edit::SetTempo(tempo), merge));
        }
        let tapped = ui
            .button("Tap")
            .on_hover_text("Tap the beat a few times to set the tempo (T)")
            .clicked()
            || tap_key;
        if tapped {
            if let Some((bpm, merge)) = self.tap.tap(std::time::Instant::now()) {
                let tempo = project.tempo.with_bpm_at(playhead_tick, bpm);
                out.edits.push((Edit::SetTempo(tempo), merge));
            }
        }
    }
}

impl Transport {
    /// The song's key at the playhead, with adding or removing a change there.
    fn key_ui(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        meter: &Meter,
        playhead_tick: f64,
        out: &mut TransportOutput,
    ) {
        ui.label("Key");
        let keys = &project.keys;
        let here = Tick(playhead_tick.round() as i64);
        let mark = keys.mark_at(here);
        let name = match mark {
            None => "None".to_owned(),
            Some(m) => m.scale().map_or("?".to_owned(), |s| s.name()),
        };
        let r = ui.button(name).on_hover_text(
            "The song's key: the piano roll shows it, and scale and chord effects follow it",
        );
        if r.clicked() {
            let tick = mark.map_or(Tick(0), |m| m.tick);
            self.key_popup.open(keys, tick, r.rect.left_bottom());
        }
        let bar = meter.bar_index(here);
        let start = meter.bar_tick(bar);
        if let Some(m) = mark.filter(|m| m.tick.0 > 0) {
            ui.weak(format!("from bar {}", meter.bar_index(m.tick) + 1));
            let remove = ui.small_button("×").on_hover_text("Remove this key change");
            if remove.clicked() {
                out.keys = Some(keys.without(m.tick));
            }
        }
        if mark.is_some_and(|m| m.tick < start) {
            let add = ui.small_button("+").on_hover_text(format!(
                "Change the key at bar {} (the playhead's bar)",
                bar + 1
            ));
            if add.clicked() {
                self.key_popup.open(keys, start, add.rect.left_bottom());
            }
        }
        if let Some(new) = self.key_popup.show(ui, keys) {
            out.keys = Some(new);
        }
    }
}

/// The song's genre environment and the "show all" switch (top of the browser).
pub fn genre_ui(ui: &mut egui::Ui, project: &mut Project, show_all: &mut bool) -> bool {
    use musiton_devices::genres::{genre, GENRES};
    let current = project.genre.as_deref().and_then(genre);
    let mut chosen = current.map(|g| g.id);
    egui::ComboBox::from_id_salt("genre")
        .selected_text(current.map_or("All sounds", |g| g.name))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut chosen, None, "All sounds");
            for g in GENRES {
                ui.selectable_value(&mut chosen, Some(g.id), g.name);
            }
        })
        .response
        .on_hover_text("Environment: instrument and preset lists show only what fits this genre");
    let changed = chosen != current.map(|g| g.id);
    if changed {
        project.genre = chosen.map(str::to_owned);
    }
    if current.is_some() {
        ui.checkbox(show_all, "Show all")
            .on_hover_text("List every instrument and preset, not only this genre's");
    }
    changed
}

/// The time signature at the playhead, with adding or removing a change there.
fn time_sig_ui(
    ui: &mut egui::Ui,
    project: &Project,
    meter: &Meter,
    playhead_tick: f64,
    out: &mut TransportOutput,
) {
    ui.label("Time sig");
    // The signature at the playhead: the song's first one or a later change.
    let playhead_bar = meter.bar_index(Tick(playhead_tick.round() as i64)) + 1;
    let change = project
        .meter_changes
        .iter()
        .enumerate()
        .filter(|(_, c)| c.bar > 1 && c.bar <= playhead_bar)
        .max_by_key(|(_, c)| c.bar)
        .map(|(i, c)| (i, *c));
    let mut sig = change.map_or(project.time_sig, |(_, c)| c.sig);
    let mut sig_changed = ui
        .add(egui::DragValue::new(&mut sig.num).range(1..=32))
        .changed();
    ui.label("/");
    egui::ComboBox::from_id_salt("den")
        .width(40.0)
        .selected_text(sig.den.to_string())
        .show_ui(ui, |ui| {
            for d in [2u8, 4, 8, 16] {
                sig_changed |= ui
                    .selectable_value(&mut sig.den, d, d.to_string())
                    .changed();
            }
        });
    if sig_changed {
        match change {
            Some((i, _)) => {
                let mut changes = project.meter_changes.clone();
                if let Some(c) = changes.get_mut(i) {
                    c.sig = sig;
                }
                out.edits.push((Edit::SetMeterChanges(changes), false));
            }
            None => out.edits.push((Edit::SetTimeSig(sig), false)),
        }
    }
    match change {
        Some((i, c)) => {
            ui.weak(format!("from bar {}", c.bar));
            if ui
                .small_button("×")
                .on_hover_text("Remove this time signature change")
                .clicked()
            {
                let mut changes = project.meter_changes.clone();
                changes.remove(i);
                out.edits.push((Edit::SetMeterChanges(changes), false));
            }
        }
        None if playhead_bar > 1
            && ui
                .small_button("+")
                .on_hover_text(format!(
                    "Start a new time signature at bar {playhead_bar} (the playhead's bar)"
                ))
                .clicked() =>
        {
            let mut changes = project.meter_changes.clone();
            changes.push(MeterChange {
                bar: playhead_bar,
                // Something different, so the change shows; edit it next.
                sig: if sig == TimeSig::new(4, 4) {
                    TimeSig::new(3, 4)
                } else {
                    TimeSig::new(4, 4)
                },
            });
            out.edits.push((Edit::SetMeterChanges(changes), false));
        }
        None => {}
    }
}

/// Metronome, loop and punch switches with their bar ranges.
fn loop_punch_ui(
    ui: &mut egui::Ui,
    project: &mut Project,
    meter: &Meter,
    out: &mut TransportOutput,
) {
    if ui
        .add(IconButton::new(Icon::Metronome, "Metronome").selected(project.metronome))
        .on_hover_text("Metronome: click track while playing and recording")
        .clicked()
    {
        project.metronome = !project.metronome;
        out.settings_changed = true;
    }
    if ui
        .add(IconButton::new(Icon::Loop, "Loop").selected(project.loop_enabled))
        .on_hover_text(keymap::hint(
            ui.ctx(),
            "Loop: repeat the loop range",
            Command::Loop,
        ))
        .clicked()
    {
        project.loop_enabled = !project.loop_enabled;
        out.settings_changed = true;
    }
    if let Some((r, merge)) = bar_range(ui, project.loop_range, meter) {
        out.edits.push((Edit::SetLoop(Some(r)), merge));
    }
    if project.punch_enabled {
        ui.separator();
        if ui
            .toggle_value(&mut project.punch_enabled, "Punch")
            .on_hover_text("Record only inside the punch range (click to switch off)")
            .changed()
        {
            out.settings_changed = true;
        }
        if let Some((r, merge)) = bar_range(ui, project.punch_range, meter) {
            out.edits.push((Edit::SetPunch(Some(r)), merge));
        }
        if project.punch_range.is_none() {
            out.edits.push((Edit::SetPunch(project.loop_range), false));
        }
    }
}

#[cfg(test)]
mod tap_tests {
    use super::TapTempo;
    use std::time::{Duration, Instant};

    #[test]
    fn taps_give_the_tempo_and_a_pause_starts_over() {
        let mut t = TapTempo::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(t.tap(at(0)), None);
        assert_eq!(t.tap(at(500)), Some((120.0, false)));
        assert_eq!(t.tap(at(1000)), Some((120.0, true)));
        // 600 ms after the last tap: the average of all intervals.
        assert_eq!(t.tap(at(1600)), Some((112.5, true)));
        // A long pause starts a new count.
        assert_eq!(t.tap(at(5000)), None);
        assert_eq!(t.tap(at(5400)), Some((150.0, false)));
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn recording_from_a_standing_song_counts_in() {
        let p = Project {
            tempo: TempoMap::constant(120.0),
            ..Project::default()
        };
        let cmds = record_commands(&p, 0, 48_000.0, false, 2);
        assert!(matches!(cmds[0], EngineCommand::SetRecording(true)));
        assert!(matches!(
            cmds[1],
            EngineCommand::CountIn {
                beats: 8,
                beat_samples: 24_000,
                beats_per_bar: 4
            }
        ));
        assert!(matches!(
            record_commands(&p, 0, 48_000.0, false, 0)[1],
            EngineCommand::Play
        ));
        // While playing, recording just starts.
        assert_eq!(record_commands(&p, 0, 48_000.0, true, 2).len(), 1);
    }

    #[test]
    fn the_engine_gets_the_key_of_the_song() {
        use musiton_engine::node::{AudioIo, AudioNode, Event, ProcessContext};
        struct Root;
        impl AudioNode for Root {
            fn num_inputs(&self) -> usize {
                0
            }
            fn num_outputs(&self) -> usize {
                1
            }
            fn prepare(&mut self, _: f32, _: usize) {}
            fn process(&mut self, ctx: &ProcessContext, io: &mut AudioIo, _: &[Event]) {
                let root = ctx.key.map_or(-1.0, |k| f32::from(k.root));
                for ch in io.outputs() {
                    ch.fill(root);
                }
            }
            fn reset(&mut self) {}
        }
        let (mut h, mut e) = musiton_engine::create(48_000.0, 256);
        let mut b = musiton_engine::graph::GraphBuilder::new();
        let n = b.add(Box::new(Root));
        b.set_output(n);
        let graph = b.build(48_000.0, 256).unwrap();
        h.send(EngineCommand::SwapGraph(Box::new(graph)));
        let mut p = Project::default();
        let mut sync = EngineSync::default();
        let mut heard = |p: &Project, h: &mut EngineHandle| {
            sync.sync(p, h);
            musiton_engine::render_offline(&mut e, 2_048, 2, 256)
                .last()
                .copied()
        };
        assert_eq!(heard(&p, &mut h), Some(-1.0));
        p.keys = vec![musiton_core::scale::KeyMark {
            tick: Tick(0),
            root: 9,
            scale: 1,
        }]
        .into();
        assert_eq!(heard(&p, &mut h), Some(9.0));
        p.keys = Default::default();
        assert_eq!(heard(&p, &mut h), Some(-1.0));
    }
}
