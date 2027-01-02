//! Remote control for automated tests on a real machine.
//!
//! `musiton --remote-control` opens a control port on 127.0.0.1 (never on the network)
//! and writes its port and a random token to `remote.json` in the data folder. Each
//! connection sends one JSON line (`{"token": …, "cmd": …, …}`) and gets one JSON line
//! back. `musiton --remote '<json>'` is a client that adds the token, sends the command and
//! prints the answer, so a shell on the same machine can drive Musiton.
//!
//! Mouse, keyboard and text commands are fed into the window's input as if a person had
//! used it, one step per frame; positions are in screenshot pixels.

use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::Deserialize;
use serde_json::{json, Value};

/// Switch that turns the control port on.
pub const SERVER_ARG: &str = "--remote-control";
/// Switch for the client: `--remote '<json command>'`.
pub const CLIENT_ARG: &str = "--remote";
/// How long the client and the port wait for Musiton to answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
/// Taken off a client's waiting time for the answer's way back.
const DEADLINE_MARGIN: Duration = Duration::from_millis(500);
/// Largest request line accepted.
const MAX_REQUEST: u64 = 1 << 20;

use musiton_app::control::{endpoint_file, send, Endpoint};

/// What [`Command::FreezeTrack`] does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FreezeMode {
    /// The track plays a rendering of itself and is locked.
    #[default]
    Freeze,
    /// The track plays its instrument and effects again.
    Unfreeze,
    /// The rendering becomes a new audio track; the original is muted.
    Bounce,
}

