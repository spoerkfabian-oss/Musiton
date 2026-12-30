//! Places a score on paper. All lengths are in staff spaces (the distance between two
//! staff lines), x to the right and y down. Signs are characters of the font
//! `MusitonScore.otf` (SMuFL codes); a font size of 4 fits the staff.

use std::ops::Range;

use super::{beam_groups, triplet_groups, Clef, Event, Head, Measure, Score};

/// Thickness of staff lines, stems and beams.
const THIN: f32 = 0.13;
const STEM: f32 = 0.12;
const BEAM: f32 = 0.5;
/// Distance between two beams.
const BEAM_STEP: f32 = 0.75;
/// Width of a note head.
const HEAD: f32 = 1.18;
/// Usual length of a stem.
const STEM_LENGTH: f32 = 3.5;
/// Space between two systems.
const SYSTEM_GAP: f32 = 4.0;
/// Bars without notes that are drawn as one from this number on.
const LONG_REST: usize = 3;
/// Text sizes.
const LYRIC: f32 = 1.7;
const CHORD: f32 = 2.0;
const SMALL: f32 = 1.4;

/// The paper.
#[derive(Debug, Clone, PartialEq)]
pub struct Paper {
    /// Width with margins.
    pub width: f32,
    /// Height with margins; `None` = one endless page.
    pub height: Option<f32>,
    /// Empty space at every edge.
    pub margin: f32,
    /// Title over the first page.
    pub title: Option<String>,
}

/// Where a text stands relative to its point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// The point is its left end.
    Left,
    /// The point is its middle.
    Center,
    /// The point is its right end.
    Right,
}

/// Something to draw.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A straight line.
    Line {
        /// One end.
        from: [f32; 2],
        /// The other end.
        to: [f32; 2],
        /// Thickness.
        width: f32,
    },
    /// A filled area with four corners.
    Area([[f32; 2]; 4]),
    /// A curve through the control points of a cubic Bézier.
    Curve {
        /// Start, two control points, end.
        points: [[f32; 2]; 4],
        /// Thickness.
        width: f32,
    },
    /// A sign of the music font.
    Sign {
        /// The character.
        sign: char,
        /// Left end of its base line.
        at: [f32; 2],
        /// Font size.
        size: f32,
    },
    /// A text.
    Text {
        /// What it says.
        text: String,
        /// Point on the base line.
        at: [f32; 2],
        /// Font size.
        size: f32,
        /// What the point is.
        align: Align,
        /// Heavier letters.
        strong: bool,
    },
}

/// A line of music.
#[derive(Debug, Clone, PartialEq)]
pub struct System {
    /// Top and bottom of its staves.
    pub y: (f32, f32),
    /// Top and bottom with everything that belongs to it.
    pub area: (f32, f32),
    /// Its part of [`Page::items`].
    pub items: Range<usize>,
    /// Song positions (ticks) and where they stand, from left to right.
    pub places: Vec<(i64, f32)>,
}

impl System {
    /// Where song position `tick` stands, if it is in this line.
    pub fn x_of(&self, tick: f64) -> Option<f32> {
        let i = self.places.partition_point(|p| p.0 as f64 <= tick);
        let (a, b) = (self.places.get(i.checked_sub(1)?)?, self.places.get(i)?);
        let part = (tick - a.0 as f64) / (b.0 - a.0).max(1) as f64;
        Some(a.1 + (b.1 - a.1) * part as f32)
    }

    /// The song position at `x`.
    pub fn tick_at(&self, x: f32) -> i64 {
        let i = self.places.partition_point(|p| p.1 <= x);
        self.places.get(i.saturating_sub(1)).map_or(0, |p| p.0)
    }
}

/// A page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// What to draw.
    pub items: Vec<Item>,
    /// Its lines of music.
    pub systems: Vec<System>,
    /// Bottom of the last line.
    pub bottom: f32,
}

/// One or more bars drawn as one.
struct Column<'a> {
    first: &'a Measure,
    /// How many bars rest here (0 = the bar is written out).
    rest: usize,
    /// Ticks of all its bars.
    len: i64,
    key_change: Option<i8>,
    new_time: bool,
    /// Moments with something in them (ticks after its start).
    moments: Vec<Moment>,
    /// Width of the key and time signature at its start.
    lead: (f32, f32),
}

/// What starts at one moment needs this space.
#[derive(Debug, Clone, Copy)]
struct Moment {
    pos: i64,
    /// Before it, for accidentals.
    before: f32,
    /// To the next one.
    after: f32,
}

impl Column<'_> {
    /// Space for the signs at its start. The key of the `first` bar in a line stands
    /// before it.
    fn lead(&self, first: bool) -> f32 {
        let (key, time) = self.lead;
        if first {
            time
        } else {
            key + time
        }
    }

    fn width(&self, stretch: f32, first: bool) -> f32 {
        let notes: f32 = self
            .moments
            .iter()
            .map(|m| m.before + m.after * stretch)
            .sum();
        self.lead(first) + 1.0 + notes
    }
}

