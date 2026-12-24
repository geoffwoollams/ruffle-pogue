//! Counts the memory this program asks for, and ends the player's process when a game takes more than it may.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub struct Counted;

static USED: AtomicU64 = AtomicU64::new(0);
static MOST: AtomicU64 = AtomicU64::new(u64::MAX);

pub fn limit(bytes: u64) {
    MOST.store(bytes, Relaxed);
}

fn more(bytes: usize) {
    if USED.fetch_add(bytes as u64, Relaxed) + bytes as u64 > MOST.load(Relaxed) {
        too_much();
    }
}

#[cold]
fn too_much() -> ! {
    // Nothing here may ask for memory: the same as FromPlayer::Trouble(Trouble::Memory, "").pack()
    let packet = [8u8, crate::wire::Trouble::Memory as u8];
    unsafe {
        libc::send(crate::player::SOCKET, packet.as_ptr().cast(), packet.len(), libc::MSG_NOSIGNAL);
        libc::_exit(1)
    }
}

unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        more(layout.size());
        let got = unsafe { System.alloc(layout) };
        self.check(got)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        more(layout.size());
        let got = unsafe { System.alloc_zeroed(layout) };
        self.check(got)
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        USED.fetch_sub(layout.size() as u64, Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        more(size.saturating_sub(layout.size()));
        USED.fetch_sub(layout.size().saturating_sub(size) as u64, Relaxed);
        let got = unsafe { System.realloc(at, layout, size) };
        self.check(got)
    }
}

impl Counted {
    fn check(&self, got: *mut u8) -> *mut u8 {
        if got.is_null() && MOST.load(Relaxed) != u64::MAX {
            too_much();
        }
        got
    }
}
