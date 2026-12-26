use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashSet},
    time::{Duration, Instant},
};

/// Timer queue. Order: due time, then order of creation.
#[derive(Default)]
pub struct Timers {
    heap: BinaryHeap<Reverse<(Instant, u64, u32)>>,
    live: HashSet<u32>,
    seq: u64,
}

impl Timers {
    pub fn arm(&mut self, id: u32, ms: f64) {
        self.seq += 1;
        // The prelude keeps `ms` within 0..=i32::MAX; do not trust it anyway.
        let ms = if ms.is_finite() {
            ms.clamp(0.0, 2_147_483_647.0)
        } else {
            0.0
        };
        let due = Instant::now() + Duration::from_micros((ms * 1000.0) as u64);
        self.live.insert(id);
        self.heap.push(Reverse((due, self.seq, id)));
    }

    pub fn disarm(&mut self, id: u32) {
        self.live.remove(&id);
        // Scripts that set and clear timers in a loop would fill the heap.
        if self.heap.len() > 1024 && self.heap.len() > self.live.len() * 2 {
            let live = &self.live;
            self.heap.retain(|Reverse((_, _, id))| live.contains(id));
        }
    }

    pub fn next_due(&mut self) -> Option<Instant> {
        while let Some(Reverse((due, _, id))) = self.heap.peek() {
            if self.live.contains(id) {
                return Some(*due);
            }
            self.heap.pop();
        }
        None
    }

    /// Moves all of them, because the process could do nothing for this time.
    pub fn delay(&mut self, time: Duration) {
        if !time.is_zero() {
            let later = |Reverse((due, seq, id))| Reverse((due + time, seq, id));
            self.heap = std::mem::take(&mut self.heap)
                .into_iter()
                .map(later)
                .collect();
        }
    }

    /// Takes the next timer whose time has come.
    pub fn pop(&mut self, now: Instant) -> Option<u32> {
        if self.next_due()? > now {
            return None;
        }
        let Reverse((_, _, id)) = self.heap.pop()?;
        self.live.remove(&id);
        Some(id)
    }
}
