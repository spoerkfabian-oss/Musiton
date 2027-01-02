//! Where the sound begins and ends in an MP4 file (`.m4a`). AAC encoders put about 20 to
//! 50 ms of silence in front and fill up the last block; the file says how much. Loops only
//! stay on the beat when both are cut off.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Largest `moov` box that is read (it holds tables, no audio, but may hold a cover).
const MAX_MOOV: u64 = 64 * 1024 * 1024;

/// The part of the decoded audio that belongs to the sound, in units of `rate` per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// Units per second.
    pub rate: u32,
    /// Units to skip at the beginning.
    pub start: u64,
    /// Units that follow.
    pub length: u64,
}

impl Span {
    /// First frame and number of frames at `sample_rate`.
    pub fn frames(self, sample_rate: u32) -> (usize, usize) {
        let scale = |units: u64| {
            (units as f64 * f64::from(sample_rate) / f64::from(self.rate.max(1))).round() as usize
        };
        (scale(self.start), scale(self.length))
    }
}

/// Reads the span from the file at `path`; `None` if it is no MP4 file or does not say.
pub(crate) fn sound_span(path: &Path) -> Option<Span> {
    let moov = read_moov(&mut musiton_core::files::open(path).ok()?)?;
    let sound = |t: &&[u8]| {
        let kind = find(t, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12));
        kind == Some(b"soun".as_slice())
    };
    let traks: Vec<&[u8]> = boxes(&moov)
        .filter(|(n, _)| n == b"trak")
        .map(|b| b.1)
        .collect();
    let trak = *traks.iter().find(|t| sound(t))?;
    let (rate, media_length) = times(find(trak, &[b"mdia", b"mdhd"])?)?;
    let edited = find(trak, &[b"edts", b"elst"]).and_then(|e| {
        let (movie_rate, _) = times(find(&moov, &[b"mvhd"])?)?;
        let (duration, start, only) = first_edit(e)?;
        let left = media_length.checked_sub(start)?;
        // The duration counts in the coarser units of the whole film (often 1 ms): where it
        // says "to the end", the exact end is the one of the track.
        let unit = f64::from(rate) / f64::from(movie_rate.max(1));
        let length = duration as f64 * unit;
        let to_the_end = !only || duration == 0 || (length - left as f64).abs() <= unit + 1.0;
        let length = if to_the_end {
            left
        } else {
            length.round() as u64
        };
        Some(Span {
            rate,
            start,
            length,
        })
    });
    edited
        .filter(|s| s.start > 0)
        .or_else(|| itunes_span(&moov, rate))
        .or(edited)
        .filter(|s| s.length > 0)
}

/// The content of the `moov` box.
fn read_moov(file: &mut File) -> Option<Vec<u8>> {
    let mut at = 0;
    loop {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0; 16];
        file.read_exact(&mut head[..8]).ok()?;
        let name = &head[4..8];
        // Every MP4 file starts with this box.
        if at == 0 && name != b"ftyp" {
            return None;
        }
        let found = name == b"moov";
        let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().ok()?));
        let mut header = 8;
        if size == 1 {
            file.read_exact(&mut head[8..]).ok()?;
            size = u64::from_be_bytes(head[8..].try_into().ok()?);
            header = 16;
        }
        let content = size.checked_sub(header)?;
        if found {
            if content > MAX_MOOV {
                return None;
            }
            let mut data = Vec::new();
            file.take(content).read_to_end(&mut data).ok()?;
            return Some(data);
        }
        at = at.checked_add(size)?;
    }
}

/// The boxes that lie one after the other in `data`: name and content.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let size = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
        let name = data.get(4..8)?.try_into().ok()?;
        let content = data.get(8..size)?;
        data = &data[size..];
        Some((name, content))
    })
}

/// The box at `path` below `data`.
fn find<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(data, |data, name| {
        boxes(data).find(|(n, _)| n == *name).map(|b| b.1)
    })
}

fn number(data: &[u8], at: usize, wide: bool) -> Option<u64> {
    if wide {
        Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
    } else {
        let bytes = data.get(at..at + 4)?.try_into().ok()?;
        Some(u64::from(u32::from_be_bytes(bytes)))
    }
}

/// Units per second and duration from an `mvhd` or `mdhd` box.
fn times(header: &[u8]) -> Option<(u32, u64)> {
    let wide = *header.first()? == 1;
    let at = if wide { 20 } else { 12 };
    let rate = u32::try_from(number(header, at, false)?).ok()?;
    Some((rate, number(header, at + 4, wide)?))
}

