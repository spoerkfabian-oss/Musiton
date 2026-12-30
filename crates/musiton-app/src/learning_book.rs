//! Help → Learning book: how to make music with Musiton, in short pages. The text lies in
//! `book/`; its README describes the marks this module understands.

use eframe::egui;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Ui};
use musiton_ui::{keymap, look};

use crate::command_search::{self, Action};

/// One page of the book.
struct Page {
    /// Name in links (the file name).
    id: &'static str,
    text: &'static str,
}

macro_rules! pages {
    ($($id:literal),* $(,)?) => {
        &[$(Page { id: $id, text: include_str!(concat!("../book/", $id, ".md")) }),*]
    };
}

/// The parts of the book with their pages, in reading order.
const PARTS: &[(&str, &[Page])] = &[
    ("Start here", pages!["welcome", "first-beat", "window"]),
    (
        "Writing music",
        pages![
            "tracks",
            "piano-roll",
            "drums",
            "theory",
            "chords",
            "generators",
            "score"
        ],
    ),
    (
        "Sounds",
        pages![
            "instruments",
            "synthesis",
            "granular",
            "samples",
            "recording"
        ],
    ),
    (
        "Shaping the song",
        pages!["effects", "automation", "mixing", "mastering", "genres"],
    ),
    (
        "Good to know",
        pages!["plugins", "pads", "saving", "musiraw", "problems", "words"],
    ),
];

fn pages() -> impl Iterator<Item = &'static Page> {
    PARTS.iter().flat_map(|(_, pages)| pages.iter())
}

impl Page {
    fn title(&self) -> &'static str {
        let first = self.text.lines().next().unwrap_or_default();
        first.trim_start_matches("# ")
    }

    /// Whether every word of `query` (in lower case) stands on the page.
    fn matches(&self, query: &str) -> bool {
        let text = self.text.replace(['`', '*'], "").to_lowercase();
        query.split_whitespace().all(|w| text.contains(w))
    }
}

