//! What the analyzer effects of the selected track display: works out a spectrum, a
//! waveform or a stereo picture from the latest sound, only the one that is shown.

use std::collections::HashMap;

use musiton_core::ids::DeviceId;
use musiton_devices::effects::analyzer::{id, HISTORY, PARAMS};
use musiton_engine::nodes::Analyzer;
use musiton_ui::analyzer_view::{AnalyzerFrame, Trace};

use crate::App;

/// Type id of the analyzer effect.
pub const ANALYZER: &str = "analyzer";
/// Columns of the spectrum and of the waveform.
const COLUMNS: usize = 480;
/// Samples the stereo match is measured over, and the ones drawn (every second one).
const MATCH_SAMPLES: usize = 8_192;
const DOT_SAMPLES: usize = 2_048;

impl App {
    /// The displays of the selected track's analyzer effects.
    pub fn analyzer_frames(&self) -> HashMap<DeviceId, AnalyzerFrame> {
        let track = self.arrange.selected;
        let Some(t) = track.and_then(|id| self.doc.project.track(id)) else {
            return HashMap::new();
        };
        let output = self.output.as_ref();
        let sample_rate = output.map(|(_, e)| e.sample_rate());
        let playhead = self.playhead().0;
        t.devices
            .iter()
            .filter(|d| d.type_id() == ANALYZER)
            .map(|d| {
                let value = |id: u64| {
                    let p = PARAMS.get(id as usize)?;
                    let auto = playhead.and_then(|tick| {
                        musiton_ui::device_panel::automated_value(t, d.id, p, tick)
                    });
                    auto.or_else(|| d.param(id)).or(Some(p.default))
                };
                let choice = |id| value(id).unwrap_or(0.0).round().max(0.0) as usize;
                let analyzer = self.graph.info.analyzers.get(&d.id);
                let live = analyzer.zip(sample_rate).filter(|_| !d.bypass);
                (d.id, frame(live, &choice))
            })
            .collect()
    }
}

/// The display for the settings `choice` (parameter id → chosen option). `live` is the
/// sound and its sample rate.
fn frame(
    live: Option<(&std::sync::Arc<Analyzer>, f32)>,
    choice: &dyn Fn(u64) -> usize,
) -> AnalyzerFrame {
    let speed = choice(id::SPEED);
    let view = choice(id::VIEW);
    let knobs: &[u64] = if view == 0 {
        &[id::VIEW, id::TILT, id::SPEED, id::RANGE, id::PEAK_HOLD]
    } else {
        &[id::VIEW, id::SPEED]
    };
    let (trace, correlation) = match live {
        None => (Trace::Off, None),
        Some((a, sample_rate)) => {
            let trace = match view {
                0 => Trace::Spectrum {
                    db: spectrum(a, sample_rate, speed),
                    tilt: [0.0, 3.0, 4.5]
                        .get(choice(id::TILT))
                        .copied()
                        .unwrap_or(0.0),
                    range: [60.0, 90.0, 120.0]
                        .get(choice(id::RANGE))
                        .copied()
                        .unwrap_or(90.0),
                    peak_hold: choice(id::PEAK_HOLD) > 0,
                },
                1 => wave(a, sample_rate, speed),
                _ => {
                    let ([l, r], _) = a.latest_stereo(DOT_SAMPLES);
                    let points = l.iter().zip(&r).step_by(2);
                    Trace::Stereo(points.map(|(l, r)| [*l, *r]).collect())
                }
            };
            (trace, correlation(a))
        }
    };
    AnalyzerFrame {
        trace,
        correlation,
        speed: [1.5, 0.4, 0.1].get(speed).copied().unwrap_or(0.4),
        knobs,
    }
}