/// One command of the protocol.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Song, tracks, transport, levels, dropouts, status and plugin problems.
    State,
    /// What each track and device costs (measured for about a second).
    Load,
    /// Open a song file.
    Open {
        /// The file.
        path: PathBuf,
    },
    /// Open the demo song.
    Demo,
    /// Save the song (to `path`, or to its current file).
    Save {
        /// New file name, if any.
        path: Option<PathBuf>,
        /// Allow writing over an existing file other than this song's own.
        #[serde(default)]
        overwrite: bool,
    },
    /// Open a song file; refused while the open song has unsaved changes, unless
    /// `discard_unsaved`.
    OpenSong {
        /// The `.musiton` file.
        path: PathBuf,
        /// Throw away unsaved changes of the open song.
        #[serde(default)]
        discard_unsaved: bool,
    },
    /// Every parameter of a device with its current value.
    Params {
        /// The track.
        track: crate::ai::TrackRef,
        /// Index in the chain (with `midi`: among the MIDI effects).
        device: usize,
        /// The device is a MIDI effect.
        #[serde(default)]
        midi: bool,
    },
    /// Load audio files into the plain Sampler as zones with root key and ranges.
    SetSamples {
        /// The instrument track.
        track: crate::ai::TrackRef,
        /// Index of the Sampler in the chain (default 0).
        #[serde(default)]
        device: Option<usize>,
        /// The zones.
        zones: Vec<crate::ai::ZoneSpec>,
        /// Replace the existing zones (default true) instead of adding.
        #[serde(default)]
        replace: Option<bool>,
    },
    /// Copy an audio file into the song folder and put it on an audio track.
    ImportAudio {
        /// Absolute path of the file.
        path: String,
        /// The audio track (default: a new one named after the file).
        #[serde(default)]
        track: Option<crate::ai::TrackRef>,
        /// Where it starts (1 = song start).
        bar: f64,
    },
    /// Render the song (or a bar range, or only some tracks) to a WAV file, faster than
    /// real time, with its own engine: playback and the open song are not touched.
    Render {
        /// The WAV file to write.
        path: PathBuf,
        /// First bar (default 1).
        #[serde(default)]
        from_bar: Option<f64>,
        /// Bar the render ends at, exclusive (default: the end of the last clip).
        #[serde(default)]
        to_bar: Option<f64>,
        /// Only these tracks (id or name) are heard, as if soloed; buses they feed stay.
        #[serde(default)]
        tracks: Vec<crate::ai::TrackRef>,
        /// Seconds of reverb / delay tail after the end (default 2).
        #[serde(default)]
        tail_secs: Option<f32>,
        /// Allow writing over an existing file.
        #[serde(default)]
        overwrite: bool,
    },
    /// Freeze, unfreeze or bounce a track. Answered when its rendering is finished.
    FreezeTrack {
        /// The track.
        track: crate::ai::TrackRef,
        /// What to do (default: freeze).
        #[serde(default)]
        mode: FreezeMode,
    },
    /// Write the melody of an audio clip as notes onto a new track.
    MelodyToNotes {
        /// The track.
        track: crate::ai::TrackRef,
        /// The clip's id.
        #[serde(default)]
        clip: Option<u64>,
        /// Instead of `clip`: a bar it starts at or covers.
        #[serde(default)]
        bar: Option<f64>,
        /// Without slides and vibrato.
        #[serde(default)]
        plain: bool,
    },
    /// Write a track as sheet music.
    ExportScore {
        /// The track.
        track: crate::ai::TrackRef,
        /// The `.pdf` or `.musicxml` file to write.
        path: PathBuf,
        /// Which staves (default: what fits the notes).
        #[serde(default)]
        staves: musiton_project::score::Staves,
        /// Shortest note value: 8, 16 (default) or 32.
        #[serde(default)]
        shortest: Option<u8>,
        /// Allow writing over an existing file.
        #[serde(default)]
        overwrite: bool,
    },
    /// Cut an audio clip at its hits onto a new track.
    SliceClip {
        /// The track.
        track: crate::ai::TrackRef,
        /// The clip's id.
        #[serde(default)]
        clip: Option<u64>,
        /// Instead of `clip`: a bar it starts at or covers.
        #[serde(default)]
        bar: Option<f64>,
        /// A sampler instead of a drum rack.
        #[serde(default)]
        sampler: bool,
    },
    /// Warp an audio clip, or tell where its hits are.
    WarpClip {
        /// The track.
        track: crate::ai::TrackRef,
        /// The clip's id.
        #[serde(default)]
        clip: Option<u64>,
        /// Instead of `clip`: a bar it starts at or covers.
        #[serde(default)]
        bar: Option<f64>,
        /// What to change.
        #[serde(flatten)]
        change: crate::warp_edit::WarpChange,
    },
    /// Tempo, key or note of an audio file.
    AnalyzeSample {
        /// The audio file.
        path: PathBuf,
    },
    /// The files that sound most like another one.
    FindSimilarSamples {
        /// The audio file to compare with.
        path: PathBuf,
        /// Search only in this folder (default: Musiton's sounds, the browser's places and
        /// the song's folder).
        #[serde(default)]
        folder: Option<PathBuf>,
        /// Most results (default 10).
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Start playback.
    Play,
    /// Stop playback.
    Stop,
    /// Move the playhead to a bar (1 = song start; fractions allowed).
    Locate {
        /// Bar number.
        bar: f64,
    },
    /// Click at a position.
    Click {
        /// X in screenshot pixels.
        x: f32,
        /// Y in screenshot pixels.
        y: f32,
        /// "left" (default), "right" or "middle".
        #[serde(default)]
        button: Option<String>,
        /// Double click.
        #[serde(default)]
        double: bool,
        /// Modifier keys held: any of "ctrl", "shift", "alt".
        #[serde(default)]
        mods: Vec<String>,
    },
    /// Press at one position, move and release at another.
    Drag {
        /// Start [x, y] in screenshot pixels.
        from: [f32; 2],
        /// End [x, y] in screenshot pixels.
        to: [f32; 2],
        /// Modifier keys held.
        #[serde(default)]
        mods: Vec<String>,
    },
    /// Move the mouse (hover).
    Hover {
        /// X in screenshot pixels.
        x: f32,
        /// Y in screenshot pixels.
        y: f32,
    },
    /// Turn the mouse wheel at a position (positive `dy` scrolls up).
    Scroll {
        /// X in screenshot pixels.
        x: f32,
        /// Y in screenshot pixels.
        y: f32,
        /// Amount in points.
        dy: f32,
        /// Modifier keys held.
        #[serde(default)]
        mods: Vec<String>,
    },
    /// Press a key (egui key names: "Space", "Enter", "A", "F5", "ArrowLeft" …).
    Key {
        /// The key.
        key: String,
        /// Modifier keys held.
        #[serde(default)]
        mods: Vec<String>,
    },
    /// Type text into the focused field.
    Text {
        /// The text.
        text: String,
    },
    /// Save a PNG of the window.
    Screenshot {
        /// The file to write.
        path: PathBuf,
    },
    /// The last lines of the log file.
    Log {
        /// How many lines (default 50).
        #[serde(default)]
        lines: Option<usize>,
    },
    /// Close Musiton without asking (unsaved changes are lost).
    Quit,
    /// The song as text plus the ids of its tracks and clips.
    Song,
    /// Every built-in instrument and effect with parameters and presets.
    Catalog,
    /// Change the song (one undo step).
    Edit {
        /// The change.
        edit: crate::ai::SongEdit,
    },
    /// Undo the last change.
    Undo,
    /// Redo the last undone change.
    Redo,
    /// Start a new song, empty or from a template (asks about unsaved changes first).
    New {
        /// Template name.
        #[serde(default)]
        template: Option<String>,
    },
}

