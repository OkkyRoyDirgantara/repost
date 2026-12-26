//! The time limit of the work in the engine. The engine asks at short intervals whether the time
//! is over. Native code of the engine does not always do that, so a thread ends the process when
//! the engine is still busy some moments later.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

/// Time for the engine to stop by itself.
const GRACE: Duration = Duration::from_millis(50);
/// Passing something on takes some time too. That is work of the script.
const SHORT: Duration = Duration::from_millis(5);

struct Shared {
    start: Instant,
    /// Microseconds after `start`. 0: there is no limit now.
    end: AtomicU64,
    /// The process waits for the application, and that time does not count.
    is_waiting: AtomicBool,
}

pub struct Deadline {
    shared: Arc<Shared>,
    watcher: Thread,
}

impl Deadline {
    /// `too_late` runs on another thread and has to end the process.
    pub fn new(too_late: impl FnOnce() + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            start: Instant::now(),
            end: AtomicU64::new(0),
            is_waiting: AtomicBool::new(false),
        });
        let watched = shared.clone();
        let watcher = thread::Builder::new()
            .name("watch".into())
            .stack_size(256 << 10)
            .spawn(move || {
                watched.wait();
                too_late();
            })?;
        Ok(Self {
            shared,
            watcher: watcher.thread().clone(),
        })
    }

    /// Work starts that may take this long.
    pub fn start(&self, time: Duration) {
        self.shared.end.store(self.shared.after(time), Relaxed);
        self.watcher.unpark();
    }

    /// Leaves at least this much time from now on.
    pub fn at_least(&self, time: Duration) {
        self.shared.end.fetch_max(self.shared.after(time), Relaxed);
    }

    /// The work is over.
    pub fn clear(&self) {
        // The watcher wakes up once more for nothing, which costs less than waking it now.
        self.shared.end.store(0, Relaxed);
    }

    /// Runs something that may wait for the application, and gives the time back when it did.
    pub fn waiting<T>(&self, wait: impl FnOnce() -> T) -> (T, Duration) {
        let start = Instant::now();
        self.shared.is_waiting.store(true, SeqCst);
        let result = wait();
        let mut time = start.elapsed();
        if time < SHORT {
            time = Duration::ZERO;
        } else {
            let more = |end| (end != 0).then(|| micros(time).saturating_add(end));
            let _ = self.shared.end.try_update(SeqCst, SeqCst, more);
        }
        self.shared.is_waiting.store(false, SeqCst);
        (result, time)
    }

    pub fn is_over(&self) -> bool {
        let end = self.shared.end.load(Relaxed);
        end != 0 && micros(self.shared.start.elapsed()) >= end
    }

    /// For the interrupt handler of the engine.
    pub fn handle(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            watcher: self.watcher.clone(),
        }
    }
}

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).unwrap_or(u64::MAX)
}

impl Shared {
    fn after(&self, time: Duration) -> u64 {
        micros(self.start.elapsed().saturating_add(time)).max(1)
    }

    /// Asked again after `is_waiting`: the wait may have ended in between, with a new end.
    fn is_past(&self) -> bool {
        let end = Duration::from_micros(self.end.load(SeqCst)).saturating_add(GRACE);
        self.start.elapsed() >= end
    }

    fn wait(&self) {
        loop {
            match self.end.load(Relaxed) {
                0 => thread::park(),
                end => {
                    let end = Duration::from_micros(end).saturating_add(GRACE);
                    let left = end.saturating_sub(self.start.elapsed());
                    if !left.is_zero() {
                        thread::park_timeout(left);
                    } else if self.is_waiting.load(SeqCst) {
                        thread::park_timeout(GRACE);
                    } else if self.end.load(SeqCst) != 0 && self.is_past() {
                        return;
                    }
                }
            }
        }
    }
}
