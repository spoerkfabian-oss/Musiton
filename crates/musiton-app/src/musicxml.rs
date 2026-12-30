//! Sheet music as a MusicXML file, for notation programs such as MuseScore.

use std::fmt::Write as _;

use musiton_core::PPQ;
use musiton_project::score::{beam_groups, triplet_groups, Clef, Event, Measure, Score};

/// `score` as a MusicXML 4.0 document.
pub fn musicxml(score: &Score, title: &str) -> String {
    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \
         \"http://www.musicxml.org/dtds/partwise.dtd\">\n\
         <score-partwise version=\"4.0\">\n",
    );
    // Writing to a string cannot fail.
    let _ = write!(
        x,
        "<work><work-title>{}</work-title></work>\n\
         <identification><encoding><software>Musiton</software></encoding></identification>\n\
         <part-list><score-part id=\"P1\"><part-name>{}</part-name></score-part></part-list>\n\
         <part id=\"P1\">\n",
        escaped(title),
        escaped(&score.part)
    );
    let mut before: Option<&Measure> = None;
    // Per staff and voice: the syllable before ended with a hyphen.
    let mut in_word = vec![[false; 2]; score.clefs.len()];
    for m in &score.measures {
        let _ = writeln!(x, "<measure number=\"{}\">", m.number);
        attributes(&mut x, score, m, before);
        if before.is_none() {
            let _ = writeln!(
                x,
                "<direction placement=\"above\"><direction-type><metronome><beat-unit>quarter\
                 </beat-unit><per-minute>{bpm}</per-minute></metronome></direction-type>\
                 <sound tempo=\"{bpm}\"/></direction>",
                bpm = (score.bpm * 100.0).round() / 100.0
            );
        }
        for (pos, name) in &m.chords {
            harmony(&mut x, *pos, name);
        }
        let mut at = 0;
        for (staff, voices) in m.staves.iter().enumerate() {
            for (v, events) in voices.iter().enumerate() {
                if events.is_empty() {
                    continue;
                }
                move_to(&mut x, &mut at, 0);
                let beams = beams(events, m);
                let triplets = triplet_groups(events);
                for (i, e) in events.iter().enumerate() {
                    move_to(&mut x, &mut at, e.pos);
                    let edge = triplets.iter().find_map(|g| match i {
                        i if i == g.start => Some("start"),
                        i if i + 1 == g.end => Some("stop"),
                        _ => None,
                    });
                    let place = Place {
                        staff,
                        voice: staff * 4 + v + 1,
                        beams: &beams[i],
                        triplet: edge,
                        drums: score.clefs.get(staff) == Some(&Clef::Percussion),
                        two_staves: score.clefs.len() > 1,
                    };
                    let word = in_word.get_mut(staff).and_then(|w| w.get_mut(v));
                    note(&mut x, e, &place, word.unwrap_or(&mut false));
                    at += e.len;
                }
            }
        }
        x.push_str("</measure>\n");
        before = Some(m);
    }
    x.push_str("</part>\n</score-partwise>\n");
    x
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn move_to(x: &mut String, at: &mut i64, to: i64) {
    let (tag, by) = if to < *at {
        ("backup", *at - to)
    } else {
        ("forward", to - *at)
    };
    if by > 0 {
        let _ = writeln!(x, "<{tag}><duration>{by}</duration></{tag}>");
    }
    *at = to;
}

fn attributes(x: &mut String, score: &Score, m: &Measure, before: Option<&Measure>) {
    let key = before.is_none_or(|b| b.fifths != m.fifths);
    let time = before.is_none_or(|b| b.sig != m.sig);
    if !key && !time {
        return;
    }
    x.push_str("<attributes>");
    if before.is_none() {
        let _ = write!(x, "<divisions>{PPQ}</divisions>");
    }
    if key {
        let _ = write!(x, "<key><fifths>{}</fifths></key>", m.fifths);
    }
    if time {
        let _ = write!(
            x,
            "<time><beats>{}</beats><beat-type>{}</beat-type></time>",
            m.sig.num, m.sig.den
        );
    }
    if before.is_none() {
        let _ = write!(x, "<staves>{}</staves>", score.clefs.len());
        for (i, clef) in score.clefs.iter().enumerate() {
            let sign = match clef {
                Clef::Treble => "<sign>G</sign><line>2</line>",
                Clef::TrebleUp => {
                    "<sign>G</sign><line>2</line><clef-octave-change>1</clef-octave-change>"
                }
                Clef::Bass => "<sign>F</sign><line>4</line>",
                Clef::BassDown => {
                    "<sign>F</sign><line>4</line><clef-octave-change>-1</clef-octave-change>"
                }
                Clef::Percussion => "<sign>percussion</sign>",
            };
            let _ = write!(x, "<clef number=\"{}\">{sign}</clef>", i + 1);
        }
    }
    x.push_str("</attributes>\n");
}

