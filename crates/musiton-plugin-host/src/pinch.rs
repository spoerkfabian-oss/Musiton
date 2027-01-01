//! Pinching with two fingers on a touchpad under Linux. The window library (winit 0.30)
//! reports it on macOS only, and Windows turns it into Ctrl + wheel by itself; here the
//! window's own Wayland or X11 connection is asked for it.
//!
//! It lives in this crate because it is the one that may talk to foreign libraries.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::Backend;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy as _, QueueHandle};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_pinch_v1 as wl_pinch, zwp_pointer_gestures_v1 as wl_gestures,
};
use x11rb::connection::Connection as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

/// How far the fingers have moved apart since the last look.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Zoom {
    /// Scale of the running gesture so far (1 at its start).
    scale: f64,
    /// Zoom not yet taken.
    factor: f64,
    /// Fingers are on the touchpad.
    active: bool,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: 1.0,
            factor: 1.0,
            active: false,
        }
    }
}

impl Zoom {
    fn begin(&mut self) {
        self.scale = 1.0;
        self.active = true;
    }

    /// The fingers are `scale` times as far apart as at the start.
    fn update(&mut self, scale: f64) {
        if self.active && scale.is_finite() && scale > 0.01 {
            self.factor *= scale / self.scale;
            self.scale = scale;
        }
    }

    fn end(&mut self) {
        self.active = false;
    }
}

/// Listens for two-finger pinches over the program's windows. Drop it before the window.
pub struct Pinch(Source);

enum Source {
    Wayland(Box<Wayland>),
    X11(Box<X11>),
}

impl Pinch {
    /// Starts to listen; `None` when the system does not report pinches.
    pub fn new(window: &(impl HasDisplayHandle + HasWindowHandle)) -> Option<Self> {
        let source = match window.display_handle().ok()?.as_raw() {
            RawDisplayHandle::Wayland(display) => {
                // SAFETY: the pointer is the open `wl_display` of the window that was just
                // borrowed. A backend made this way never closes it, and the user of this
                // type drops it before the window (see above), so the display outlives it.
                // libwayland allows several event queues on one display; only ours is used.
                let backend =
                    unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
                Source::Wayland(Box::new(Wayland::new(Connection::from_backend(backend))?))
            }
            RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_) => {
                let id = match window.window_handle().ok()?.as_raw() {
                    RawWindowHandle::Xlib(w) => u32::try_from(w.window).ok()?,
                    RawWindowHandle::Xcb(w) => w.window.get(),
                    _ => return None,
                };
                Source::X11(Box::new(X11::new(id)?))
            }
            _ => return None,
        };
        Some(Self(source))
    }

    /// The zoom since the last call (1 = none, above 1 = fingers moved apart). Never waits.
    pub fn take(&mut self) -> f32 {
        let zoom = match &mut self.0 {
            Source::Wayland(w) => {
                w.look();
                &mut w.state.zoom
            }
            Source::X11(x) => {
                x.look();
                &mut x.zoom
            }
        };
        std::mem::replace(&mut zoom.factor, 1.0) as f32
    }

    /// Whether a pinch is going on: look again soon.
    pub fn active(&self) -> bool {
        match &self.0 {
            Source::Wayland(w) => w.state.zoom.active,
            Source::X11(x) => x.zoom.active,
        }
    }
}

/// An event queue of our own on the window's Wayland connection. The window library reads
/// the connection; what is ours waits in this queue.
struct Wayland {
    connection: Connection,
    queue: EventQueue<WaylandState>,
    state: WaylandState,
    seat: wl_seat::WlSeat,
    gestures: wl_gestures::ZwpPointerGesturesV1,
    /// Only while the seat has a pointer: asking another one is an error that ends the window.
    listening: Option<(wl_pointer::WlPointer, wl_pinch::ZwpPointerGesturePinchV1)>,
}

#[derive(Default)]
struct WaylandState {
    zoom: Zoom,
    /// The seat has a mouse or touchpad.
    has_pointer: bool,
}

