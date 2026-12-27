//! Snap grid.

use musiton_core::{Meter, Tick, TimeSig, PPQ};

/// Grid that positions snap to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Snap {
    /// No snapping.
    Off,
    /// Whole bars (follows the time signature).
    #[default]
    Bar,
    /// Note value 1/`n` (1, 2, 4, 8, 16, 32), optionally triplet.
    Note {
        /// Denominator.
        n: u8,
        /// Triplet (2/3 of the length).
        triplet: bool,
    },
}

impl Snap {
    /// All choices offered in the UI.
    pub const ALL: [Snap; 14] = [
        Snap::Off,
        Snap::Bar,
        Snap::Note {
            n: 1,
            triplet: false,
        },
        Snap::Note {
            n: 2,
            triplet: false,
        },
        Snap::Note {
            n: 4,
            triplet: false,
        },
        Snap::Note {
            n: 8,
            triplet: false,
        },
        Snap::Note {
            n: 16,
            triplet: false,
        },
        Snap::Note {
            n: 32,
            triplet: false,
        },
        Snap::Note {
            n: 2,
            triplet: true,
        },
        Snap::Note {
            n: 4,
            triplet: true,
        },
        Snap::Note {
            n: 8,
            triplet: true,
        },
        Snap::Note {
            n: 16,
            triplet: true,
        },
        Snap::Note {
            n: 32,
            triplet: true,
        },
        Snap::Note {
            n: 1,
            triplet: true,
        },
    ];

    /// Grid step in ticks (`None` when off).
    pub fn step(self, sig: TimeSig) -> Option<i64> {
        match self {
            Snap::Off => None,
            Snap::Bar => Some(sig.ticks_per_bar()),
            Snap::Note { n, triplet } => {
                let len = PPQ * 4 / i64::from(n.max(1));
                Some(if triplet { len * 2 / 3 } else { len })
            }
        }
    }

    /// Rounds `tick` to the nearest grid line. Bars follow the time signature changes;
    /// note grids start again at each change (a bar start).
    pub fn round(self, tick: f64, meter: &Meter) -> Tick {
        let (floor, next) = self.around(tick, meter);
        if tick - floor.0 as f64 >= next.0 as f64 - tick {
            next
        } else {
            floor
        }
    }

    /// Rounds `tick` down to the grid line at or before it.
    pub fn floor(self, tick: f64, meter: &Meter) -> Tick {
        self.around(tick, meter).0
    }

    /// The grid lines at or before `tick` and after it.
    fn around(self, tick: f64, meter: &Meter) -> (Tick, Tick) {
        let t = Tick(tick.floor() as i64);
        match self {
            Snap::Off => (Tick(tick.floor() as i64), Tick(tick.floor() as i64 + 1)),
            Snap::Bar => {
                let bar = meter.bar_index(t);
                (meter.bar_tick(bar), meter.bar_tick(bar + 1))
            }
            Snap::Note { .. } => {
                let step = self.step(meter.sig_at(t)).unwrap_or(1).max(1);
                let origin = meter.segment_start(t).0;
                let k = ((tick - origin as f64) / step as f64).floor() as i64;
                (Tick(origin + k * step), Tick(origin + (k + 1) * step))
            }
        }
    }

    /// Text for menus ("1/8T").
    pub fn label(self) -> String {
        match self {
            Snap::Off => "Off".into(),
            Snap::Bar => "Bar".into(),
            Snap::Note { n, triplet } => format!("1/{n}{}", if triplet { "T" } else { "" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use musiton_core::MeterChange;

    #[test]
    fn steps() {
        let s44 = TimeSig::default();
        assert_eq!(Snap::Off.step(s44), None);
        assert_eq!(Snap::Bar.step(s44), Some(3840));
        assert_eq!(Snap::Bar.step(TimeSig::new(3, 4)), Some(2880));
        assert_eq!(
            Snap::Note {
                n: 4,
                triplet: false
            }
            .step(s44),
            Some(960)
        );
        assert_eq!(
            Snap::Note {
                n: 8,
                triplet: true
            }
            .step(s44),
            Some(320)
        );
        assert_eq!(
            Snap::Note {
                n: 32,
                triplet: false
            }
            .step(s44),
            Some(120)
        );
    }

    #[test]
    fn rounding() {
        let s = Meter::default();
        let q = Snap::Note {
            n: 4,
            triplet: false,
        };
        assert_eq!(q.round(1400.0, &s), Tick(960));
        assert_eq!(q.round(1500.0, &s), Tick(1920));
        assert_eq!(q.floor(1919.0, &s), Tick(960));
        assert_eq!(Snap::Off.round(12.6, &s), Tick(13));
        assert_eq!(Snap::Off.floor(12.6, &s), Tick(12));
        assert_eq!(q.round(-500.0, &s), Tick(-960));
        assert_eq!(
            Snap::Note {
                n: 8,
                triplet: true
            }
            .label(),
            "1/8T"
        );
    }

    #[test]
    fn rounding_follows_time_signature_changes() {
        // 4/4, then 3/4 from bar 2 (tick 3840), then 4/4 from bar 3 (tick 6720).
        let m = Meter::new(
            TimeSig::default(),
            &[
                MeterChange {
                    bar: 2,
                    sig: TimeSig::new(3, 4),
                },
                MeterChange {
                    bar: 3,
                    sig: TimeSig::new(4, 4),
                },
            ],
        );
        assert_eq!(Snap::Bar.round(6_000.0, &m), Tick(6_720));
        assert_eq!(Snap::Bar.floor(6_000.0, &m), Tick(3_840));
        let half = Snap::Note {
            n: 2,
            triplet: false,
        };
        // Half notes count from the change at 6720, not from the song start.
        assert_eq!(half.floor(7_000.0, &m), Tick(6_720));
        assert_eq!(half.floor(8_700.0, &m), Tick(8_640));
    }
}
