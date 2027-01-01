//! The load window: measures while it is open, keeps the history of the last minutes and
//! shows both ([`musiton_ui::load_view`]).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use musiton_engine::load::NodeLoads;
use musiton_engine::{EngineShared, WorkDone};
use musiton_project::{DeviceKind, DeviceSlot, Project, TrackKind};
use musiton_ui::load_view::{
    Frames, History, LoadAction, LoadInput, LoadView, Moment, Part, TrackLoad, KEPT, STEP_SECS,
};
use musiton_ui::UiAction;

use crate::engine_graph::GraphInfo;
use crate::settings::WindowPlace;
use crate::system_load::Watch;

/// How long the assistant's question waits for sound.
const PATIENCE: Duration = Duration::from_secs(3);
/// Share of the newest value in the shown one (the rest is what was shown before).
const NEWEST: f32 = 0.5;

/// The window and what it has measured.
#[derive(Default)]
pub(crate) struct LoadWindow {
    pub(crate) open: bool,
    /// Bring the window to the front, over the main one.
    fetch: bool,
    view: LoadView,
    history: History,
    last: Option<Sample>,
    nodes: NodeRates,
    helpers: Vec<f32>,
    tracks: Vec<TrackLoad>,
    /// Reads the computer's values while the window is open.
    watch: Option<Watch>,
    frames: FrameTimes,
    /// Where the window is now.
    place: Option<WindowPlace>,
    /// The assistant wants to know what the tracks cost; answered when it is measured.
    asked: Vec<(Instant, std::sync::mpsc::Sender<serde_json::Value>)>,
}

/// The engine's counters at one moment.
struct Sample {
    at: Instant,
    work: WorkDone,
    xruns: u64,
    bar: Option<f64>,
}

/// What each node of the playing graph costs.
#[derive(Default)]
struct NodeRates {
    of: Arc<NodeLoads>,
    /// Counters at the last look (empty = not measured yet).
    before: Vec<u64>,
    /// Share of the time there is, by node (empty = not known yet).
    rates: Vec<f32>,
}

impl NodeRates {
    /// Takes the counters of `loads` after `audio` more nanoseconds of sound.
    fn update(&mut self, loads: &Arc<NodeLoads>, audio: u64) {
        if !Arc::ptr_eq(&self.of, loads) {
            *self = Self {
                of: loads.clone(),
                ..Self::default()
            };
        }
        let now = loads.all();
        if !self.before.is_empty() && audio > 0 {
            let first = self.rates.is_empty();
            self.rates.resize(now.len(), 0.0);
            for ((rate, now), before) in self.rates.iter_mut().zip(&now).zip(&self.before) {
                let new = share(*now, *before, audio);
                *rate = if first {
                    new
                } else {
                    *rate * (1.0 - NEWEST) + new * NEWEST
                };
            }
        }
        self.before = now;
    }
}

/// Times of the pictures drawn within the last second.
#[derive(Default)]
struct FrameTimes(VecDeque<(Instant, f32)>);

impl FrameTimes {
    fn push(&mut self, now: Instant, secs: f32) {
        self.0.push_back((now, secs * 1_000.0));
        let old = |t: &Instant| now.duration_since(*t) > Duration::from_secs(1);
        while self.0.front().is_some_and(|(t, _)| old(t)) {
            self.0.pop_front();
        }
    }

    fn summary(&self) -> Frames {
        let millis = self.0.iter().map(|(_, ms)| *ms);
        Frames {
            millis: millis.clone().sum::<f32>() / self.0.len().max(1) as f32,
            worst: millis.fold(0.0, f32::max),
            per_second: self.0.len() as u32,
        }
    }
}

/// Share of `audio` nanoseconds that the work from `before` to `now` took.
fn share(now: u64, before: u64, audio: u64) -> f32 {
    if audio == 0 {
        return 0.0;
    }
    (now.saturating_sub(before) as f64 / audio as f64) as f32
}

