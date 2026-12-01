//! Ableton Link: shares tempo and play / stop with other apps on the network (DAWs, phone
//! apps, DJ software). Only in builds with `--features link` (Link is GPL; such a build is
//! GPL as a whole).

use rusty_link::{AblLink, SessionState};

/// What changed on the network since the last [`LinkSync::sync`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LinkEvents {
    /// Another app set this tempo.
    pub tempo: Option<f64>,
    /// Another app started (`true`) or stopped playback.
    pub playing: Option<bool>,
}

/// A Link session.
pub struct LinkSync {
    link: AblLink,
    state: SessionState,
    /// The tempo and play state last agreed with the network.
    tempo: f64,
    playing: bool,
}

impl LinkSync {
    /// A session at `bpm`, switched off.
    pub fn new(bpm: f64) -> Self {
        let link = AblLink::new(bpm);
        link.enable_start_stop_sync(true);
        Self {
            link,
            state: SessionState::new(),
            tempo: bpm,
            playing: false,
        }
    }

    /// Switches Link on or off.
    pub fn set_enabled(&mut self, on: bool) {
        self.link.enable(on);
    }

    /// Whether Link is on.
    pub fn enabled(&self) -> bool {
        self.link.is_enabled()
    }

    /// Other apps in the session.
    pub fn peers(&self) -> u64 {
        self.link.num_peers()
    }

    /// Sends Musiton's tempo and play state when they changed here, and reports what other
    /// apps changed.
    pub fn sync(&mut self, bpm: f64, playing: bool) -> LinkEvents {
        let mut events = LinkEvents::default();
        if !self.link.is_enabled() {
            self.tempo = bpm;
            self.playing = playing;
            return events;
        }
        self.link.capture_app_session_state(&mut self.state);
        let now = self.link.clock_micros();
        let mut commit = false;
        if (bpm - self.tempo).abs() > 1e-6 {
            self.state.set_tempo(bpm, now);
            self.tempo = bpm;
            commit = true;
        } else if (self.state.tempo() - bpm).abs() > 0.005 {
            self.tempo = self.state.tempo();
            events.tempo = Some(self.tempo);
        }
        if playing != self.playing {
            self.state.set_is_playing(playing, now);
            self.playing = playing;
            commit = true;
        } else if self.state.is_playing() != playing {
            self.playing = self.state.is_playing();
            events.playing = Some(self.playing);
        }
        if commit {
            self.link.commit_app_session_state(&self.state);
        }
        events
    }
}
