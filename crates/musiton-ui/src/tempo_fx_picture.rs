//! Pictures of the effects that follow the song's beat grid.

use crate::device_picture::{Ink, Look, Picture};

/// Most repeats drawn (more would melt into each other).
const MAX_BLOCKS: usize = 256;
/// Height of a block at full level.
const FULL: f32 = 0.8;

/// One interval of the beat repeat: the live sound up to the window, the cell it catches
/// and the repeats, each as high as it is loud.
pub(crate) fn beat_repeat(look: &Look) -> Picture {
    let beats = |name, default| {
        let label = look.option(name);
        label.and_then(|l| look.beats(l)).unwrap_or(default)
    };
    let hold = look.or("Hold", 0.0) > 0.5;
    let every = if hold {
        look.bar // It repeats all the time: one bar shows it.
    } else {
        beats("Every", 4.0)
    }
    .max(1e-3);
    let length = if hold { every } else { beats("Length", 1.0) }.min(every);
    let shift = (look.or("Shift", 0.0) * 0.25).clamp(0.0, every - length);
    let grid = beats("Grid", 0.25).max(1e-3);
    let gate = look.or("Gate", 1.0).clamp(0.0, 1.0);
    let quieter = 1.0 - look.or("Fade", 0.0).clamp(0.0, 1.0);
    let mix = look.or("Mix", 1.0).clamp(0.0, 1.0);
    let pitch = look.or("Pitch", 0.0);
    let end = every - shift;
    let start = end - length;
    // How loud the sound is in cell `n` of the window (0 = the live one).
    let level = |n: usize| 1.0 - mix + mix * quieter.powi(n as i32);
    let x = |beat: f32| (beat / every).clamp(0.0, 1.0);
    let block = |from: f32, to: f32, height: f32| {
        let (a, b) = (x(from), x(to));
        vec![[a, 0.0], [a, height], [b, height], [b, 0.0]]
    };
    let mut p = Picture::new("Repeats");
    if start > 0.0 {
        p = p.line(Ink::Guide, block(0.0, start, FULL));
    }
    if shift > 0.0 {
        p = p.line(Ink::Guide, block(end, every, FULL));
    }
    p = p.line(Ink::Alt, block(start, (start + grid).min(end), FULL));
    let cells = ((length / grid - 1e-3).ceil().max(1.0) as usize).min(MAX_BLOCKS);
    for n in 1..cells {
        let from = start + n as f32 * grid;
        let to = (from + grid * gate).min(end);
        p = p.line(Ink::Main, block(from, to, FULL * level(n)));
        if pitch != 0.0 {
            // Each repeat is a step higher or lower (at most two octaves).
            let at = 0.4 + 0.4 * (pitch * n as f32 / 24.0).clamp(-1.0, 1.0);
            p = p.line(Ink::Alt, vec![[x(from), at], [x(to), at]]);
        }
    }
    p.dot = look.beat.map(|beat| {
        let at = beat.rem_euclid(f64::from(every)) as f32;
        let n = if (start..end).contains(&at) {
            ((at - start) / grid) as usize
        } else {
            0
        };
        [x(at), FULL * level(n)]
    });
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::params::ParamInfo;

    const PARAMS: [ParamInfo; 5] = [
        ParamInfo::choice(0, "Every", &["1/4", "1 bar"], 1),
        ParamInfo::choice(1, "Length", &["1/4", "1 bar", "2 bars"], 0),
        ParamInfo::new(2, "Shift", 0.0, 15.0, 0.0),
        ParamInfo::choice(3, "Grid", &["1/16", "1/4"], 0),
        ParamInfo::new(4, "Fade", 0.0, 1.0, 0.5),
    ];

    fn draw(bar: f32, beat: Option<f64>, value: &dyn Fn(&ParamInfo) -> f32) -> Picture {
        beat_repeat(&Look {
            type_id: "beatrepeat",
            params: &PARAMS,
            value,
            bpm: 120.0,
            time: beat,
            beat,
            bar,
            key: None,
        })
    }

    #[test]
    fn repeats_sit_at_the_end_of_the_interval_and_get_quieter() {
        let p = draw(4.0, Some(7.3), &|p| p.default);
        let blocks: Vec<_> = p.lines.iter().filter(|l| l.ink == Ink::Main).collect();
        assert_eq!(blocks.len(), 3);
        assert!((blocks[0].points[0][0] - 13.0 / 16.0).abs() < 1e-4);
        assert!((blocks[2].points[3][0] - 1.0).abs() < 1e-4);
        assert!((blocks[0].points[1][1] - FULL * 0.5).abs() < 1e-4);
        assert!((blocks[1].points[1][1] - FULL * 0.25).abs() < 1e-4);
        // Beat 7.3 is 0.3 beats into the second bar's window: its first repeat.
        let dot = p.dot.unwrap();
        assert!((dot[0] - 3.3 / 4.0).abs() < 1e-4 && (dot[1] - FULL * 0.5).abs() < 1e-4);
        // In 3/4 the window is the third beat.
        let p = draw(3.0, None, &|p| p.default);
        let live = p.lines.iter().find(|l| l.ink == Ink::Alt).unwrap();
        assert!((live.points[0][0] - 2.0 / 3.0).abs() < 1e-4);
        assert!(p.dot.is_none());
    }

    #[test]
    fn a_window_longer_than_its_interval_fills_it() {
        let p = draw(4.0, None, &|p| match p.name {
            "Every" => 0.0,
            "Length" => 2.0,
            "Shift" => 15.0,
            _ => p.default,
        });
        assert!(p.lines.iter().all(|l| l.ink != Ink::Guide));
        assert_eq!(p.lines.len(), 4);
    }
}