fn device_name(d: &DeviceSlot) -> String {
    let known = |id: &str| {
        let effect = musiton_devices::effect_type(id).map(|t| t.name);
        effect.or_else(|| Some(musiton_devices::instrument_type(id)?.name))
    };
    match &d.kind {
        DeviceKind::Plugin { name, .. } => name.clone(),
        DeviceKind::Builtin { type_id, .. } => known(type_id).unwrap_or(type_id).to_owned(),
    }
}

/// Adds up the nodes of each track and device.
fn track_loads(project: &Project, info: &GraphInfo, rates: &[f32]) -> Vec<TrackLoad> {
    if rates.is_empty() {
        return Vec::new();
    }
    let mut sums: HashMap<_, f32> = HashMap::new();
    for (owner, rate) in info.owners.iter().zip(rates) {
        *sums.entry(*owner).or_default() += rate;
    }
    let mut out: Vec<TrackLoad> = Vec::new();
    for t in &project.tracks {
        if t.kind == TrackKind::Folder {
            continue;
        }
        let mut parts: Vec<Part> = t
            .devices
            .iter()
            .filter_map(|d| {
                let load = *sums.get(&(Some(t.id), Some(d.id)))?;
                let name = device_name(d);
                Some(Part { name, load })
            })
            .collect();
        if let Some(&load) = sums.get(&(Some(t.id), None)) {
            let name = match t.kind {
                TrackKind::Audio => "Clips, fader and sends",
                _ => "Fader and sends",
            };
            let name = name.into();
            parts.push(Part { name, load });
        }
        let [r, g, b] = t.color;
        out.push(TrackLoad {
            track: Some(t.id),
            name: t.name.clone(),
            color: egui::Color32::from_rgb(r, g, b),
            load: parts.iter().map(|p| p.load).sum(),
            parts,
        });
    }
    out.push(TrackLoad {
        track: None,
        name: "Master and metronome".into(),
        color: egui::Color32::GRAY,
        load: sums.get(&(None, None)).copied().unwrap_or(0.0),
        parts: Vec::new(),
    });
    out
}

impl LoadWindow {
    /// Opens the window, or brings it to the main window when it is open already.
    pub(crate) fn show(&mut self) {
        self.fetch = self.open;
        self.open = true;
    }

    /// Answers `reply` with what the tracks cost, as soon as that is measured.
    pub(crate) fn ask(&mut self, reply: std::sync::mpsc::Sender<serde_json::Value>) {
        self.asked.push((Instant::now(), reply));
    }