/// A chord name such as "Bbm7/F".
fn harmony(x: &mut String, pos: i64, name: &str) {
    let (chord, bass) = match name.rsplit_once('/') {
        Some((c, b)) if b.starts_with(|c: char| c.is_ascii_uppercase()) => (c, Some(b)),
        _ => (name, None),
    };
    let split = |text: &str| -> (String, i32, String) {
        let mut chars = text.chars().peekable();
        let letter = chars.next().map_or(String::new(), String::from);
        let mut alter = 0;
        while let Some(c) = chars.next_if(|c| matches!(c, '#' | 'b')) {
            alter += if c == '#' { 1 } else { -1 };
        }
        (letter, alter, chars.collect())
    };
    let (step, alter, shape) = split(chord);
    let kind = match shape.as_str() {
        "" => "major",
        "m" => "minor",
        "7" => "dominant",
        "maj7" => "major-seventh",
        "m7" => "minor-seventh",
        "dim" => "diminished",
        "aug" => "augmented",
        "sus4" => "suspended-fourth",
        "sus2" => "suspended-second",
        "6" => "major-sixth",
        "m6" => "minor-sixth",
        "9" => "dominant-ninth",
        "maj9" => "major-ninth",
        "m9" => "minor-ninth",
        "5" => "power",
        _ => "other",
    };
    let _ = write!(
        x,
        "<harmony><root><root-step>{step}</root-step><root-alter>{alter}</root-alter></root>\
         <kind text=\"{}\">{kind}</kind>",
        escaped(&shape)
    );
    if let Some((step, alter, _)) = bass.map(split) {
        let _ = write!(
            x,
            "<bass><bass-step>{step}</bass-step><bass-alter>{alter}</bass-alter></bass>"
        );
    }
    let _ = writeln!(x, "<offset>{pos}</offset></harmony>");
}

/// What each event's beams do, from the outer one on: "begin", "continue", "end" or a hook.
fn beams(events: &[Event], m: &Measure) -> Vec<Vec<&'static str>> {
    let mut out = vec![Vec::new(); events.len()];
    for group in beam_groups(events, m.sig) {
        for i in group.clone() {
            let has = |i: usize, level: usize| {
                group.contains(&i) && events.get(i).is_some_and(|e| e.value.beams() > level)
            };
            for level in 0..events[i].value.beams() {
                let before = i > 0 && has(i - 1, level);
                out[i].push(match (before, has(i + 1, level)) {
                    (true, true) => "continue",
                    (true, false) => "end",
                    (false, true) => "begin",
                    (false, false) if i + 1 == group.end => "backward hook",
                    (false, false) => "forward hook",
                });
            }
        }
    }
    out
}

/// Where a note stands and what connects it.
struct Place<'a> {
    staff: usize,
    voice: usize,
    beams: &'a [&'static str],
    triplet: Option<&'static str>,
    drums: bool,
    two_staves: bool,
}

