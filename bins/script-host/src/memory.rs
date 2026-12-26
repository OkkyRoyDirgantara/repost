//! Two memory limits: one for the JavaScript heap, one for the whole process.

use api_script_proto::msg::EXIT_MEMORY;
use rquickjs::allocator::{Allocator, RustAllocator};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    ptr,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

/// The limit of the engine. Each script brings its own: one with a large response gets more.
#[derive(Clone)]
pub struct EngineLimit(Rc<Cell<usize>>, Rc<Cell<bool>>);

impl EngineLimit {
    /// The process can start before anybody knows what its scripts may use.
    pub fn new(bytes: usize) -> Self {
        Self(Rc::new(Cell::new(bytes)), Rc::default())
    }

    /// The limit of the next script, 0 when it brings none. After the first one never less than
    /// before: what is in use already would not fit any more.
    pub fn for_script(&self, bytes: usize) {
        let old = self.0.get();
        if bytes == 0 {
            return;
        }
        if bytes > old || !self.1.replace(true) {
            // The room for everything else in the process stays the same.
            LIMIT.update(Relaxed, Relaxed, |limit| {
                limit.saturating_sub(old).saturating_add(bytes)
            });
            self.0.set(bytes);
        }
    }
}

/// Allocator for the engine. A script that hits the limit is over: QuickJS may
/// be unable to build an error object then and throws `null`, which the sandbox
/// takes for success. `refused` tells us what really happened.
pub struct EngineMemory {
    used: usize,
    limit: EngineLimit,
    refused: Rc<Cell<bool>>,
}

impl EngineMemory {
    pub fn new(limit: EngineLimit, refused: Rc<Cell<bool>>) -> Self {
        Self {
            used: 0,
            limit,
            refused,
        }
    }

    fn fits(&self, more: usize) -> bool {
        let ok = self
            .used
            .checked_add(more)
            .is_some_and(|n| n <= self.limit.0.get());
        if !ok {
            self.refused.set(true);
        }
        ok
    }

    fn count(&mut self, p: *mut u8) -> *mut u8 {
        if p.is_null() {
            self.refused.set(true);
        } else {
            // SAFETY: `p` was just returned by `RustAllocator`.
            self.used += unsafe { RustAllocator::usable_size(p) };
        }
        p
    }
}

// SAFETY: all memory comes from `RustAllocator`; this only counts and refuses.
unsafe impl Allocator for EngineMemory {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if !self.fits(size) {
            return ptr::null_mut();
        }
        let p = RustAllocator.alloc(size);
        self.count(p)
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        let total = count.saturating_mul(size);
        if total == 0 || !self.fits(total) {
            return ptr::null_mut();
        }
        let p = RustAllocator.calloc(count, size);
        self.count(p)
    }

    unsafe fn dealloc(&mut self, p: *mut u8) {
        unsafe {
            self.used -= RustAllocator::usable_size(p);
            RustAllocator.dealloc(p);
        }
    }

    unsafe fn realloc(&mut self, p: *mut u8, new_size: usize) -> *mut u8 {
        let old = unsafe { RustAllocator::usable_size(p) };
        if new_size > old && !self.fits(new_size - old) {
            return ptr::null_mut();
        }
        let new = unsafe { RustAllocator.realloc(p, new_size) };
        if new.is_null() {
            self.refused.set(true);
            return new;
        }
        self.used -= old;
        self.count(new)
    }

    unsafe fn usable_size(p: *mut u8) -> usize {
        unsafe { RustAllocator::usable_size(p) }
    }
}

/// Counts every allocation of the process, also those of native helpers.
pub struct ProcessMemory;

static USED: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

pub fn limit_process(bytes: usize) {
    LIMIT.store(bytes, Relaxed);
}

/// Ends the process at once, whatever its other threads are doing.
pub fn exit(code: i32) {
    // SAFETY: runs no other code of this process.
    unsafe { libc::_exit(code) }
}

fn add(size: usize) {
    if USED.fetch_add(size, Relaxed).saturating_add(size) > LIMIT.load(Relaxed) {
        // No message and no unwinding: both need memory. The parent knows the code.
        exit(EXIT_MEMORY);
    }
}

// SAFETY: passes everything on to the system allocator.
unsafe impl GlobalAlloc for ProcessMemory {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        add(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        add(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        USED.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        if new_size > l.size() {
            add(new_size - l.size());
        } else {
            USED.fetch_sub(l.size() - new_size, Relaxed);
        }
        unsafe { System.realloc(p, l, new_size) }
    }
}
