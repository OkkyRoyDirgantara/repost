//! Bounds the bytes of responses that wait for a script.
//!
//! Readers wait while too much is held. The oldest reader may go on alone, up
//! to the size of one response, so that half-read responses cannot block each
//! other for ever.

use std::{
    collections::BTreeSet,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

#[derive(Default)]
struct State {
    held: usize,
    readers: BTreeSet<u64>,
    next: u64,
    closed: bool,
}

pub struct Gate {
    state: Mutex<State>,
    changed: Condvar,
    total: usize,
    each: usize,
    /// Bytes that went to the host's queue and were not written yet.
    queued: Arc<AtomicUsize>,
    queue_low: usize,
}

pub struct Reader {
    gate: Arc<Gate>,
    id: u64,
    bytes: usize,
}

impl Gate {
    pub fn new(total: usize, each: usize, queued: Arc<AtomicUsize>, queue_low: usize) -> Arc<Self> {
        Arc::new(Self { state: Mutex::default(), changed: Condvar::new(), total, each, queued, queue_low })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn reader(self: &Arc<Self>) -> Reader {
        let mut s = self.lock();
        s.next += 1;
        let id = s.next;
        s.readers.insert(id);
        Reader { gate: self.clone(), id, bytes: 0 }
    }

    /// Ends all waiting; used when the host is gone.
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }
}

impl Reader {
    /// Asks for room for `n` more bytes. Waits, and says no when the response
    /// is too large or nobody needs it any more.
    pub fn room(&mut self, n: usize) -> bool {
        if self.bytes + n > self.gate.each {
            return false;
        }
        let mut s = self.gate.lock();
        loop {
            if s.closed {
                return false;
            }
            let queued = self.gate.queued.load(Ordering::Relaxed);
            let oldest = s.readers.first() == Some(&self.id);
            if s.held + queued + n <= self.gate.total || (oldest && queued <= self.gate.queue_low) {
                s.held += n;
                self.bytes += n;
                return true;
            }
            // The queue shrinks without a signal, so look again after a while.
            s = self.gate.changed.wait_timeout(s, Duration::from_millis(5)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

impl Drop for Reader {
    /// The bytes were handed on, or thrown away.
    fn drop(&mut self) {
        let mut s = self.gate.lock();
        s.held -= self.bytes;
        s.readers.remove(&self.id);
        drop(s);
        self.gate.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_large_responses_never_block_each_other() {
        let gate = Gate::new(100, 80, Arc::default(), 0);
        let peak = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..20)
            .map(|i| {
                let (gate, peak) = (gate.clone(), peak.clone());
                std::thread::spawn(move || {
                    let mut r = gate.reader();
                    // Every fifth one is too large.
                    let size = if i % 5 == 0 { 90 } else { 70 };
                    for _ in 0..size {
                        if !r.room(1) {
                            return false;
                        }
                        peak.fetch_max(gate.lock().held, Ordering::Relaxed);
                    }
                    true
                })
            })
            .collect();
        let ok = workers.into_iter().filter_map(|w| w.join().ok()).filter(|ok| *ok).count();
        assert_eq!(ok, 16);
        assert!(peak.load(Ordering::Relaxed) <= 180);
        assert_eq!(gate.lock().held, 0);
        gate.close();
        assert!(!gate.reader().room(1));
    }
}