/// A command waiting for the app, with the way back to its client.
pub struct Request {
    /// What to do.
    pub command: Command,
    /// Where the answer goes.
    pub reply: mpsc::Sender<Value>,
    /// After this the client has stopped waiting: the command is dropped, not carried out,
    /// so a client that retries does not get it done twice.
    pub deadline: Instant,
}

/// The control port of a running app.
pub struct Server {
    rx: mpsc::Receiver<Request>,
}

impl Server {
    /// Opens the port and starts answering connections; `ctx` is woken for each request.
    pub fn start(ctx: egui::Context) -> anyhow::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let endpoint = Endpoint {
            port: listener.local_addr()?.port(),
            token: new_token(),
        };
        let file = endpoint_file().ok_or_else(|| anyhow::anyhow!("no data folder"))?;
        write_private(&file, &serde_json::to_string(&endpoint)?)?;
        tracing::info!(
            "remote control on 127.0.0.1:{} ({})",
            endpoint.port,
            file.display()
        );
        let (tx, rx) = mpsc::channel();
        listen(listener, endpoint.token, tx, ctx)?;
        Ok(Self { rx })
    }

    /// Requests that arrived since the last call.
    pub fn take(&self) -> Vec<Request> {
        self.rx.try_iter().collect()
    }
}

/// Writes `text` to a new file only this user may read (on Windows the data folder is the
/// user's own already).
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    // An old file would keep its permissions.
    if let Err(e) = std::fs::remove_file(file) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

/// Connections answered at the same time; more are turned away.
const MAX_CONNECTIONS: usize = 32;

/// A random token (from the standard library's randomly keyed hasher).
fn new_token() -> String {
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// Answers connections on `listener`, each on its own thread: a command that waits for
/// the app (or a client that never sends its line) must not hold up the next one.
fn listen(
    listener: TcpListener,
    token: String,
    tx: mpsc::Sender<Request>,
    ctx: egui::Context,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("remote-control".into())
        .spawn(move || {
            // Every connection holds a copy while it is open.
            let open = Arc::new(());
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    // E.g. no file descriptors left: try again, but not all the time.
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                };
                if Arc::strong_count(&open) > MAX_CONNECTIONS {
                    let _ = writeln!(
                        stream,
                        "{}",
                        json!({"ok": false, "error": "too many connections"})
                    );
                    continue;
                }
                let held = open.clone();
                let (token, tx, ctx) = (token.clone(), tx.clone(), ctx.clone());
                let spawned = std::thread::Builder::new()
                    .name("remote-connection".into())
                    .spawn(move || {
                        let _held = held;
                        if let Err(e) = serve(stream, &token, &tx, &ctx) {
                            tracing::warn!("remote control: {e}");
                        }
                    });
                if let Err(e) = spawned {
                    tracing::warn!("remote control: no thread for a connection: {e}");
                }
            }
        })?;
    Ok(())
}

