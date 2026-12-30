//! Sheet music as a PDF file, to print. Every sign and letter is drawn as an outline, so
//! the file needs no fonts and looks the same everywhere.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

use musiton_project::score::layout::{lay_out, Align, Item, Paper};
use musiton_project::score::Score;
use musiton_ui::look::{MUSIC_FONT, STRONG_FONT, TEXT_FONT};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};

/// A4 in points.
const PAGE: (f32, f32) = (595.28, 841.89);
/// A staff space in points (1.75 mm, a usual size for parts).
const SPACE: f32 = 4.96;

/// An error while a PDF is written.
#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    /// A built-in font could not be read.
    #[error("the built-in font is broken: {0}")]
    Font(String),
    /// Packing a page failed.
    #[error("packing a page failed: {0}")]
    Io(#[from] std::io::Error),
}

/// `score` on A4 pages.
pub fn pdf(score: &Score, title: &str) -> Result<Vec<u8>, PdfError> {
    let paper = Paper {
        width: PAGE.0 / SPACE,
        height: Some(PAGE.1 / SPACE),
        margin: 9.0,
        title: Some(title.to_owned()),
    };
    let pages = lay_out(score, &paper);
    let mut ink = Ink::new()?;
    let mut contents = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        let mut out = String::from("1 j 0 J\n");
        for item in &page.items {
            ink.draw(item, &mut out);
        }
        if pages.len() > 1 {
            let number = Item::Text {
                text: format!("{} / {}", i + 1, pages.len()),
                at: [paper.width / 2.0, PAGE.1 / SPACE - 4.0],
                size: 1.6,
                align: Align::Center,
                strong: false,
            };
            ink.draw(&number, &mut out);
        }
        contents.push(out);
    }

    // Objects: 1 catalog, 2 page tree, 3 signs, then the signs, then two per page.
    let first_page = 4 + ink.signs.len();
    let mut file = File::default();
    file.object("<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", first_page + 2 * i))
        .collect();
    file.object(&format!(
        "<< /Type /Pages /Count {} /Kids [{}] >>",
        pages.len(),
        kids.join(" ")
    ));
    let names: Vec<String> = (0..ink.signs.len())
        .map(|i| format!("/G{i} {} 0 R", 4 + i))
        .collect();
    file.object(&format!("<< /XObject << {} >> >>", names.join(" ")));
    let mut signs: Vec<&Sign> = ink.signs.values().collect();
    signs.sort_by_key(|s| s.number);
    for s in signs {
        let head = "/Type /XObject /Subtype /Form /BBox [-4000 -4000 8000 8000] ";
        file.stream(head, s.path.as_bytes())?;
    }
    for (i, content) in contents.iter().enumerate() {
        file.object(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources 3 0 R /Contents {} 0 R >>",
            PAGE.0,
            PAGE.1,
            first_page + 2 * i + 1
        ));
        file.stream("", content.as_bytes())?;
    }
    Ok(file.finish())
}

/// The objects of a PDF file.
struct File {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}

impl Default for File {
    fn default() -> Self {
        Self {
            bytes: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            offsets: Vec::new(),
        }
    }
}

impl File {
    fn start(&mut self) {
        self.offsets.push(self.bytes.len());
        let number = self.offsets.len();
        self.bytes.extend(format!("{number} 0 obj\n").bytes());
    }

    fn object(&mut self, text: &str) {
        self.start();
        self.bytes.extend(text.bytes());
        self.bytes.extend(b"\nendobj\n");
    }

    fn stream(&mut self, head: &str, data: &[u8]) -> std::io::Result<()> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(data)?;
        let data = z.finish()?;
        self.start();
        let len = data.len();
        let head = format!("<< {head}/Filter /FlateDecode /Length {len} >>\nstream\n");
        self.bytes.extend(head.bytes());
        self.bytes.extend(data);
        self.bytes.extend(b"\nendstream\nendobj\n");
        Ok(())
    }

    fn finish(mut self) -> Vec<u8> {
        let at = self.bytes.len();
        let count = self.offsets.len() + 1;
        let mut end = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for o in &self.offsets {
            // Writing to a string cannot fail.
            // Every entry is 20 bytes long.
            let _ = writeln!(end, "{o:010} 00000 n ");
        }
        let _ = write!(
            end,
            "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n"
        );
        self.bytes.extend(end.bytes());
        self.bytes
    }
}

/// The outline of a letter or music sign, used wherever it appears.
struct Sign {
    number: usize,
    path: String,
    /// Width at font size 1.
    advance: f32,
    /// Font units per size.
    units: f32,
}

/// Draws items as PDF commands.
struct Ink {
    fonts: [FontRef<'static>; 3],
    /// By font and character.
    signs: BTreeMap<(usize, char), Sign>,
}

const TEXT: usize = 0;
const STRONG: usize = 1;
const MUSIC: usize = 2;

impl Ink {
    fn new() -> Result<Self, PdfError> {
        let font =
            |bytes: &'static [u8]| FontRef::new(bytes).map_err(|e| PdfError::Font(e.to_string()));
        Ok(Self {
            fonts: [font(TEXT_FONT)?, font(STRONG_FONT)?, font(MUSIC_FONT)?],
            signs: BTreeMap::new(),
        })
    }

