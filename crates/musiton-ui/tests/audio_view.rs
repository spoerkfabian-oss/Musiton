//! Headless tests of the audio clip editor with the mouse.

use egui::{Event, PointerButton, Pos2, RawInput, Rect};
use musiton_core::audio::{AudioData, Peaks};
use musiton_core::ids::{AssetId, ClipId, TrackId};
use musiton_core::{Tick, PPQ};
use musiton_project::{AudioClip, Clip, Edit, Project, Track, TrackKind};
use musiton_ui::audio_view::{AudioInput, AudioView};
use musiton_ui::UiAction;

const WIDTH: f32 = 1000.0;

/// One bar of audio at 120 BPM.
fn song() -> (Project, Peaks) {
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        kind: TrackKind::Audio,
        clips: vec![Clip::Audio(AudioClip {
            id: ClipId(2),
            asset: AssetId(3),
            length: Tick(4 * PPQ),
            ..AudioClip::default()
        })],
        ..Track::default()
    });
    p.next_id = 9;
    let audio = AudioData {
        sample_rate: 48_000,
        channels: vec![vec![0.1; 96_000]],
    };
    (p, Peaks::compute(&audio))
}

struct Editor {
    ctx: egui::Context,
    view: AudioView,
    song: Project,
    peaks: Peaks,
}

impl Editor {
    fn new() -> Self {
        let (song, peaks) = song();
        let mut e = Self {
            ctx: egui::Context::default(),
            view: AudioView::default(),
            song,
            peaks,
        };
        e.frame(vec![]);
        e
    }

    /// One frame; its edits go into the song.
    fn frame(&mut self, events: Vec<Event>) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(WIDTH, 400.0))),
            events,
            ..RawInput::default()
        };
        let input = AudioInput {
            clip: (TrackId(1), ClipId(2)),
            hits: Some(&[0.0, 0.5, 1.0, 1.5]),
            peaks: Some(&self.peaks),
            playhead: None,
        };
        let mut actions = Vec::new();
        let mut out = self.ctx.run_ui(raw, |ui| {
            egui::CentralPanel::no_frame().show(ui, |ui| {
                actions = self.view.ui(ui, &self.song, &input);
            });
        });
        out.textures_delta.clear();
        for a in actions {
            if let UiAction::Edit { mut edit, .. } = a {
                assert!(matches!(edit, Edit::ReplaceClip { .. }));
                edit.apply(&mut self.song).unwrap();
            }
        }
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.frame(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn double_click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false, true, false] {
            self.button(pos, pressed);
        }
    }

    /// Where the hits play (beats), and the number of markers.
    fn hits(&self) -> (Vec<f64>, usize) {
        let Some(Clip::Audio(a)) = self.song.tracks[0].clips.first() else {
            panic!("no clip");
        };
        let at = |s: f64| a.tick_at_source_secs(&self.song.tempo, s) / PPQ as f64;
        let markers = a.warp.as_ref().map_or(0, |w| w.markers.len());
        ([0.5, 1.0, 1.5].map(at).to_vec(), markers)
    }
}

/// Screen position of `beat` (the clip fills 95 % of the view).
fn at(beat: f32) -> Pos2 {
    Pos2::new(WIDTH * 0.95 * beat / 4.0, 300.0)
}

#[test]
fn a_dragged_hit_snaps_to_the_grid_and_the_others_stay() {
    let mut e = Editor::new();
    e.frame(vec![Event::PointerMoved(at(2.0))]);
    e.button(at(2.0), true);
    for beat in [2.1, 2.2, 2.27] {
        e.frame(vec![Event::PointerMoved(at(beat))]);
        assert_eq!(e.hits().1, 0, "nothing changes before the button is up");
    }
    e.button(at(2.27), false);
    let (hits, markers) = e.hits();
    assert_eq!(markers, 3);
    for (got, want) in hits.iter().zip([1.0, 2.25, 3.0]) {
        assert!((got - want).abs() < 1e-3, "{hits:?}");
    }
}

#[test]
fn a_double_click_sets_and_removes_a_marker() {
    let mut e = Editor::new();
    e.double_click(at(1.5));
    let (hits, markers) = e.hits();
    assert_eq!(markers, 1);
    assert!((hits[0] - 1.0).abs() < 1e-2, "a new marker moves nothing");
    // egui takes clicks in quick succession for a triple click.
    e.ctx.memory_mut(|m| *m = Default::default());
    for _ in 0..60 {
        e.frame(vec![]);
    }
    e.double_click(at(1.5));
    assert_eq!(e.hits().1, 0);
}
