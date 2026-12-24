//! POGUE_WINDOW_PARENT: the game's window inside another program's, on X11.

use sdl3_sys::everything::*;
use std::ffi::{c_int, c_ulong, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

use crate::common::log;

static OURS: AtomicU64 = AtomicU64::new(0);
static NOT_PUT_IN: AtomicBool = AtomicBool::new(false);
/// The other program is gone, and this window with it: the game ends as if it was told to
pub static GONE: AtomicBool = AtomicBool::new(false);

pub fn parent() -> Option<String> {
    std::env::var("POGUE_WINDOW_PARENT").ok().filter(|p| !p.is_empty())
}

/// Xlib's XErrorEvent
#[repr(C)]
struct WindowError {
    kind: c_int,
    display: *mut c_void,
    id: c_ulong,
    serial: c_ulong,
    code: u8,
    request: u8,
    minor: u8,
}

/// Xlib's XDestroyWindowEvent
#[repr(C)]
struct Destroyed {
    kind: c_int,
    serial: c_ulong,
    sent: c_int,
    display: *mut c_void,
    told: c_ulong,
    window: c_ulong,
}

extern "C" fn failed(_: *mut c_void, error: *mut WindowError) -> c_int {
    const BAD_WINDOW: u8 = 3;
    const BAD_DRAWABLE: u8 = 9;
    let (ours, error) = (OURS.load(SeqCst), unsafe { &*error });
    if ours == 0 {
        NOT_PUT_IN.store(true, SeqCst);
    } else if error.id as u64 == ours && matches!(error.code, BAD_WINDOW | BAD_DRAWABLE) {
        GONE.store(true, SeqCst);
    }
    0
}

unsafe extern "C" fn event(_: *mut c_void, event: *mut XEvent) -> bool {
    const DESTROY_NOTIFY: c_int = 17;
    let gone = unsafe { &*event.cast::<Destroyed>() };
    if gone.kind == DESTROY_NOTIFY && gone.window as u64 == OURS.load(SeqCst) {
        GONE.store(true, SeqCst);
    }
    true
}

type Handler = extern "C" fn(*mut c_void, *mut WindowError) -> c_int;

/// Puts the window into the other program's before it is ever seen
pub fn enter(window: *mut SDL_Window, parent: &str) -> Result<(), String> {
    let number: c_ulong = parent.parse().ok().filter(|n| *n != 0).ok_or_else(|| format!("POGUE_WINDOW_PARENT isn't a window's number: {parent}"))?;
    unsafe {
        let all = SDL_GetWindowProperties(window);
        let display = SDL_GetPointerProperty(all, SDL_PROP_WINDOW_X11_DISPLAY_POINTER, std::ptr::null_mut());
        let own = SDL_GetNumberProperty(all, SDL_PROP_WINDOW_X11_WINDOW_NUMBER, 0) as c_ulong;
        if display.is_null() {
            return Err("POGUE_WINDOW_PARENT is for X11 only".into());
        }
        // SDL has it open too
        let library = SDL_LoadObject(c"libX11.so.6".as_ptr());
        let find = |name: &std::ffi::CStr| if library.is_null() { None } else { SDL_LoadFunction(library, name.as_ptr()) };
        let (Some(handle), Some(measure), Some(reparent), Some(sync)) = (find(c"XSetErrorHandler"), find(c"XGetGeometry"), find(c"XReparentWindow"), find(c"XSync")) else {
            return Err("libX11.so.6 can't be used".into());
        };
        let handle: extern "C" fn(Handler) -> *mut c_void = std::mem::transmute(handle);
        let measure: extern "C" fn(*mut c_void, c_ulong, *mut c_ulong, *mut c_int, *mut c_int, *mut u32, *mut u32, *mut u32, *mut u32) -> c_int = std::mem::transmute(measure);
        let reparent: extern "C" fn(*mut c_void, c_ulong, c_ulong, c_int, c_int) -> c_int = std::mem::transmute(reparent);
        let sync: extern "C" fn(*mut c_void, c_int) -> c_int = std::mem::transmute(sync);
        sync(display, 0);
        handle(failed);
        let (mut root, mut x, mut y, mut width, mut height, mut border, mut depth) = (0, 0, 0, 0, 0, 0, 0);
        if measure(display, number, &mut root, &mut x, &mut y, &mut width, &mut height, &mut border, &mut depth) == 0 {
            NOT_PUT_IN.store(true, SeqCst);
        } else {
            reparent(display, own, number, 0, 0);
        }
        sync(display, 0);
        if NOT_PUT_IN.load(SeqCst) {
            return Err(format!("there is no window {number} to be in"));
        }
        OURS.store(own as u64, SeqCst);
        SDL_SetX11EventHook(Some(event), std::ptr::null_mut());
        // Its size is only known once it is there
        SDL_ShowWindow(window);
        SDL_SyncWindow(window);
        SDL_GetWindowSizeInPixels(window, &mut x, &mut y);
        log(format!("window: in {number}, {x}x{y}"));
    }
    Ok(())
}