/// Lays `score` out on `paper`.
pub fn lay_out(score: &Score, paper: &Paper) -> Vec<Page> {
    let columns = columns(score);
    let mut pages = vec![Page::default()];
    let mut y = paper.margin;
    if let Some(title) = &paper.title {
        let page = &mut pages[0];
        let mut text = |text: &str, x, y, size, align, strong| {
            page.items.push(Item::Text {
                text: text.to_owned(),
                at: [x, y],
                size,
                align,
                strong,
            });
        };
        text(title, paper.width / 2.0, y + 3.0, 4.0, Align::Center, true);
        text(&score.part, paper.margin, y + 6.5, 2.0, Align::Left, false);
        y += 8.0;
    }
    let mut left = columns.as_slice();
    let mut first = true;
    while let Some(start) = left.first() {
        let prefix = prefix_width(score, start, first);
        let room = paper.width - 2.0 * paper.margin - prefix;
        let mut count = 1;
        let mut used = start.width(1.0, true);
        while let Some(c) = left.get(count) {
            used += c.width(1.0, false);
            if used > room {
                break;
            }
            count += 1;
        }
        let (now, rest) = left.split_at(count);
        left = rest;
        let width = |stretch: f32| {
            let widths = now.iter().enumerate();
            widths.map(|(i, c)| c.width(stretch, i == 0)).sum::<f32>()
        };
        let fixed = width(0.0);
        let free = width(1.0) - fixed;
        let mut stretch = (room - fixed) / free.max(0.1);
        if left.is_empty() {
            // The last line is not pulled apart.
            stretch = stretch.min(1.3);
        }
        let system = Drawing::system(score, now, prefix, stretch.max(0.2), first, left.is_empty());
        let height = system.bottom - system.top;
        let limit = paper.height.map_or(f32::MAX, |h| h - paper.margin);
        let empty = pages.last().is_none_or(|p| p.systems.is_empty());
        if y + height > limit && !empty {
            pages.push(Page::default());
            y = paper.margin;
        }
        let Some(page) = pages.last_mut() else { break };
        let down = y - system.top;
        system.put(page, paper.margin, down);
        y += height;
        page.bottom = y;
        y += SYSTEM_GAP;
        first = false;
    }
    pages
}

fn columns(score: &Score) -> Vec<Column<'_>> {
    let mut out: Vec<Column> = Vec::new();
    let mut before: Option<&Measure> = None;
    let mut i = 0;
    while let Some(m) = score.measures.get(i) {
        let key_change = before.filter(|b| b.fifths != m.fifths).map(|b| b.fifths);
        let new_time = before.is_none_or(|b| b.sig != m.sig);
        let alike = |n: &&Measure| n.is_empty() && n.sig == m.sig && n.fifths == m.fifths;
        let rest = score.measures[i..].iter().take_while(alike).count();
        let rest = if rest >= LONG_REST { rest } else { 0 };
        let bars = rest.max(1);
        let len = m.sig.ticks_per_bar() * bars as i64;
        let mut lead = (0.0, 0.0);
        if let (Some(old), true) = (key_change, !score.clefs.contains(&Clef::Percussion)) {
            lead.0 = key_width(old, m.fifths) + 0.8;
        }
        // The first time signature belongs to the start of the line.
        if new_time && before.is_some() {
            lead.1 = time_width(m) + 0.8;
        }
        out.push(Column {
            first: m,
            rest,
            len,
            key_change,
            new_time: new_time && before.is_some(),
            moments: if rest > 0 {
                let moment = Moment {
                    pos: 0,
                    before: 0.0,
                    after: 9.0,
                };
                vec![moment]
            } else {
                moments(m)
            },
            lead,
        });
        i += bars;
        before = score.measures.get(i - 1);
    }
    out
}

/// The moments of a bar and the space they need.
fn moments(m: &Measure) -> Vec<Moment> {
    let events = || m.staves.iter().flatten().flatten();
    let mut at: Vec<i64> = events().map(|e| e.pos).collect();
    at.extend(m.chords.iter().map(|c| c.0));
    at.push(0);
    at.sort_unstable();
    at.dedup();
    let end = m.sig.ticks_per_bar();
    let mut out: Vec<Moment> = Vec::with_capacity(at.len());
    for (i, &pos) in at.iter().enumerate() {
        let next = at.get(i + 1).copied().unwrap_or(end);
        // Twice as long needs a bit more space, not twice as much.
        let long = ((next - pos).max(60) as f32 / 120.0).log2();
        let mut after = 1.6 + 0.95 * long.max(0.0);
        let mut before = 0.0_f32;
        for e in events().filter(|e| e.pos == pos) {
            let marks = accidental_columns(&e.heads);
            let seconds = e.heads.windows(2).any(|h| h[1].step - h[0].step < 2);
            // Heads on the left of the stem push the accidentals further out.
            let aside = if seconds { HEAD } else { 0.0 };
            before = before.max(1.15 * marks as f32 + aside);
            let dots = 0.8 * f32::from(e.value.dots);
            let body = HEAD * if seconds { 2.0 } else { 1.0 };
            after = after.max(body + dots + 0.5);
            // Lyrics are centred: half of this one and, roughly, half of the next.
            after = after.max(text_width(&e.lyric, LYRIC) + 0.6);
        }
        if let Some((_, name)) = m.chords.iter().find(|c| c.0 == pos) {
            // The name may reach over notes, but not into the next name.
            let next = m.chords.iter().find(|c| c.0 > pos).map_or(end, |c| c.0);
            let between = at.iter().filter(|t| (pos..next).contains(t)).count();
            after = after.max((text_width(name, CHORD) + 0.6) / between.max(1) as f32);
        }
        out.push(Moment { pos, before, after });
    }
    out
}