fn serve(
    stream: TcpStream,
    token: &str,
    tx: &mpsc::Sender<Request>,
    ctx: &egui::Context,
) -> anyhow::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line)?;
    let answer = match serde_json::from_str::<Value>(&line) {
        Ok(v) if v.get("token").and_then(Value::as_str) == Some(token) => {
            // How long the client waits (`within`, seconds), less a margin for the way back.
            let wait = v
                .get("within")
                .and_then(Value::as_f64)
                .filter(|s| s.is_finite() && *s > 0.0)
                .map_or(ANSWER_TIMEOUT, |s| {
                    Duration::from_secs_f64(s.min(musiton_app::control::MAX_WITHIN.as_secs_f64()))
                        .saturating_sub(DEADLINE_MARGIN)
                });
            match serde_json::from_value::<Command>(v) {
                Ok(command) => {
                    let (reply, answer) = mpsc::channel();
                    let deadline = Instant::now() + wait;
                    tx.send(Request {
                        command,
                        reply,
                        deadline,
                    })?;
                    ctx.request_repaint();
                    answer
                        .recv_timeout(wait + DEADLINE_MARGIN)
                        .unwrap_or_else(|_| json!({"ok": false, "error": "no answer from the app"}))
                }
                Err(e) => json!({"ok": false, "error": format!("bad command: {e}")}),
            }
        }
        Ok(_) => json!({"ok": false, "error": "wrong token"}),
        Err(e) => json!({"ok": false, "error": format!("not JSON: {e}")}),
    };
    let mut stream = stream;
    writeln!(stream, "{answer}")?;
    Ok(())
}

/// Client mode: sends `command` (JSON, or `@file` holding the JSON) to the running app and
/// prints the answer.
/// Exit code 0 when the answer says ok, 1 otherwise.
pub fn client(command: &str) -> ! {
    let result = (|| -> anyhow::Result<Value> {
        let text = match command.strip_prefix('@') {
            Some(file) => std::fs::read_to_string(file)?,
            None => command.to_owned(),
        };
        Ok(send(serde_json::from_str(&text)?)?)
    })();
    let answer = result.unwrap_or_else(|e| json!({"ok": false, "error": e.to_string()}));
    println!("{answer}");
    let ok = answer.get("ok").and_then(Value::as_bool) == Some(true);
    std::process::exit(if ok { 0 } else { 1 })
}

/// One frame's worth of fake input, and the answer to send once it was fed.
struct Step {
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    done: Option<mpsc::Sender<Value>>,
}

/// Turns commands into input events, one step per frame.
#[derive(Default)]
pub struct Injector {
    steps: VecDeque<Step>,
}

fn modifiers(mods: &[String]) -> egui::Modifiers {
    let mut m = egui::Modifiers::default();
    for name in mods {
        match name.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => {
                m.ctrl = true;
                m.command = true;
            }
            "shift" => m.shift = true,
            "alt" => m.alt = true,
            _ => {}
        }
    }
    m
}

impl Injector {
    /// Whether input is still waiting to be fed.
    pub fn busy(&self) -> bool {
        !self.steps.is_empty()
    }

    fn push(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        self.steps.push_back(Step {
            events,
            modifiers,
            done: None,
        });
    }

