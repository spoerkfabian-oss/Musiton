//! Looper pads: their panel, and following the transport while they play.

use super::*;
use musiton_project::{Clip, Pad, TrackKind};
use musiton_ui::pads::{PadAction, PadsInput};

impl App {
    /// The "Pads" tab.
    pub(crate) fn pads_panel(&mut self, ui: &mut egui::Ui) {
        let (now, playing) = self.playhead();
        let now = now.unwrap_or(0.0);
        let project = &self.doc.project;
        let track = self.pad_track();
        // The MIDI clip open in the editor, else the first selected one.
        let open = self.piano_roll.clip;
        let clip = open.filter(|_| self.edited_audio().is_none()).or_else(|| {
            project.tracks.iter().find_map(|t| {
                t.clips.iter().find_map(|c| match c {
                    Clip::Midi(m) if self.arrange.selected_clips.contains(&m.id) => {
                        Some((t.id, m.id))
                    }
                    _ => None,
                })
            })
        });
        let states = self.pads.states(project, now);
        let input = PadsInput {
            states: &states,
            track,
            clip,
            write_to_song: self.pads.write_to_song,
            record_bars: self.pads.record_bars,
        };
        for action in musiton_ui::pads::pads_ui(ui, project, &input) {
            self.pad_action(action, now, playing);
        }
    }

    /// The selected track if it is an instrument track (what a pad records from).
    fn pad_track(&self) -> Option<musiton_core::ids::TrackId> {
        self.arrange.selected.filter(|id| {
            self.doc
                .project
                .track(*id)
                .is_some_and(|t| t.kind == TrackKind::Instrument)
        })
    }

    fn pad_action(&mut self, action: PadAction, now: f64, playing: bool) {
        let project = &self.doc.project;
        let set_pad = |i: usize, pad: Option<Pad>| {
            let pads = musiton_project::with_pad(&project.pads, i, pad);
            pads::Request::Edit(Box::new(musiton_project::Edit::SetPads(pads)))
        };
        let requests = match action {
            PadAction::Press(i) => self.pads.press(project, i, now, playing),
            PadAction::Record(i) => match self.pad_track() {
                Some(track) => self.pads.record(project, i, track, now, playing),
                None => Vec::new(),
            },
            PadAction::CancelRecord => {
                self.pads.cancel_record();
                Vec::new()
            }
            PadAction::TakeClip { pad, track, clip } => {
                let taken = project.track(track).and_then(|t| {
                    t.clips.iter().find_map(|c| match c {
                        Clip::Midi(m) if m.id == clip => Some(Pad {
                            name: t.name.clone(),
                            track,
                            length: m.length,
                            notes: m
                                .notes
                                .iter()
                                .filter(|n| n.start.0 >= 0 && n.start.0 < m.length.0)
                                .copied()
                                .collect(),
                        }),
                        _ => None,
                    })
                });
                taken.map(|p| set_pad(pad, Some(p))).into_iter().collect()
            }
            PadAction::Clear(i) => {
                let edit = set_pad(i, None);
                self.pads.forget(i);
                vec![edit]
            }
            PadAction::StopAll => {
                self.pads.stop_all(project, now, playing);
                Vec::new()
            }
            PadAction::WriteToSong(on) => {
                self.pads.write_to_song = on;
                Vec::new()
            }
            PadAction::RecordBars(bars) => {
                self.pads.record_bars = bars;
                Vec::new()
            }
        };
        self.pad_requests(requests);
    }

    fn pad_requests(&mut self, requests: Vec<pads::Request>) {
        for r in requests {
            match r {
                pads::Request::Play => {
                    if !self.playhead().1 {
                        self.transport.toggle_play = true;
                    }
                }
                pads::Request::Edit(edit) => {
                    if let Err(e) = self.doc.perform(*edit, false) {
                        self.set_status(format!("Pads: {e}"));
                    }
                    // The clips the pads played took the next free numbers.
                    self.doc.project.count_ids();
                }
            }
        }
    }

    /// Follows the transport: starts and stops pads on their bars, finishes recordings,
    /// and writes what the pads played into the song when it stops.
    pub(crate) fn update_pads(&mut self) {
        let (Some(now), playing) = self.playhead() else {
            return;
        };
        let Some((out, engine)) = &self.output else {
            return;
        };
        let latency = i64::from(out.info().buffer_size.unwrap_or(256));
        let sr = f64::from(engine.sample_rate());
        let tempo = self.doc.project.tempo.clone();
        let to_tick = move |pos: u64| {
            let s = (pos as i64 - latency).max(0) as f64;
            musiton_core::Tick(tempo.sample_to_tick(s, sr).round() as i64)
        };
        let requests = self.pads.update(&self.doc.project, now, playing, &to_tick);
        self.pad_requests(requests);
    }
}
