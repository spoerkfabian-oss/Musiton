//! Editor windows on Linux: X11 windows that plugins put their own window into (XEmbed).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use x11rb::connection::Connection;
use x11rb::properties::WmSizeHints;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
    EventMask, PropMode, StackMode, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    /// Atoms the windows use.
    Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _NET_WM_NAME,
        _NET_ACTIVE_WINDOW,
        UTF8_STRING,
        _XEMBED,
        _XEMBED_INFO,
    }
}

// XEmbed messages and flags (freedesktop.org XEmbed protocol).
const XEMBED_EMBEDDED_NOTIFY: u32 = 0;
const XEMBED_WINDOW_ACTIVATE: u32 = 1;
const XEMBED_WINDOW_DEACTIVATE: u32 = 2;
const XEMBED_FOCUS_IN: u32 = 4;
const XEMBED_FOCUS_OUT: u32 = 5;
const XEMBED_MAPPED: u32 = 1;

/// The connection all editor windows share.
struct Display {
    conn: RustConnection,
    root: u32,
    visual: u32,
    black: u32,
    atoms: Atoms,
    windows: RefCell<Vec<Weak<State>>>,
}

/// What the events of one window report back to its owner.
struct State {
    id: u32,
    closed: Cell<bool>,
    size: Cell<(i32, i32)>,
    resized: Cell<Option<(i32, i32)>>,
    /// Number of our last size request: size events from before it are out of date.
    request: Cell<u16>,
    /// The plugin's window inside, once known.
    client: Cell<Option<u32>>,
}

thread_local! {
    static DISPLAY: RefCell<Option<Rc<Display>>> = const { RefCell::new(None) };
}

/// The connection to the X server, opened when first needed; `None` without one.
fn display() -> Option<Rc<Display>> {
    DISPLAY.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_none() {
            *d = Display::open().map(Rc::new);
        }
        d.clone()
    })
}

/// Whether this system can show plugin editors.
pub(crate) fn supported() -> bool {
    display().is_some()
}

impl Display {
    fn open() -> Option<Self> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
        let s = conn.setup().roots.get(screen)?;
        let (root, visual, black) = (s.root, s.root_visual, s.black_pixel);
        Some(Self {
            conn,
            root,
            visual,
            black,
            atoms,
            windows: RefCell::new(Vec::new()),
        })
    }

    fn state(&self, id: u32) -> Option<Rc<State>> {
        self.windows
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .find(|s| s.id == id)
    }

    fn xembed(&self, client: u32, message: u32, data: u32) {
        let event = ClientMessageEvent::new(
            32,
            client,
            self.atoms._XEMBED,
            [x11rb::CURRENT_TIME, message, 0, data, 0],
        );
        let _ = self
            .conn
            .send_event(false, client, EventMask::NO_EVENT, event);
    }

    /// Greets the plugin's window `client` inside `parent`, and shows it when it asks the
    /// host to (others show themselves).
    fn embed(&self, state: &State, client: u32) {
        if state.client.get() == Some(client) {
            return;
        }
        state.client.set(Some(client));
        let info = self
            .conn
            .get_property(false, client, self.atoms._XEMBED_INFO, AtomEnum::ANY, 0, 2)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32()?.nth(1));
        if info.is_some_and(|flags| flags & XEMBED_MAPPED != 0) {
            let _ = self.conn.map_window(client);
        }
        self.xembed(client, XEMBED_EMBEDDED_NOTIFY, state.id);
        self.xembed(client, XEMBED_WINDOW_ACTIVATE, 0);
        self.xembed(client, XEMBED_FOCUS_IN, 0);
    }

    fn handle(&self, event: &Event) {
        match event {
            Event::ClientMessage(e) if e.type_ == self.atoms.WM_PROTOCOLS => {
                if e.data.as_data32().first() == Some(&self.atoms.WM_DELETE_WINDOW) {
                    if let Some(s) = self.state(e.window) {
                        // The owner detaches the plugin first, then destroys the window.
                        s.closed.set(true);
                    }
                }
            }
            Event::DestroyNotify(e) => {
                if let Some(s) = self.state(e.window) {
                    s.closed.set(true);
                } else if let Some(s) = self.state(e.event) {
                    if s.client.get() == Some(e.window) {
                        s.client.set(None);
                    }
                }
            }
            Event::ConfigureNotify(e) => {
                if let Some(s) = self.state(e.window) {
                    s.configured(e.sequence, (i32::from(e.width), i32::from(e.height)));
                }
            }
            Event::CreateNotify(e) => {
                if let Some(s) = self.state(e.parent) {
                    self.embed(&s, e.window);
                }
            }
            Event::ReparentNotify(e) => {
                if let Some(s) = self.state(e.parent) {
                    self.embed(&s, e.window);
                }
            }
            Event::FocusIn(e) => {
                if let Some(c) = self.state(e.event).and_then(|s| s.client.get()) {
                    self.xembed(c, XEMBED_WINDOW_ACTIVATE, 0);
                    self.xembed(c, XEMBED_FOCUS_IN, 0);
                }
            }
            Event::FocusOut(e) => {
                if let Some(c) = self.state(e.event).and_then(|s| s.client.get()) {
                    self.xembed(c, XEMBED_FOCUS_OUT, 0);
                    self.xembed(c, XEMBED_WINDOW_DEACTIVATE, 0);
                }
            }
            _ => {}
        }
    }
}

impl State {
    /// The window has `size` now, as of request number `sequence`.
    fn configured(&self, sequence: u16, size: (i32, i32)) {
        // Numbers wrap around: "before" means less than half the range back.
        let old = (sequence.wrapping_sub(self.request.get()) as i16) < 0;
        if !old && size != self.size.get() {
            self.size.set(size);
            self.resized.set(Some(size));
        }
    }
}