/// About how wide `text` is.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.56
}

fn key_width(old: i8, new: i8) -> f32 {
    let naturals = if new == 0 { old.unsigned_abs() } else { 0 };
    f32::from(new.unsigned_abs().max(naturals)) * 1.0
}

fn time_width(m: &Measure) -> f32 {
    if m.sig.num.max(m.sig.den) > 9 {
        3.4
    } else {
        1.8
    }
}

/// Width of clef, key and time at the start of a line.
fn prefix_width(score: &Score, c: &Column, first: bool) -> f32 {
    let mut width = 4.0;
    let old = c.key_change.unwrap_or(0);
    if (c.first.fifths != 0 || old != 0) && !score.clefs.contains(&Clef::Percussion) {
        width += key_width(old, c.first.fifths) + 0.6;
    }
    if first {
        width += time_width(c.first) + 0.6;
    }
    width
}

/// How many accidentals of a chord stand side by side.
fn accidental_columns(heads: &[Head]) -> usize {
    let columns = accidental_places(heads);
    columns.iter().map(|c| c.1 + 1).max().unwrap_or(0)
}

/// Head and column (0 = next to the note) of each accidental.
fn accidental_places(heads: &[Head]) -> Vec<(usize, usize)> {
    // Lowest step used in each column, from the top down.
    let mut used: Vec<i32> = Vec::new();
    let mut out = Vec::new();
    for (i, h) in heads.iter().enumerate().rev() {
        if h.accidental.is_none() {
            continue;
        }
        let free = used.iter().position(|low| low - h.step >= 6);
        let column = free.unwrap_or(used.len());
        match used.get_mut(column) {
            Some(low) => *low = h.step,
            None => used.push(h.step),
        }
        out.push((i, column));
    }
    out
}

fn accidental_sign(alter: i8) -> char {
    match alter {
        2 => '\u{E263}',
        1 => '\u{E262}',
        -1 => '\u{E260}',
        -2 => '\u{E264}',
        _ => '\u{E261}',
    }
}

/// A tie that waits for the next note.
struct OpenTie {
    staff: usize,
    pitch: u8,
    /// End of its head and its height.
    x: f32,
    y: f32,
    down: bool,
    /// Song position it reaches to.
    until: i64,
}

/// A line of music while it is drawn: y = 0 is the top line of the upper staff.
struct Drawing {
    items: Vec<Item>,
    places: Vec<(i64, f32)>,
    top: f32,
    bottom: f32,
    /// Height of the staves.
    staves: f32,
}

/// What one staff has drawn: highest and lowest point.
#[derive(Clone, Copy)]
struct Reach(f32, f32);

impl Reach {
    fn add(&mut self, y: f32) {
        self.0 = self.0.min(y);
        self.1 = self.1.max(y);
    }
}