impl Wayland {
    fn new(connection: Connection) -> Option<Self> {
        let (globals, queue) = registry_queue_init::<WaylandState>(&connection).ok()?;
        let handle = queue.handle();
        let gestures: wl_gestures::ZwpPointerGesturesV1 = globals.bind(&handle, 1..=3, ()).ok()?;
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=5, ()).ok()?;
        let mut new = Self {
            connection,
            queue,
            state: WaylandState::default(),
            seat,
            gestures,
            listening: None,
        };
        new.look();
        Some(new)
    }

    fn look(&mut self) {
        // A broken connection ends the whole window; nothing to do about it here.
        let _ = self.queue.dispatch_pending(&mut self.state);
        if !self.state.has_pointer {
            self.stop();
        } else if self.listening.is_none() {
            let handle = self.queue.handle();
            let pointer = self.seat.get_pointer(&handle, ());
            let pinch = self.gestures.get_pinch_gesture(&pointer, &handle, ());
            self.listening = Some((pointer, pinch));
        }
        let _ = self.connection.flush();
    }
}

impl Wayland {
    fn stop(&mut self) {
        if let Some((pointer, pinch)) = self.listening.take() {
            pinch.destroy();
            if pointer.version() >= 3 {
                pointer.release();
            }
            self.state.zoom.end();
        }
    }
}

impl Drop for Wayland {
    fn drop(&mut self) {
        self.stop();
        let _ = self.connection.flush();
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_seat::WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            let all = capabilities.into_result();
            state.has_pointer = all.is_ok_and(|c| c.contains(wl_seat::Capability::Pointer));
        }
    }
}

impl Dispatch<wl_pinch::ZwpPointerGesturePinchV1, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_pinch::ZwpPointerGesturePinchV1,
        event: wl_pinch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pinch::Event::Begin { .. } => state.zoom.begin(),
            wl_pinch::Event::Update { scale, .. } => state.zoom.update(scale),
            wl_pinch::Event::End { .. } => state.zoom.end(),
            _ => {}
        }
    }
}

