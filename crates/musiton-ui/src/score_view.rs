//! The "Score" tab: the selected instrument track as sheet music.

use std::collections::HashMap;

use egui::{
    pos2, vec2, Color32, ComboBox, FontId, Painter, Pos2, Rect, ScrollArea, Sense, Shape, Stroke,
    Ui,
};
use musiton_core::ids::TrackId;
use musiton_core::Tick;
use musiton_project::score::layout::{lay_out, Align, Item, Page, Paper};
use musiton_project::score::{Score, ScoreOptions, Staves};
use musiton_project::Project;

use crate::look;

/// Sizes of the notes on screen: pixels per staff space.
const SIZES: std::ops::RangeInclusive<f32> = 4.0..=16.0;
/// Free space at the edges, in staff spaces.
const MARGIN: f32 = 3.0;

/// What the tab needs to know.
#[derive(Debug, Clone, Copy)]
pub struct ScoreInput {
    /// The track to show.
    pub track: Option<TrackId>,
    /// The open song (another number = another song).
    pub song: u64,
    /// State of the song (another number = something was edited).
    pub revision: u64,
    /// Song position in ticks.
    pub playhead: Option<f64>,
    /// Whether the song plays.
    pub playing: bool,
}

/// What the user wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreAction {
    /// Go to a place in the song.
    Locate(Tick),
    /// Open the pages in the program for PDF files, to print them.
    Print,
    /// Save the pages as a PDF file.
    SavePdf,
    /// Save as MusicXML for other notation programs.
    SaveMusicXml,
}

/// What a finished page depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    track: TrackId,
    revision: u64,
    options: ScoreOptions,
    width: f32,
}

/// The tab's state.
#[derive(Debug)]
pub struct ScoreView {
    options: ScoreOptions,
    /// Pixels per staff space.
    size: f32,
    song: u64,
    /// Staves chosen for a track.
    staves: HashMap<TrackId, Staves>,
    page: Option<(Key, Option<Page>)>,
    /// The line the playhead was in.
    line: Option<usize>,
    /// Whether the song played in the last frame.
    played: bool,
}

impl Default for ScoreView {
    fn default() -> Self {
        Self {
            options: ScoreOptions::default(),
            size: 8.0,
            song: 0,
            staves: HashMap::new(),
            page: None,
            line: None,
            played: false,
        }
    }
}

impl ScoreView {
    /// How `track` is written.
    pub fn options(&self, track: TrackId) -> ScoreOptions {
        ScoreOptions {
            staves: self.staves.get(&track).copied().unwrap_or_default(),
            ..self.options
        }
    }

    /// Draws the tab.
    pub fn ui(&mut self, ui: &mut Ui, project: &Project, input: &ScoreInput) -> Vec<ScoreAction> {
        if self.song != input.song {
            self.song = input.song;
            self.staves.clear();
            self.page = None;
        }
        let track = input.track.and_then(|id| project.track(id));
        let Some(track) = track.filter(|t| t.kind == musiton_project::TrackKind::Instrument) else {
            ui.weak("Select an instrument track to see its notes as sheet music.");
            return Vec::new();
        };
        let mut actions = Vec::new();
        self.tools(ui, track.id, &mut actions);
        let width = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(120.0);
        let key = Key {
            track: track.id,
            revision: input.revision,
            options: self.options(track.id),
            width: (width / self.size).max(30.0),
        };
        if self.page.as_ref().is_none_or(|(k, _)| *k != key) {
            let score = Score::of(project, track.id, &key.options);
            let paper = Paper {
                width: key.width,
                height: None,
                margin: MARGIN,
                title: None,
            };
            let page = score.and_then(|s| lay_out(&s, &paper).into_iter().next());
            self.page = Some((key, page));
        }
        let Some((_, Some(page))) = &self.page else {
            ui.weak("This track has no notes yet. Audio clips cannot be shown as sheet music.");
            return actions;
        };
        let size = self.size;
        let area = ScrollArea::vertical().id_salt("score").auto_shrink(false);
        area.show_viewport(ui, |ui, seen| {
            let need = vec2(width, (page.bottom + MARGIN) * size);
            let (rect, response) = ui.allocate_exact_size(need, Sense::click());
            let painter = ui.painter_at(rect);
            let ink = ui.visuals().text_color();
            let brush = Brush {
                painter: &painter,
                origin: rect.min,
                size,
                ink,
            };
            let now = input.playhead;
            let mut line = None;
            for (i, s) in page.systems.iter().enumerate() {
                let x = now.and_then(|t| s.x_of(t));
                if x.is_some() {
                    line = Some(i);
                }
                if s.area.1 * size < seen.min.y || s.area.0 * size > seen.max.y {
                    continue;
                }
                for item in page.items.get(s.items.clone()).unwrap_or_default() {
                    brush.draw(item);
                }
                if let Some(x) = x {
                    let x = rect.min.x + x * size;
                    let y = rect.min.y + (s.y.0 - 1.0) * size..=rect.min.y + (s.y.1 + 1.0) * size;
                    painter.vline(x, y, Stroke::new(1.5, look::BRIGHT));
                }
            }
            let played = std::mem::replace(&mut self.played, input.playing);
            let started = input.playing && !played;
            if started || line != self.line {
                self.line = line;
                if let Some(s) = line.and_then(|l| page.systems.get(l)) {
                    if input.playing {
                        let y = |y: f32| rect.min.y + y * size;
                        let line = Rect::from_x_y_ranges(rect.x_range(), y(s.area.0)..=y(s.area.1));
                        ui.scroll_to_rect(line, None);
                    }
                }
            }
            let response = response.on_hover_text_at_pointer("Click: go to this place in the song");
            if let Some(at) = response
                .interact_pointer_pos()
                .filter(|_| response.clicked())
            {
                let at = (at - rect.min) / size;
                let near = page.systems.iter().min_by(|a, b| {
                    let far = |s: &musiton_project::score::layout::System| {
                        (at.y - s.y.1).max(s.y.0 - at.y).max(0.0)
                    };
                    far(a).total_cmp(&far(b))
                });
                if let Some(s) = near {
                    actions.push(ScoreAction::Locate(Tick(s.tick_at(at.x))));
                }
            }
        });
        actions
    }