/// A line of a page.
#[derive(Debug, PartialEq)]
enum Line<'a> {
    Title(&'a str),
    Section(&'a str),
    Text(&'a str),
    /// A list entry with its mark ("•" or "1.").
    Item(&'a str, &'a str),
    Tip(&'a str),
    /// A button that runs a command of the command search.
    Try(&'a str),
    /// A link to another page.
    Link(&'a str),
    /// A row of steps: name and pattern.
    Steps(&'a str, &'a str),
    Picture(&'a str),
}

/// Makes a line or a piece of one from its text.
type Make<'a, T> = fn(&'a str) -> T;

fn parse<'a>(line: &'a str) -> Option<Line<'a>> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let marks: [(&str, Make<'a, Line<'a>>); 7] = [
        ("## ", Line::Section),
        ("# ", Line::Title),
        ("- ", |t| Line::Item("•", t)),
        ("> ", Line::Tip),
        ("=> ", Line::Try),
        ("-> ", Line::Link),
        ("!", Line::Picture),
    ];
    for (mark, make) in marks {
        if let Some(rest) = line.strip_prefix(mark) {
            return Some(make(rest));
        }
    }
    if let Some((name, steps)) = line.strip_prefix('|').and_then(|l| l.rsplit_once(' ')) {
        return Some(Line::Steps(name, steps));
    }
    if let Some((number, text)) = line.split_once(". ") {
        if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) {
            return Some(Line::Item(
                line.get(..=number.len()).unwrap_or(number),
                text,
            ));
        }
    }
    Some(Line::Text(line))
}

/// A piece of a line.
#[derive(Debug, PartialEq)]
enum Span<'a> {
    Plain(&'a str),
    Bold(&'a str),
    /// A name as it stands in the window.
    Name(&'a str),
    /// The keys of the command with this id.
    Keys(&'a str),
}

fn spans<'a>(mut text: &'a str) -> Vec<Span<'a>> {
    let marks: [(&str, &str, Make<'a, Span<'a>>); 3] = [
        ("**", "**", Span::Bold),
        ("`", "`", Span::Name),
        ("{key:", "}", Span::Keys),
    ];
    let mut out = Vec::new();
    while !text.is_empty() {
        let next = marks
            .iter()
            .filter_map(|(open, close, make)| {
                let (before, rest) = text.split_once(open)?;
                let (inside, after) = rest.split_once(close)?;
                Some((before, make(inside), after))
            })
            .min_by_key(|(before, ..)| before.len());
        let Some((before, span, after)) = next else {
            out.push(Span::Plain(text));
            break;
        };
        if !before.is_empty() {
            out.push(Span::Plain(before));
        }
        out.push(span);
        text = after;
    }
    out
}

/// The keys the user has for the command `id`.
fn keys_of(ctx: &egui::Context, id: &str) -> Option<String> {
    let info = keymap::COMMANDS.iter().find(|c| c.id == id)?;
    Some(keymap::text(ctx, info.command))
}

/// `text` with its bold words, names and keys.
fn rich(ui: &Ui, text: &str) -> LayoutJob {
    const SIZE: f32 = 14.0;
    let v = ui.visuals();
    let plain = TextFormat {
        font_id: egui::FontId::proportional(SIZE),
        color: v.text_color(),
        line_height: Some(SIZE * 1.5),
        valign: Align::Center,
        ..TextFormat::default()
    };
    let bold = TextFormat {
        font_id: look::title_font(SIZE),
        color: v.strong_text_color(),
        ..plain.clone()
    };
    let name = TextFormat {
        background: look::shades(v).ring.gamma_multiply(0.6),
        ..bold.clone()
    };
    let mut job = LayoutJob::default();
    for span in spans(text) {
        match span {
            Span::Plain(t) => job.append(t, 0.0, plain.clone()),
            Span::Bold(t) => job.append(t, 0.0, bold.clone()),
            Span::Name(t) => job.append(&format!("\u{a0}{t}\u{a0}"), 0.0, name.clone()),
            Span::Keys(id) => match keys_of(ui.ctx(), id) {
                Some(k) if !k.is_empty() => job.append(&k, 0.0, bold.clone()),
                _ => job.append("(no key set)", 0.0, plain.clone()),
            },
        }
    }
    job
}

/// The window: which page is open and what is searched.
#[derive(Default)]
pub(crate) struct LearningBook {
    pub(crate) open: bool,
    query: String,
    /// Index of the page shown.
    page: usize,
    /// Another page was opened: start at its top.
    turned: bool,
}

impl LearningBook {
    /// Draws the window; returns the command of a "Try it" button that was clicked.
    pub(crate) fn show(&mut self, ctx: &egui::Context) -> Option<Action> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut chosen = None;
        let room = ctx.content_rect().size() - egui::vec2(60.0, 80.0);
        egui::Window::new("Learning book")
            .open(&mut open)
            .collapsible(false)
            .default_pos([200.0, 70.0])
            .default_size([860.0_f32.min(room.x), 620.0_f32.min(room.y)])
            .min_size([480.0, 300.0])
            .show(ctx, |ui| {
                egui::Panel::left("book_contents")
                    .resizable(false)
                    .exact_size(210.0)
                    .show(ui, |ui| self.contents(ui));
                egui::CentralPanel::default().show(ui, |ui| chosen = self.reading(ui));
            });
        self.open = open;
        chosen
    }

    fn turn_to(&mut self, page: usize) {
        self.page = page;
        self.turned = true;
    }

    /// The list of pages, or of those with the words searched for.
    fn contents(&mut self, ui: &mut Ui) {
        ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Search the book")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        let query = self.query.trim().to_lowercase();
        let mut clicked = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut index = 0;
                let mut found = false;
                for (part, pages) in PARTS {
                    let mut headed = false;
                    for page in *pages {
                        let i = index;
                        index += 1;
                        if !page.matches(&query) {
                            continue;
                        }
                        if !headed {
                            ui.add_space(6.0);
                            ui.weak(*part);
                            headed = true;
                        }
                        found = true;
                        if ui.selectable_label(i == self.page, page.title()).clicked() {
                            clicked = Some(i);
                        }
                    }
                }
                if !found {
                    ui.weak("Nothing found");
                }
            });
        if let Some(i) = clicked {
            self.turn_to(i);
        }
    }

    /// The open page, with the way to the one before and after.
    fn reading(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut chosen = None;
        let mut turn = None;
        let page = pages().nth(self.page)?;
        let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.turned) {
            area = area.vertical_scroll_offset(0.0);
        }
        area.show(ui, |ui| {
            // Lines that are not too long read better; room for the scroll bar.
            ui.set_max_width((ui.available_width() - 16.0).min(620.0));
            for line in page.text.lines().filter_map(parse) {
                match line {
                    Line::Try(name) => {
                        ui.add_space(4.0);
                        if ui.button(format!("Try it: {name}")).clicked() {
                            chosen = command_search::named(name);
                        }
                    }
                    Line::Link(id) => {
                        if let Some(i) = pages().position(|p| p.id == id) {
                            ui.add_space(4.0);
                            let title = pages().nth(i).map_or("", Page::title);
                            if ui.link(format!("Read on: {title}")).clicked() {
                                turn = Some(i);
                            }
                        }
                    }
                    line => draw(ui, &line),
                }
            }
            ui.add_space(12.0);
            ui.separator();
            ui.horizontal(|ui| {
                let last = pages().count() - 1;
                if ui
                    .add_enabled(self.page > 0, egui::Button::new("‹ Back"))
                    .clicked()
                {
                    turn = Some(self.page - 1);
                }
                if ui
                    .add_enabled(self.page < last, egui::Button::new("Next ›"))
                    .clicked()
                {
                    turn = Some(self.page + 1);
                }
                ui.weak(format!("Page {} of {}", self.page + 1, last + 1));
            });
            ui.add_space(8.0);
        });
        if let Some(i) = turn {
            self.turn_to(i);
        }
        chosen
    }
}