/// Objects whose events do not matter here.
macro_rules! ignore {
    ($($object:ty => $data:ty),*) => {$(
        impl Dispatch<$object, $data> for WaylandState {
            fn event(
                _: &mut Self,
                _: &$object,
                _: <$object as wayland_client::Proxy>::Event,
                _: &$data,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}
ignore!(
    wl_registry::WlRegistry => GlobalListContents,
    wl_pointer::WlPointer => (),
    wl_gestures::ZwpPointerGesturesV1 => ()
);

/// A connection of our own to the X server (21.1 or newer), for the main window.
struct X11 {
    connection: RustConnection,
    zoom: Zoom,
}

impl X11 {
    fn new(window: u32) -> Option<Self> {
        let (connection, _) = x11rb::connect(None).ok()?;
        let version = connection
            .xinput_xi_query_version(2, 4)
            .ok()?
            .reply()
            .ok()?;
        if (version.major_version, version.minor_version) < (2, 4) {
            return None;
        }
        let wanted = [
            xinput::GESTURE_PINCH_BEGIN_EVENT,
            xinput::GESTURE_PINCH_UPDATE_EVENT,
            xinput::GESTURE_PINCH_END_EVENT,
        ];
        let mask = wanted.iter().fold(0, |mask, event| mask | 1_u32 << event);
        let masks = [xinput::EventMask {
            deviceid: u16::from(u8::from(xinput::Device::ALL_MASTER)),
            mask: vec![mask.into()],
        }];
        connection
            .xinput_xi_select_events(window, &masks)
            .ok()?
            .check()
            .ok()?;
        Some(Self {
            connection,
            zoom: Zoom::default(),
        })
    }

    fn look(&mut self) {
        while let Ok(Some(event)) = self.connection.poll_for_event() {
            match event {
                Event::XinputGesturePinchBegin(_) => self.zoom.begin(),
                Event::XinputGesturePinchUpdate(e) => {
                    // A fixed-point number with 16 bits after the point.
                    self.zoom.update(f64::from(e.scale) / 65_536.0);
                }
                Event::XinputGesturePinchEnd(_) => self.zoom.end(),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::Duration;
    use wayland_client::protocol as client;
    use wayland_protocols::wp::pointer_gestures::zv1::server::{
        zwp_pointer_gesture_pinch_v1 as pinch, zwp_pointer_gestures_v1 as gestures,
    };
    use wayland_server::protocol::{wl_compositor, wl_pointer, wl_seat, wl_surface};
    use wayland_server::{
        Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
    };

    #[test]
    fn the_zoom_adds_up_over_gestures() {
        let mut z = Zoom::default();
        z.update(3.0);
        assert_eq!(z.factor, 1.0, "no gesture yet");
        z.begin();
        z.update(1.5);
        z.update(2.0);
        z.end();
        z.begin();
        z.update(0.5);
        z.update(f64::NAN);
        z.update(0.0);
        assert!((z.factor - 1.0).abs() < 1e-9 && z.active);
    }

    /// A desktop with one mouse pointer and a touchpad.
    #[derive(Default)]
    struct Desktop {
        pinch: Option<pinch::ZwpPointerGesturePinchV1>,
        window: Option<wl_surface::WlSurface>,
        /// It has a mouse or touchpad.
        mouse: bool,
        /// Somebody asked for a pointer.
        asked: Arc<AtomicBool>,
    }

    macro_rules! global {
        ($object:ty) => {
            impl GlobalDispatch<$object, ()> for Desktop {
                fn bind(
                    _: &mut Self,
                    _: &DisplayHandle,
                    _: &Client,
                    new: New<$object>,
                    (): &(),
                    init: &mut DataInit<'_, Self>,
                ) {
                    init.init(new, ());
                }
            }
        };
    }
    impl GlobalDispatch<wl_seat::WlSeat, ()> for Desktop {
        fn bind(
            desktop: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            new: New<wl_seat::WlSeat>,
            (): &(),
            init: &mut DataInit<'_, Self>,
        ) {
            let seat = init.init(new, ());
            seat.capabilities(if desktop.mouse {
                wl_seat::Capability::Pointer
            } else {
                wl_seat::Capability::Touch
            });
        }
    }
    global!(wl_compositor::WlCompositor);
    global!(gestures::ZwpPointerGesturesV1);

    impl Dispatch<wl_seat::WlSeat, ()> for Desktop {
        fn request(
            desktop: &mut Self,
            _: &Client,
            _: &wl_seat::WlSeat,
            request: wl_seat::Request,
            (): &(),
            _: &DisplayHandle,
            init: &mut DataInit<'_, Self>,
        ) {
            if let wl_seat::Request::GetPointer { id } = request {
                desktop.asked.store(true, Ordering::Relaxed);
                init.init(id, ());
            }
        }
    }

    impl Dispatch<wl_compositor::WlCompositor, ()> for Desktop {
        fn request(
            desktop: &mut Self,
            _: &Client,
            _: &wl_compositor::WlCompositor,
            request: wl_compositor::Request,
            (): &(),
            _: &DisplayHandle,
            init: &mut DataInit<'_, Self>,
        ) {
            if let wl_compositor::Request::CreateSurface { id } = request {
                desktop.window = Some(init.init(id, ()));
            }
        }
    }

    impl Dispatch<gestures::ZwpPointerGesturesV1, ()> for Desktop {
        fn request(
            desktop: &mut Self,
            _: &Client,
            _: &gestures::ZwpPointerGesturesV1,
            request: gestures::Request,
            (): &(),
            _: &DisplayHandle,
            init: &mut DataInit<'_, Self>,
        ) {
            if let gestures::Request::GetPinchGesture { id, .. } = request {
                desktop.pinch = Some(init.init(id, ()));
            }
        }
    }

    macro_rules! quiet {
        ($($object:ty),*) => {$(
            impl Dispatch<$object, ()> for Desktop {
                fn request(
                    _: &mut Self,
                    _: &Client,
                    _: &$object,
                    _: <$object as Resource>::Request,
                    (): &(),
                    _: &DisplayHandle,
                    _: &mut DataInit<'_, Self>,
                ) {
                }
            }
        )*};
    }
    quiet!(
        wl_pointer::WlPointer,
        pinch::ZwpPointerGesturePinchV1,
        wl_surface::WlSurface
    );

    /// Runs a desktop on a thread of its own until it is told to stop. As soon as somebody
    /// listens, two fingers move to twice their distance.
    fn run_desktop(
        socket: UnixStream,
        with_gestures: bool,
        mut desktop: Desktop,
    ) -> (Arc<AtomicBool>, JoinHandle<()>) {
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut display = Display::<Desktop>::new().unwrap();
            let mut handle = display.handle();
            handle.create_global::<Desktop, wl_seat::WlSeat, ()>(5, ());
            handle.create_global::<Desktop, wl_compositor::WlCompositor, ()>(4, ());
            if with_gestures {
                handle.create_global::<Desktop, gestures::ZwpPointerGesturesV1, ()>(3, ());
            }
            handle.insert_client(socket, Arc::new(())).unwrap();
            let begun = std::time::Instant::now();
            let mut sent = false;
            while !stopped.load(Ordering::Relaxed) && begun.elapsed() < Duration::from_secs(10) {
                if display.dispatch_clients(&mut desktop).is_err() {
                    break;
                }
                if let (Some(p), Some(window), false) = (&desktop.pinch, &desktop.window, sent) {
                    p.begin(1, 0, window, 2);
                    p.update(1, 0.0, 0.0, 1.25, 0.0);
                    p.update(2, 0.0, 0.0, 2.0, 0.0);
                    sent = true;
                }
                if display.flush_clients().is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        (stop, thread)
    }

    /// Stands for the window library: it has a queue of its own on the same connection.
    struct Window;

    macro_rules! window {
        ($($object:ty => $data:ty),*) => {$(
            impl wayland_client::Dispatch<$object, $data> for Window {
                fn event(
                    _: &mut Self,
                    _: &$object,
                    _: <$object as wayland_client::Proxy>::Event,
                    _: &$data,
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )*};
    }
    window!(
        client::wl_registry::WlRegistry => GlobalListContents,
        client::wl_compositor::WlCompositor => (),
        client::wl_surface::WlSurface => ()
    );

    #[test]
    fn a_wayland_desktop_reports_the_pinch() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (stop, desktop) = run_desktop(
            theirs,
            true,
            Desktop {
                mouse: true,
                ..Desktop::default()
            },
        );
        let connection = Connection::from_socket(ours).unwrap();
        let (globals, queue) = registry_queue_init::<Window>(&connection).unwrap();
        let compositor: client::wl_compositor::WlCompositor =
            globals.bind(&queue.handle(), 1..=4, ()).unwrap();
        let _window = compositor.create_surface(&queue.handle(), ());
        let mut w = Wayland::new(connection).expect("the desktop has pinches");
        let begun = std::time::Instant::now();
        while w.state.zoom.factor < 1.9 && begun.elapsed() < Duration::from_secs(4) {
            // In the program the window library reads the connection.
            if let Some(read) = w.connection.prepare_read() {
                let _ = read.read();
            }
            w.look();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            (w.state.zoom.factor - 2.0).abs() < 1e-6,
            "{:?}",
            w.state.zoom
        );
        let mut p = Pinch(Source::Wayland(Box::new(w)));
        assert!(p.active());
        assert!((p.take() - 2.0).abs() < 1e-5);
        assert_eq!(p.take(), 1.0);
        drop(p);
        stop.store(true, Ordering::Relaxed);
        desktop.join().unwrap();
    }

    #[test]
    fn a_desktop_without_gestures_is_left_alone() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (stop, desktop) = run_desktop(theirs, false, Desktop::default());
        assert!(Wayland::new(Connection::from_socket(ours).unwrap()).is_none());
        stop.store(true, Ordering::Relaxed);
        desktop.join().unwrap();
    }

    #[test]
    fn a_seat_without_a_pointer_is_not_asked_for_one() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let asked = Arc::new(AtomicBool::new(false));
        let touch_only = Desktop {
            asked: asked.clone(),
            ..Desktop::default()
        };
        let (stop, desktop) = run_desktop(theirs, true, touch_only);
        let mut w = Wayland::new(Connection::from_socket(ours).unwrap()).unwrap();
        for _ in 0..50 {
            if let Some(read) = w.connection.prepare_read() {
                let _ = read.read();
            }
            w.look();
            std::thread::sleep(Duration::from_millis(2));
        }
        stop.store(true, Ordering::Relaxed);
        desktop.join().unwrap();
        assert!(!asked.load(Ordering::Relaxed) && w.listening.is_none());
    }
}
