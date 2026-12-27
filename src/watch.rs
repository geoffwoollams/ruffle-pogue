//! Ends the program when it can't do so itself: its main thread can be stuck in the graphics driver, for ever.

use sdl3_sys::everything::*;
use std::os::fd::{AsRawFd, IntoRawFd};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::child::{Other, PLAYER};
use crate::common::{self, Problem, log, problem};
use crate::overlay::{Overlay, pogue_overlay_bar_height, pogue_overlay_spot};
use crate::saves::{self, Saves};
use crate::wire::{Bell, socket_pair};

/// How long the program has to end by itself. When its main thread is still in the driver after the first part of that, another
/// takes its place, and gives the player so long
const PATIENCE: Duration = Duration::from_millis(3500);
const FIRST: Duration = Duration::from_millis(1000);
const FOR_PLAYER: Duration = Duration::from_millis(2000);
/// A picture that takes longer to show, and how often that is looked for
const STUCK: u64 = 1000;
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// Told to end, by a signal or by the window while the main thread is stuck
static ENDING: AtomicBool = AtomicBool::new(false);
/// It is about to end, for whatever reason
static OVER: AtomicBool = AtomicBool::new(false);
/// The bell that a signal rings
static SIGNAL: AtomicI32 = AtomicI32::new(-1);
/// What went wrong before the end
static WRONG: Mutex<Option<Problem>> = Mutex::new(None);

/// Whose turn it is with SDL's events and the menu: the main thread's, but for when it is in the driver
static DESK: Mutex<()> = Mutex::new(());
/// Since when it is there, in milliseconds. 0: it isn't
static AWAY: AtomicU64 = AtomicU64::new(0);
static WINDOW: AtomicPtr<SDL_Window> = AtomicPtr::new(std::ptr::null_mut());
static OVERLAY: AtomicPtr<Overlay> = AtomicPtr::new(std::ptr::null_mut());
/// What the main thread would end the game with
type Rest = (Other, Arc<Mutex<Saves>>);
static OTHER: Mutex<Option<Rest>> = Mutex::new(None);
/// Whether the mouse is this copy's
static MOUSE: AtomicBool = AtomicBool::new(true);

fn now() -> u64 {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000
}

pub fn ending() -> bool {
    ENDING.load(SeqCst)
}

/// From a signal's handler too
fn ring() {
    OVER.store(true, SeqCst);
    // (what is interrupted may be about to look at its own error)
    unsafe {
        let error = *libc::__errno_location();
        Bell(SIGNAL.load(SeqCst)).ring();
        *libc::__errno_location() = error;
    }
}

extern "C" fn end(_: libc::c_int) {
    ENDING.store(true, SeqCst);
    ring();
}

/// The main thread closes all from here on. What of that never comes back is cut off
pub fn closing(outcome: &Result<(), Problem>) {
    *WRONG.lock().unwrap_or_else(|e| e.into_inner()) = outcome.clone().err();
    ring();
}