/// Draws a line without buttons.
fn draw(ui: &mut Ui, line: &Line<'_>) {
    match *line {
        Line::Title(t) => {
            ui.label(RichText::new(t).font(look::title_font(24.0)).strong());
            ui.add_space(6.0);
        }
        Line::Section(t) => {
            ui.add_space(12.0);
            ui.label(RichText::new(t).font(look::title_font(17.0)).strong());
            ui.add_space(2.0);
        }
        Line::Text(t) => {
            let job = rich(ui, t);
            ui.label(job);
            ui.add_space(2.0);
        }
        Line::Item(mark, t) => {
            ui.horizontal_top(|ui| {
                let width = 22.0;
                let job = rich(ui, mark);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    egui::Layout::right_to_left(Align::Min),
                    |ui| {
                        ui.set_min_width(width);
                        ui.label(job);
                    },
                );
                let job = rich(ui, t);
                ui.add(egui::Label::new(job).wrap());
            });
        }
        Line::Tip(t) => {
            ui.add_space(8.0);
            let raised = look::shades(ui.visuals()).raised;
            egui::Frame::new()
                .fill(raised)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let job = rich(ui, &format!("**Tip:** {t}"));
                    ui.label(job);
                });
            ui.add_space(4.0);
        }
        Line::Steps(name, steps) => step_row(ui, name, steps),
        Line::Picture(name) => picture(ui, name),
        Line::Try(_) | Line::Link(_) => {}
    }
}

/// A row of steps as in the "Steps" tab, the beats set apart.
fn step_row(ui: &mut Ui, name: &str, steps: &str) {
    const NAME: f32 = 70.0;
    const STEP: f32 = 20.0;
    let count = steps.chars().count();
    ui.add_space(2.0);
    let size = egui::vec2(NAME + count as f32 * STEP + 16.0, STEP);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    let v = ui.visuals();
    p.text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(13.0),
        v.text_color(),
    );
    for (i, c) in steps.chars().enumerate() {
        let x = rect.left() + NAME + i as f32 * STEP + (i / 4) as f32 * 4.0;
        let cell = Rect::from_min_size(Pos2::new(x, rect.top()), egui::vec2(STEP, STEP));
        let color = if c == 'x' {
            look::accent(ui.ctx())
        } else {
            look::shades(v).ring
        };
        p.rect_filled(cell.shrink(1.5), CornerRadius::ZERO, color);
    }
}

/// A drawing over the width of the page. Returns nothing for an unknown name.
fn picture(ui: &mut Ui, name: &str) {
    let height = match name {
        "window" => 230.0,
        "signal" => 60.0,
        _ => 130.0,
    };
    ui.add_space(6.0);
    let size = egui::vec2(ui.available_width().min(520.0), height);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let pen = Pen::new(ui, rect);
    match name {
        "window" => window_picture(&pen),
        "signal" => signal_picture(&pen),
        "envelope" => envelope_picture(&pen),
        "filter" => filter_picture(&pen),
        "grains" => grains_picture(&pen),
        _ => {}
    }
    ui.add_space(6.0);
}

/// Draws in parts of a rectangle: (0, 0) is its upper left corner, (1, 1) the lower right.
struct Pen {
    painter: egui::Painter,
    rect: Rect,
    text: Color32,
    weak: Color32,
    box_fill: Color32,
    accent: Color32,
}