/// Level (dB) at [`COLUMNS`] log-spaced frequencies from 20 Hz to 20 kHz. "Fast" looks at
/// half as many samples as the others: quicker, but less exact in the bass.
fn spectrum(a: &Analyzer, sample_rate: f32, speed: usize) -> Vec<f32> {
    let n = if speed < 2 { 16_384 } else { 8_192 };
    let ([l, r], _) = a.latest_stereo(n);
    let bins: Vec<f32> = musiton_dsp::fft::stereo_spectrum(&l, &r)
        .iter()
        .map(|m| 20.0 * m.max(1e-8).log10())
        .collect();
    let bin_hz = sample_rate / n as f32;
    let freq = |column: f32| 20.0 * 1_000f32.powf(column / (COLUMNS - 1) as f32);
    (0..COLUMNS)
        .map(|i| {
            let i = i as f32;
            let (lo, hi) = (freq(i - 0.5) / bin_hz, freq(i + 0.5) / bin_hz);
            if hi - lo < 1.0 {
                // Between two bins: a smooth curve through them.
                return musiton_dsp::resample::cubic(&bins, f64::from(freq(i) / bin_hz));
            }
            let from = (lo.round() as usize).min(bins.len());
            let to = (hi.round() as usize + 1).min(bins.len());
            bins.get(from..to)
                .unwrap_or(&[])
                .iter()
                .fold(-160.0, |m, x| m.max(*x))
        })
        .collect()
}

/// Lowest and highest sample per column over the last second (slow), half a second or a
/// quarter of a second (fast).
fn wave(a: &Analyzer, sample_rate: f32, speed: usize) -> Trace {
    let seconds = [1.0, 0.5, 0.25].get(speed).copied().unwrap_or(0.5);
    let wanted = ((seconds * sample_rate) as usize).min(HISTORY / 4 * 3);
    let per_column = (wanted / COLUMNS).max(1);
    let shown = per_column * COLUMNS;
    let (channels, written) = a.latest_stereo(shown + per_column);
    // Columns start at fixed samples, so the picture scrolls without flickering.
    let newest = per_column + shown - written % per_column;
    let columns = channels.map(|x| {
        x.get(newest - shown..newest)
            .unwrap_or(&[])
            .chunks_exact(per_column)
            .map(|c| {
                c.iter()
                    .fold([f32::MAX, f32::MIN], |[lo, hi], v| [lo.min(*v), hi.max(*v)])
            })
            .collect()
    });
    Trace::Wave {
        columns,
        seconds: shown as f32 / sample_rate,
    }
}