impl Drawing {
    fn system(
        score: &Score,
        columns: &[Column],
        prefix: f32,
        stretch: f32,
        first: bool,
        last: bool,
    ) -> Self {
        let mut d = Self {
            items: Vec::new(),
            places: Vec::new(),
            top: 0.0,
            bottom: 4.0,
            staves: 4.0,
        };

        // The x of every moment of every column.
        let mut x = prefix;
        let mut xs: Vec<(f32, Vec<f32>)> = Vec::new();
        for (i, c) in columns.iter().enumerate() {
            let mut at = x + c.lead(i == 0) + 1.0;
            let mut places = Vec::new();
            for m in &c.moments {
                at += m.before;
                places.push(at);
                d.places.push((c.first.tick.0 + m.pos, at));
                at += m.after * stretch;
            }
            xs.push((x, places));
            x += c.width(stretch, i == 0);
        }
        let width = x;
        if let Some(c) = columns.last() {
            d.places.push((c.first.tick.0 + c.len, x));
        }
        let mut offset = 0.0;
        let mut upper: Option<f32> = None;
        for (staff, clef) in score.clefs.iter().enumerate() {
            let from = d.items.len();
            let reach = d.staff(columns, &xs, staff, *clef, width, first);
            if let Some(low) = upper {
                // Far enough below the staff above.
                offset += (low - reach.0 + 2.0).max(8.0);
            }
            for item in &mut d.items[from..] {
                shift(item, 0.0, offset);
            }
            d.top = d.top.min(reach.0 + offset);
            d.bottom = d.bottom.max(reach.1 + offset);
            d.staves = offset + 4.0;
            upper = Some(reach.1);
        }
        d.bar_lines(columns, &xs, width, last, score.clefs.len() > 1);
        d.above(score, columns, &xs, first);
        d
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2], width: f32) {
        self.items.push(Item::Line { from, to, width });
    }

    fn sign(&mut self, sign: char, x: f32, y: f32) {
        self.items.push(Item::Sign {
            sign,
            at: [x, y],
            size: 4.0,
        });
    }

    fn text(&mut self, text: String, x: f32, y: f32, size: f32, align: Align, strong: bool) {
        self.items.push(Item::Text {
            text,
            at: [x, y],
            size,
            align,
            strong,
        });
    }

    fn bar_lines(
        &mut self,
        columns: &[Column],
        xs: &[(f32, Vec<f32>)],
        width: f32,
        last: bool,
        brace: bool,
    ) {
        let low = self.staves;
        if brace {
            self.line([0.0, 0.0], [0.0, low], THIN);
            // The sign is as high as four spaces at size 4.
            self.items.push(Item::Sign {
                sign: '\u{E000}',
                at: [-1.6, low],
                size: low,
            });
        }
        for (x, _) in xs.iter().skip(1) {
            self.line([*x, 0.0], [*x, low], THIN);
        }
        if last && !columns.is_empty() {
            self.line([width - 1.0, 0.0], [width - 1.0, low], THIN);
            self.line([width - 0.25, 0.0], [width - 0.25, low], 0.5);
        } else {
            self.line([width, 0.0], [width, low], THIN);
        }
    }

    /// Chord names, tempo and the bar number.
    fn above(&mut self, score: &Score, columns: &[Column], xs: &[(f32, Vec<f32>)], first: bool) {
        let mut top = self.top.min(-1.0);
        let names = columns.iter().any(|c| !c.first.chords.is_empty());
        if names {
            let y = top - 0.8;
            for (c, (_, places)) in columns.iter().zip(xs) {
                for (pos, name) in &c.first.chords {
                    let i = c.moments.iter().position(|m| m.pos == *pos);
                    if let Some(x) = i.and_then(|i| places.get(i)) {
                        self.text(name.clone(), *x, y, CHORD, Align::Left, true);
                    }
                }
            }
            top = y - CHORD;
        }
        if first {
            let y = top - 1.0;
            self.items.push(Item::Sign {
                sign: '\u{ECA5}',
                at: [0.0, y],
                size: 2.4,
            });
            let bpm = format!("= {}", (score.bpm * 10.0).round() / 10.0);
            self.text(bpm, 1.3, y, LYRIC, Align::Left, false);
            top = y - 2.0;
        } else if let Some(c) = columns.first() {
            let number = c.first.number.to_string();
            self.text(number, 0.0, -1.0, SMALL, Align::Left, false);
            top = top.min(-1.0 - SMALL);
        }
        self.top = top;
    }

    /// One staff with y = 0 at its top line.
    fn staff(
        &mut self,
        columns: &[Column],
        xs: &[(f32, Vec<f32>)],
        staff: usize,
        clef: Clef,
        width: f32,
        first: bool,
    ) -> Reach {
        for i in 0..5 {
            let y = i as f32;
            self.line([0.0, y], [width, y], THIN);
        }
        let mut reach = Reach(-0.5, 4.5);
        let (sign, line) = match clef {
            Clef::Treble => ('\u{E050}', 3.0),
            Clef::TrebleUp => ('\u{E053}', 3.0),
            Clef::Bass => ('\u{E062}', 1.0),
            Clef::BassDown => ('\u{E064}', 1.0),
            Clef::Percussion => ('\u{E069}', 2.0),
        };
        self.sign(sign, 0.5, line);
        if matches!(clef, Clef::Treble | Clef::TrebleUp) {
            reach.add(-1.4);
            reach.add(5.6);
        }
        let mut x = 4.0;
        if let Some(c) = columns.first() {
            // Without sharps or flats, naturals take back the key of the line before.
            let old = c.key_change.unwrap_or(0);
            if clef != Clef::Percussion && (c.first.fifths != 0 || old != 0) {
                x = self.key(clef, x, old, c.first.fifths) + 0.6;
            }
            if first {
                self.time(c.first, x);
            }
        }
        let mut lyrics = Vec::new();
        let mut ties: Vec<OpenTie> = Vec::new();
        for (i, (c, (left, places))) in columns.iter().zip(xs).enumerate() {
            let mut x = left + 0.8;
            let change = c.key_change.filter(|_| i > 0 && clef != Clef::Percussion);
            if let Some(old) = change {
                x = self.key(clef, x, old, c.first.fifths) + 0.8;
            }
            let lead = c.lead(i == 0);
            let right = xs.get(i + 1).map_or(width, |next| next.0);
            if c.new_time {
                self.time(c.first, x);
            }
            if c.rest > 0 {
                self.long_rest(c.rest, left + lead, right, &mut reach);
                continue;
            }
            let Some(voices) = c.first.staves.get(staff) else {
                continue;
            };
            let x_of = |pos: i64| {
                let i = c.moments.iter().position(|m| m.pos == pos);
                i.and_then(|i| places.get(i)).copied().unwrap_or(*left)
            };

            let highest = highest_voice(voices);
            for (v, events) in voices.iter().enumerate() {
                let up = highest.map(|h| h == v);
                let bar = Bar {
                    events,
                    measure: c.first,
                    clef,
                    up,
                    middle: (left + lead + right) / 2.0,
                    staff,
                };
                self.voice(&bar, &x_of, &mut reach, &mut ties);
                for e in events.iter().filter(|e| !e.lyric.is_empty()) {
                    lyrics.push((x_of(e.pos) + HEAD / 2.0, e.lyric.clone()));
                }
            }
        }
        // Ties that go on in the next line.
        for t in ties {
            self.tie(t.x, width - 0.3, t.y, t.down);
        }
        if !lyrics.is_empty() {
            let y = reach.1 + 0.6 + LYRIC;
            for (x, text) in lyrics {
                self.text(text, x, y, LYRIC, Align::Center, false);
            }
            reach.add(y + 0.5);
        }
        reach
    }

    /// A key signature at `x`; returns where it ends.
    fn key(&mut self, clef: Clef, x: f32, old: i8, new: i8) -> f32 {
        // Steps above the lowest line in a treble clef; two lower in a bass clef.
        const SHARPS: [i32; 7] = [8, 5, 9, 6, 3, 7, 4];
        const FLATS: [i32; 7] = [4, 7, 3, 6, 2, 5, 1];
        let lower = if matches!(clef, Clef::Bass | Clef::BassDown) {
            2
        } else {
            0
        };
        let shown = if new == 0 { old } else { new };
        let steps = if shown > 0 { SHARPS } else { FLATS };
        let sign = accidental_sign(new.signum());
        let mut x = x;
        for step in steps.into_iter().take(usize::from(shown.unsigned_abs())) {
            self.sign(sign, x, 4.0 - (step - lower) as f32 / 2.0);
            x += 1.0;
        }
        x
    }

    fn time(&mut self, m: &Measure, x: f32) {
        let wide = time_width(m);
        for (number, y) in [(m.sig.num, 1.0), (m.sig.den, 3.0)] {
            let digits = number.to_string();
            let mut at = x + (wide - 1.75 * digits.len() as f32) / 2.0;
            for d in digits.bytes() {
                if let Some(sign) = char::from_u32(0xE080 + u32::from(d - b'0')) {
                    self.sign(sign, at, y);
                }
                at += 1.75;
            }
        }
    }

    fn long_rest(&mut self, bars: usize, left: f32, right: f32, reach: &mut Reach) {
        let (from, to) = (left + 1.2, right - 1.2);
        self.line([from, 2.0], [to, 2.0], 0.8);
        for x in [from, to] {
            self.line([x, 1.0], [x, 3.0], STEM);
        }
        let digits = bars.to_string();
        let mut at = (from + to - 1.75 * digits.len() as f32) / 2.0;
        for d in digits.bytes() {
            if let Some(sign) = char::from_u32(0xE080 + u32::from(d - b'0')) {
                self.sign(sign, at, -1.6);
            }
            at += 1.75;
        }
        reach.add(-2.8);
    }

    /// A tie from `x0` to `x1`.
    fn tie(&mut self, x0: f32, x1: f32, y: f32, down: bool) {
        let side = if down { 1.0 } else { -1.0 };
        let y = y + 0.6 * side;
        let bow = (0.3 + (x1 - x0) * 0.08).min(1.1) * side;
        let third = (x1 - x0) / 4.0;
        self.items.push(Item::Curve {
            points: [
                [x0, y],
                [x0 + third, y + bow],
                [x1 - third, y + bow],
                [x1, y],
            ],
            width: 0.18,
        });
    }

    fn voice(
        &mut self,
        bar: &Bar,
        x_of: &dyn Fn(i64) -> f32,
        reach: &mut Reach,
        ties: &mut Vec<OpenTie>,
    ) {
        let events = bar.events;
        let beams = beam_groups(events, bar.measure.sig);
        // Stem direction and end of every event.
        let mut stems: Vec<Option<(bool, f32)>> = vec![None; events.len()];
        for (i, e) in events.iter().enumerate() {
            if !e.is_rest() && e.value.power > 0 {
                let up = bar.stem_up(std::slice::from_ref(e));
                stems[i] = Some((up, bar.stem_end(e, up)));
            }
        }
        for g in &beams {
            self.beam(bar, g, x_of, &mut stems, reach);
        }
        for (i, e) in events.iter().enumerate() {
            let x = x_of(e.pos);
            if e.is_rest() {
                self.rest(bar, e, x, reach);
                continue;
            }
            let up = stems[i].map_or_else(|| bar.stem_up(std::slice::from_ref(e)), |s| s.0);
            self.heads(bar, e, x, up, reach, ties);
            let Some((up, end)) = stems[i] else { continue };
            let (low, high) = bar.span(e);
            // The stem starts at the head farthest from its end.
            let (stem_x, start) = if up {
                (x + HEAD - STEM / 2.0, low - 0.17)
            } else {
                (x + STEM / 2.0, high + 0.17)
            };
            self.line([stem_x, start], [stem_x, end], STEM);
            reach.add(end);
            if !beams.iter().any(|g| g.contains(&i)) && e.value.beams() > 0 {
                let base = if up { 0xE240 } else { 0xE241 };
                let sign = base + 2 * (e.value.beams() as u32 - 1);
                if let Some(sign) = char::from_u32(sign) {
                    self.sign(sign, stem_x - STEM / 2.0, end);
                }
            }
        }
        for g in triplet_groups(events) {
            self.triplet(events, &g, x_of, &stems, beams.contains(&g), reach);
        }
    }

    fn rest(&mut self, bar: &Bar, e: &Event, x: f32, reach: &mut Reach) {
        // Out of the way of the other voice.
        let aside = match bar.up {
            Some(true) => -2.0,
            Some(false) => 2.0,
            None => 0.0,
        };
        if e.bar_rest {
            self.sign('\u{E4E3}', bar.middle - 0.56, 1.0 + aside);
            return;
        }
        let y = if e.value.power == 0 { 1.0 } else { 2.0 } + aside;
        if let Some(sign) = char::from_u32(0xE4E3 + u32::from(e.value.power)) {
            self.sign(sign, x, y);
        }
        if e.value.dots > 0 {
            self.sign('\u{E1E7}', x + 1.4, y - 0.5);
        }
        reach.add(y - 1.5);
        reach.add(y + 2.0);
    }

    fn heads(
        &mut self,
        bar: &Bar,
        e: &Event,
        x: f32,
        up: bool,
        reach: &mut Reach,
        ties: &mut Vec<OpenTie>,
    ) {
        // Heads next to each other in height stand on both sides of the stem.
        let mut sides = vec![0.0_f32; e.heads.len()];
        let order: Vec<usize> = if up {
            (0..e.heads.len()).collect()
        } else {
            (0..e.heads.len()).rev().collect()
        };
        for w in order.windows(2) {
            let near = (e.heads[w[1]].step - e.heads[w[0]].step).abs() < 2;
            if near && sides[w[0]] == 0.0 {
                sides[w[1]] = if up { HEAD } else { -HEAD };
            }
        }
        for (i, column) in accidental_places(&e.heads) {
            let h = &e.heads[i];
            let left = x + sides.iter().copied().fold(0.0, f32::min);
            let sign = accidental_sign(h.accidental.unwrap_or(0));
            self.sign(sign, left - 1.15 * (column + 1) as f32, bar.y(h));
        }
        let right = x + HEAD + sides.iter().copied().fold(0.0, f32::max);
        for (h, side) in e.heads.iter().zip(&sides) {
            let (x, y) = (x + side, bar.y(h));
            let sign = match (e.value.power, h.cross) {
                (0, false) => '\u{E0A2}',
                (1, false) => '\u{E0A3}',
                (_, false) => '\u{E0A4}',
                (0, true) => '\u{E0A7}',
                (1, true) => '\u{E0A8}',
                (_, true) => '\u{E0A9}',
            };
            self.sign(sign, x, y);
            // Ledger lines.
            let mut line = -1.0;
            while line >= y {
                self.line([x - 0.4, line], [x + HEAD + 0.4, line], THIN * 1.3);
                line -= 1.0;
            }
            let mut line = 5.0;
            while line <= y {
                self.line([x - 0.4, line], [x + HEAD + 0.4, line], THIN * 1.3);
                line += 1.0;
            }
            if e.value.dots > 0 {
                let on_line = y.fract().abs() < 0.1;
                self.sign('\u{E1E7}', right + 0.35, if on_line { y - 0.5 } else { y });
            }
            reach.add(y - 0.6);
            reach.add(y + 0.6);
            let start = bar.measure.tick.0 + e.pos;
            if h.tie_from {
                let i = ties
                    .iter()
                    .position(|t| t.staff == bar.staff && t.pitch == h.pitch && t.until == start);
                match i.map(|i| ties.swap_remove(i)) {
                    Some(t) => self.tie(t.x, x - 0.1, t.y, t.down),
                    // It comes from the line before.
                    None => self.tie(x - 2.2, x - 0.1, y, up),
                }
            }
            if h.tie_to {
                ties.push(OpenTie {
                    staff: bar.staff,
                    pitch: h.pitch,
                    x: right + 0.1,
                    y,
                    down: up,
                    until: start + e.len,
                });
            }
        }
    }

    /// The beams of a group; its stems end at the outer one.
    fn beam(
        &mut self,
        bar: &Bar,
        group: &Range<usize>,
        x_of: &dyn Fn(i64) -> f32,
        stems: &mut [Option<(bool, f32)>],
        reach: &mut Reach,
    ) {
        let events = &bar.events[group.clone()];
        let (Some(a), Some(z)) = (events.first(), events.last()) else {
            return;
        };
        let up = bar.stem_up(events);
        let side = if up { 1.0 } else { -1.0 };
        let x = |e: &Event| x_of(e.pos) + if up { HEAD - STEM / 2.0 } else { STEM / 2.0 };
        let ends: Vec<f32> = events.iter().map(|e| bar.stem_end(e, up)).collect();
        let (x0, x1) = (x(a), x(z));
        let rise = ends[ends.len() - 1] - ends[0];
        let slope = rise.clamp(-1.0, 1.0) * 0.6 / (x1 - x0).max(1.0);
        // Every stem is at least as long as it would be alone, less a little.
        let need = events.iter().zip(&ends).map(|(e, end)| {
            let at = end + 0.5 * side - slope * (x(e) - x0);
            at * side
        });
        let base = need.fold(f32::MAX, f32::min) * side;
        let y = |at: f32| base + slope * (at - x0);
        for (i, e) in group.clone().zip(events) {
            stems[i] = Some((up, y(x(e))));
        }
        reach.add(y(x0));
        reach.add(y(x1));
        for level in 0..3 {
            let has = |e: &Event| e.value.beams() > level;
            let shift = (level as f32 * BEAM_STEP) * side;
            let mut i = 0;
            while i < events.len() {
                if !has(&events[i]) {
                    i += 1;
                    continue;
                }
                let from = i;
                while events.get(i + 1).is_some_and(has) {
                    i += 1;
                }
                let (mut l, mut r) = (x(&events[from]), x(&events[i]));
                if from == i {
                    // A stub towards the note it belongs to.
                    if i + 1 == events.len() || (i > 0 && events[i].pos % 480 != 0) {
                        l = r - 1.0;
                    } else {
                        r = l + 1.0;
                    }
                }
                (l, r) = (l - STEM / 2.0, r + STEM / 2.0);
                let (yl, yr) = (y(l) + shift, y(r) + shift);
                let thick = BEAM * side;
                self.items.push(Item::Area([
                    [l, yl],
                    [r, yr],
                    [r, yr + thick],
                    [l, yl + thick],
                ]));
                i += 1;
            }
        }
    }

    fn triplet(
        &mut self,
        events: &[Event],
        group: &Range<usize>,
        x_of: &dyn Fn(i64) -> f32,
        stems: &[Option<(bool, f32)>],
        beamed: bool,
        reach: &mut Reach,
    ) {
        let (Some(a), Some(z)) = (events.get(group.start), events.get(group.end - 1)) else {
            return;
        };
        let ends = stems[group.clone()].iter().flatten();
        let up = ends.clone().next().is_none_or(|s| s.0);
        let tip = |m: f32, s: &(bool, f32)| if up { m.min(s.1) } else { m.max(s.1) };
        let outer = ends.fold(if up { -0.5 } else { 4.5 }, tip);
        let (x0, x1) = (x_of(a.pos), x_of(z.pos) + HEAD);
        let y = if up { outer - 1.0 } else { outer + 1.0 };
        let middle = (x0 + x1) / 2.0;
        let sixth = events[group.clone()].iter().any(|e| e.len < 320);
        self.items.push(Item::Sign {
            sign: if sixth { '\u{E886}' } else { '\u{E883}' },
            at: [middle - 0.45, y + 0.55],
            size: 3.0,
        });
        if !beamed {
            let hook = if up { 0.6 } else { -0.6 };
            self.line([x0, y + hook], [x0, y], THIN);
            self.line([x0, y], [middle - 0.8, y], THIN);
            self.line([middle + 0.8, y], [x1, y], THIN);
            self.line([x1, y], [x1, y + hook], THIN);
        }
        reach.add(y - 0.7);
        reach.add(y + 0.7);
    }

    /// Moves the drawing onto a page.
    fn put(self, page: &mut Page, x: f32, y: f32) {
        page.systems.push(System {
            y: (y, y + self.staves),
            area: (y + self.top, y + self.bottom),
            items: page.items.len()..page.items.len() + self.items.len(),
            places: self.places.iter().map(|(t, at)| (*t, at + x)).collect(),
        });
        page.items.extend(self.items.into_iter().map(|mut i| {
            shift(&mut i, x, y);
            i
        }));
    }
}