impl Pen {
    fn new(ui: &Ui, rect: Rect) -> Self {
        let shades = look::shades(ui.visuals());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::ZERO, shades.sunken);
        Self {
            painter,
            rect,
            text: ui.visuals().text_color(),
            weak: ui.visuals().weak_text_color(),
            box_fill: shades.ring,
            accent: look::accent(ui.ctx()),
        }
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.lerp_inside(egui::vec2(x, y))
    }

    fn line(&self, points: &[(f32, f32)], color: Color32) {
        let points = points.iter().map(|&(x, y)| self.at(x, y)).collect();
        self.painter.line(points, Stroke::new(2.0, color));
    }

    fn write(&self, x: f32, y: f32, text: &str, color: Color32) {
        self.painter.text(
            self.at(x, y),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(12.0),
            color,
        );
    }

    /// A box from corner to corner with a name in its middle.
    fn name_box(&self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), text: &str) {
        let r = Rect::from_two_pos(self.at(x0, y0), self.at(x1, y1)).shrink(2.0);
        self.painter
            .rect_filled(r, CornerRadius::ZERO, self.box_fill);
        self.write((x0 + x1) / 2.0, (y0 + y1) / 2.0, text, self.text);
    }
}

fn window_picture(p: &Pen) {
    p.name_box((0.0, 0.0), (1.0, 0.1), "Menus");
    p.name_box((0.0, 0.1), (1.0, 0.22), "Play, tempo, key, loop");
    p.name_box((0.0, 0.22), (0.24, 0.58), "Browser");
    p.name_box((0.24, 0.22), (0.42, 0.58), "Tracks");
    p.name_box(
        (0.42, 0.22),
        (1.0, 0.58),
        "Clips: the song from left to right",
    );
    p.name_box(
        (0.0, 0.58),
        (1.0, 0.93),
        "Editor, Steps, Device, Mixer or Pads",
    );
    p.name_box((0.0, 0.93), (1.0, 1.0), "");
}

fn signal_picture(p: &Pen) {
    let names = ["Notes", "Instrument", "Effect 1", "Effect 2", "Mixer"];
    for (i, name) in names.iter().enumerate() {
        let x = 0.01 + i as f32 * 0.2;
        p.name_box((x, 0.2), (x + 0.16, 0.8), name);
        if i + 1 < names.len() {
            p.line(&[(x + 0.165, 0.5), (x + 0.195, 0.5)], p.accent);
            p.line(
                &[(x + 0.185, 0.4), (x + 0.195, 0.5), (x + 0.185, 0.6)],
                p.accent,
            );
        }
    }
}

fn envelope_picture(p: &Pen) {
    const TOP: f32 = 0.12;
    const HOLD: f32 = 0.45;
    const FLOOR: f32 = 0.8;
    let corners = [
        (0.03, FLOOR),
        (0.2, TOP),
        (0.42, HOLD),
        (0.72, HOLD),
        (0.97, FLOOR),
    ];
    for &(x, y) in corners.iter().skip(1).take(3) {
        p.line(&[(x, y), (x, FLOOR)], p.box_fill);
    }
    p.line(&corners, look::BRIGHT);
    for (x, name) in [
        (0.115, "Attack"),
        (0.31, "Decay"),
        (0.57, "Sustain"),
        (0.845, "Release"),
    ] {
        p.write(x, 0.91, name, p.weak);
    }
}

fn filter_picture(p: &Pen) {
    const CUTOFF: f32 = 0.6;
    let curve: Vec<(f32, f32)> = (0..=100)
        .map(|i| i as f32 / 100.0)
        .map(|x| {
            // Two octaves per tenth of the width, 12 dB per octave, a little resonance.
            let f = ((x - CUTOFF) * 14.0).exp2();
            let level = 1.0 / ((1.0 - f * f).powi(2) + (f / 1.4).powi(2)).sqrt();
            (x, (0.7 - 0.35 * level).clamp(0.05, 0.8))
        })
        .collect();
    p.line(&[(CUTOFF, 0.05), (CUTOFF, 0.8)], p.box_fill);
    p.line(&curve, look::BRIGHT);
    for (x, name) in [
        (0.08, "low"),
        (0.3, "goes through"),
        (CUTOFF, "Cutoff"),
        (0.8, "taken away"),
        (0.95, "high"),
    ] {
        p.write(x, 0.91, name, p.weak);
    }
}

