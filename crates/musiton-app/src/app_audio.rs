//! Audio input/output device state of the app.

use super::*;

impl App {
    /// Full power while the song plays, when the user wants it.
    pub(crate) fn update_power(&mut self, ctx: &egui::Context) {
        let playing = self.playhead().1;
        self.audio_io
            .power
            .update(self.settings.ui.full_power, playing);
        if self.audio_io.power.held() {
            // To notice the end of the song also when nothing else is drawn.
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    /// Restarts the audio output (and input) on the chosen device.
    pub(crate) fn restart_audio(&mut self) {
        self.audio_io.fallback = false;
        let device = self.settings.audio.output_device.clone();
        self.start_audio(device);
    }

    /// Opens `device` (`None`: the system default) with the saved audio settings.
    pub(crate) fn start_audio(&mut self, device: Option<String>) {
        // Close the input first: it may hold the headset that the new output needs.
        self.audio_io.input = None;
        self.audio_io.input_error = None;
        self.output = None;
        self.audio_io.started = Instant::now();
        let a = &self.settings.audio;
        let request = OutputRequest {
            device_id: device,
            sample_rate: a.sample_rate,
            buffer_size: a.buffer_size,
        };
        match audio::start_output(&request) {
            Ok((out, mut engine)) => {
                self.sync.reset();
                self.graph = GraphState::default();
                // The default input of a PC with Bluetooth headphones is often their
                // microphone; opening it puts them into phone mode and silences the music.
                let hands_free = a.input_enabled
                    && a.input_device.is_none()
                    && audio::default_input_name()
                        .is_some_and(|n| audio::is_hands_free(&n, Some(&out.info().device_name)));
                if hands_free {
                    self.audio_io.input_error = Some(
                        "not opened: the default input is a Bluetooth headset microphone, \
                         which would switch the headphones to phone sound. Choose an input in \
                         Options > Audio settings to record."
                            .to_owned(),
                    );
                } else if a.input_enabled {
                    let rate = out.info().sample_rate;
                    match audio::start_input(a.input_device.as_deref(), rate, a.buffer_size) {
                        Ok((stream, source)) => {
                            engine.send(musiton_engine::EngineCommand::SetInput(Some(Box::new(
                                source,
                            ))));
                            self.audio_io.input = Some(stream);
                        }
                        Err(e) => {
                            tracing::warn!("audio input failed: {e}");
                            self.audio_io.input_error = Some(e.to_string());
                        }
                    }
                }
                self.midi.port = None;
                self.midi.error = None;
                if a.midi_enabled {
                    match musiton_io::midi::start_midi_input(a.midi_input.as_deref()) {
                        Ok((stream, rx)) => {
                            engine.send(musiton_engine::EngineCommand::SetMidiInput(Some(
                                Box::new(rx),
                            )));
                            self.midi.port = Some(stream);
                        }
                        Err(e) => self.midi.error = Some(e),
                    }
                }
                self.output = Some((out, engine));
                self.audio_io.error = None;
                musiton_app::power::raise_sound_threads();
            }
            Err(e) => {
                tracing::error!("audio output failed: {e}");
                self.audio_io.error = Some(e.to_string());
            }
        }
    }

    /// Picks up the result of a running latency measurement.
    pub(crate) fn update_measurement(&mut self) {
        if !self.audio_io.measuring {
            return;
        }
        let Some((_, e)) = &self.output else {
            self.audio_io.measuring = false;
            return;
        };
        match e.shared().probe_result() {
            musiton_engine::PROBE_NONE => {}
            musiton_engine::PROBE_TIMEOUT => {
                self.audio_io.measuring = false;
                self.win.audio_dialog.measure_status =
                    "No click heard on input 1 — check the cable/microphone and input level."
                        .into();
            }
            frames => {
                self.audio_io.measuring = false;
                let frames = frames as u32;
                self.settings.audio.measured_latency = Some(frames);
                self.win.audio_dialog.set_measured(Some(frames));
                self.save_settings();
                self.win.audio_dialog.measure_status = format!("Round trip: {frames} samples");
            }
        }
    }

    /// Frames recorded audio is moved earlier to line up with what was heard.
    pub(crate) fn record_latency(&self) -> i64 {
        let Some((out, _)) = &self.output else {
            return 0;
        };
        let info = out.info();
        let estimate = info.buffer_size.unwrap_or(256) * 2;
        self.settings
            .audio
            .record_latency(estimate, info.sample_rate)
    }

    /// Says so when the microphone or interface stopped delivering audio.
    fn check_input(&mut self) {
        let Some(name) = self.audio_io.input.as_ref().and_then(|i| {
            let failed = i.has_failed();
            failed.then(|| i.device_name.clone())
        }) else {
            return;
        };
        self.audio_io.input = None;
        let text = format!("{name} stopped. Is it still connected? Options > Audio settings");
        let recording = self.output.as_ref().is_some_and(|(_, e)| {
            let shared = e.shared();
            shared.recording() && shared.playing()
        });
        if recording {
            self.error = Some(format!(
                "{text}\n\nFrom here on the recording contains only silence."
            ));
        }
        self.audio_io.input_error = Some(text);
    }

    /// Notices an output that stopped (or never started) playing and switches to the
    /// system default output once, so there is sound again without a restart.
    pub(crate) fn check_audio(&mut self) {
        self.check_input();
        let Some((out, _)) = &self.output else {
            return;
        };
        let silent = out.callbacks() == 0 && self.audio_io.started.elapsed() > AUDIO_START_TIME;
        if !(out.has_failed() || silent) {
            return;
        }
        let name = out.info().device_name.clone();
        if self.settings.audio.output_device.is_some() && !self.audio_io.fallback {
            tracing::warn!("{name} does not play; switching to the system default output");
            self.audio_io.fallback = true;
            self.start_audio(None);
            self.audio_io.error = None;
            self.set_status(format!(
                "{name} did not play, so Musiton switched to the system default output. \
                 Check Options > Audio settings."
            ));
        } else if silent && self.audio_io.error.is_none() {
            self.audio_io.error = Some(format!(
                "{name} does not play (in use by another program, or Bluetooth headphones \
                 in phone mode?)"
            ));
        }
    }

    /// Takes the audio dialog's new settings, saves them and restarts audio.
    pub(crate) fn apply_audio_settings(&mut self, audio: AudioSettings) {
        self.settings.audio = audio;
        self.save_settings();
        self.restart_audio();
    }
}

/// Audio input and output device state.
pub(crate) struct AudioIo {
    pub(crate) input: Option<musiton_io::audio::AudioInputStream>,
    pub(crate) input_error: Option<String>,
    pub(crate) error: Option<String>,
    /// When the output was last started (for noticing one that never plays).
    pub(crate) started: std::time::Instant,
    /// The chosen output failed and the system default is used instead.
    pub(crate) fallback: bool,
    pub(crate) measuring: bool,
    /// Holds the computer's full power while the song plays.
    pub(crate) power: musiton_app::power::FullPower,
}

impl Default for AudioIo {
    fn default() -> Self {
        Self {
            input: None,
            input_error: None,
            error: None,
            started: std::time::Instant::now(),
            fallback: false,
            measuring: false,
            power: Default::default(),
        }
    }
}