fn shift(item: &mut Item, x: f32, y: f32) {
    let points: &mut [[f32; 2]] = match item {
        Item::Line { from, to, .. } => {
            *from = [from[0] + x, from[1] + y];
            std::slice::from_mut(to)
        }
        Item::Area(points) | Item::Curve { points, .. } => points,
        Item::Sign { at, .. } | Item::Text { at, .. } => std::slice::from_mut(at),
    };
    for p in points {
        *p = [p[0] + x, p[1] + y];
    }
}

/// A voice of a bar in one staff.
struct Bar<'a> {
    events: &'a [Event],
    measure: &'a Measure,
    clef: Clef,
    /// Direction of all stems when there are two voices.
    up: Option<bool>,
    /// Middle of the bar.
    middle: f32,
    staff: usize,
}

impl Bar<'_> {
    fn y(&self, h: &Head) -> f32 {
        4.0 - (h.step - self.clef.bottom()) as f32 / 2.0
    }

    /// Height of the lowest and the highest head.
    fn span(&self, e: &Event) -> (f32, f32) {
        let ys = e.heads.iter().map(|h| self.y(h));
        (
            ys.clone().fold(f32::MIN, f32::max),
            ys.fold(f32::MAX, f32::min),
        )
    }

    fn stem_up(&self, events: &[Event]) -> bool {
        self.up.unwrap_or_else(|| {
            // Away from the note farthest from the middle line.
            let spans = events.iter().map(|e| self.span(e));
            let (low, high) = spans.fold((2.0_f32, 2.0_f32), |m, s| (m.0.max(s.0), m.1.min(s.1)));
            low - 2.0 > 2.0 - high
        })
    }

    fn stem_end(&self, e: &Event, up: bool) -> f32 {
        let (low, high) = self.span(e);
        let more = 0.5 * e.value.beams().saturating_sub(1) as f32;
        // Stems of notes far outside reach to the middle line.
        if up {
            (high - STEM_LENGTH - more).min(2.0)
        } else {
            (low + STEM_LENGTH + more).max(2.0)
        }
    }
}