    /// Whether the assistant waits for an answer.
    pub(crate) fn is_asked(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Notes how long the last picture took.
    pub(crate) fn frame(&mut self, secs: Option<f32>) {
        if let Some(secs) = secs {
            self.frames.push(Instant::now(), secs);
        }
    }

    /// Looks at the counters twice a second. `bar` is where the song plays.
    fn sample(
        &mut self,
        shared: &EngineShared,
        project: &Project,
        info: &GraphInfo,
        bar: Option<f64>,
    ) {
        self.asked.retain(|(since, reply)| {
            let wait = since.elapsed() < PATIENCE;
            if !wait {
                let _ = reply.send(serde_json::json!({"ok": false,
                    "error": "the audio device takes no sound right now"}));
            }
            wait
        });
        let measure = self.open || self.is_asked();
        info.loads.measure(measure);
        let past = self.last.as_ref().map(|l| l.at.elapsed().as_secs_f32());
        if past.is_some_and(|p| p < STEP_SECS) {
            return;
        }
        let now = Sample {
            at: Instant::now(),
            work: shared.work_done(),
            xruns: shared.xruns(),
            bar,
        };
        let peak = shared.take_peak();
        let last = self.last.take();
        let (before, xruns, from) = match &last {
            // Smaller counters: the audio was started anew.
            Some(l) if l.work.audio <= now.work.audio => (l.work.clone(), l.xruns, l.bar),
            _ => (WorkDone::default(), 0, None),
        };
        let audio = now.work.audio - before.audio;
        if let (Some(_), Some(past)) = (&last, past) {
            let missed = ((past / STEP_SECS) as usize).saturating_sub(1);
            let moment = Moment {
                mean: share(now.work.busy, before.busy, audio),
                peak,
                // "reset" sets the counter back.
                dropouts: now.xruns.saturating_sub(xruns),
                // Nobody knows where in a longer time it was.
                bar: from.filter(|_| bar.is_some() && missed == 0),
            };
            // When the looks came late, the time in between counts as even.
            for _ in 0..missed.min(KEPT) {
                self.history.push(Moment {
                    peak: moment.mean,
                    dropouts: 0,
                    ..moment
                });
            }
            self.history.push(moment);
        }
        if measure {
            let helpers = now.work.helpers.iter().enumerate();
            self.helpers = helpers
                .map(|(i, n)| {
                    let before = before.helpers.get(i).copied().unwrap_or(0);
                    share(*n, before, audio)
                })
                .collect();
            self.nodes.update(&info.loads, audio);
            // Until a new graph is measured, the values of the last one stay.
            if !self.nodes.rates.is_empty() {
                self.tracks = track_loads(project, info, &self.nodes.rates);
                let answer = self.answer();
                for (_, reply) in self.asked.drain(..) {
                    let _ = reply.send(answer.clone());
                }
            }
        } else {
            self.nodes = NodeRates::default();
            self.tracks.clear();
        }
        self.last = Some(now);
    }

    /// What the tracks cost, for the assistant.
    fn answer(&self) -> serde_json::Value {
        let percent = |load: f32| (f64::from(load) * 10_000.0).round() / 100.0;
        let mut tracks: Vec<&TrackLoad> = self.tracks.iter().collect();
        tracks.sort_by(|a, b| b.load.total_cmp(&a.load));
        let tracks: Vec<_> = tracks
            .iter()
            .map(|t| {
                let part =
                    |p: &Part| serde_json::json!({"name": p.name, "percent": percent(p.load)});
                let parts: Vec<_> = t.parts.iter().map(part).collect();
                serde_json::json!({
                    "track": t.track.map(|t| t.0),
                    "name": t.name,
                    "percent": percent(t.load),
                    "parts": parts,
                })
            })
            .collect();
        let helpers: Vec<f64> = self.helpers.iter().map(|h| percent(*h)).collect();
        serde_json::json!({"ok": true, "tracks": tracks, "helpers_percent": helpers})
    }
}

impl crate::App {
    /// Measures: always, also while Musiton is minimized, so that the history has no gaps.
    pub(crate) fn sample_load(&mut self, ctx: &egui::Context) {
        let (tick, playing) = self.playhead();
        let meter = self.doc.project.meter();
        let bar = tick
            .filter(|_| playing)
            .map(|t| meter.bars_at(musiton_core::time::Tick(t as i64)) + 1.0);
        let load = &mut self.win.load;
        match &self.output {
            Some((_, e)) => load.sample(e.shared(), &self.doc.project, &self.graph.info, bar),
            None => {
                load.last = None;
                load.asked.clear();
            }
        }
        if playing || load.is_asked() {
            ctx.request_repaint_after(Duration::from_secs_f32(STEP_SECS));
        }
    }

    /// Draws the window while it is open.
    pub(crate) fn load_window(&mut self, ctx: &egui::Context) {
        let load = &mut self.win.load;
        if !load.open {
            return;
        }
        let watch = load.watch.get_or_insert_with(|| Watch::start(ctx.clone()));
        let computer = watch.latest();
        let id = egui::ViewportId::from_hash_of("load");
        let saved = self.settings.ui.load_window.unwrap_or(WindowPlace {
            at: None,
            size: [620.0, 680.0],
        });
        let mut window = egui::ViewportBuilder::default()
            .with_title(format!("Load — {}", crate::APP_NAME))
            .with_inner_size(saved.size);
        if let Some(at) = saved.at {
            window = window.with_position(at);
        }
        if std::mem::take(&mut load.fetch) {
            // It may lie on a screen that is no longer there.
            if let Some(main) = ctx.input(|i| i.viewport().outer_rect) {
                let at = main.min + egui::vec2(60.0, 60.0);
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::OuterPosition(at));
            }
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
        }
        let system_frame = self.settings.ui.system_frame;
        let actions =
            musiton_ui::window_bar::own_window(ctx, id, window, "Load", system_frame, |ui| {
                let (close, outer, inner) = ui.input(|i| {
                    let v = i.viewport();
                    (v.close_requested(), v.outer_rect, v.inner_rect)
                });
                if close {
                    load.open = false;
                }
                if let Some(inner) = inner {
                    load.place = Some(WindowPlace {
                        at: outer.map(|r| [r.min.x, r.min.y]),
                        size: [inner.width(), inner.height()],
                    });
                }
                let input = LoadInput {
                    history: &load.history,
                    tracks: &load.tracks,
                    helpers: &load.helpers,
                    computer: &computer,
                    frames: load.frames.summary(),
                };
                load.view.ui(ui, &input)
            });
        if !load.open {
            load.watch = None;
            self.keep_load_place();
        }
        for action in actions {
            match action {
                LoadAction::Select(track) => self.arrange.selected = Some(track),
                LoadAction::Locate(bar) => {
                    let to = self.doc.project.meter().at_bars((bar - 1.0).max(0.0));
                    self.apply_actions(vec![UiAction::Locate(to)]);
                }
            }
        }
    }