    /// Queues a key press with `modifiers`.
    fn press(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            self.push(vec![event], modifiers);
        }
    }

    /// Queues the input of `command` (scaled by `ppp` pixels per point); `reply` is
    /// answered after the last step. Returns `false` for commands that are not input.
    pub fn queue(&mut self, command: &Command, ppp: f32, reply: &mpsc::Sender<Value>) -> bool {
        let at = |x: f32, y: f32| egui::pos2(x / ppp, y / ppp);
        let button = |pos, button, pressed, modifiers| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        };
        match command {
            Command::Click {
                x,
                y,
                button: which,
                double,
                mods,
            } => {
                let m = modifiers(mods);
                let b = match which.as_deref() {
                    Some("right") => egui::PointerButton::Secondary,
                    Some("middle") => egui::PointerButton::Middle,
                    _ => egui::PointerButton::Primary,
                };
                let p = at(*x, *y);
                self.push(vec![egui::Event::PointerMoved(p)], m);
                for _ in 0..if *double { 2 } else { 1 } {
                    self.push(vec![button(p, b, true, m)], m);
                    self.push(vec![button(p, b, false, m)], m);
                }
            }
            Command::Drag { from, to, mods } => {
                let m = modifiers(mods);
                let (a, b) = (at(from[0], from[1]), at(to[0], to[1]));
                self.push(vec![egui::Event::PointerMoved(a)], m);
                self.push(vec![button(a, egui::PointerButton::Primary, true, m)], m);
                for i in 1..=10 {
                    self.push(
                        vec![egui::Event::PointerMoved(a.lerp(b, i as f32 / 10.0))],
                        m,
                    );
                }
                self.push(vec![button(b, egui::PointerButton::Primary, false, m)], m);
            }
            Command::Hover { x, y } => {
                self.push(
                    vec![egui::Event::PointerMoved(at(*x, *y))],
                    egui::Modifiers::default(),
                );
            }
            Command::Scroll { x, y, dy, mods } => {
                let m = modifiers(mods);
                self.push(vec![egui::Event::PointerMoved(at(*x, *y))], m);
                self.push(
                    vec![egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, *dy),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: m,
                    }],
                    m,
                );
            }
            Command::Key { key: name, mods } => {
                let Some(k) = egui::Key::from_name(name) else {
                    let _ =
                        reply.send(json!({"ok": false, "error": format!("unknown key {name}")}));
                    return true;
                };
                self.press(k, modifiers(mods));
            }
            Command::Text { text } => {
                self.push(
                    vec![egui::Event::Text(text.clone())],
                    egui::Modifiers::default(),
                );
            }
            _ => return false,
        }
        if let Some(last) = self.steps.back_mut() {
            last.done = Some(reply.clone());
        }
        true
    }

    /// Feeds the next step into this frame's input.
    pub fn feed(&mut self, raw: &mut egui::RawInput) {
        if let Some(step) = self.steps.pop_front() {
            raw.events
                .push(egui::Event::ModifiersChanged(step.modifiers));
            raw.events.extend(step.events);
            if self.steps.is_empty() {
                raw.events
                    .push(egui::Event::ModifiersChanged(egui::Modifiers::default()));
            }
            if let Some(done) = step.done {
                let _ = done.send(json!({"ok": true}));
            }
        }
    }
}

/// Writes `image` as a PNG file.
pub fn save_png(image: &egui::ColorImage, path: &Path) -> anyhow::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let [w, h] = image.size;
    let mut encoder = png::Encoder::new(file, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
    writer.write_image_data(&bytes)?;
    Ok(())
}