/// Handles waiting events of the editor windows (their connection has no other loop).
pub(crate) fn pump_messages() {
    let Some(d) = DISPLAY.with(|d| d.borrow().clone()) else {
        return;
    };
    loop {
        match d.conn.poll_for_event() {
            Ok(Some(event)) => d.handle(&event),
            Ok(None) => break,
            Err(_) => {
                // The X server is gone: every window went with it.
                for s in d.windows.borrow().iter().filter_map(Weak::upgrade) {
                    s.closed.set(true);
                }
                DISPLAY.with(|d| *d.borrow_mut() = None);
                return;
            }
        }
    }
    let _ = d.conn.flush();
}

/// An editor window.
pub(crate) struct Window {
    display: Rc<Display>,
    state: Rc<State>,
    resizable: bool,
}

fn clamp(v: i32) -> u16 {
    v.clamp(1, i32::from(i16::MAX)) as u16
}

impl Window {
    pub(crate) fn new(title: &str, width: i32, height: i32, resizable: bool) -> Option<Self> {
        crate::xlib_errors::survive();
        let d = display()?;
        let id = d.conn.generate_id().ok()?;
        let aux = CreateWindowAux::new().background_pixel(d.black).event_mask(
            EventMask::STRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_NOTIFY | EventMask::FOCUS_CHANGE,
        );
        d.conn
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                d.root,
                0,
                0,
                clamp(width),
                clamp(height),
                0,
                WindowClass::INPUT_OUTPUT,
                d.visual,
                &aux,
            )
            .ok()?;
        let c = &d.conn;
        let (string, replace) = (AtomEnum::STRING, PropMode::REPLACE);
        let title = title.as_bytes();
        c.change_property8(replace, id, AtomEnum::WM_NAME, string, title)
            .ok()?;
        c.change_property8(
            replace,
            id,
            d.atoms._NET_WM_NAME,
            d.atoms.UTF8_STRING,
            title,
        )
        .ok()?;
        // The class of the main window, so the desktop groups both under Musiton's icon.
        c.change_property8(
            replace,
            id,
            AtomEnum::WM_CLASS,
            string,
            b"musiton\0musiton\0",
        )
        .ok()?;
        c.change_property32(
            replace,
            id,
            d.atoms.WM_PROTOCOLS,
            AtomEnum::ATOM,
            &[d.atoms.WM_DELETE_WINDOW],
        )
        .ok()?;
        let state = Rc::new(State {
            id,
            closed: Cell::new(false),
            size: Cell::new((width, height)),
            resized: Cell::new(None),
            request: Cell::new(0),
            client: Cell::new(None),
        });
        {
            let mut windows = d.windows.borrow_mut();
            windows.retain(|w| w.strong_count() > 0);
            windows.push(Rc::downgrade(&state));
        }
        let window = Self {
            display: d.clone(),
            state,
            resizable,
        };
        window.set_client_size(width, height);
        // The plugin uses the window through its own connection: it must exist by then.
        d.conn.sync().ok()?;
        Some(window)
    }

    pub(crate) fn handle(&self) -> *mut c_void {
        self.state.id as usize as *mut c_void
    }

    pub(crate) fn show(&self) {
        let d = &self.display;
        let id = self.state.id;
        let _ = d.conn.map_window(id);
        let raise = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        let _ = d.conn.configure_window(id, &raise);
        // Asks the window manager to bring it to the front (source 1: an application).
        let event = ClientMessageEvent::new(
            32,
            id,
            d.atoms._NET_ACTIVE_WINDOW,
            [1, x11rb::CURRENT_TIME, 0, 0, 0],
        );
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        let _ = d.conn.send_event(false, d.root, mask, event);
        let _ = d.conn.flush();
    }

    /// Whether the open window could be made fixed in size.
    pub(crate) fn make_fixed(&mut self) -> bool {
        self.resizable = false;
        let (w, h) = self.state.size.get();
        self.set_client_size(w, h);
        true
    }

    pub(crate) fn set_client_size(&self, width: i32, height: i32) {
        let d = &self.display;
        let (w, h) = (clamp(width), clamp(height));
        let size = (i32::from(w), i32::from(h));
        let mut hints = WmSizeHints::new();
        if !self.resizable {
            hints.min_size = Some(size);
            hints.max_size = Some(size);
        }
        let _ = hints.set_normal_hints(&d.conn, self.state.id);
        let aux = ConfigureWindowAux::new()
            .width(u32::from(w))
            .height(u32::from(h));
        if let Ok(cookie) = d.conn.configure_window(self.state.id, &aux) {
            self.state.request.set(cookie.sequence_number() as u16);
        }
        self.state.size.set(size);
        self.state.resized.set(None);
        let _ = d.conn.flush();
    }

    pub(crate) fn closed(&self) -> bool {
        self.state.closed.get()
    }

    pub(crate) fn take_resized(&self) -> Option<(i32, i32)> {
        self.state.resized.take()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.display.conn.destroy_window(self.state.id);
        let _ = self.display.conn.sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sizes_after_the_last_request_count_as_resized_by_the_user() {
        let s = State {
            id: 1,
            closed: Cell::new(false),
            size: Cell::new((800, 600)),
            resized: Cell::new(None),
            request: Cell::new(3),
            client: Cell::new(None),
        };
        // The echo of the first size, still under way when 800 × 600 was asked for (also
        // when the number wrapped around in between).
        s.configured(65_535, (640, 480));
        s.configured(2, (640, 480));
        s.configured(3, (800, 600));
        assert_eq!(s.resized.take(), None);
        s.configured(3, (900, 700));
        assert_eq!(s.resized.take(), Some((900, 700)));
        assert_eq!(s.size.get(), (900, 700));
    }
}
