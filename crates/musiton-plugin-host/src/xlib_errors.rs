//! Keeps Xlib from ending the program over a plugin's mistake: without a handler of its
//! own, Xlib answers any refused request (a window that is gone, an unknown atom) with
//! `exit`. Plugins draw through Xlib and count on the host to install one.

use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

type Handler = Option<unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int>;
type SetErrorHandler = unsafe extern "C" fn(Handler) -> Handler;

unsafe extern "C" fn ignore(_display: *mut c_void, _error: *mut c_void) -> c_int {
    0
}

/// `XSetErrorHandler` of the system's Xlib (the one plugins use too), if there is one.
fn set_error_handler() -> Option<SetErrorHandler> {
    static SETTER: OnceLock<Option<SetErrorHandler>> = OnceLock::new();
    *SETTER.get_or_init(|| {
        // SAFETY: Xlib has no load-time code beyond the C library's; the symbol has this
        // signature (Xlib.h); the library is leaked, so the pointer stays valid.
        unsafe {
            let lib = libloading::Library::new("libX11.so.6").ok()?;
            let set = *lib.get::<SetErrorHandler>(b"XSetErrorHandler\0").ok()?;
            std::mem::forget(lib);
            Some(set)
        }
    })
}

/// Replaces Xlib's own handler; one that the program or its window library installed stays.
pub(crate) fn survive() {
    let Some(set) = set_error_handler() else {
        return;
    };
    // SAFETY: both handlers are valid functions of the expected type; `None` stands for
    // Xlib's own, which the second call returns.
    unsafe {
        let before = set(None);
        let xlibs_own = set(Some(ignore));
        let address = |h: Handler| h.map_or(0, |f| f as usize);
        if address(before) != address(xlibs_own) {
            set(before);
        }
    }
}