/// The last `lines` lines of the log file.
pub fn log_tail(lines: usize) -> String {
    let text = crate::settings::Settings::data_dir()
        .and_then(|d| std::fs::read_to_string(d.join("musiton.log")).ok())
        .unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_command_does_not_block_the_next_connection() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        listen(listener, "secret".into(), tx, egui::Context::default()).unwrap();
        // A valid command the app does not answer yet…
        let mut first = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        writeln!(first, r#"{{"token":"secret","cmd":"state"}}"#).unwrap();
        let waiting = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // …and a plain HTTP request still gets its answer at once.
        let mut second = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        second
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(second, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        let mut line = String::new();
        BufReader::new(&second).read_line(&mut line).unwrap();
        assert!(line.contains("not JSON"), "{line}");
        // The first one is answered once the app gets to it.
        waiting.reply.send(json!({"ok": true})).unwrap();
        first
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut line = String::new();
        BufReader::new(&first).read_line(&mut line).unwrap();
        assert_eq!(line.trim(), r#"{"ok":true}"#);
        // A client that waits 2 s gives the app 1.5 s.
        let mut third = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        writeln!(third, r#"{{"token":"secret","cmd":"state","within":2}}"#).unwrap();
        let req = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let left = req.deadline.saturating_duration_since(Instant::now());
        assert!(
            left <= Duration::from_millis(1500) && left > Duration::from_millis(1000),
            "{left:?}"
        );
    }

    #[test]
    fn too_many_connections_are_turned_away() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, _rx) = mpsc::channel();
        listen(listener, "secret".into(), tx, egui::Context::default()).unwrap();
        let _held: Vec<TcpStream> = (0..MAX_CONNECTIONS)
            .map(|_| TcpStream::connect(addr).unwrap())
            .collect();
        let mut line = String::new();
        let more = TcpStream::connect(addr).unwrap();
        BufReader::new(more).read_line(&mut line).unwrap();
        assert!(line.contains("too many connections"), "{line}");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_user_may_read_the_key() {
        use std::os::unix::fs::PermissionsExt;
        let file = std::env::temp_dir().join(format!("musiton-key-{}.json", std::process::id()));
        std::fs::write(&file, "old, readable by all").unwrap();
        write_private(&file, "key").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "key");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn commands_parse_and_clicks_become_input_steps() {
        let c: Command =
            serde_json::from_str(r#"{"cmd":"click","x":200,"y":100,"double":true}"#).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut inj = Injector::default();
        assert!(inj.queue(&c, 2.0, &tx));
        let mut raw = egui::RawInput::default();
        let mut presses = 0;
        while inj.busy() {
            assert!(rx.try_recv().is_err(), "answered before the input was fed");
            raw.events.clear();
            inj.feed(&mut raw);
            for e in &raw.events {
                if let egui::Event::PointerButton { pos, pressed, .. } = e {
                    assert_eq!(*pos, egui::pos2(100.0, 50.0));
                    presses += usize::from(*pressed);
                }
            }
        }
        assert_eq!(presses, 2);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);

        let c: Command = serde_json::from_str(r#"{"cmd":"state"}"#).unwrap();
        assert!(!inj.queue(&c, 1.0, &tx));
        let c: Command = serde_json::from_str(r#"{"cmd":"key","key":"Nope"}"#).unwrap();
        assert!(inj.queue(&c, 1.0, &tx));
        assert_eq!(rx.try_recv().unwrap()["ok"], false);
        assert!(serde_json::from_str::<Command>(r#"{"cmd":"fly"}"#).is_err());
        assert_eq!(new_token().len(), 32);
        assert_ne!(new_token(), new_token());
    }

    #[test]
    fn every_mcp_tool_becomes_a_command_the_app_understands() {
        use serde_json::json;
        let args = json!({"key": "A", "factor": 2, "track": "Bass", "bar": 1, "bars": 2, "notes": [], "bpm": 120,
            "name": "x", "instrument": "polysynth", "effect": "eq", "device": 0, "param": "Gain",
            "value": 1, "clip": 1, "path": "x.png", "template": "House", "output": "master",
            "source": null, "bus": "Drums", "level_db": -6, "to_bar": 3, "points": [],
            "sfz": "C:/x.sfz", "solo": true, "overwrite": true, "discard_unsaved": true,
            "tracks": ["Bass"], "generator": "euclid", "from_bar": 1, "chain": "Vocal", "midi": true,
            "zones": [{"path": "C:/x.wav", "root_key": "C4"}], "text": "la",
            "chords": [{"bar": 1, "chord": "Am7"}], "part": "Bass", "beats": 4, "unit": 4});
        let names = musiton_app::mcp::tool_names();
        assert_eq!(names.len(), 66);
        for name in names {
            let mut args = args.clone();
            if ["add_effect", "remove_path"].contains(&name) {
                // Here it is a path of a parallel device, not a file.
                args["path"] = json!({"device": 1, "path": "Dirty"});
            }
            if name == "set_markers" {
                // Song markers; those of warp_clip are others.
                args["markers"] = json!([{"bar": 1, "name": "Drop"}]);
            }
            let cmd = musiton_app::mcp::command(name, &args).unwrap();
            let parsed: Result<Command, _> = serde_json::from_value(cmd);
            assert!(parsed.is_ok(), "{name}: {parsed:?}");
        }
    }
}