    /// Remembers where the window is for the next time.
    pub(crate) fn keep_load_place(&mut self) {
        let place = self.win.load.place.take();
        if place.is_some() && place != self.settings.ui.load_window {
            self.settings.ui.load_window = place;
            self.save_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_graph_starts_from_zero() {
        let graph = || {
            let mut b = musiton_engine::graph::GraphBuilder::new();
            let n = b.add(Box::new(musiton_engine::nodes::Mix::new(2)));
            b.set_output(n);
            b.build(48_000.0, 64).unwrap().loads()
        };
        let (one, two) = (graph(), graph());
        let mut rates = NodeRates::default();
        rates.update(&one, 1_000);
        assert!(rates.rates.is_empty(), "one look is no measurement");
        rates.update(&one, 1_000);
        assert_eq!(rates.rates, [0.0]);
        rates.update(&two, 1_000);
        assert!(rates.rates.is_empty());
        assert_eq!(share(300, 100, 1_000), 0.2);
        assert_eq!(share(300, 100, 0), 0.0);
    }

    #[test]
    fn the_list_stays_while_a_new_graph_is_measured_and_questions_are_answered() {
        let project = Project {
            tracks: vec![musiton_project::Track::default()],
            ..Project::default()
        };
        let info = || {
            let (assets, plugins) = Default::default();
            let built =
                crate::engine_graph::build(&project, &assets, &plugins, 48_000.0, 64, 0).unwrap();
            built.info
        };
        let shared = EngineShared::new();
        let mut load = LoadWindow::default();
        let look = |load: &mut LoadWindow, info: &GraphInfo| {
            shared.add_work(0.001, 0.01);
            if let Some(last) = &mut load.last {
                last.at -= Duration::from_secs_f32(STEP_SECS);
            }
            load.sample(&shared, &project, info, Some(3.5));
        };
        let (first, second) = (info(), info());
        look(&mut load, &first);
        assert!(load.tracks.is_empty(), "nobody asked");
        let (tx, rx) = std::sync::mpsc::channel();
        load.ask(tx);
        look(&mut load, &first);
        assert!(load.is_asked() && rx.try_recv().is_err());
        look(&mut load, &first);
        assert!(!load.is_asked());
        assert_eq!(rx.try_recv().unwrap()["tracks"][0]["percent"], 0.0);
        load.open = true;
        look(&mut load, &first);
        look(&mut load, &first);
        assert_eq!(load.tracks.len(), 2);
        look(&mut load, &second);
        assert_eq!(load.tracks.len(), 2, "the last values stay");
    }

    #[test]
    fn frame_times_cover_one_second() {
        let mut f = FrameTimes::default();
        let t = Instant::now();
        f.push(t, 0.5);
        for i in 0..4 {
            f.push(t + Duration::from_millis(1_500 + i * 100), 0.002);
        }
        let s = f.summary();
        assert_eq!(s.per_second, 4);
        assert!((s.millis - 2.0).abs() < 1e-3 && (s.worst - 2.0).abs() < 1e-3);
    }
}