fn note(x: &mut String, e: &Event, p: &Place, in_word: &mut bool) {
    let kind = ["whole", "half", "quarter", "eighth", "16th", "32nd"];
    let kind = kind[usize::from(e.value.power).min(5)];
    // What comes after the pitch, in the order the format wants.
    let tail = |x: &mut String, accidental: Option<i8>, cross: bool, first: bool| {
        let _ = write!(x, "<voice>{}</voice>", p.voice);
        if !e.bar_rest {
            let _ = write!(x, "<type>{kind}</type>");
        }
        for _ in 0..e.value.dots {
            x.push_str("<dot/>");
        }
        if let Some(a) = accidental {
            let name = match a {
                2 => "double-sharp",
                1 => "sharp",
                -1 => "flat",
                -2 => "flat-flat",
                _ => "natural",
            };
            let _ = write!(x, "<accidental>{name}</accidental>");
        }
        if e.triplet {
            x.push_str(
                "<time-modification><actual-notes>3</actual-notes><normal-notes>2\
                 </normal-notes></time-modification>",
            );
        }
        if cross {
            x.push_str("<notehead>x</notehead>");
        }
        if p.two_staves {
            let _ = write!(x, "<staff>{}</staff>", p.staff + 1);
        }
        if first {
            for (i, b) in p.beams.iter().enumerate() {
                let _ = write!(x, "<beam number=\"{}\">{b}</beam>", i + 1);
            }
        }
    };
    let tuplet = |x: &mut String| {
        if let Some(edge) = p.triplet {
            let _ = write!(x, "<tuplet type=\"{edge}\"/>");
        }
    };
    if e.is_rest() {
        let bar = if e.bar_rest { " measure=\"yes\"" } else { "" };
        let _ = write!(x, "<note><rest{bar}/><duration>{}</duration>", e.len);
        tail(x, None, false, false);
        if p.triplet.is_some() {
            x.push_str("<notations>");
            tuplet(x);
            x.push_str("</notations>");
        }
        x.push_str("</note>\n");
        return;
    }
    for (i, h) in e.heads.iter().enumerate() {
        x.push_str("<note>");
        if i > 0 {
            x.push_str("<chord/>");
        }
        let step = ["C", "D", "E", "F", "G", "A", "B"][h.step.rem_euclid(7) as usize];
        let octave = h.step.div_euclid(7);
        if p.drums {
            let _ = write!(
                x,
                "<unpitched><display-step>{step}</display-step><display-octave>{octave}\
                 </display-octave></unpitched>"
            );
        } else {
            let _ = write!(x, "<pitch><step>{step}</step>");
            if h.alter != 0 {
                let _ = write!(x, "<alter>{}</alter>", h.alter);
            }
            // The format cannot go below octave 0.
            let _ = write!(x, "<octave>{}</octave></pitch>", octave.max(0));
        }
        let _ = write!(x, "<duration>{}</duration>", e.len);
        let ties: Vec<&str> = [(h.tie_from, "stop"), (h.tie_to, "start")]
            .into_iter()
            .filter_map(|(on, t)| on.then_some(t))
            .collect();
        for t in &ties {
            let _ = write!(x, "<tie type=\"{t}\"/>");
        }
        tail(x, h.accidental, h.cross, i == 0);
        if !ties.is_empty() || (i == 0 && p.triplet.is_some()) {
            x.push_str("<notations>");
            for t in &ties {
                let _ = write!(x, "<tied type=\"{t}\"/>");
            }
            if i == 0 {
                tuplet(x);
            }
            x.push_str("</notations>");
        }
        if i == 0 && !e.lyric.is_empty() {
            let goes_on = e.lyric.ends_with('-');
            let _ = write!(
                x,
                "<lyric><syllabic>{}</syllabic><text>{}</text></lyric>",
                match (*in_word, goes_on) {
                    (false, false) => "single",
                    (false, true) => "begin",
                    (true, true) => "middle",
                    (true, false) => "end",
                },
                escaped(e.lyric.trim_end_matches('-'))
            );
            *in_word = goes_on;
        }
        x.push_str("</note>\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::templates;
    use musiton_project::score::ScoreOptions;

    #[test]
    fn every_open_tag_is_closed_and_bars_are_full() {
        let songs = templates::TEMPLATES.iter().map(|t| (t.build)());
        let options = ScoreOptions::default();
        let scores = songs.flat_map(|p| {
            let score = |t: &musiton_project::Track| Score::of(&p, t.id, &options);
            p.tracks.iter().filter_map(score).collect::<Vec<_>>()
        });
        for score in scores {
            let x = musicxml(&score, "A & B <1>");
            assert!(x.contains("A &amp; B &lt;1&gt;"));
            let mut open: Vec<&str> = Vec::new();
            for part in x.split('<').skip(1) {
                let tag = part.split('>').next().unwrap();
                if tag.starts_with(['?', '!']) || tag.ends_with('/') {
                    continue;
                }
                match tag.strip_prefix('/') {
                    Some(name) => assert_eq!(open.pop(), Some(name)),
                    None => open.push(tag.split(' ').next().unwrap()),
                }
            }
            assert!(open.is_empty(), "{open:?}");
            assert_eq!(x.matches("<measure ").count(), score.measures.len());
        }
    }

    #[test]
    fn words_keep_their_syllables_together() {
        let mut p = (templates::TEMPLATES[2].build)();
        let track = p.tracks.iter_mut().find(|t| !t.is_drums()).unwrap();
        let id = track.id;
        let Some(musiton_project::Clip::Midi(clip)) = track.clips.first_mut() else {
            panic!("no notes");
        };
        let first = clip.notes[0].clone();
        clip.notes = (0..4)
            .zip(["Mu-", "si-", "ton", "ja"])
            .map(|(i, text)| musiton_project::Note {
                start: musiton_core::Tick(i * PPQ),
                length: musiton_core::Tick(PPQ),
                lyric: musiton_project::lyrics::Syllable::new(text),
                ..first.clone()
            })
            .collect();
        let score = Score::of(&p, id, &ScoreOptions::default()).unwrap();
        let x = musicxml(&score, "");
        let kinds = x.split("<syllabic>").skip(1);
        let kinds: Vec<_> = kinds.map(|k| k.split('<').next().unwrap()).collect();
        assert_eq!(kinds, ["begin", "middle", "end", "single"]);
    }

    #[test]
    fn chord_names_keep_their_letters() {
        let mut x = String::new();
        harmony(&mut x, 960, "Bbm7/F#");
        assert!(x.contains("<root-step>B</root-step><root-alter>-1</root-alter>"));
        assert!(x.contains(">minor-seventh</kind>"));
        assert!(x.contains("<bass-step>F</bass-step><bass-alter>1</bass-alter>"));
        x.clear();
        harmony(&mut x, 0, "C6/9");
        assert!(x.contains("text=\"6/9\">other"));
    }
}