/// Duration and start of the first part of an `elst` box that is not a pause, and whether it
/// is the only one (the parts of an edited file are read in one piece from there on).
fn first_edit(list: &[u8]) -> Option<(u64, u64, bool)> {
    let wide = *list.first()? == 1;
    let (field, entry) = if wide { (8, 20) } else { (4, 12) };
    let pause = if wide { u64::MAX } else { u64::from(u32::MAX) };
    let count = number(list, 4, false)? as usize;
    let mut parts = (0..count)
        .map_while(|i| {
            let at = 8 + i * entry;
            Some((number(list, at, wide)?, number(list, at + field, wide)?))
        })
        .filter(|(_, start)| *start != pause);
    let (duration, start) = parts.next()?;
    Some((duration, start, parts.next().is_none()))
}

/// The note of iTunes about the same: " 00000000 00000840 000001CA 00000000003F31F6 …"
/// (skip at the beginning, at the end, length).
fn itunes_span(moov: &[u8], rate: u32) -> Option<Span> {
    let name = b"iTunSMPB";
    let at = moov.windows(name.len()).position(|w| w == name)?;
    // Name, then a "data" box: size, name, type, language, text.
    let text = moov.get(at + name.len() + 16..)?;
    let text = &text[..text.len().min(120)];
    let text = String::from_utf8_lossy(text);
    let mut words = text.split_whitespace().skip(1);
    let mut number = || u64::from_str_radix(words.next()?, 16).ok();
    let (start, _end, length) = (number()?, number()?, number()?);
    Some(Span {
        rate,
        start,
        length,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut b = ((content.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(name);
        b.extend(content);
        b
    }

    fn header(rate: u32, duration: u32) -> Vec<u8> {
        let mut h = vec![0; 12];
        h.extend(rate.to_be_bytes());
        h.extend(duration.to_be_bytes());
        h
    }

    /// A file with a sound track of 5000 units, `edits` (duration, start) and a note.
    fn span(name: &str, edits: &[(u32, u32)], note: &str) -> Option<Span> {
        let mut list = vec![0; 4];
        list.extend((edits.len() as u32).to_be_bytes());
        for (duration, start) in edits {
            list.extend(duration.to_be_bytes());
            list.extend(start.to_be_bytes());
            list.extend(65_536_u32.to_be_bytes());
        }
        let hdlr = boxed(b"hdlr", b"\0\0\0\0\0\0\0\0soun\0\0\0\0");
        let mdia = [boxed(b"mdhd", &header(48_000, 5000)), hdlr].concat();
        let edts = boxed(b"edts", &boxed(b"elst", &list));
        let trak = [edts, boxed(b"mdia", &mdia)].concat();
        let mut moov = [boxed(b"mvhd", &header(1000, 104)), boxed(b"trak", &trak)].concat();
        if !note.is_empty() {
            let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
            data.extend(note.as_bytes());
            moov.extend(boxed(
                b"udta",
                &[b"iTunSMPB".to_vec(), boxed(b"data", &data)].concat(),
            ));
        }
        let file = [
            boxed(b"ftyp", b"M4A "),
            boxed(b"mdat", &[7; 99]),
            boxed(b"moov", &moov),
        ];
        let path = std::env::temp_dir().join(format!("musiton-mp4-{}-{name}", std::process::id()));
        std::fs::write(&path, file.concat()).unwrap();
        let span = sound_span(&path);
        let _ = std::fs::remove_file(&path);
        span
    }

    #[test]
    fn the_edit_list_or_the_note_of_itunes_gives_the_span() {
        let is = |start, length| {
            Some(Span {
                rate: 48_000,
                start,
                length,
            })
        };
        // 83 ms are the 3976 units after the start, rounded: the exact end counts.
        assert_eq!(span("end", &[(83, 1024)], ""), is(1024, 3976));
        assert_eq!(span("part", &[(50, 1024)], ""), is(1024, 2400));
        assert_eq!(
            span("pause", &[(9, u32::MAX), (50, 1024)], ""),
            is(1024, 2400)
        );
        assert_eq!(span("parts", &[(20, 1024), (20, 3000)], ""), is(1024, 3976));
        let note = " 00000000 00000840 00000048 0000000000000B00 00000000";
        assert_eq!(span("note", &[], note), is(0x840, 0xB00));
        assert_eq!(span("both", &[(50, 1024)], note), is(1024, 2400));
        assert_eq!(span("none", &[], ""), None);
        // Damaged values: no panic, no span.
        assert_eq!(span("late", &[(50, 6000)], ""), None);
        assert_eq!(span("cut", &[], " 00000000 zz"), None);
        assert_eq!(is(1024, 2400).map(|s| s.frames(96_000)), Some((2048, 4800)));
    }
}
