//! Headless tests of the "Score" tab with the mouse.

use egui::{Event, PointerButton, Pos2, RawInput, Rect};
use musiton_core::ids::{ClipId, TrackId};
use musiton_core::{Tick, PPQ};
use musiton_project::{Clip, MidiClip, Note, Project, Track, TrackKind};
use musiton_ui::look;
use musiton_ui::score_view::{ScoreAction, ScoreInput, ScoreView};

/// Quarter notes for `bars` bars.
fn song(bars: i64) -> Project {
    let note = |i: i64| Note {
        pitch: 60 + (i % 12) as u8,
        velocity: 100,
        start: Tick(i * PPQ),
        length: Tick(PPQ),
        channel: 0,
        lyric: Default::default(),
        bend: Default::default(),
        skip: 0,
        shade: Default::default(),
    };
    let mut p = Project::default();
    p.tracks.push(Track {
        id: TrackId(1),
        kind: TrackKind::Instrument,
        clips: vec![Clip::Midi(MidiClip {
            id: ClipId(2),
            start: Tick(0),
            length: Tick(bars * 4 * PPQ),
            notes: (0..bars * 4).map(note).collect(),
            cc: Vec::new(),
            accompany: None,
            link: None,
        })],
        ..Track::default()
    });
    p
}

struct Tab {
    ctx: egui::Context,
    view: ScoreView,
    song: Project,
    playhead: f64,
    playing: bool,
}

impl Tab {
    fn new(song: Project) -> Self {
        let ctx = egui::Context::default();
        look::apply(&ctx);
        let mut tab = Self {
            ctx,
            view: ScoreView::default(),
            song,
            playhead: 0.0,
            playing: true,
        };
        // The fonts arrive with the second frame.
        tab.frame(vec![]);
        tab.frame(vec![]);
        tab
    }

    fn frame(&mut self, events: Vec<Event>) -> (Vec<ScoreAction>, Vec<(String, Rect)>) {
        let size = egui::vec2(1100.0, 400.0);
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events,
            ..RawInput::default()
        };
        let input = ScoreInput {
            track: Some(TrackId(1)),
            song: 1,
            revision: 1,
            playhead: Some(self.playhead),
            playing: self.playing,
        };
        let mut actions = Vec::new();
        let mut out = self.ctx.run_ui(raw, |ui| {
            egui::CentralPanel::no_frame().show(ui, |ui| {
                actions = self.view.ui(ui, &self.song, &input);
            });
        });
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect())),
            _ => None,
        });
        (actions, texts.collect())
    }

    fn click(&mut self, pos: Pos2) -> Vec<ScoreAction> {
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]).0
    }

    /// Where the black note heads stand.
    fn heads(&mut self) -> Vec<Pos2> {
        let texts = self.frame(vec![]).1;
        let heads = texts.iter().filter(|t| t.0 == "\u{E0A4}");
        heads.map(|t| t.1.center()).collect()
    }
}

#[test]
fn a_click_on_a_note_goes_there() {
    let mut tab = Tab::new(song(2));
    let heads = tab.heads();
    assert_eq!(heads.len(), 8);
    for i in [5, 0, 3] {
        let want = [ScoreAction::Locate(Tick(i as i64 * PPQ))];
        assert_eq!(tab.click(heads[i]), want);
    }
}

#[test]
fn the_buttons_ask_for_files() {
    let mut tab = Tab::new(song(1));
    let texts = tab.frame(vec![]).1;
    for (name, want) in [
        ("Print…", ScoreAction::Print),
        ("Save as PDF…", ScoreAction::SavePdf),
        ("Save as MusicXML…", ScoreAction::SaveMusicXml),
    ] {
        let at = texts.iter().find(|t| t.0 == name).unwrap().1.center();
        assert_eq!(tab.click(at), [want]);
    }
}

#[test]
fn the_page_follows_the_song() {
    let mut tab = Tab::new(song(64));
    let first = tab.heads();
    // Stopped, the page stays where the user put it; it moves when playing starts.
    tab.playing = false;
    tab.playhead = 60.0 * 4.0 * PPQ as f64;
    for _ in 0..60 {
        tab.frame(vec![]);
    }
    assert_eq!(tab.heads(), first);
    tab.playing = true;
    // Scrolling glides for a few frames.
    for _ in 0..60 {
        tab.frame(vec![]);
    }
    let texts = tab.frame(vec![]).1;
    let last_bars = |n: &(String, Rect)| n.0.parse::<i64>().is_ok_and(|b| b > 50);
    assert!(texts.iter().any(last_bars), "{texts:?}");
    assert!(first.len() < 64 * 4, "only what is seen is drawn");
}