/// `wake` wakes the main thread, if it waits for the window's events
pub fn signals(wake: fn()) -> std::io::Result<()> {
    let (rings, listens) = socket_pair()?;
    SIGNAL.store(rings.into_raw_fd(), SeqCst);
    unsafe {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, end as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    std::thread::Builder::new().name("signals".into()).spawn(move || {
        while !OVER.load(SeqCst) {
            Bell(listens.as_raw_fd()).wait();
        }
        if ending() {
            wake();
        }
        let stuck = AWAY.load(SeqCst);
        std::thread::sleep(FIRST);
        let other = OTHER.lock().unwrap_or_else(|e| e.into_inner()).take();
        match other {
            Some((player, saves)) if stuck != 0 && AWAY.load(SeqCst) == stuck => {
                player.end(FOR_PLAYER, |message| saves.lock().unwrap_or_else(|e| e.into_inner()).take(message));
            }
            _ => std::thread::sleep(PATIENCE - FIRST),
        }
        let saved = saves::wait_while_written();
        log("error the program doesn't end by itself, and is ended by force");
        let player = PLAYER.load(SeqCst);
        if player > 0 {
            unsafe { libc::kill(player, libc::SIGKILL) };
        }
        // (the player ends with this process)
        let wrong = WRONG.try_lock().ok().and_then(|mut wrong| wrong.take());
        let wrong = wrong.or_else(|| (!saved).then(|| problem("save-failed", "a save can't be written in time")));
        unsafe { libc::_exit(wrong.map_or(0, |wrong| common::fail(&wrong))) }
    })?;
    Ok(())
}

/// The main thread's hold on the window's events, given back while it is in the driver
pub struct Desk(Option<MutexGuard<'static, ()>>);

impl Desk {
    /// From here on the window can be closed while the main thread is stuck
    pub fn new(window: *mut SDL_Window, overlay: *mut Overlay, mouse: bool, rest: Rest) -> std::io::Result<Self> {
        WINDOW.store(window, SeqCst);
        OVERLAY.store(overlay, SeqCst);
        MOUSE.store(mouse, SeqCst);
        *OTHER.lock().unwrap_or_else(|e| e.into_inner()) = Some(rest);
        let desk = Self(Some(hold()));
        std::thread::Builder::new().name("window".into()).spawn(look)?;
        Ok(desk)
    }

    /// `work` asks the driver for something, and uses neither SDL's events nor changes the menu
    pub fn away<T>(&mut self, work: impl FnOnce() -> T) -> T {
        AWAY.store(now().max(1), SeqCst);
        self.0 = None;
        let done = work();
        self.0 = Some(hold());
        AWAY.store(0, SeqCst);
        done
    }
}

fn hold() -> MutexGuard<'static, ()> {
    DESK.lock().unwrap_or_else(|e| e.into_inner())
}

/// On a thread of its own: reading the events can get stuck where the main thread is
fn look() {
    while !OVER.load(SeqCst) {
        std::thread::sleep(LOOK_EVERY);
        let since = AWAY.load(SeqCst);
        if since == 0 || now().saturating_sub(since) < STUCK {
            continue;
        }
        let Ok(_desk) = DESK.try_lock() else { continue };
        // Still the same picture? The events stay where they are, for the main thread if it comes back
        if AWAY.load(SeqCst) == since && !OVER.load(SeqCst) && unsafe { wants_out() } {
            log("the window is closed while the graphics driver doesn't answer");
            end(0);
        }
    }
}

/// Whether the window is told to close, or the title bar's button for that has been clicked
unsafe fn wants_out() -> bool {
    const BAR: f32 = 32.0; // the title bar's height, and its button's width, before they are scaled
    const BUTTON: f32 = 46.0;
    const SPOT_BUTTON: i32 = 2;
    unsafe {
        SDL_PumpEvents();
        if SDL_HasEvent(SDL_EVENT_QUIT.0 as u32) || SDL_HasEvent(SDL_EVENT_WINDOW_CLOSE_REQUESTED.0 as u32) {
            return true;
        }
        if !MOUSE.load(SeqCst) {
            return false;
        }
        let (window, overlay) = (WINDOW.load(SeqCst), OVERLAY.load(SeqCst));
        let (mut width, density) = (0, SDL_GetWindowPixelDensity(window));
        SDL_GetWindowSizeInPixels(window, &mut width, std::ptr::null_mut());
        let bar = pogue_overlay_bar_height(overlay) as f32;
        let mut events: [SDL_Event; 64] = std::mem::zeroed();
        let up = SDL_EVENT_MOUSE_BUTTON_UP.0 as u32;
        let count = SDL_PeepEvents(events.as_mut_ptr(), events.len() as i32, SDL_PEEKEVENT, up, up).max(0) as usize;
        events[..count].iter().map(|e| e.button).any(|click| {
            let (x, y) = (click.x * density, click.y * density);
            click.button == 1 && x >= width as f32 - bar * BUTTON / BAR && pogue_overlay_spot(overlay, x, y) == SPOT_BUTTON
        })
    }
}
