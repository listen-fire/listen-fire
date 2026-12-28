//! The memory requests this thread made while counting was on: a counting
//! wrapper over the system allocator, which the test binary installs as its
//! global allocator. The host's own work (the fake module building its
//! answers) is left out by switching counting off while it serves.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Requests {
    /// Fresh blocks asked for (`alloc`, `alloc_zeroed`).
    pub allocs: u64,
    /// Blocks grown or shrunk in place of a fresh one.
    pub reallocs: u64,
    /// Bytes asked for by both, a grown block counted at its new size.
    pub bytes: u64,
}

thread_local! {
    // Const initialised, so reading them never allocates inside the allocator.
    static ON: Cell<bool> = const { Cell::new(false) };
    static SEEN: Cell<Requests> = const { Cell::new(Requests { allocs: 0, reallocs: 0, bytes: 0 }) };
}

pub struct Counting;

fn note(fresh: bool, bytes: usize) {
    // `try_with`: a thread being torn down still frees through here.
    let _ = ON.try_with(|on| {
        if on.get() {
            let _ = SEEN.try_with(|seen| {
                let mut now = seen.get();
                if fresh { now.allocs += 1 } else { now.reallocs += 1 }
                now.bytes += bytes as u64;
                seen.set(now);
            });
        }
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(true, layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(true, layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(false, new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Start counting this thread's requests from zero.
pub fn start() {
    SEEN.with(|seen| seen.set(Requests::default()));
    ON.with(|on| on.set(true));
}

/// Count, or stop counting for a while, without losing what was counted.
pub fn counting(on: bool) {
    ON.with(|flag| flag.set(on));
}

/// Stop counting; what was counted since `start`.
pub fn stop() -> Requests {
    ON.with(|on| on.set(false));
    SEEN.with(Cell::get)
}