/// Which of two voices is the higher one; `None` when only one plays.
fn highest_voice(voices: &[Vec<Event>; 2]) -> Option<usize> {
    let mean = |v: &[Event]| {
        let steps: Vec<i32> = v.iter().flat_map(|e| &e.heads).map(|h| h.step).collect();
        let sum: i32 = steps.iter().sum();
        (!steps.is_empty()).then(|| f64::from(sum) / steps.len() as f64)
    };
    let (a, b) = (mean(&voices[0])?, mean(&voices[1])?);
    Some(usize::from(b > a))
}

#[cfg(test)]
mod tests {
    use super::super::tests::song;
    use super::super::ScoreOptions;
    use super::*;
    use musiton_core::ids::TrackId;

    fn page(notes: &[(u8, i64, i64)], paper: &Paper) -> Vec<Page> {
        let p = song(notes);
        let score = Score::of(&p, TrackId(1), &ScoreOptions::default()).unwrap();
        lay_out(&score, paper)
    }

    fn a4() -> Paper {
        Paper {
            width: 120.0,
            height: Some(170.0),
            margin: 8.0,
            title: Some("Song".into()),
        }
    }

    fn signs(pages: &[Page], wanted: char) -> Vec<[f32; 2]> {
        let items = pages.iter().flat_map(|p| &p.items);
        items
            .filter_map(|i| match i {
                Item::Sign { sign, at, .. } if *sign == wanted => Some(*at),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn heads_stand_at_their_height_from_left_to_right() {
        // C4 on its ledger line, G4 on the second line, B4 on the middle one.
        let pages = page(&[(60, 0, 960), (67, 960, 960), (71, 1920, 960)], &a4());
        let heads = signs(&pages, '\u{E0A4}');
        let top = pages[0].systems[0].y.0;
        let ys: Vec<f32> = heads.iter().map(|h| h[1] - top).collect();
        assert_eq!(ys, [5.0, 3.0, 2.0]);
        assert!(heads.windows(2).all(|w| w[1][0] > w[0][0] + HEAD));
        let s = &pages[0].systems[0];
        assert_eq!(s.x_of(960.0), Some(heads[1][0]));
        assert_eq!(s.tick_at(heads[2][0] + 0.1), 1920);
    }

    #[test]
    fn a_long_song_fills_pages_and_stays_inside_the_margins() {
        let notes: Vec<_> = (0..2_000)
            .map(|i| (48 + (i * 5 % 37) as u8, i * 480, 200 + i % 5 * 200))
            .collect();
        let pages = page(&notes, &a4());
        assert!(pages.len() > 3, "{}", pages.len());
        for (i, p) in pages.iter().enumerate() {
            assert!(p.bottom <= 162.0 + 0.01, "page {i}: {}", p.bottom);
            for w in p.systems.windows(2) {
                assert!(w[1].y.0 > w[0].y.1);
            }
            for item in &p.items {
                let xs: Vec<f32> = match item {
                    Item::Line { from, to, .. } => vec![from[0], to[0]],
                    Item::Area(a) => a.iter().map(|p| p[0]).collect(),
                    Item::Curve { points, .. } => points.iter().map(|p| p[0]).collect(),
                    Item::Sign { at, .. } | Item::Text { at, .. } => vec![at[0]],
                };
                assert!(xs.iter().all(|x| (5.0..=113.0).contains(x)), "{item:?}");
            }
        }
        // Every bar once and in order.
        let ticks: Vec<i64> = pages
            .iter()
            .flat_map(|p| &p.systems)
            .flat_map(|s| s.places.iter().map(|p| p.0))
            .collect();
        assert!(ticks.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn many_empty_bars_become_one_sign() {
        let pages = page(&[(60, 0, 960), (60, 20 * 3840, 960)], &a4());
        assert_eq!(pages[0].systems.len(), 1);
        // The 19 over the long rest.
        assert_eq!(signs(&pages, '\u{E081}').len(), 1);
        assert_eq!(signs(&pages, '\u{E089}').len(), 1);
    }

    #[test]
    fn a_change_to_c_major_shows_naturals_wherever_it_falls() {
        for bars in 2..30 {
            let notes: Vec<_> = (0..40).map(|i| (74, i * 3840, 3840)).collect();
            let mut p = song(&notes);
            let mark = |tick, root| musiton_core::scale::KeyMark {
                tick: musiton_core::Tick(tick),
                root,
                scale: 0,
            };
            p.keys = vec![mark(0, 2), mark(bars * 3840, 0)].into();
            let score = Score::of(&p, TrackId(1), &ScoreOptions::default()).unwrap();
            let naturals = signs(&lay_out(&score, &a4()), '\u{E261}');
            assert_eq!(naturals.len(), 2, "after {bars} bars");
        }
    }

    #[test]
    fn a_tie_over_a_line_break_is_drawn_twice() {
        let notes: Vec<_> = (0..24).map(|i| (60, 1920 + i * 3840, 3840)).collect();
        let pages = page(&notes, &a4());
        let systems: usize = pages.iter().map(|p| p.systems.len()).sum();
        assert!(systems > 1);
        let curves = pages.iter().flat_map(|p| &p.items);
        let curves = curves.filter(|i| matches!(i, Item::Curve { .. })).count();
        assert_eq!(curves, 24 + systems - 1);
    }

    #[test]
    fn accidentals_of_a_chord_do_not_cover_each_other() {
        let head = |step, accidental| Head {
            pitch: 0,
            step,
            alter: 1,
            accidental,
            tie_from: false,
            tie_to: false,
            cross: false,
        };
        let heads = [
            head(28, Some(1)),
            head(30, Some(1)),
            head(32, None),
            head(36, Some(1)),
        ];
        assert_eq!(accidental_places(&heads), [(3, 0), (1, 0), (0, 1)]);
    }
}