/// How alike the channels are, −1 … 1 (`None` in silence, 0 when only one side sounds).
fn correlation(a: &Analyzer) -> Option<f32> {
    let ([l, r], _) = a.latest_stereo(MATCH_SAMPLES);
    let (mut ll, mut rr, mut lr) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (l, r) in l.iter().zip(&r) {
        let (l, r) = (f64::from(*l), f64::from(*r));
        ll += l * l;
        rr += r * r;
        lr += l * r;
    }
    // −100 dB average level.
    let silence = 1e-10 * MATCH_SAMPLES as f64;
    if ll + rr < silence {
        return None;
    }
    let level = (ll * rr).sqrt();
    Some(if level > 0.0 {
        (lr / level) as f32
    } else {
        0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use std::sync::Arc;

    const SR: f32 = 48_000.0;

    fn filled(f: impl Fn(f32) -> [f32; 2]) -> Arc<Analyzer> {
        let a = Analyzer::stereo(HISTORY);
        for i in 0..HISTORY {
            let [l, r] = f(i as f32 / SR);
            a.push_stereo(l, r);
        }
        a
    }

    fn column(freq: f32) -> usize {
        ((freq / 20.0).log10() / 3.0 * (COLUMNS - 1) as f32).round() as usize
    }

    #[test]
    fn neighbouring_bass_notes_show_as_two_peaks() {
        let a = filled(|t| [0.25 * ((TAU * 50.0 * t).sin() + (TAU * 60.0 * t).sin()); 2]);
        for speed in [0, 1] {
            let db = spectrum(&a, SR, speed);
            let (low, gap, high) = (db[column(50.0)], db[column(54.8)], db[column(60.0)]);
            assert!(
                (low + 12.0).abs() < 1.5 && (high + 12.0).abs() < 1.5,
                "{low} {high}"
            );
            assert!(gap < low - 6.0, "{low} {gap} {high}");
        }
        // A tone reads its level in the treble too, where a column spans many bins.
        let a = filled(|t| [0.5 * (TAU * 9_000.0 * t).sin(); 2]);
        for speed in [0, 2] {
            let db = spectrum(&a, SR, speed);
            assert!((db[column(9_000.0)] + 6.0).abs() < 1.5);
            assert!(db[column(4_000.0)] < -80.0);
        }
    }

    #[test]
    fn the_stereo_match_tells_mono_wide_and_out_of_phase_apart() {
        let sine = |hz: f32, t: f32| 0.5 * (TAU * hz * t).sin();
        let of = |f: &dyn Fn(f32) -> [f32; 2]| correlation(&filled(f));
        assert!(of(&|t| [sine(200.0, t); 2]).unwrap() > 0.999);
        assert!(of(&|t| [sine(200.0, t), -sine(200.0, t)]).unwrap() < -0.999);
        let wide = of(&|t| [sine(200.0, t), sine(331.0, t)]).unwrap();
        assert!(wide.abs() < 0.05, "{wide}");
        assert_eq!(of(&|t| [sine(200.0, t), 0.0]), Some(0.0));
        assert_eq!(of(&|_| [0.0; 2]), None);
    }

    #[test]
    fn the_wave_shows_a_hit_where_it_was_and_scrolls_in_whole_columns() {
        let a = Analyzer::stereo(HISTORY);
        let push = |n: usize, x: f32| (0..n).for_each(|_| a.push_stereo(x, 0.5 * x));
        let columns = || match wave(&a, SR, 1) {
            Trace::Wave { columns, seconds } => {
                assert!((seconds - 0.5).abs() < 0.001);
                columns
            }
            t => panic!("{t:?}"),
        };
        push(48_000, 0.0);
        push(50, 0.8);
        push(12_000, 0.0);
        let [l, r] = columns();
        assert_eq!(l.len(), COLUMNS);
        let hit = l.iter().position(|c| c[1] > 0.0).unwrap();
        assert!((238..=240).contains(&hit), "{hit}");
        assert_eq!((l[hit], r[hit]), ([0.8; 2], [0.4; 2]));
        // 10 samples more: the same columns; 50 (one column) more: moved by one.
        push(10, 0.0);
        let later = columns()[0].iter().position(|c| c[1] > 0.0).unwrap();
        push(50, 0.0);
        let last = columns()[0].iter().position(|c| c[1] > 0.0).unwrap();
        assert!(
            hit - later <= 1 && later - last == 1,
            "{hit} {later} {last}"
        );
    }

    #[test]
    fn each_view_gets_its_data_and_knobs_and_a_bypassed_one_nothing() {
        let a = filled(|t| [(TAU * 100.0 * t).sin(); 2]);
        for (view, knobs) in [(0, 5), (1, 2), (2, 2)] {
            let choice = |id| if id == id::VIEW { view } else { 1 };
            let f = frame(Some((&a, SR)), &choice);
            assert_eq!(f.knobs.len(), knobs);
            assert!(f.correlation.is_some());
            let shown = match f.trace {
                Trace::Spectrum {
                    db, tilt, range, ..
                } => {
                    assert_eq!((tilt, range, db.len()), (3.0, 90.0, COLUMNS));
                    0
                }
                Trace::Wave { .. } => 1,
                Trace::Stereo(p) => {
                    assert_eq!(p.len(), DOT_SAMPLES / 2);
                    2
                }
                Trace::Off => 3,
            };
            assert_eq!(shown, view);
            assert_eq!(frame(None, &choice).trace, Trace::Off);
        }
    }
}