    fn tools(&mut self, ui: &mut Ui, track: TrackId, actions: &mut Vec<ScoreAction>) {
        ui.horizontal(|ui| {
            const STAVES: [(Staves, &str); 5] = [
                (Staves::Auto, "Automatic"),
                (Staves::Treble, "Treble clef"),
                (Staves::Bass, "Bass clef"),
                (Staves::Piano, "Piano (two staves)"),
                (Staves::Drums, "Drums"),
            ];
            let staves = self.staves.entry(track).or_default();
            let name = STAVES.iter().find(|s| s.0 == *staves).map_or("", |s| s.1);
            ui.label("Staff");
            ComboBox::from_id_salt("score staves")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for (value, name) in STAVES {
                        ui.selectable_value(staves, value, name);
                    }
                });
            ui.label("Shortest note")
                .on_hover_text("Notes are rounded to this value; triplets are found by themselves");
            let shortest = &mut self.options.shortest;
            ComboBox::from_id_salt("score shortest")
                .width(56.0)
                .selected_text(format!("1/{shortest}"))
                .show_ui(ui, |ui| {
                    for value in [8, 16, 32] {
                        ui.selectable_value(shortest, value, format!("1/{value}"));
                    }
                });
            ui.checkbox(&mut self.options.chords, "Chords")
                .on_hover_text("Names from the chord lane over the notes");
            ui.checkbox(&mut self.options.lyrics, "Lyrics");
            ui.label("Size");
            ui.spacing_mut().slider_width = 80.0;
            ui.add(egui::Slider::new(&mut self.size, SIZES).show_value(false));
            ui.separator();
            let mut button = |text: &str, tip: &str, action| {
                if ui.button(text).on_hover_text(tip).clicked() {
                    actions.push(action);
                }
            };
            button(
                "Print…",
                "Opens the pages in your PDF program; print them there",
                ScoreAction::Print,
            );
            button("Save as PDF…", "A4 pages", ScoreAction::SavePdf);
            button(
                "Save as MusicXML…",
                "For notation programs such as MuseScore",
                ScoreAction::SaveMusicXml,
            );
        });
        ui.add_space(2.0);
    }
}

/// Draws the parts of a page.
struct Brush<'a> {
    painter: &'a Painter,
    origin: Pos2,
    size: f32,
    ink: Color32,
}

impl Brush<'_> {
    fn point(&self, p: [f32; 2]) -> Pos2 {
        self.origin + vec2(p[0], p[1]) * self.size
    }

    fn draw(&self, item: &Item) {
        let stroke = |width: f32| Stroke::new((width * self.size).max(1.0), self.ink);
        match item {
            Item::Line { from, to, width } => {
                self.painter
                    .line_segment([self.point(*from), self.point(*to)], stroke(*width));
            }
            Item::Area(points) => {
                let points = points.map(|p| self.point(p)).to_vec();
                self.painter
                    .add(Shape::convex_polygon(points, self.ink, Stroke::NONE));
            }
            Item::Curve { points, width } => {
                let points = points.map(|p| self.point(p));
                self.painter
                    .add(egui::epaint::CubicBezierShape::from_points_stroke(
                        points,
                        false,
                        Color32::TRANSPARENT,
                        stroke(*width),
                    ));
            }
            Item::Sign { sign, at, size } => {
                let font = look::music_font(size * self.size);
                self.text(&sign.to_string(), *at, Align::Left, font);
            }
            Item::Text {
                text,
                at,
                size,
                align,
                strong,
            } => {
                let size = size * self.size;
                let font = if *strong {
                    look::title_font(size)
                } else {
                    FontId::proportional(size)
                };
                self.text(text, *at, *align, font);
            }
        }
    }

    /// `at` is on the base line of the text.
    fn text(&self, text: &str, at: [f32; 2], align: Align, font: FontId) {
        let galley = self.painter.layout_no_wrap(text.to_owned(), font, self.ink);
        let base = galley
            .rows
            .first()
            .map_or(0.0, |r| r.pos.y + r.glyphs.first().map_or(0.0, |g| g.pos.y));
        let part = match align {
            Align::Left => 0.0,
            Align::Center => 0.5,
            Align::Right => 1.0,
        };
        let corner = self.point(at) - vec2(galley.size().x * part, base);
        self.painter
            .galley(pos2(corner.x, corner.y), galley, self.ink);
    }
}