fn grains_picture(p: &Pen) {
    for k in 0..9 {
        let start = 0.02 + k as f32 * 0.1;
        let grain: Vec<(f32, f32)> = (0..=24)
            .map(|i| i as f32 / 24.0)
            .map(|t| {
                (
                    start + t * 0.16,
                    0.8 - 0.65 * (t * std::f32::consts::PI).sin(),
                )
            })
            .collect();
        let color = if k % 2 == 0 { p.accent } else { look::BRIGHT };
        p.line(&grain, color);
    }
    p.write(
        0.5,
        0.91,
        "grains that fade in and out over each other",
        p.weak,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every line of every page, with the page's name.
    fn lines() -> impl Iterator<Item = (&'static str, Line<'static>)> {
        pages().flat_map(|p| p.text.lines().filter_map(parse).map(|l| (p.id, l)))
    }

    fn texts() -> impl Iterator<Item = (&'static str, &'static str)> {
        pages().flat_map(|p| p.text.lines().map(|l| (p.id, l)))
    }

    #[test]
    fn marks_are_read() {
        assert_eq!(parse("## Bass"), Some(Line::Section("Bass")));
        assert_eq!(
            parse("12. Do it. Now"),
            Some(Line::Item("12.", "Do it. Now"))
        );
        assert_eq!(parse("One. Two"), Some(Line::Text("One. Two")));
        assert_eq!(parse("|Hi-hat x..."), Some(Line::Steps("Hi-hat", "x...")));
        assert_eq!(parse("  "), None);
        let want = vec![
            Span::Plain("Press "),
            Span::Keys("play"),
            Span::Plain(" or "),
            Span::Name("Stop"),
            Span::Bold("now"),
            Span::Plain(" 2 * 3"),
        ];
        assert_eq!(spans("Press {key:play} or `Stop`**now** 2 * 3"), want);
    }

    #[test]
    fn links_buttons_keys_and_pictures_exist() {
        for (page, line) in lines() {
            match line {
                Line::Link(id) => assert!(pages().any(|p| p.id == id), "{page}: {id}"),
                Line::Try(name) => {
                    assert!(command_search::named(name).is_some(), "{page}: {name}");
                }
                Line::Steps(name, steps) => {
                    assert_eq!(steps.len(), 16, "{page}: {name}");
                    assert!(steps.chars().all(|c| "x.".contains(c)), "{page}: {name}");
                }
                Line::Picture(name) => assert!(
                    ["window", "signal", "envelope", "filter", "grains"].contains(&name),
                    "{page}: {name}"
                ),
                _ => {}
            }
        }
        for (page, text) in texts() {
            for span in spans(text) {
                if let Span::Keys(id) = span {
                    let known = keymap::COMMANDS.iter().any(|c| c.id == id);
                    assert!(known, "{page}: {id}");
                }
            }
        }
    }

    #[test]
    fn every_page_has_one_title_and_no_loose_marks() {
        for p in pages() {
            let titles = p.text.lines().filter(|l| l.starts_with("# ")).count();
            assert!(p.text.starts_with("# ") && titles == 1, "{}", p.id);
            for l in p.text.lines() {
                for s in spans(l) {
                    if let Span::Plain(t) = s {
                        let loose = ["`", "**", "{"].iter().any(|m| t.contains(m));
                        assert!(!loose, "{}: {l}", p.id);
                    }
                }
            }
        }
    }

    #[test]
    fn all_files_are_in_the_book() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/book");
        for f in std::fs::read_dir(dir).unwrap() {
            let path = f.unwrap().path();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            assert!(name == "README" || pages().any(|p| p.id == name), "{name}");
        }
    }

    /// Texts in quotes of all source files below `dir`.
    fn quoted(dir: &std::path::Path, out: &mut std::collections::HashSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                quoted(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let code: String = std::fs::read_to_string(&path)
                    .unwrap()
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .flat_map(|l| [l, "\n"])
                    .collect();
                out.extend(code.split('"').map(str::to_owned));
            }
        }
    }

    #[test]
    fn names_stand_in_the_window() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut known = std::collections::HashSet::new();
        for c in [
            "musiton-app",
            "musiton-ui",
            "musiton-devices",
            "musiton-project",
        ] {
            quoted(&crates.join(c).join("src"), &mut known);
        }
        let mut wrong = Vec::new();
        for (page, text) in texts() {
            for span in spans(text) {
                if let Span::Name(name) = span {
                    if !known.contains(name) && name != "musiton --mcp" {
                        wrong.push(format!("{page}: {name}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "not in the window: {wrong:#?}");
    }

    #[test]
    fn search_finds_pages() {
        let find =
            |q: &str| -> Vec<&str> { pages().filter(|p| p.matches(q)).map(|p| p.id).collect() };
        assert!(find("latency buffer size").contains(&"recording"));
        assert_eq!(find("").len(), pages().count());
        assert!(find("nothinglikethis").is_empty());
    }
}