    fn sign(&mut self, font: usize, c: char) -> &Sign {
        let number = self.signs.len();
        let f = &self.fonts[font];
        self.signs.entry((font, c)).or_insert_with(|| {
            // A letter the font lacks becomes its empty box.
            let id = f.charmap().map(c).unwrap_or(GlyphId::NOTDEF);
            let units = f32::from(
                f.metrics(Size::unscaled(), LocationRef::default())
                    .units_per_em,
            );
            let widths = f.glyph_metrics(Size::unscaled(), LocationRef::default());
            let mut pen = Path::default();
            if let Some(g) = f.outline_glyphs().get(id) {
                let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
                if let Err(e) = g.draw(settings, &mut pen) {
                    tracing::warn!("no outline for {c:?}: {e}");
                }
            }
            pen.text.push_str("f\n");
            Sign {
                number,
                path: pen.text,
                advance: widths.advance_width(id).unwrap_or(0.0) / units,
                units,
            }
        })
    }

    fn draw(&mut self, item: &Item, out: &mut String) {
        let p = |a: &[f32; 2]| format!("{:.2} {:.2}", a[0] * SPACE, PAGE.1 - a[1] * SPACE);
        // Writing to a string cannot fail.
        let _ = match item {
            Item::Line { from, to, width } => {
                writeln!(out, "{:.2} w {} m {} l S", width * SPACE, p(from), p(to))
            }
            Item::Area([a, b, c, d]) => {
                writeln!(out, "{} m {} l {} l {} l f", p(a), p(b), p(c), p(d))
            }
            Item::Curve {
                points: [a, b, c, d],
                width,
            } => writeln!(
                out,
                "{:.2} w {} m {} {} {} c S",
                width * SPACE,
                p(a),
                p(b),
                p(c),
                p(d)
            ),
            Item::Sign { sign, at, size } => {
                self.put(MUSIC, *sign, *at, *size, out);
                Ok(())
            }
            Item::Text {
                text,
                at,
                size,
                align,
                strong,
            } => {
                let font = if *strong { STRONG } else { TEXT };
                let width: f32 = text.chars().map(|c| self.sign(font, c).advance).sum();
                let part = match align {
                    Align::Left => 0.0,
                    Align::Center => 0.5,
                    Align::Right => 1.0,
                };
                let mut x = at[0] - width * size * part;
                for c in text.chars() {
                    self.put(font, c, [x, at[1]], *size, out);
                    x += self.sign(font, c).advance * size;
                }
                Ok(())
            }
        };
    }

    fn put(&mut self, font: usize, c: char, at: [f32; 2], size: f32, out: &mut String) {
        let s = self.sign(font, c);
        let k = size * SPACE / s.units;
        let (x, y) = (at[0] * SPACE, PAGE.1 - at[1] * SPACE);
        let _ = writeln!(
            out,
            "q {k:.5} 0 0 {k:.5} {x:.2} {y:.2} cm /G{} Do Q",
            s.number
        );
    }
}

/// An outline as PDF path commands.
#[derive(Default)]
struct Path {
    text: String,
    at: (f32, f32),
}

impl OutlinePen for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        let _ = writeln!(self.text, "{x:.0} {y:.0} m");
        self.at = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let _ = writeln!(self.text, "{x:.0} {y:.0} l");
        self.at = (x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (x0, y0) = self.at;
        let third = |a: f32, c: f32| a + (c - a) * 2.0 / 3.0;
        self.curve_to(
            third(x0, cx),
            third(y0, cy),
            third(x, cx),
            third(y, cy),
            x,
            y,
        );
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let _ = writeln!(self.text, "{ax:.0} {ay:.0} {bx:.0} {by:.0} {x:.0} {y:.0} c");
        self.at = (x, y);
    }

    fn close(&mut self) {
        self.text.push_str("h\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates;
    use musiton_project::score::ScoreOptions;

    #[test]
    fn a_song_becomes_a_well_formed_file() {
        let p = (templates::TEMPLATES[2].build)();
        let track = p.tracks.iter().find_map(|t| {
            let score = Score::of(&p, t.id, &ScoreOptions::default());
            score.filter(|_| !t.is_drums())
        });
        let score = track.expect("a melodic track");
        let bytes = pdf(&score, "Übung (1)").unwrap();
        assert!(bytes.starts_with(b"%PDF-1.4") && bytes.ends_with(b"%%EOF\n"));
        // Every offset in the table points at its object.
        let text = String::from_utf8_lossy(&bytes);
        let start = bytes.windows(5).rposition(|w| w == b"xref\n");
        let table = bytes.windows(7).position(|w| w == b"xref\n0 ").unwrap();
        assert!(start.is_some() && text.contains("/Count"));
        let lines = String::from_utf8(bytes[table..].to_vec()).unwrap();
        let offsets = lines.lines().filter(|l| l.ends_with(" 00000 n "));
        let mut count = 0;
        for (i, l) in offsets.enumerate() {
            let at: usize = l[..10].parse().unwrap();
            let want = format!("{} 0 obj", i + 1);
            assert!(bytes[at..].starts_with(want.as_bytes()), "{want}");
            count += 1;
        }
        assert!(count > 10);
    }
}
